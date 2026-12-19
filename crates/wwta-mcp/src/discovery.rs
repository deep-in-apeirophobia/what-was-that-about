//! `<data dir>/mcp-endpoint.json`: where the running app listens, so the stdio entry can
//! forward to it. The token is not in it (the stdio process reads `settings.json`).
//!
//! The file format is frozen: older installed executables read what newer apps write.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use wwta_core::types::McpSettings;

/// The app's bundle identifier; its data directory is named after it.
pub const IDENTIFIER: &str = "com.whatwasthatabout.desktop";
pub const FILE_NAME: &str = "mcp-endpoint.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub port: u16,
    /// The app's process id (a file left by a crash names a dead process).
    pub pid: u32,
    pub app_version: String,
    /// RFC 3339.
    pub started_at: String,
}

impl Endpoint {
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }
}

/// The app's data directory (Tauri's `app_data_dir`): `dirs::data_dir()/<identifier>`.
pub fn default_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(IDENTIFIER)
}

pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE_NAME)
}

/// The endpoint file, if present and readable. Doesn't check that the app still runs.
pub fn read(data_dir: &Path) -> Option<Endpoint> {
    serde_json::from_slice(&std::fs::read(path(data_dir)).ok()?).ok()
}

/// Writes the file atomically (like `settings.json`), readable only by the user on Unix.
pub fn write(data_dir: &Path, endpoint: &Endpoint) -> io::Result<()> {
    let target = path(data_dir);
    let tmp = target.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(endpoint)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, &target)
}

/// Best effort: readers also check the pid.
pub fn remove(data_dir: &Path) {
    let _ = std::fs::remove_file(path(data_dir));
}

/// The `mcp` part of `settings.json` (defaults when the file or the field is missing).
pub fn read_settings(data_dir: &Path) -> McpSettings {
    std::fs::read(data_dir.join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("mcp").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_read_remove() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), None);
        let e = Endpoint {
            port: 47821,
            pid: 12345,
            app_version: "0.1.0".into(),
            started_at: "2026-12-19T10:00:00Z".into(),
        };
        write(dir.path(), &e).unwrap();
        assert_eq!(read(dir.path()), Some(e.clone()));
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path(dir.path())).unwrap()).unwrap();
        assert_eq!(json["appVersion"], "0.1.0");
        assert_eq!(json["startedAt"], "2026-12-19T10:00:00Z");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(path(dir.path()))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(e.url(), "http://127.0.0.1:47821/mcp");
        remove(dir.path());
        assert_eq!(read(dir.path()), None);
    }

    #[test]
    fn settings_default_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_settings(dir.path()), McpSettings::default());
        std::fs::write(
            dir.path().join("settings.json"),
            r#"{"theme":"dark","mcp":{"enabled":true,"port":5000,"token":"t"}}"#,
        )
        .unwrap();
        let s = read_settings(dir.path());
        assert!(s.enabled);
        assert_eq!(s.port, 5000);
        assert_eq!(s.token, "t");
        assert!(s.allow_write, "missing fields keep their defaults");
    }
}
