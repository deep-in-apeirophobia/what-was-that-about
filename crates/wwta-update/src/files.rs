//! File tables: the identity of a frontend build.
//!
//! A table lists every file of the built frontend (`dist/`) with its SHA-256. Its id is the
//! hash of the table itself, so two builds with byte-identical frontends share an id. The
//! desktop app embeds the table of the frontend it was compiled with (see src-tauri/build.rs)
//! and the release manifest carries the table of every published frontend.

use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative path with `/` separators, as the webview requests it (`assets/index-x.js`).
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// All files under `dir`, sorted by path. A missing directory is an empty table.
pub fn scan_dir(dir: &Path) -> std::io::Result<Vec<FileEntry>> {
    let mut out = Vec::new();
    if dir.is_dir() {
        walk(dir, dir, &mut out)?;
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<FileEntry>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            walk(root, &path, out)?;
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .expect("walked path is under root")
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        out.push(FileEntry {
            path: rel,
            sha256: sha256_file(&path)?,
            size: entry.metadata()?.len(),
        });
    }
    Ok(())
}

/// Content id of a table (independent of its order).
pub fn table_id(files: &[FileEntry]) -> String {
    let mut sorted: Vec<&FileEntry> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut h = Sha256::new();
    for f in sorted {
        h.update(f.path.as_bytes());
        h.update([0]);
        h.update(f.sha256.as_bytes());
        h.update(b"\n");
    }
    hex(&h.finalize())
}

/// Reject paths that could escape the directory they are written into.
pub fn safe_rel_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_and_id() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets")).unwrap();
        std::fs::write(dir.path().join("index.html"), "<html>").unwrap();
        std::fs::write(dir.path().join("assets/a.js"), "a").unwrap();
        let t = scan_dir(dir.path()).unwrap();
        assert_eq!(
            t.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            ["assets/a.js", "index.html"]
        );
        assert_eq!(t[0].sha256, sha256_hex(b"a"));
        let mut rev = t.clone();
        rev.reverse();
        assert_eq!(table_id(&t), table_id(&rev));
        std::fs::write(dir.path().join("assets/a.js"), "b").unwrap();
        assert_ne!(table_id(&t), table_id(&scan_dir(dir.path()).unwrap()));
        assert!(scan_dir(&dir.path().join("missing")).unwrap().is_empty());
    }

    #[test]
    fn rejects_escaping_paths() {
        assert!(safe_rel_path("assets/a.js"));
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a//b",
            "C:/x",
            "a\\b",
            "./a",
        ] {
            assert!(!safe_rel_path(bad), "{bad}");
        }
    }
}
