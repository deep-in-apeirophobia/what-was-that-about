//! Checking for, downloading and staging updates (the app side).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;

use crate::codec;
use crate::files::{sha256_file, sha256_hex, FileEntry};
use crate::manifest::*;
use crate::state::OverlayManifest;

/// What is running now.
#[derive(Debug, Clone)]
pub struct Local {
    pub platform: String,
    pub channel: String,
    /// Newest build in use: the executable's, or the frontend overlay's if newer.
    pub build: u64,
    pub native_id: String,
    /// Frontend being served (overlay or compiled-in).
    pub frontend_id: String,
    /// Frontend compiled into the executable.
    pub embedded_frontend_id: String,
}

#[derive(Debug, Clone)]
pub struct UpdatePlan {
    pub build: u64,
    pub version: String,
    pub tag: String,
    pub notes_url: String,
    pub installer_url: Option<String>,
    /// New executable, when the native code changed.
    pub native: Option<Native>,
    /// Frontend to overlay (absent when the new executable already contains it).
    pub frontend: Option<Frontend>,
    /// Native id after the update.
    pub native_id: String,
}

impl UpdatePlan {
    /// Bytes to download in the best case (deltas apply).
    pub fn download_size(&self, local: &Local, exe_sha256: Option<&str>) -> u64 {
        let n = self.native.as_ref().map_or(0, |n| {
            exe_sha256
                .and_then(|s| n.deltas.iter().find(|d| d.from == s))
                .map_or(n.full.size, |d| d.blob.size)
        });
        let f = self.frontend.as_ref().map_or(0, |f| {
            f.deltas
                .iter()
                .find(|d| d.from == local.frontend_id)
                .map_or(f.full.size, |d| d.blob.size)
        });
        n + f
    }
}

/// Real manifests are tens of KB (four platforms, one file table each).
const MAX_MANIFEST: usize = 4 << 20;

/// Fetch and verify a channel manifest. Unsigned or tampered manifests are refused.
pub async fn fetch_manifest(
    client: &reqwest::Client,
    url: &str,
    public_key: &str,
    channel: &str,
) -> Result<Manifest> {
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .await?
        .error_for_status()?;
    // Read at most MAX_MANIFEST bytes: the signature is only checked after parsing.
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if body.len() + chunk.len() > MAX_MANIFEST {
            bail!("the update manifest is too large");
        }
        body.extend_from_slice(&chunk);
    }
    let envelope: Envelope =
        serde_json::from_slice(&body).context("the update server sent an unreadable manifest")?;
    let sig = envelope
        .signature
        .as_deref()
        .context("the update manifest is not signed")?;
    crate::sign::verify(public_key, envelope.manifest.as_bytes(), sig)?;
    let m: Manifest = serde_json::from_str(&envelope.manifest)?;
    if m.schema > SCHEMA {
        bail!("this version can't read the new update format; install the update manually");
    }
    if m.channel != channel {
        bail!(
            "asked for the {channel} channel but got a {} manifest",
            m.channel
        );
    }
    Ok(m)
}

/// `None`: up to date. `bad_builds` are component builds that failed to start (an executable
/// or frontend keeps the build number that produced it across later releases).
pub fn plan(m: &Manifest, local: &Local, bad_builds: &[u64]) -> Result<Option<UpdatePlan>> {
    let Some(p) = m.platforms.get(&local.platform) else {
        bail!(
            "the {} channel has no build for {}",
            m.channel,
            local.platform
        );
    };
    // Switching channels installs the other channel's newest build even if it is older.
    if m.channel == local.channel && m.build <= local.build {
        return Ok(None);
    }
    let native = (p.native.native_id != local.native_id).then(|| p.native.clone());
    let frontend_after = match &native {
        Some(n) => n.frontend_id.as_str(),
        None => local.frontend_id.as_str(),
    };
    let frontend = (p.frontend.id != frontend_after).then(|| p.frontend.clone());
    if native.is_none() && frontend.is_none() {
        return Ok(None);
    }
    let bad = native
        .as_ref()
        .is_some_and(|n| bad_builds.contains(&n.build))
        || frontend
            .as_ref()
            .is_some_and(|f| bad_builds.contains(&f.build));
    if bad {
        return Ok(None);
    }
    Ok(Some(UpdatePlan {
        build: m.build,
        version: m.version.clone(),
        tag: m.tag.clone(),
        notes_url: m.notes_url.clone(),
        installer_url: p.installer_url.clone(),
        native_id: p.native.native_id.clone(),
        native,
        frontend,
    }))
}

pub type Progress<'a> = dyn FnMut(u64) + Send + 'a;

