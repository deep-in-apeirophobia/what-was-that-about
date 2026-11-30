//! A downloaded frontend, layered over the one compiled into the executable.
//!
//! The overlay directory only holds files that differ from the compiled-in frontend; the rest
//! are served from the executable. Directories are immutable once written, so a running app
//! keeps serving its overlay while a newer one is staged next to it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::files::{safe_rel_path, sha256_hex, FileEntry};
use crate::state::OverlayManifest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Disk,
    Embedded,
}

#[derive(Debug)]
pub struct Overlay {
    pub id: String,
    pub build: u64,
    pub dir: PathBuf,
    files: HashMap<String, (FileEntry, Source)>,
}

pub enum Lookup {
    /// File content from the overlay directory.
    Disk(Vec<u8>),
    /// Serve the compiled-in asset of the same path (identical content).
    Embedded,
}

impl Overlay {
    /// Open an overlay and check it is complete; disk files are verified against their hash.
    pub fn load(dir: &Path, embedded: &[FileEntry]) -> Result<Self> {
        let m: OverlayManifest = serde_json::from_slice(
            &std::fs::read(dir.join("manifest.json")).context("reading overlay manifest")?,
        )?;
        let embedded: HashMap<&str, &str> = embedded
            .iter()
            .map(|f| (f.path.as_str(), f.sha256.as_str()))
            .collect();
        let mut files = HashMap::new();
        for f in m.files {
            if !safe_rel_path(&f.path) {
                bail!("unsafe path {}", f.path);
            }
            let disk = dir.join(&f.path);
            let source = if disk.is_file() {
                if sha256_hex(&std::fs::read(&disk)?) != f.sha256 {
                    bail!("{} is corrupt", f.path);
                }
                Source::Disk
            } else if embedded.get(f.path.as_str()) == Some(&f.sha256.as_str()) {
                Source::Embedded
            } else {
                bail!("{} is missing", f.path);
            };
            files.insert(f.path.clone(), (f, source));
        }
        Ok(Self {
            id: m.id,
            build: m.build,
            dir: dir.to_path_buf(),
            files,
        })
    }

    /// `None`: not part of this frontend (the app then falls back like Tauri does).
    pub fn get(&self, path: &str) -> Option<Lookup> {
        let (f, source) = self.files.get(path)?;
        match source {
            Source::Embedded => Some(Lookup::Embedded),
            Source::Disk => std::fs::read(self.dir.join(&f.path)).ok().map(Lookup::Disk),
        }
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// Content of a disk file with this hash (used as a delta source for the next update).
    pub fn read_by_hash(&self, sha256: &str) -> Option<Vec<u8>> {
        self.files
            .values()
            .find(|(f, s)| *s == Source::Disk && f.sha256 == sha256)
            .and_then(|(f, _)| std::fs::read(self.dir.join(&f.path)).ok())
    }
}
