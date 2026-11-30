//! Building a release: manifest, packs and deltas (CI side, `wwta-release publish`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::codec;
use crate::files::{scan_dir, sha256_hex, table_id, FileEntry};
use crate::manifest::*;

/// Frontend deltas published per build (one per recent frontend).
pub const FRONTEND_DELTAS: usize = 8;
/// Native deltas published when the executable changes (one per recent executable).
pub const NATIVE_DELTAS: usize = 2;

pub struct PlatformInput {
    pub name: String,
    /// The built frontend (`dist/`) of this platform.
    pub dist: PathBuf,
    /// The executable exactly as installers install it.
    pub binary: PathBuf,
    /// Asset name of the installer in the same release.
    pub installer: Option<String>,
}

/// Tauri's bundler stamps the installer format into the executable it packages
/// (`__TAURI_BUNDLE_TYPE_VAR_NSS` for NSIS…). Published executables carry the stamp of the
/// installer that can update in place, so they are byte-identical to installed ones and
/// deltas apply.
pub fn default_bundle_type(platform: &str) -> Option<&'static str> {
    if platform.starts_with("windows") {
        Some("NSS")
    } else if platform.starts_with("linux") {
        Some("DEB")
    } else {
        None
    }
}

const BUNDLE_MARKER: &[u8] = b"__TAURI_BUNDLE_TYPE_VAR_";

/// Rewrite the bundle stamp in place, as the bundler does. False when there is none.
pub fn set_bundle_type(exe: &mut [u8], code: &str) -> bool {
    assert_eq!(code.len(), 3);
    let Some(i) = exe.windows(BUNDLE_MARKER.len() + 3).position(|w| {
        w.starts_with(BUNDLE_MARKER) && w[BUNDLE_MARKER.len()..].iter().all(u8::is_ascii_uppercase)
    }) else {
        return false;
    };
    let at = i + BUNDLE_MARKER.len();
    exe[at..at + 3].copy_from_slice(code.as_bytes());
    true
}

pub struct Options {
    pub channel: String,
    pub build: u64,
    pub version: String,
    pub tag: String,
    pub repo: String,
    pub native_id: String,
    pub published_at: String,
    pub platforms: Vec<PlatformInput>,
    /// The channel's current manifest, if any.
    pub prev: Option<Manifest>,
    pub history: History,
    /// Native blobs listed by `needed_blobs`, named by their SHA-256.
    pub prev_blobs: PathBuf,
    /// Receives `assets/` (upload to the build's release), `channel.json` and `history.json`
    /// (upload to the channel's pointer release).
    pub out: PathBuf,
    pub signing_key: Option<String>,
    pub level: i32,
    /// Where the assets will be downloadable from; defaults to the GitHub release of `tag`.
    pub asset_base: Option<String>,
}

/// A SHA-256 in lowercase hex. History is unsigned, so its hashes become file names only after
/// this check.
pub fn is_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// An https URL that can be printed one per line and passed to a shell safely.
fn safe_url(url: &str) -> bool {
    url.starts_with("https://") && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Native blobs the publisher needs for deltas: (url, sha256) of recent executables that
/// differ from `native_id`.
pub fn needed_blobs(history: &History, native_id: &str) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    history
        .platforms
        .values()
        .flat_map(|p| p.natives.iter().take(NATIVE_DELTAS))
        .filter(|r| r.native_id != native_id && is_sha256(&r.full.sha256))
        .filter(|r| safe_url(&r.full.url) && seen.insert(r.full.sha256.clone()))
        .map(|r| (r.full.url.clone(), r.full.sha256.clone()))
        .collect()
}