/// Download a blob into `cache` (resuming a partial download) and check its hash.
pub async fn download(
    client: &reqwest::Client,
    blob: &Blob,
    cache: &Path,
    progress: &mut Progress<'_>,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(cache).await?;
    let dest = cache.join(&blob.sha256);
    let cached = tokio::fs::metadata(&dest)
        .await
        .is_ok_and(|m| m.len() == blob.size)
        && {
            let dest = dest.clone();
            let sha = tokio::task::spawn_blocking(move || sha256_file(&dest)).await?;
            sha.is_ok_and(|s| s == blob.sha256)
        };
    if !cached {
        let _ = tokio::fs::remove_file(&dest).await;
    }
    if cached {
        progress(blob.size);
        return Ok(dest);
    }
    let part = cache.join(format!("{}.part", blob.sha256));
    let mut attempt = 0u32;
    loop {
        let have = tokio::fs::metadata(&part)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if have == blob.size {
            break;
        }
        let result: Result<()> = async {
            if have > blob.size {
                let _ = tokio::fs::remove_file(&part).await;
                bail!("the server sent more data than expected");
            }
            let mut req = client.get(&blob.url);
            if have > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
            }
            let resp = req.send().await?.error_for_status()?;
            let resumed = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
            let mut out = if resumed {
                tokio::fs::OpenOptions::new()
                    .append(true)
                    .open(&part)
                    .await?
            } else {
                tokio::fs::File::create(&part).await?
            };
            let mut done = if resumed { have } else { 0 };
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                // The signed size bounds what reaches the disk.
                if done + chunk.len() as u64 > blob.size {
                    drop(out);
                    let _ = tokio::fs::remove_file(&part).await;
                    bail!("the server sent more data than expected");
                }
                out.write_all(&chunk).await?;
                done += chunk.len() as u64;
                progress(done.min(blob.size));
            }
            out.flush().await?;
            if done != blob.size {
                bail!("the download ended early ({done} of {} bytes)", blob.size);
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            attempt += 1;
            if attempt > 5 {
                return Err(e.context("downloading the update"));
            }
            log::warn!("update download failed (attempt {attempt}): {e:#}; retrying");
            tokio::time::sleep(Duration::from_secs(2u64 << attempt)).await;
        }
    }
    let sha = {
        let part = part.clone();
        tokio::task::spawn_blocking(move || sha256_file(&part)).await??
    };
    if sha != blob.sha256 {
        let _ = tokio::fs::remove_file(&part).await;
        bail!("the downloaded update is corrupt (checksum mismatch)");
    }
    tokio::fs::rename(&part, &dest).await?;
    Ok(dest)
}

/// Build the executable described by `n` at `dest`, from a delta against `current_exe` when
/// one applies, otherwise from the full download.
pub async fn stage_native(
    client: &reqwest::Client,
    cache: &Path,
    n: &Native,
    current_exe: &Path,
    dest: &Path,
    progress: &mut Progress<'_>,
) -> Result<()> {
    let exe = current_exe.to_path_buf();
    let current_sha = tokio::task::spawn_blocking(move || sha256_file(&exe)).await??;
    let mut built = None;
    if let Some(d) = n.deltas.iter().find(|d| d.from == current_sha) {
        let result: Result<Vec<u8>> = async {
            let patch = download(client, &d.blob, cache, progress).await?;
            let exe = current_exe.to_path_buf();
            tokio::task::spawn_blocking(move || {
                codec::apply_patch(&std::fs::read(exe)?, &std::fs::read(patch)?)
            })
            .await?
        }
        .await;
        match result {
            Ok(bytes) if sha256_hex(&bytes) == n.sha256 => built = Some(bytes),
            Ok(_) => log::warn!("update delta produced the wrong executable; downloading it whole"),
            Err(e) => log::warn!("update delta failed: {e:#}; downloading the whole executable"),
        }
    }
    let bytes = match built {
        Some(b) => b,
        None => {
            let full = download(client, &n.full, cache, progress).await?;
            let bytes =
                tokio::task::spawn_blocking(move || codec::decompress(&std::fs::read(full)?))
                    .await??;
            if sha256_hex(&bytes) != n.sha256 {
                bail!("the downloaded executable doesn't match the release");
            }
            bytes
        }
    };
    write_executable(dest, &bytes).await
}

async fn write_executable(dest: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let tmp = dest.with_extension("partial");
    let mut f = tokio::fs::File::create(&tmp).await?;
    f.write_all(bytes).await?;
    // On disk before anything points at it: after a power cut the executable must not come
    // back empty (the rollback code lives in it).
    f.sync_all().await?;
    drop(f);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).await?;
    }
    tokio::fs::rename(&tmp, dest).await?;
    Ok(())
}

