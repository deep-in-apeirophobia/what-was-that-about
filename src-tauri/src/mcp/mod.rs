//! The MCP server agents on this computer connect to: HTTP on 127.0.0.1 while the app runs,
//! and the `--mcp` stdio entry (see the `wwta-mcp` crate).
//!
//! `start` (from `setup`) follows the job events and, when MCP is on, binds the port and
//! writes `mcp-endpoint.json` so stdio processes can forward here. `settings_changed`
//! restarts or stops the listener without restarting the app; on exit the endpoint file is
//! removed.

mod app_backend;
mod guard;
mod http;
mod jobs;
// MERGE(M2): delete with reads.rs (see there).
mod reads;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent};
use wwta_core::types::{now_iso, Settings};
use wwta_mcp::discovery::{self, Endpoint};
use wwta_mcp::CancellationToken;

use crate::events;
use crate::state::{store_settings, AppState};
use app_backend::AppBackend;
use jobs::JobTracker;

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

#[derive(Debug, Clone, PartialEq)]
enum Listen {
    Off,
    Listening(u16),
    PortInUse(u16),
    Error(String),
}

struct Running {
    ct: CancellationToken,
    task: tauri::async_runtime::JoinHandle<()>,
}

/// The app's MCP server (managed state).
pub struct McpHost {
    jobs: Arc<JobTracker>,
    /// One start/stop at a time.
    lifecycle: tokio::sync::Mutex<()>,
    running: Mutex<Option<Running>>,
    listen: Mutex<Listen>,
    /// When the recent requests came in (the last minute's).
    requests: Mutex<VecDeque<Instant>>,
    /// `recent_requests` of the last `mcp://status` event.
    reported: AtomicU32,
}

const WINDOW: Duration = Duration::from_secs(60);

impl McpHost {
    fn new(jobs: Arc<JobTracker>) -> Self {
        Self {
            jobs,
            lifecycle: tokio::sync::Mutex::new(()),
            running: Mutex::new(None),
            listen: Mutex::new(Listen::Off),
            requests: Mutex::new(VecDeque::new()),
            reported: AtomicU32::new(0),
        }
    }

    fn record_request(&self) {
        let mut r = self.requests.lock().unwrap();
        r.push_back(Instant::now());
        prune_requests(&mut r);
    }

    fn recent_requests(&self) -> u32 {
        let mut r = self.requests.lock().unwrap();
        prune_requests(&mut r);
        r.len() as u32
    }
}

fn prune_requests(r: &mut VecDeque<Instant>) {
    while r.front().is_some_and(|t| t.elapsed() > WINDOW) {
        r.pop_front();
    }
    // a runaway client can't grow this without bound
    while r.len() > 100_000 {
        r.pop_front();
    }
}

#[tauri::command]
pub fn mcp_status(app: AppHandle) -> McpStatus {
    status(&app)
}

fn status(app: &AppHandle) -> McpStatus {
    let (listen, recent_requests) = match app.try_state::<McpHost>() {
        Some(h) => (h.listen.lock().unwrap().clone(), h.recent_requests()),
        None => (Listen::Off, 0),
    };
    let (state, message, url) = match listen {
        Listen::Off => ("off", None, None),
        Listen::Listening(port) => (
            "listening",
            None,
            Some(format!("http://127.0.0.1:{port}/mcp")),
        ),
        Listen::PortInUse(port) => (
            "portInUse",
            Some(format!(
                "Port {port} is used by another program. Pick another port."
            )),
            None,
        ),
        Listen::Error(e) => ("error", Some(e), None),
    };
    McpStatus {
        state: state.into(),
        message,
        url,
        exe_path: exe_path(),
        recent_requests,
    }
}

fn emit_status(app: &AppHandle) {
    let s = status(app);
    if let Some(h) = app.try_state::<McpHost>() {
        h.reported.store(s.recent_requests, Ordering::Relaxed);
    }
    let _ = app.emit(events::MCP_STATUS, s);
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

/// Called once from `setup`, after `AppState` is managed: follows job events, starts the
/// listener when MCP is on, and removes the endpoint file on exit.
pub fn start(app: AppHandle) {
    let jobs = JobTracker::new();
    jobs.listen(&app);
    app.manage(McpHost::new(jobs));
    let exit = tauri::plugin::Builder::<tauri::Wry>::new("wwta-mcp")
        .on_event(|app, event| {
            if let RunEvent::Exit = event {
                stop_now(app);
            }
        })
        .build();
    if let Err(e) = app.plugin(exit) {
        log::warn!("couldn't watch for exit (the MCP endpoint file may stay behind): {e}");
    }
    spawn_status_ticker(app.clone());
    ensure_token(&app);
    if app.state::<AppState>().settings().mcp.enabled {
        tauri::async_runtime::spawn(apply(app));
    }
}

/// MCP is on but has no token (settings edited by hand): make one.
fn ensure_token(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut s = state.settings();
    if !s.mcp.enabled || !s.mcp.token.is_empty() {
        return;
    }
    match generate_token() {
        Ok(t) => {
            s.mcp.token = t;
            if let Err(e) = store_settings(&state.paths.settings, &s) {
                log::warn!("couldn't save the new MCP token: {e:#}");
            }
            *state.settings.write().unwrap() = s;
        }
        Err(e) => log::error!("couldn't create an MCP token: {e}"),
    }
}

/// Sends `mcp://status` when the request count of the last minute changed (also as old
/// requests age out), checked every few seconds while listening.
fn spawn_status_ticker(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let Some(host) = app.try_state::<McpHost>() else {
                continue;
            };
            let listening = matches!(*host.listen.lock().unwrap(), Listen::Listening(_));
            if listening && host.recent_requests() != host.reported.load(Ordering::Relaxed) {
                emit_status(&app);
            }
        }
    });
}

