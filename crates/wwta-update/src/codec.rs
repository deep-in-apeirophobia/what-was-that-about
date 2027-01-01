//! Compression, binary deltas and frontend packs (all zstd).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::files::{safe_rel_path, sha256_hex, FileEntry};

/// Large enough to reference a whole executable (~115 MB today) when patching.
fn window_log(len: usize) -> u32 {
    let bits = usize::BITS - len.max(1).leading_zeros();
    bits.clamp(20, 30)
}

/// Upper bound accepted when decoding; the decoder only allocates what a frame declares.
const MAX_WINDOW_LOG: u32 = 31;

pub fn compress(data: &[u8], level: i32) -> Result<Vec<u8>> {
    let mut enc = zstd::stream::write::Encoder::new(Vec::new(), level)?;
    enc.include_checksum(true)?;
    enc.long_distance_matching(true)?;
    enc.window_log(window_log(data.len()))?;
    enc.set_pledged_src_size(Some(data.len() as u64))?;
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

pub fn decompress(data: &[u8]) -> Result<Vec<u8>> {
    let mut dec = zstd::stream::read::Decoder::new(data)?;
    dec.window_log_max(MAX_WINDOW_LOG)?;
    let mut out = Vec::new();
    dec.read_to_end(&mut out)?;
    Ok(out)
}

/// The level of the quick second attempt in `make_patch`.
const QUICK_LEVEL: i32 = 3;

/// A delta that turns `old` into `new` (same format as `zstd --patch-from`).
///
/// No one level is best: between published builds, 19 makes patches a quarter to a third smaller
/// than 3, but when little changed it can miss the long matches and make them 150 times larger.
/// So both are tried (the quick one takes about a second) and the smaller patch wins.
pub fn make_patch(old: &[u8], new: &[u8], level: i32) -> Result<Vec<u8>> {
    let patch = patch_at(old, new, level)?;
    if level <= QUICK_LEVEL {
        return Ok(patch);
    }
    let quick = patch_at(old, new, QUICK_LEVEL)?;
    Ok(if quick.len() < patch.len() {
        quick
    } else {
        patch
    })
}

fn patch_at(old: &[u8], new: &[u8], level: i32) -> Result<Vec<u8>> {
    let mut enc = zstd::stream::write::Encoder::with_ref_prefix(Vec::new(), level, old)?;
    enc.include_checksum(true)?;
    enc.long_distance_matching(true)?;
    enc.window_log(window_log(old.len().max(new.len())))?;
    enc.set_pledged_src_size(Some(new.len() as u64))?;
    enc.write_all(new)?;
    Ok(enc.finish()?)
}

pub fn apply_patch(old: &[u8], patch: &[u8]) -> Result<Vec<u8>> {
    let mut dec = zstd::stream::read::Decoder::with_ref_prefix(patch, old)?;
    dec.window_log_max(MAX_WINDOW_LOG)?;
    let mut out = Vec::new();
    dec.read_to_end(&mut out)?;
    Ok(out)
}

/// tar.zst of `files` read from `root`.
pub fn make_pack(root: &Path, files: &[&FileEntry], level: i32) -> Result<Vec<u8>> {
    let mut tar = tar::Builder::new(Vec::new());
    tar.mode(tar::HeaderMode::Deterministic);
    for f in files {
        let data = std::fs::read(root.join(&f.path)).with_context(|| f.path.clone())?;
        if sha256_hex(&data) != f.sha256 {
            bail!("{} changed while packing", f.path);
        }
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut header, &f.path, data.as_slice())?;
    }
    compress(&tar.into_inner()?, level)
}

/// Files of a pack by path. Rejects paths that would escape the target directory.
pub fn read_pack(data: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    let tar_bytes = decompress(data)?;
    let mut archive = tar::Archive::new(tar_bytes.as_slice());
    let mut out = HashMap::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type() != tar::EntryType::Regular {
            continue;
        }
        let path = entry.path()?.to_string_lossy().replace('\\', "/");
        if !safe_rel_path(&path) {
            bail!("unsafe path in pack: {path}");
        }
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut buf)?;
        out.insert(path, buf);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::scan_dir;

    fn pseudo_random(n: usize, seed: u64) -> Vec<u8> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    #[test]
    fn compress_roundtrip() {
        let data = pseudo_random(300_000, 1);
        assert_eq!(decompress(&compress(&data, 3).unwrap()).unwrap(), data);
    }

    #[test]
    fn patch_is_small_and_exact() {
        let old = pseudo_random(4 << 20, 7);
        let mut new = old.clone();
        // An insertion shifts everything after it, as recompiling a function does.
        new.splice(1000..1000, pseudo_random(5000, 9));
        new[3_000_000] ^= 0xff;
        let patch = make_patch(&old, &new, 19).unwrap();
        assert!(patch.len() < 20_000, "patch is {} bytes", patch.len());
        assert_eq!(apply_patch(&old, &patch).unwrap(), new);
        // Applying against another base fails the checksum instead of producing garbage.
        let other = pseudo_random(4 << 20, 8);
        assert!(apply_patch(&other, &patch).is_err());
    }

    #[test]
    fn pack_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets")).unwrap();
        std::fs::write(dir.path().join("index.html"), "<html>").unwrap();
        std::fs::write(dir.path().join("assets/a.js"), "console.log(1)").unwrap();
        let table = scan_dir(dir.path()).unwrap();
        let pack = make_pack(dir.path(), &table.iter().collect::<Vec<_>>(), 19).unwrap();
        let files = read_pack(&pack).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files["assets/a.js"], b"console.log(1)");
    }

    #[test]
    fn pack_rejects_traversal() {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_entry_type(tar::EntryType::Regular);
        // `append_data` refuses `..`, so write the name into the header by hand.
        header.as_gnu_mut().unwrap().name[..5].copy_from_slice(b"../x\0");
        header.set_cksum();
        tar.append(&header, &b"x"[..]).unwrap();
        let pack = compress(&tar.into_inner().unwrap(), 3).unwrap();
        assert!(read_pack(&pack).is_err());
    }
}