/// Write the overlay for `f` under `<root>/<dir name>` and return the directory name.
///
/// `current_id` is the frontend being served (delta base). `local` returns content this
/// machine already has by SHA-256 (the running overlay or the compiled-in assets). Files
/// listed in `embedded` (compiled into the executable that will serve the overlay) are not
/// written; pass none when that executable is a different one than the running one.
#[allow(clippy::too_many_arguments)]
pub async fn stage_frontend(
    client: &reqwest::Client,
    cache: &Path,
    root: &Path,
    f: &Frontend,
    current_id: &str,
    embedded: &[FileEntry],
    local: &(dyn Fn(&str) -> Option<Vec<u8>> + Sync),
    progress: &mut Progress<'_>,
) -> Result<String> {
    let name = f.id[..f.id.len().min(16)].to_string();
    let dir = root.join(&name);
    if crate::overlay::Overlay::load(&dir, embedded).is_ok_and(|o| o.id == f.id) {
        return Ok(name);
    }
    if let Some(d) = f.deltas.iter().find(|d| d.from == current_id) {
        let attempt = match download(client, &d.blob, cache, progress).await {
            Ok(pack) => assemble(&pack, f, &dir, embedded, local),
            Err(e) => Err(e),
        };
        match attempt {
            Ok(()) => return Ok(name),
            Err(e) => log::warn!("frontend delta failed ({e:#}); downloading it whole"),
        }
    }
    let pack = download(client, &f.full, cache, progress).await?;
    assemble(&pack, f, &dir, embedded, local)?;
    Ok(name)
}

