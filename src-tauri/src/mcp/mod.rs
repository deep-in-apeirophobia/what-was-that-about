//! The MCP server agents on this computer connect to: HTTP on 127.0.0.1 while the app runs,
//! and the `--mcp` stdio entry (see the `wwta-mcp` crate).
//!
//! Scaffold: the listener isn't hosted yet (`start` does nothing, the status is always
//! "off"); the stdio entry serves the library read-only.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use wwta_core::types::Settings;

use crate::events;
use crate::state::{store_settings, AppState};

/// Returned by `mcp_status` and sent on `mcp://status`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    /// "off" | "listening" | "portInUse" | "error"
    pub state: String,
    pub message: Option<String>,
    /// "http://127.0.0.1:47821/mcp" while listening.
    pub url: Option<String>,
    /// The executable stdio clients start with `--mcp` ($APPIMAGE-aware).
    pub exe_path: String,
    /// Requests in the last 60 seconds.
    pub recent_requests: u32,
}

#[tauri::command]
pub fn mcp_status(app: AppHandle) -> McpStatus {
    status(&app)
}

fn status(_app: &AppHandle) -> McpStatus {
    McpStatus {
        state: "off".into(),
        message: None,
        url: None,
        exe_path: exe_path(),
        recent_requests: 0,
    }
}

/// A new access token; clients configured with the old one stop connecting.
#[tauri::command]
pub fn mcp_regenerate_token(app: AppHandle) -> Result<Settings, String> {
    let state = app.state::<AppState>();
    let old = state.settings();
    let mut settings = old.clone();
    settings.mcp.token = generate_token().map_err(|e| e.to_string())?;
    store_settings(&state.paths.settings, &settings).map_err(|e| format!("{e:#}"))?;
    *state.settings.write().unwrap() = settings.clone();
    settings_changed(&app, &old, &settings);
    Ok(settings)
}

/// Starts the HTTP listener when MCP is on (called once from `setup`).
pub fn start(_app: AppHandle) {}

/// After `save_settings` stored new settings: restarts the listener when `enabled`, `port` or
/// `token` changed.
pub fn settings_changed(app: &AppHandle, old: &Settings, new: &Settings) {
    if old.mcp != new.mcp {
        let _ = app.emit(events::MCP_STATUS, status(app));
    }
}

/// Before `save_settings` stores new settings: turning MCP on for the first time creates the
/// access token.
pub fn before_save(settings: &mut Settings) {
    if settings.mcp.enabled && settings.mcp.token.is_empty() {
        match generate_token() {
            Ok(t) => settings.mcp.token = t,
            Err(e) => log::error!("couldn't create an MCP token: {e}"),
        }
    }
}

/// 32 random bytes from the OS, base64url without padding.
pub fn generate_token() -> Result<String, getrandom::Error> {
    use base64::Engine;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

/// What stdio snippets start: the AppImage itself on Linux (the executable lives in a
/// temporary mount), else this executable.
pub fn exe_path() -> String {
    #[cfg(target_os = "linux")]
    if let Some(p) = std::env::var_os("APPIMAGE").filter(|p| !p.is_empty()) {
        return p.to_string_lossy().into_owned();
    }
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `what-was-that-about --mcp`: serve MCP on stdin/stdout until it closes, then exit with
/// the returned code. None without `--mcp`.
pub fn stdio_main(identifier: &str) -> Option<i32> {
    if !std::env::args_os().skip(1).any(|a| a == "--mcp") {
        return None;
    }
    let data_dir = dirs::data_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(identifier);
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("what-was-that-about --mcp: {e}");
            return Some(1);
        }
    };
    Some(match runtime.block_on(wwta_mcp::stdio::run(data_dir)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("what-was-that-about --mcp: {e:#}");
            1
        }
    })
}