pub fn publish(o: &Options) -> Result<(Envelope, History)> {
    // A re-run of an older CI run must not point the channel back at its build.
    if let Some(prev) = o.prev.as_ref().filter(|p| p.channel == o.channel) {
        if prev.build >= o.build {
            bail!(
                "the {} channel is already at build {}; not publishing build {}",
                o.channel,
                prev.build,
                o.build
            );
        }
    }
    let assets = o.out.join("assets");
    std::fs::create_dir_all(&assets)?;
    let base = o
        .asset_base
        .clone()
        .unwrap_or_else(|| format!("https://github.com/{}/releases/download/{}", o.repo, o.tag));
    let url = |name: &str| format!("{}/{name}", base.trim_end_matches('/'));
    let mut history = o.history.clone();
    let results: Vec<Result<(String, Platform, PlatformHistory)>> = std::thread::scope(|s| {
        let handles: Vec<_> = o
            .platforms
            .iter()
            .map(|p| {
                let prev = o.prev.as_ref().and_then(|m| m.platforms.get(&p.name));
                let hist = history.platforms.get(&p.name).cloned().unwrap_or_default();
                let assets = &assets;
                let url = &url;
                s.spawn(move || {
                    publish_platform(o, p, prev, hist, assets, url)
                        .with_context(|| format!("platform {}", p.name))
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut platforms = std::collections::BTreeMap::new();
    for r in results {
        let (name, platform, hist) = r?;
        platforms.insert(name.clone(), platform);
        history.platforms.insert(name, hist);
    }
    let manifest = Manifest {
        schema: SCHEMA,
        channel: o.channel.clone(),
        build: o.build,
        version: o.version.clone(),
        tag: o.tag.clone(),
        notes_url: format!("https://github.com/{}/releases/tag/{}", o.repo, o.tag),
        published_at: o.published_at.clone(),
        platforms,
    };
    let text = serde_json::to_string_pretty(&manifest)?;
    let signature = match &o.signing_key {
        Some(k) => Some(crate::sign::sign(k, text.as_bytes())?),
        None => None,
    };
    let envelope = Envelope {
        manifest: text,
        signature,
    };
    std::fs::write(
        o.out.join("channel.json"),
        serde_json::to_vec_pretty(&envelope)?,
    )?;
    std::fs::write(
        o.out.join("history.json"),
        serde_json::to_vec_pretty(&history)?,
    )?;
    Ok((envelope, history))
}

fn publish_platform(
    o: &Options,
    p: &PlatformInput,
    prev: Option<&Platform>,
    mut hist: PlatformHistory,
    assets: &Path,
    url: &(dyn Fn(&str) -> String + Sync),
) -> Result<(String, Platform, PlatformHistory)> {
    // ---- frontend
    let files = scan_dir(&p.dist)?;
    if files.is_empty() {
        bail!("{} is empty", p.dist.display());
    }
    check_html(&p.dist, &files)?;
    let id = table_id(&files);
    let frontend = match prev {
        Some(prev) if prev.frontend.id == id => prev.frontend.clone(),
        _ => {
            let all: Vec<&FileEntry> = files.iter().collect();
            let full = write_asset(
                assets,
                &format!("frontend-{}.tar.zst", short(&id)),
                &codec::make_pack(&p.dist, &all, o.level)?,
                url,
            )?;
            let mut deltas = Vec::new();
            for base in hist.frontends.iter().filter(|f| f.id != id) {
                let have: HashSet<&str> = base.files.iter().map(|f| f.sha256.as_str()).collect();
                let missing: Vec<&FileEntry> = files
                    .iter()
                    .filter(|f| !have.contains(f.sha256.as_str()))
                    .collect();
                let pack = codec::make_pack(&p.dist, &missing, o.level)?;
                if pack.len() as u64 >= full.size {
                    continue;
                }
                let name = format!("frontend-{}-to-{}.tar.zst", short(&base.id), short(&id));
                deltas.push(Delta {
                    from: base.id.clone(),
                    blob: write_asset(assets, &name, &pack, url)?,
                });
            }
            Frontend {
                id: id.clone(),
                build: o.build,
                files: files.clone(),
                full,
                deltas,
            }
        }
    };
    if hist.frontends.first().map(|f| &f.id) != Some(&id) {
        hist.frontends.retain(|f| f.id != id);
        hist.frontends.insert(
            0,
            FrontendRecord {
                id: id.clone(),
                build: o.build,
                files,
            },
        );
        hist.frontends.truncate(FRONTEND_DELTAS + 1);
    }

    // ---- native
    let native = match prev {
        Some(prev) if prev.native.native_id == o.native_id => prev.native.clone(),
        _ => {
            let mut raw =
                std::fs::read(&p.binary).with_context(|| p.binary.display().to_string())?;
            if let Some(code) = default_bundle_type(&p.name) {
                if !set_bundle_type(&mut raw, code) {
                    bail!("{} has no bundle type stamp", p.binary.display());
                }
            }
            let sha256 = sha256_hex(&raw);
            let full = write_asset(
                assets,
                &format!("native-{}-{}.zst", p.name, o.build),
                &codec::compress(&raw, o.level)?,
                url,
            )?;
            let mut deltas = Vec::new();
            for base in hist
                .natives
                .iter()
                .take(NATIVE_DELTAS)
                .filter(|r| r.native_id != o.native_id && r.sha256 != sha256)
            {
                // A missing or damaged base only costs this delta (clients take the full file).
                let old = (is_sha256(&base.full.sha256))
                    .then(|| std::fs::read(o.prev_blobs.join(&base.full.sha256)).ok())
                    .flatten()
                    .filter(|blob| sha256_hex(blob) == base.full.sha256)
                    .and_then(|blob| codec::decompress(&blob).ok())
                    .filter(|old| sha256_hex(old) == base.sha256);
                let Some(old) = old else {
                    eprintln!(
                        "warning: {} build {}: base executable missing or damaged, no delta",
                        p.name, base.build
                    );
                    continue;
                };
                let patch = codec::make_patch(&old, &raw, o.level)?;
                if patch.len() as u64 >= full.size {
                    continue;
                }
                let name = format!("native-{}-{}-to-{}.patch.zst", p.name, base.build, o.build);
                deltas.push(Delta {
                    from: base.sha256.clone(),
                    blob: write_asset(assets, &name, &patch, url)?,
                });
            }
            // A re-run after a half-finished upload may already list this executable.
            hist.natives
                .retain(|r| r.sha256 != sha256 && r.build != o.build);
            hist.natives.insert(
                0,
                NativeRecord {
                    build: o.build,
                    native_id: o.native_id.clone(),
                    sha256: sha256.clone(),
                    full: full.clone(),
                },
            );
            hist.natives.truncate(NATIVE_DELTAS);
            Native {
                build: o.build,
                native_id: o.native_id.clone(),
                sha256,
                size: raw.len() as u64,
                frontend_id: id,
                full,
                deltas,
            }
        }
    };
    Ok((
        p.name.clone(),
        Platform {
            installer_url: p.installer.as_deref().map(url),
            native,
            frontend,
        },
        hist,
    ))
}

fn short(id: &str) -> &str {
    &id[..id.len().min(12)]
}

fn write_asset(
    dir: &Path,
    name: &str,
    data: &[u8],
    url: &(dyn Fn(&str) -> String + Sync),
) -> Result<Blob> {
    std::fs::write(dir.join(name), data)?;
    Ok(Blob {
        url: url(name),
        sha256: sha256_hex(data),
        size: data.len() as u64,
    })
}

/// The app serves updated HTML without Tauri's compile-time CSP processing, which is only
/// needed for inline scripts and styles. Vite emits neither; fail loudly if that changes.
fn check_html(root: &Path, files: &[FileEntry]) -> Result<()> {
    for f in files.iter().filter(|f| f.path.ends_with(".html")) {
        let html = std::fs::read_to_string(root.join(&f.path))?.to_ascii_lowercase();
        if html.contains("<style") {
            bail!("{} has an inline <style>; updates can't serve it", f.path);
        }
        for (i, _) in html.match_indices("<script") {
            let tag = &html[i..html[i..].find('>').map_or(html.len(), |e| i + e)];
            if !tag.contains(" src=") {
                bail!("{} has an inline <script>; updates can't serve it", f.path);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needed_blobs_rejects_unsafe_hashes() {
        let rec = |sha: &str, url: &str| NativeRecord {
            build: 1,
            native_id: "old".into(),
            sha256: sha.into(),
            full: Blob {
                url: url.into(),
                sha256: sha.into(),
                size: 1,
            },
        };
        let good = "a".repeat(64);
        let mut h = History::default();
        h.platforms.insert(
            "linux-x64".into(),
            PlatformHistory {
                frontends: vec![],
                natives: vec![
                    rec("../../target/release/wwta-release", "https://x/a"),
                    rec(&good, "https://x/b"),
                ],
            },
        );
        // A URL that would inject a second line into the CI download loop.
        h.platforms.insert(
            "windows-x64".into(),
            PlatformHistory {
                frontends: vec![],
                natives: vec![rec(&"b".repeat(64), "https://x/c ../../x\nhttps://x/d")],
            },
        );
        assert_eq!(needed_blobs(&h, "new"), [("https://x/b".to_string(), good)]);
        assert!(!is_sha256(&"A".repeat(64)));
    }

    #[test]
    fn stamps_bundle_type() {
        let mut exe = b"xx__TAURI_BUNDLE_TYPE_VAR_UNK\0yy".to_vec();
        assert!(set_bundle_type(&mut exe, "NSS"));
        assert_eq!(exe, b"xx__TAURI_BUNDLE_TYPE_VAR_NSS\0yy");
        assert!(set_bundle_type(&mut exe, "DEB"));
        assert_eq!(exe, b"xx__TAURI_BUNDLE_TYPE_VAR_DEB\0yy");
        assert!(!set_bundle_type(&mut b"nothing here".to_vec(), "DEB"));
    }

    #[test]
    fn rejects_inline_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("index.html");
        std::fs::write(&p, r#"<script type="module" src="/a.js"></script>"#).unwrap();
        check_html(dir.path(), &scan_dir(dir.path()).unwrap()).unwrap();
        std::fs::write(&p, "<script>alert(1)</script>").unwrap();
        assert!(check_html(dir.path(), &scan_dir(dir.path()).unwrap()).is_err());
        std::fs::write(&p, "<style>a{}</style>").unwrap();
        assert!(check_html(dir.path(), &scan_dir(dir.path()).unwrap()).is_err());
    }
}