fn assemble(
    pack: &Path,
    f: &Frontend,
    dir: &Path,
    embedded: &[FileEntry],
    local: &(dyn Fn(&str) -> Option<Vec<u8>> + Sync),
) -> Result<()> {
    let packed = codec::read_pack(&std::fs::read(pack)?)?;
    let embedded: HashMap<&str, &str> = embedded
        .iter()
        .map(|e| (e.path.as_str(), e.sha256.as_str()))
        .collect();
    let tmp = dir.with_extension("partial");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    for e in &f.files {
        if !crate::files::safe_rel_path(&e.path) {
            bail!("unsafe path {}", e.path);
        }
        if embedded.get(e.path.as_str()) == Some(&e.sha256.as_str()) {
            continue;
        }
        let ok = |b: &Vec<u8>| sha256_hex(b) == e.sha256;
        let bytes = packed
            .get(&e.path)
            .filter(|b| ok(b))
            .cloned()
            .or_else(|| local(&e.sha256).filter(ok))
            .with_context(|| format!("{} is missing", e.path))?;
        let out = tmp.join(&e.path);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(out, bytes)?;
    }
    std::fs::write(
        tmp.join("manifest.json"),
        serde_json::to_vec_pretty(&OverlayManifest {
            id: f.id.clone(),
            build: f.build,
            files: f.files.clone(),
        })?,
    )?;
    let _ = std::fs::remove_dir_all(dir);
    std::fs::rename(&tmp, dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{scan_dir, table_id};

    fn manifest(native_id: &str, frontend_id: &str, native_frontend: &str) -> Manifest {
        let blob = Blob {
            url: String::new(),
            sha256: String::new(),
            size: 10,
        };
        let mut platforms = std::collections::BTreeMap::new();
        platforms.insert(
            "linux-x64".into(),
            Platform {
                installer_url: None,
                native: Native {
                    build: 10,
                    native_id: native_id.into(),
                    sha256: String::new(),
                    size: 0,
                    frontend_id: native_frontend.into(),
                    full: blob.clone(),
                    deltas: vec![],
                },
                frontend: Frontend {
                    id: frontend_id.into(),
                    build: 12,
                    files: vec![],
                    full: blob,
                    deltas: vec![],
                },
            },
        );
        Manifest {
            schema: SCHEMA,
            channel: "nightly".into(),
            build: 12,
            version: "0.1.0".into(),
            tag: "t".into(),
            notes_url: String::new(),
            published_at: String::new(),
            platforms,
        }
    }

    fn local(build: u64, native_id: &str, frontend: &str) -> Local {
        Local {
            platform: "linux-x64".into(),
            channel: "nightly".into(),
            build,
            native_id: native_id.into(),
            frontend_id: frontend.into(),
            embedded_frontend_id: frontend.into(),
        }
    }

    #[test]
    fn plans() {
        // Only the UI changed: frontend overlay, no executable.
        let p = plan(&manifest("n1", "f2", "f1"), &local(10, "n1", "f1"), &[])
            .unwrap()
            .unwrap();
        assert!(p.native.is_none() && p.frontend.is_some());
        // Native changed and its executable contains the newest UI: no overlay.
        let p = plan(&manifest("n2", "f2", "f2"), &local(10, "n1", "f1"), &[])
            .unwrap()
            .unwrap();
        assert!(p.native.is_some() && p.frontend.is_none());
        // Native changed, UI changed again after it: both.
        let p = plan(&manifest("n2", "f3", "f2"), &local(10, "n1", "f1"), &[])
            .unwrap()
            .unwrap();
        assert!(p.native.is_some() && p.frontend.is_some());
        // Up to date, older, or known bad.
        assert!(
            plan(&manifest("n1", "f2", "f1"), &local(12, "n1", "f2"), &[])
                .unwrap()
                .is_none()
        );
        assert!(
            plan(&manifest("n1", "f2", "f1"), &local(13, "n1", "f1"), &[])
                .unwrap()
                .is_none()
        );
        // The manifest (build 12) reuses the executable of build 10, which failed to start.
        assert!(
            plan(&manifest("n2", "f2", "f2"), &local(9, "n1", "f1"), &[10])
                .unwrap()
                .is_none()
        );
        // A bad frontend (build 12) isn't installed either.
        assert!(
            plan(&manifest("n1", "f2", "f1"), &local(10, "n1", "f1"), &[12])
                .unwrap()
                .is_none()
        );
        // The manifest's build number alone doesn't block anything.
        assert!(
            plan(&manifest("n2", "f2", "f2"), &local(9, "n1", "f1"), &[12])
                .unwrap()
                .is_some()
        );
        // Switching channel installs even an older build.
        let mut l = local(13, "n1", "f1");
        l.channel = "stable".into();
        assert!(plan(&manifest("n2", "f2", "f2"), &l, &[])
            .unwrap()
            .is_some());
        // Unknown platform.
        l.platform = "linux-arm64".into();
        assert!(plan(&manifest("n2", "f2", "f2"), &l, &[]).is_err());
    }

    #[test]
    fn assembles_from_pack_and_local_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dist = tmp.path().join("dist");
        std::fs::create_dir_all(dist.join("assets")).unwrap();
        std::fs::write(dist.join("index.html"), "new html").unwrap();
        std::fs::write(dist.join("assets/font.woff2"), "font").unwrap();
        std::fs::write(dist.join("assets/app-2.js"), "app 2").unwrap();
        std::fs::write(dist.join("assets/lib.js"), "lib").unwrap();
        let files = scan_dir(&dist).unwrap();
        let f = Frontend {
            id: table_id(&files),
            build: 2,
            files: files.clone(),
            full: Blob {
                url: String::new(),
                sha256: String::new(),
                size: 0,
            },
            deltas: vec![],
        };
        // The compiled-in frontend has the font; lib.js is in the running overlay.
        let embedded: Vec<FileEntry> = files
            .iter()
            .filter(|e| e.path == "assets/font.woff2")
            .cloned()
            .chain([FileEntry {
                path: "index.html".into(),
                sha256: sha256_hex(b"old html"),
                size: 8,
            }])
            .collect();
        let changed: Vec<&FileEntry> = files
            .iter()
            .filter(|e| e.path == "index.html" || e.path == "assets/app-2.js")
            .collect();
        let pack_path = tmp.path().join("pack");
        std::fs::write(&pack_path, codec::make_pack(&dist, &changed, 3).unwrap()).unwrap();
        let lib_sha = sha256_hex(b"lib");
        let local = |sha: &str| (sha == lib_sha).then(|| b"lib".to_vec());
        let out = tmp.path().join("overlay");
        assemble(&pack_path, &f, &out, &embedded, &local).unwrap();
        assert!(!out.join("assets/font.woff2").exists());
        assert_eq!(std::fs::read(out.join("assets/lib.js")).unwrap(), b"lib");
        let o = crate::overlay::Overlay::load(&out, &embedded).unwrap();
        assert_eq!(o.id, f.id);
        assert!(matches!(
            o.get("assets/font.woff2"),
            Some(crate::overlay::Lookup::Embedded)
        ));
        assert!(
            matches!(o.get("index.html"), Some(crate::overlay::Lookup::Disk(b)) if b == b"new html")
        );
        assert!(o.get("assets/app-1.js").is_none());
        // Without the local file the pack is incomplete.
        let none = |_: &str| None;
        assert!(assemble(&pack_path, &f, &out, &embedded, &none).is_err());
    }
}