/// After `save_settings` stored new settings: restarts the listener when `enabled`, `port` or
/// `token` changed (a new token also ends sessions opened with the old one).
pub fn settings_changed(app: &AppHandle, old: &Settings, new: &Settings) {
    let (o, n) = (&old.mcp, &new.mcp);
    if o.enabled != n.enabled || o.port != n.port || o.token != n.token {
        if app.try_state::<McpHost>().is_some() {
            tauri::async_runtime::spawn(apply(app.clone()));
        }
    } else if o != n {
        // what agents may do is read per call; nothing to restart
        emit_status(app);
    }
}

/// Bring the listener in line with the settings: stop it, then start it again if MCP is on.
async fn apply(app: AppHandle) {
    let host = app.state::<McpHost>();
    let _one = host.lifecycle.lock().await;
    let old = host.running.lock().unwrap().take();
    if let Some(r) = old {
        r.ct.cancel();
        // wait for the accept loop to drop the listener, so the port can be bound again
        let _ = r.task.await;
        remove_endpoint(&app);
    }
    let settings = app.state::<AppState>().settings().mcp;
    let listen = if !settings.enabled {
        Listen::Off
    } else if settings.token.is_empty() {
        Listen::Error("There's no access token. Regenerate it.".into())
    } else {
        match http::bind(settings.port).await {
            Ok(listener) => {
                let port = listener
                    .local_addr()
                    .map(|a| a.port())
                    .unwrap_or(settings.port);
                let ct = CancellationToken::new();
                let backend = Arc::new(AppBackend::new(app.clone(), host.jobs.clone()));
                let task = tauri::async_runtime::spawn(http::serve(
                    listener,
                    backend,
                    settings.token.clone(),
                    ct.clone(),
                    hooks(&app),
                ));
                *host.running.lock().unwrap() = Some(Running { ct, task });
                write_endpoint(&app, port);
                log::info!("MCP server listening on 127.0.0.1:{port}");
                Listen::Listening(port)
            }
            Err(e) if port_taken(&e) => {
                log::warn!("MCP port {} is taken: {e}", settings.port);
                Listen::PortInUse(settings.port)
            }
            Err(e) => {
                log::warn!("MCP server couldn't listen on {}: {e}", settings.port);
                Listen::Error(format!("Couldn't listen on port {}: {e}", settings.port))
            }
        }
    };
    *host.listen.lock().unwrap() = listen;
    emit_status(&app);
}

/// Counts requests for the status line and records each tool call (`mcp request`: the
/// tool's name, transport, client name, success and latency; never arguments or results).
fn hooks(app: &AppHandle) -> http::Hooks {
    let (a, b) = (app.clone(), app.clone());
    http::Hooks {
        on_request: Box::new(move |_transport| {
            if let Some(h) = a.try_state::<McpHost>() {
                h.record_request();
            }
        }),
        on_call: Box::new(move |c: http::Call| {
            b.state::<AppState>().analytics.capture(
                "mcp request",
                serde_json::json!({
                    "tool": c.tool,
                    "transport": c.transport,
                    "success": c.success,
                    "latency_ms": c.latency_ms,
                    "client": c.client,
                }),
            );
        }),
    }
}

/// Another program has the port (Windows also refuses ports it reserves, as "access denied").
fn port_taken(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::AddrInUse
        || (cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// On exit: stop serving and remove the endpoint file (synchronously; the runtime is going).
fn stop_now(app: &AppHandle) {
    let Some(host) = app.try_state::<McpHost>() else {
        return;
    };
    let running = host.running.lock().unwrap().take();
    if let Some(r) = running {
        r.ct.cancel();
        remove_endpoint(app);
    }
}

fn write_endpoint(app: &AppHandle, port: u16) {
    let data = &app.state::<AppState>().paths.data;
    let endpoint = Endpoint {
        port,
        pid: std::process::id(),
        app_version: env!("WWTA_APP_VERSION").into(),
        started_at: now_iso(),
    };
    if let Err(e) = discovery::write(data, &endpoint) {
        log::warn!("couldn't write the MCP endpoint file: {e}");
    }
}

/// Removes the endpoint file if this process wrote it (another instance may own it).
fn remove_endpoint(app: &AppHandle) {
    let data = &app.state::<AppState>().paths.data;
    if discovery::read(data).is_some_and(|e| e.pid == std::process::id()) {
        discovery::remove(data);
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
/// the returned code. None without `--mcp`. Logs go to stderr; stdout is the protocol.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_long_and_distinct() {
        let a = generate_token().unwrap();
        let b = generate_token().unwrap();
        assert_eq!(a.len(), 43);
        assert_ne!(a, b);
        assert!(a
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn request_window() {
        let mut r = VecDeque::new();
        r.push_back(Instant::now() - Duration::from_secs(61));
        r.push_back(Instant::now());
        prune_requests(&mut r);
        assert_eq!(r.len(), 1);
    }

    #[tokio::test]
    async fn port_in_use_is_detected() {
        let taken = http::bind(0).await.unwrap();
        let port = taken.local_addr().unwrap().port();
        let e = http::bind(port).await.unwrap_err();
        assert!(port_taken(&e), "{e:?}");
    }
}
