//! `wwta-release` — builds the self-update assets of a release (used by CI).
//!
//! wwta-release keygen
//! wwta-release needed-blobs --prev <dir> --native-id <id>
//! wwta-release publish --channel <c> --build <n> --version <v> --tag <t> --repo <owner/name>
//!     --native-id <id> --prev <dir> --out <dir> [--level 19] [--asset-base <url>] [--unsigned]
//!     --platform <name>,<dist dir>,<executable>[,<installer asset name>] ...
//! wwta-release verify <channel.json> --public-key <base64>
//!
//! `--prev` holds the channel's current `channel.json` and `history.json` (both optional, for
//! the first release) and `blobs/`, where the files listed by `needed-blobs` were downloaded
//! (named by their SHA-256). The signing key comes from `WWTA_UPDATE_SIGNING_KEY`.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use wwta_update::manifest::{Envelope, History, Manifest};
use wwta_update::publish::{self, Options, PlatformInput};

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1).cloned())
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn required(args: &[String], flag: &str) -> Result<String> {
    arg_value(args, flag).with_context(|| format!("missing {flag}"))
}

/// The channel's current manifest and history. The manifest's entries are re-signed when a
/// component is reused, so it must carry a valid signature (`public_key` None: `--unsigned`).
fn read_prev(dir: &Path, public_key: Option<&str>) -> Result<(Option<Manifest>, History)> {
    let manifest = match std::fs::read(dir.join("channel.json")) {
        Ok(b) => {
            let env: Envelope = serde_json::from_slice(&b)?;
            if let Some(pk) = public_key {
                let sig = env
                    .signature
                    .as_deref()
                    .context("the previous channel.json is not signed")?;
                wwta_update::sign::verify(pk, env.manifest.as_bytes(), sig)
                    .context("the previous channel.json")?;
            }
            Some(serde_json::from_str(&env.manifest)?)
        }
        Err(_) => None,
    };
    let history = match std::fs::read(dir.join("history.json")) {
        Ok(b) => serde_json::from_slice(&b)?,
        Err(_) => History::default(),
    };
    Ok((manifest, history))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("keygen") => {
            let (private, public) = wwta_update::sign::keygen()?;
            println!("WWTA_UPDATE_SIGNING_KEY (secret) = {private}");
            println!("WWTA_UPDATE_PUBKEY (variable)    = {public}");
        }
        Some("needed-blobs") => {
            let (_, history) = read_prev(&PathBuf::from(required(&args, "--prev")?), None)?;
            for (url, sha) in publish::needed_blobs(&history, &required(&args, "--native-id")?) {
                println!("{url} {sha}");
            }
        }
        Some("publish") => {
            let prev_dir = PathBuf::from(required(&args, "--prev")?);
            // Apps refuse unsigned manifests; `--unsigned` is for local experiments only.
            let signing_key = std::env::var("WWTA_UPDATE_SIGNING_KEY")
                .ok()
                .filter(|k| !k.trim().is_empty());
            if signing_key.is_none() && !has(&args, "--unsigned") {
                bail!("WWTA_UPDATE_SIGNING_KEY is not set (pass --unsigned for a local test)");
            }
            let public_key = signing_key
                .as_deref()
                .map(wwta_update::sign::public_key)
                .transpose()?;
            let (prev, history) = read_prev(&prev_dir, public_key.as_deref())?;
            let mut platforms = Vec::new();
            for (i, a) in args.iter().enumerate() {
                if a != "--platform" {
                    continue;
                }
                let spec = args.get(i + 1).context("--platform needs a value")?;
                let parts: Vec<&str> = spec.split(',').collect();
                if !(3..=4).contains(&parts.len()) {
                    bail!("--platform {spec}: expected name,dist,executable[,installer]");
                }
                platforms.push(PlatformInput {
                    name: parts[0].into(),
                    dist: parts[1].into(),
                    binary: parts[2].into(),
                    installer: parts
                        .get(3)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string()),
                });
            }
            if platforms.is_empty() {
                bail!("no --platform given");
            }
            let opts = Options {
                channel: required(&args, "--channel")?,
                build: required(&args, "--build")?.parse()?,
                version: required(&args, "--version")?,
                tag: required(&args, "--tag")?,
                repo: required(&args, "--repo")?,
                native_id: required(&args, "--native-id")?,
                published_at: arg_value(&args, "--published-at").unwrap_or_default(),
                platforms,
                prev,
                history,
                prev_blobs: prev_dir.join("blobs"),
                out: PathBuf::from(required(&args, "--out")?),
                signing_key,
                level: arg_value(&args, "--level").map_or(Ok(19), |l| l.parse())?,
                asset_base: arg_value(&args, "--asset-base"),
            };
            let (envelope, _) = publish::publish(&opts)?;
            let m: Manifest = serde_json::from_str(&envelope.manifest)?;
            for (name, p) in &m.platforms {
                let kb = |n: u64| n.div_ceil(1024);
                eprintln!(
                    "{name}: frontend {} ({} KB full, {} deltas); native build {} ({} KB full, deltas {:?} KB)",
                    &p.frontend.id[..12],
                    kb(p.frontend.full.size),
                    p.frontend.deltas.len(),
                    p.native.build,
                    kb(p.native.full.size),
                    p.native.deltas.iter().map(|d| kb(d.blob.size)).collect::<Vec<_>>(),
                );
            }
        }
        Some("verify") => {
            let path = args.get(1).context("missing channel.json")?;
            let env: Envelope = serde_json::from_slice(&std::fs::read(path)?)?;
            let sig = env.signature.as_deref().context("manifest is not signed")?;
            wwta_update::sign::verify(
                &required(&args, "--public-key")?,
                env.manifest.as_bytes(),
                sig,
            )?;
            println!("signature ok");
        }
        _ => {
            eprintln!(
                "usage: wwta-release keygen | needed-blobs | publish | verify (see the source header)"
            );
            std::process::exit(2)
        }
    }
    Ok(())
}
