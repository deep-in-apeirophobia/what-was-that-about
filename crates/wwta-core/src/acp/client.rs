//! [`AgentClient`]: one agent process per [`AgentConfig`], started lazily, shared by clones.
//! It runs `initialize` (and `authenticate`), hands out sessions up to `max_sessions` at a
//! time, applies the model and effort options, keeps the last lines of stderr for the log,
//! and stops the process after a while without sessions or on [`AgentClient::shutdown`].
//!
//! The JSON-RPC loop is our own (newline-delimited JSON over the child's stdio, ACP v1
//! messages built and read as JSON, the `initialize` reply through the SDK's schema types):
//! the SDK's connection API is closure-scoped and negotiates protocol versions itself, while
//! we need a long-lived connection shared by sessions, our own timeouts and crash handling,
//! and to accept agents that answer `protocolVersion: 2` with a v1 body (Antigravity).

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch, Mutex, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;

use super::process::{self, ProcessTree};
use super::render;
use super::{
    presets, wire, AcpError, AgentConfig, AgentInfo, AgentModel, AuthMethod, McpServerSpec,
    Session, SessionEvent, SessionRequest, StopReason, SystemPromptSupport,
};
use crate::llm::{Msg, Usage};

/// `initialize` must answer within this (npx may first download the adapter: longer).
pub const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(30);
pub const NPX_INITIALIZE_TIMEOUT: Duration = Duration::from_secs(120);
pub const SESSION_NEW_TIMEOUT: Duration = Duration::from_secs(60);
/// Small requests (`session/set_config_option`).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// `authenticate` may wait for the user to finish signing in in a browser.
pub const AUTHENTICATE_TIMEOUT: Duration = Duration::from_secs(300);
/// The agent process stops after this long without a session.
pub const IDLE_SHUTDOWN: Duration = Duration::from_secs(300);
/// How long [`AgentClient::shutdown`] lets the agent exit by itself, and then its process
/// group after SIGTERM, before killing them (the whole shutdown stays under 3 s).
const SHUTDOWN_GRACE: Duration = Duration::from_secs(1);
const STDERR_RING: usize = 16 * 1024;
/// JSON-RPC error code ACP uses for "authentication required".
pub(super) const AUTH_REQUIRED: i64 = -32000;

pub(super) type BoxRead = Box<dyn AsyncRead + Unpin + Send>;
pub(super) type BoxWrite = Box<dyn AsyncWrite + Unpin + Send>;

enum Launcher {
    /// Resolve and spawn the configured program.
    Process,
    /// Tests and the fake agent: a fresh pair of streams per start.
    #[cfg(any(test, feature = "acp-fake"))]
    Streams(Box<dyn Fn() -> (BoxRead, BoxWrite) + Send + Sync>),
}

/// Handle to a local agent. Cheap to clone; clones share the process.
#[derive(Clone)]
pub struct AgentClient {
    inner: Arc<Inner>,
}

pub(super) struct Inner {
    pub(super) cfg: AgentConfig,
    launcher: Launcher,
    slots: Arc<Semaphore>,
    conn: Mutex<Option<Arc<Conn>>>,
    /// Changes with every [`AgentClient::shutdown`], which gives up a start still going on
    /// (it holds `conn` until the agent answered `initialize`).
    stop: watch::Sender<u64>,
    /// Sessions open (and other requests running); the idle timer waits for 0.
    active: AtomicUsize,
    idle_epoch: AtomicU64,
    /// Window size from the last `usage_update`, kept across restarts.
    pub(super) context_size: StdMutex<Option<u64>>,
    stderr: Arc<StdMutex<VecDeque<u8>>>,
    /// Arguments that worked when the configured ones didn't (Gemini's old flag).
    args_override: StdMutex<Option<Vec<String>>>,
    /// [`AgentClient::close`] was called: never start the agent again.
    closed: AtomicBool,
}

fn lock<T>(m: &StdMutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AgentClient {
    /// Starts nothing: the process starts with the first request.
    pub fn new(cfg: AgentConfig) -> Self {
        Self::build(cfg, Launcher::Process)
    }

    /// A client whose "process" is a pair of streams from `connect`, called on every start
    /// (and restart after a crash). For tests: see [`super::fake::FakeAgent::client`].
    #[cfg(any(test, feature = "acp-fake"))]
    pub fn with_streams<F, R, W>(cfg: AgentConfig, connect: F) -> Self
    where
        F: Fn() -> (R, W) + Send + Sync + 'static,
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self::build(
            cfg,
            Launcher::Streams(Box::new(move || {
                let (r, w) = connect();
                (Box::new(r) as BoxRead, Box::new(w) as BoxWrite)
            })),
        )
    }

    fn build(cfg: AgentConfig, launcher: Launcher) -> Self {
        let slots = Arc::new(Semaphore::new(cfg.max_sessions.max(1)));
        Self {
            inner: Arc::new(Inner {
                cfg,
                launcher,
                slots,
                conn: Mutex::new(None),
                stop: watch::channel(0).0,
                active: AtomicUsize::new(0),
                idle_epoch: AtomicU64::new(0),
                context_size: StdMutex::new(None),
                stderr: Arc::new(StdMutex::new(VecDeque::new())),
                args_override: StdMutex::new(None),
                closed: AtomicBool::new(false),
            }),
        }
    }

    pub fn config(&self) -> &AgentConfig {
        &self.inner.cfg
    }

    /// Start if needed and return what the agent said about itself. The first call on a new
    /// process also opens (and closes) one session, which is where agents list their models
    /// and where a missing sign-in shows up.
    pub async fn info(&self) -> Result<AgentInfo, AcpError> {
        let _busy = Busy::new(&self.inner);
        let conn = self.inner.conn().await?;
        if !conn.models_known.load(Ordering::SeqCst) {
            drop(self.open_session(SessionRequest::default()).await?);
        }
        let conn = self.inner.conn().await?;
        let mut info = lock(&conn.info).clone();
        info.context_size = *lock(&self.inner.context_size);
        Ok(info)
    }

    /// Sign in with one of the agent's own methods ([`AgentInfo::auth_methods`]).
    pub async fn authenticate(&self, method_id: &str) -> Result<(), AcpError> {
        let _busy = Busy::new(&self.inner);
        let conn = self.inner.conn().await?;
        let methods = lock(&conn.info).auth_methods.clone();
        conn.rpc
            .call(
                "authenticate",
                json!({ "methodId": method_id }),
                AUTHENTICATE_TIMEOUT,
                "authenticate",
            )
            .await
            .map(|_| ())
            .map_err(|e| self.inner.map_call(e, methods, "authenticate"))
    }

    /// One-shot completion in a session without tools; same shape as
    /// [`crate::llm::Client::complete`]. Errors are [`AcpError`]s inside the `anyhow::Error`.
    pub async fn complete(
        &self,
        messages: &[Msg],
        json_mode: bool,
        cancel: &AtomicBool,
    ) -> anyhow::Result<(String, Option<Usage>)> {
        Ok(self.complete_inner(messages, json_mode, cancel).await?)
    }

    async fn complete_inner(
        &self,
        messages: &[Msg],
        json_mode: bool,
        cancel: &AtomicBool,
    ) -> Result<(String, Option<Usage>), AcpError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(AcpError::Cancelled);
        }
        let req = SessionRequest {
            system: render::system_of(messages),
            mcp_servers: vec![],
        };
        let mut session = tokio::select! {
            s = self.open_session(req) => s?,
            _ = cancelled(cancel) => return Err(AcpError::Cancelled),
        };
        let rendered = render::render(messages, session.render_options(json_mode));
        session.prompt(rendered.blocks).await?;
        let mut text = String::new();
        let mut usage = None;
        loop {
            let event = tokio::select! {
                e = session.next() => e?,
                _ = cancelled(cancel) => {
                    session.cancel().await;
                    return Err(AcpError::Cancelled);
                }
            };
            match event {
                SessionEvent::Text(t) => text.push_str(&t),
                // no tools in a completion: refuse whatever the agent wants to run
                SessionEvent::Permission { request, .. } => session.permit(request, false).await?,
                SessionEvent::Usage { cost_usd, .. } => {
                    usage = Some(Usage {
                        prompt_tokens: 0,
                        completion_tokens: 0,
                        cost: cost_usd,
                    })
                }
                SessionEvent::Done { stop } => {
                    return match stop {
                        StopReason::Refusal => Err(AcpError::Refused),
                        StopReason::Cancelled => Err(AcpError::Cancelled),
                        // max_tokens: the text as is; the JSON repair pass handles a cut-off
                        _ => Ok((text, usage)),
                    };
                }
                SessionEvent::Thought
                | SessionEvent::ToolCall { .. }
                | SessionEvent::ToolCallUpdate { .. } => {}
            }
        }
    }

    /// Open a session (waits for a free slot).
    pub async fn open_session(&self, req: SessionRequest) -> Result<Session, AcpError> {
        let inner = &self.inner;
        let permit = inner
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AcpError::Protocol("the agent client is closed".into()))?;
        let slot = Slot {
            busy: Busy::new(inner),
            _permit: permit,
        };
        let conn = inner.conn().await?;
        // `session/new` runs in a task of its own: when this future is dropped meanwhile (a
        // cancelled request), the task still takes the reply, and dropping the session it
        // made closes that on the agent and frees the slot.
        let task = tokio::spawn({
            let (inner, conn) = (inner.clone(), conn.clone());
            async move {
                let (id, options) = inner.new_session(&conn, &req).await?;
                let (tx, rx) = mpsc::unbounded_channel();
                lock(&conn.rpc.sessions).insert(id.clone(), tx);
                let prefix = match conn.caps.system_prompt {
                    SystemPromptSupport::None => req.system.filter(|s| !s.trim().is_empty()),
                    _ => None,
                };
                let login_hint = presets::login_hint(&inner.cfg.preset);
                // From here the session owns the cleanup (forget it, `session/close`, free
                // the slot), also when the options below are never set.
                let session = Session::new(id.clone(), conn, slot, rx, prefix, login_hint);
                Ok::<_, AcpError>((id, options, session))
            }
        });
        let (id, options, session) = task
            .await
            .map_err(|_| AcpError::Protocol("opening a session failed".into()))??;
        if !conn.rpc.alive() {
            return Err(AcpError::Crashed);
        }
        let options = inner.apply_options(&conn, &id, options).await;
        conn.set_models(&options);
        Ok(session)
    }

    /// Stop the agent and every process it started, if running: close its stdin, give it 1 s
    /// to exit, then end the rest of the tree (Unix: SIGTERM to the process group, SIGKILL
    /// 1 s later; Windows: the job object). Done within about 2.2 s; dropping the future
    /// early still kills the tree. An agent that is still starting is stopped the same
    /// way, and the requests waiting for it fail with [`AcpError::Crashed`]. Later requests start the
    /// agent again.
    pub async fn shutdown(&self) {
        self.inner.stop.send_modify(|n| *n += 1);
        let conn = self.inner.conn.lock().await.take();
        if let Some(c) = conn {
            c.shutdown().await;
        }
    }

    /// Stop the agent like [`AgentClient::shutdown`], for good: every later request on this
    /// client and its clones fails with [`AcpError::Crashed`] instead of starting the agent
    /// again. For a client whose settings were replaced, so a request still running on it
    /// (a Fix with batches left) can't send more of the transcript to the old agent.
    pub async fn close(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        self.shutdown().await;
    }

    /// What the running agent has said about itself so far (`initialize`, the last
    /// `session/new`), without starting anything. After [`AgentClient::info`] failed with
    /// [`AcpError::Auth`] this still has the agent's `auth_methods` (they are also in the
    /// error). None when no agent process is running.
    pub fn known_info(&self) -> Option<AgentInfo> {
        let g = self.inner.conn.try_lock().ok()?;
        let conn = g.as_ref().filter(|c| c.rpc.alive())?;
        let mut info = lock(&conn.info).clone();
        info.context_size = *lock(&self.inner.context_size);
        Some(info)
    }

    /// Whether the agent process is running (started and not crashed or stopped).
    pub fn is_running(&self) -> bool {
        match self.inner.conn.try_lock() {
            Ok(g) => g.as_ref().is_some_and(|c| c.rpc.alive()),
            Err(_) => true,
        }
    }

    /// The last 16 KB the agent wrote to stderr, for the log. Never show it to the user or
    /// send it anywhere: it can contain paths and prompt text.
    pub fn stderr_tail(&self) -> String {
        let ring = lock(&self.inner.stderr);
        let (a, b) = ring.as_slices();
        let mut bytes = a.to_vec();
        bytes.extend_from_slice(b);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

async fn cancelled(flag: &AtomicBool) {
    while !flag.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Tells a start that [`AgentClient::shutdown`] was called since this was made.
struct Stop {
    rx: watch::Receiver<u64>,
    from: u64,
}

impl Stop {
    fn new(tx: &watch::Sender<u64>) -> Self {
        let rx = tx.subscribe();
        let from = *rx.borrow();
        Self { rx, from }
    }

    #[cfg(any(test, feature = "acp-fake"))]
    fn is_stopped(&self) -> bool {
        *self.rx.borrow() != self.from
    }

    /// Returns once stopped, also when asked again. Cancel-safe.
    async fn stopped(&mut self) {
        let from = self.from;
        let _ = self.rx.wait_for(|n| *n != from).await;
    }
}

/// Counts as activity for the idle timer while it lives.
pub(super) struct Busy {
    pub(super) inner: Arc<Inner>,
}

impl Busy {
    fn new(inner: &Arc<Inner>) -> Self {
        inner.active.fetch_add(1, Ordering::SeqCst);
        Self {
            inner: inner.clone(),
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if self.inner.active.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.inner.schedule_idle();
        }
    }
}

/// One of the client's `max_sessions` slots, held by a [`Session`].
pub(super) struct Slot {
    pub(super) busy: Busy,
    _permit: OwnedSemaphorePermit,
}

impl Inner {
    /// The running connection, started if needed.
    async fn conn(self: &Arc<Self>) -> Result<Arc<Conn>, AcpError> {
        // from before the lock: a shutdown also ends the wait of requests queued behind a start
        let mut stop = Stop::new(&self.stop);
        let mut g = self.conn.lock().await;
        if self.closed.load(Ordering::SeqCst) {
            return Err(AcpError::Crashed);
        }
        if let Some(c) = g.as_ref() {
            if c.rpc.alive() {
                return Ok(c.clone());
            }
        }
        if let Some(old) = g.take() {
            old.kill();
        }
        let c = Arc::new(self.start(&mut stop).await?);
        *g = Some(c.clone());
        drop(g);
        self.schedule_idle();
        Ok(c)
    }

    /// Stop the process after [`IDLE_SHUTDOWN`] unless a session opens (or one is open).
    fn schedule_idle(self: &Arc<Self>) {
        let epoch = self.idle_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let weak = Arc::downgrade(self);
        rt.spawn(async move {
            tokio::time::sleep(IDLE_SHUTDOWN).await;
            let Some(inner) = weak.upgrade() else { return };
            let mut g = inner.conn.lock().await;
            if inner.active.load(Ordering::SeqCst) != 0
                || inner.idle_epoch.load(Ordering::SeqCst) != epoch
            {
                return;
            }
            if let Some(c) = g.take() {
                log::debug!("agent: idle, stopping it");
                c.shutdown().await;
            }
        });
    }

    async fn start(&self, stop: &mut Stop) -> Result<Conn, AcpError> {
        let args = lock(&self.args_override)
            .clone()
            .unwrap_or_else(|| self.cfg.args.clone());
        match self.start_with(&args, stop).await {
            Err(AcpError::Crashed)
                if self.cfg.preset == "gemini" && args.iter().any(|a| a == "--acp") =>
            {
                let alt: Vec<String> = args
                    .iter()
                    .map(|a| match a.as_str() {
                        "--acp" => "--experimental-acp".to_string(),
                        _ => a.clone(),
                    })
                    .collect();
                log::info!("agent: `gemini --acp` exited; trying --experimental-acp");
                let conn = self.start_with(&alt, stop).await?;
                *lock(&self.args_override) = Some(alt);
                Ok(conn)
            }
            r => r,
        }
    }

    async fn start_with(&self, args: &[String], stop: &mut Stop) -> Result<Conn, AcpError> {
        let (r, w, tree, stderr): (BoxRead, BoxWrite, Option<ProcessTree>, Option<BoxRead>) =
            match &self.launcher {
                Launcher::Process => {
                    let mut tree = tokio::select! {
                        // first: a request that waited behind a start given up on mustn't
                        // start another. Nothing runs yet while this waits.
                        biased;
                        _ = stop.stopped() => return Err(AcpError::Crashed),
                        tree = self.spawn(args) => tree?,
                    };
                    let (Some(stdin), Some(stdout)) =
                        (tree.child.stdin.take(), tree.child.stdout.take())
                    else {
                        return Err(AcpError::Protocol("the agent's pipes are missing".into()));
                    };
                    let stderr = tree.child.stderr.take().map(|e| Box::new(e) as BoxRead);
                    (Box::new(stdout), Box::new(stdin), Some(tree), stderr)
                }
                #[cfg(any(test, feature = "acp-fake"))]
                Launcher::Streams(connect) => {
                    if stop.is_stopped() {
                        return Err(AcpError::Crashed);
                    }
                    let (r, w) = connect();
                    (r, w, None, None)
                }
            };
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let rpc = Arc::new(Rpc::new(out_tx));
        let mut tasks = vec![
            tokio::spawn(read_loop(rpc.clone(), r)),
            tokio::spawn(write_loop(rpc.clone(), out_rx, w)),
        ];
        if let Some(e) = stderr {
            tasks.push(tokio::spawn(stderr_loop(e, self.stderr.clone())));
        }
        let mut conn = Conn {
            rpc,
            caps: Caps::default(),
            info: StdMutex::new(empty_info()),
            models_known: AtomicBool::new(false),
            tree: StdMutex::new(tree),
            tasks,
        };
        let npx = Path::new(&self.cfg.program)
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("npx"));
        let timeout = if npx {
            NPX_INITIALIZE_TIMEOUT
        } else {
            INITIALIZE_TIMEOUT
        };
        let params = json!({
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": { "readTextFile": false, "writeTextFile": false },
                "terminal": false,
            },
            "clientInfo": { "name": "what-was-that-about", "version": env!("CARGO_PKG_VERSION") },
        });
        // on error `conn` drops here, which kills the process
        let reply = tokio::select! {
            biased;
            _ = stop.stopped() => {
                // the whole shutdown, not just a drop: when the app quits, nothing is left to
                // send the SIGKILL that follows a drop's SIGTERM
                conn.shutdown().await;
                return Err(AcpError::Crashed);
            }
            r = conn.rpc.call("initialize", params, timeout, "initialize") => {
                r.map_err(|e| self.map_call(e, vec![], "initialize"))?
            }
        };
        let (caps, info) = parse_initialize(reply)?;
        conn.caps = caps;
        *lock(&conn.info) = info;
        Ok(conn)
    }

    async fn spawn(&self, args: &[String]) -> Result<ProcessTree, AcpError> {
        let program = self.cfg.program.clone();
        // the resolver may read the login shell's PATH (up to 2 s, once)
        let resolved = tokio::task::spawn_blocking(move || process::resolve(&program))
            .await
            .map_err(|_| AcpError::Protocol("could not look for the agent".into()))?
            .map_err(|e| match e {
                AcpError::Missing { hint } if hint == presets::NODE_HINT => {
                    AcpError::Missing { hint }
                }
                _ => self.missing(),
            })?;
        let _ = std::fs::create_dir_all(&self.cfg.cwd);
        process::spawn_tree(&resolved, args, &self.cfg.env, &self.cfg.cwd).map_err(|e| {
            match e.kind() {
                std::io::ErrorKind::NotFound => self.missing(),
                std::io::ErrorKind::InvalidInput => AcpError::Protocol(e.to_string()),
                _ => AcpError::Protocol(format!("could not start the agent: {e}")),
            }
        })
    }

    fn missing(&self) -> AcpError {
        AcpError::Missing {
            hint: presets::install_hint(&self.cfg.preset, &self.cfg.program).into(),
        }
    }

    /// An error of a request as an [`AcpError`]. The agent's error message is only logged.
    pub(super) fn map_call(&self, e: CallError, methods: Vec<AuthMethod>, what: &str) -> AcpError {
        match e {
            CallError::Acp(a) => a,
            CallError::Rpc(r) if r.code == AUTH_REQUIRED => AcpError::Auth {
                hint: presets::login_hint(&self.cfg.preset).into(),
                methods,
            },
            CallError::Rpc(r) => {
                log::debug!("agent: {what} failed with {}: {}", r.code, r.message);
                AcpError::Protocol(format!("{what} failed (error {})", r.code))
            }
        }
    }

    /// `session/new`; returns the session id and the `configOptions`.
    async fn new_session(
        &self,
        conn: &Conn,
        req: &SessionRequest,
    ) -> Result<(String, Value), AcpError> {
        let mut params = json!({
            "cwd": self.cfg.cwd.to_string_lossy(),
            "mcpServers": req.mcp_servers.iter().map(server_json).collect::<Vec<_>>(),
        });
        if let Some(system) = req.system.as_deref().filter(|s| !s.trim().is_empty()) {
            let mode = match conn.caps.system_prompt {
                SystemPromptSupport::Override => Some("override"),
                SystemPromptSupport::Append => Some("append"),
                SystemPromptSupport::None => None,
            };
            if let Some(mode) = mode {
                params["systemPrompt"] =
                    json!({ "mode": mode, "content": [{ "type": "text", "text": system }] });
            }
        }
        if self.cfg.preset == "claude" {
            // The adapter passes these Agent SDK options through: no built-in tools.
            params["_meta"] = json!({ "claudeCode": { "options": {
                "tools": [],
                "disallowedTools": ["Bash", "Read", "Write", "Edit", "Glob", "Grep",
                    "WebFetch", "WebSearch", "Task", "NotebookEdit"],
            } } });
        }
        let methods = lock(&conn.info).auth_methods.clone();
        let reply = conn
            .rpc
            .call("session/new", params, SESSION_NEW_TIMEOUT, "session/new")
            .await
            .map_err(|e| self.map_call(e, methods, "session/new"))?;
        let id = reply["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AcpError::Protocol("session/new returned no session id".into()))?
            .to_string();
        Ok((
            id,
            reply.get("configOptions").cloned().unwrap_or(Value::Null),
        ))
    }

    /// Select the configured model and effort where the agent offers them. Failures only
    /// mean the agent's default stays; returns the options as they now are.
    async fn apply_options(&self, conn: &Conn, session_id: &str, mut options: Value) -> Value {
        let wanted = [
            ("model", self.cfg.model.as_deref()),
            ("thought_level", self.cfg.effort.as_deref()),
        ];
        for (category, want) in wanted {
            let Some(want) = want else { continue };
            let Some(opt) = select_option(&options, category) else {
                continue;
            };
            let Some(value) = pick_value(&opt, want, category == "thought_level") else {
                log::debug!("agent: no {category} option matches the setting");
                continue;
            };
            if value == opt.current {
                continue;
            }
            let params = json!({ "sessionId": session_id, "configId": opt.id, "value": value });
            match conn
                .rpc
                .call(
                    "session/set_config_option",
                    params,
                    REQUEST_TIMEOUT,
                    "session/set_config_option",
                )
                .await
            {
                Ok(reply) if reply["configOptions"].is_array() => {
                    options = reply["configOptions"].clone()
                }
                Ok(_) => {
                    if let Some(o) = options.as_array_mut().and_then(|a| {
                        a.iter_mut()
                            .find(|o| o["id"].as_str() == Some(opt.id.as_str()))
                    }) {
                        o["currentValue"] = value.into();
                    }
                }
                Err(_) => log::debug!("agent: could not set the {category} option"),
            }
        }
        options
    }
}

fn server_json(s: &McpServerSpec) -> Value {
    json!({
        "name": s.name,
        "command": s.command.to_string_lossy(),
        "args": s.args,
        "env": s.env.iter().map(|(k, v)| json!({ "name": k, "value": v })).collect::<Vec<_>>(),
    })
}

fn empty_info() -> AgentInfo {
    AgentInfo {
        name: String::new(),
        version: String::new(),
        image: false,
        audio: false,
        system_prompt: SystemPromptSupport::None,
        models: vec![],
        current_model: None,
        auth_methods: vec![],
        context_size: None,
    }
}

/// What we need from the `initialize` reply. Any `protocolVersion` ≥ 1 is accepted when the
/// rest reads as v1 (Antigravity answers 2).
fn parse_initialize(v: Value) -> Result<(Caps, AgentInfo), AcpError> {
    let r: wire::InitializeResponse = serde_json::from_value(v)
        .map_err(|_| AcpError::Protocol("the agent's initialize reply could not be read".into()))?;
    if r.protocol_version.as_u16() < 1 {
        return Err(AcpError::Protocol(
            "the agent speaks an older protocol version".into(),
        ));
    }
    let ac = &r.agent_capabilities;
    let system_prompt = match &ac.session_capabilities.system_prompt {
        None => SystemPromptSupport::None,
        Some(s) if s.mode.as_ref().is_some_and(|m| m.override_.is_some()) => {
            SystemPromptSupport::Override
        }
        Some(_) => SystemPromptSupport::Append,
    };
    let caps = Caps {
        image: ac.prompt_capabilities.image,
        audio: ac.prompt_capabilities.audio,
        system_prompt,
        close: ac.session_capabilities.close.is_some(),
    };
    let (name, version) = r
        .agent_info
        .as_ref()
        .map(|i| {
            let name = i.title.clone().filter(|t| !t.trim().is_empty());
            (name.unwrap_or_else(|| i.name.clone()), i.version.clone())
        })
        .unwrap_or_default();
    let info = AgentInfo {
        name,
        version,
        image: caps.image,
        audio: caps.audio,
        system_prompt,
        auth_methods: r.auth_methods.iter().map(AuthMethod::from).collect(),
        ..empty_info()
    };
    Ok((caps, info))
}

/// A select-type session config option.
#[derive(Debug, Clone, PartialEq)]
struct SelectOption {
    id: String,
    current: String,
    /// (value, name)
    choices: Vec<(String, String)>,
}

fn select_option(options: &Value, category: &str) -> Option<SelectOption> {
    let o = options.as_array()?.iter().find(|o| {
        o["category"].as_str() == Some(category) && o["type"].as_str().is_none_or(|t| t == "select")
    })?;
    let mut choices = vec![];
    flatten_choices(&o["options"], &mut choices);
    Some(SelectOption {
        id: o["id"].as_str()?.to_string(),
        current: o["currentValue"].as_str().unwrap_or("").to_string(),
        choices,
    })
}

/// Options may come in groups (`{group, name, options: [...]}`).
fn flatten_choices(v: &Value, out: &mut Vec<(String, String)>) {
    for item in v.as_array().into_iter().flatten() {
        if item["options"].is_array() {
            flatten_choices(&item["options"], out);
        } else if let Some(value) = item["value"].as_str() {
            let name = item["name"].as_str().unwrap_or(value);
            out.push((value.to_string(), name.to_string()));
        }
    }
}

/// The option value for `want`: a value (exact, then any case), then a name (any case), and
/// for effort the usual other words for the three levels. Values come first because settings
/// store a value, and one choice's name may be another's value.
fn pick_value(opt: &SelectOption, want: &str, effort: bool) -> Option<String> {
    let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let exact = |w: &str| {
        let by = |f: &dyn Fn(&(String, String)) -> bool| opt.choices.iter().find(|c| f(c));
        by(&|(v, _)| v == w)
            .or_else(|| by(&|(v, _)| eq(v, w)))
            .or_else(|| by(&|(_, n)| eq(n, w)))
            .map(|(v, _)| v.clone())
    };
    if let Some(v) = exact(want) {
        return Some(v);
    }
    if !effort {
        return None;
    }
    let synonyms: &[&str] = match want.to_ascii_lowercase().as_str() {
        "low" => &["minimal", "min", "light"],
        "medium" => &["default", "normal", "standard"],
        "high" => &["max", "maximum", "xhigh", "heavy"],
        _ => &[],
    };
    synonyms.iter().find_map(|w| exact(w))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Caps {
    pub(super) image: bool,
    pub(super) audio: bool,
    pub(super) system_prompt: SystemPromptSupport,
    /// `session/close` is supported.
    pub(super) close: bool,
}

/// One running agent process (or stream pair) after `initialize`.
pub(super) struct Conn {
    pub(super) rpc: Arc<Rpc>,
    pub(super) caps: Caps,
    pub(super) info: StdMutex<AgentInfo>,
    /// A session was opened, so `info.models` is filled in (or the agent has none).
    models_known: AtomicBool,
    tree: StdMutex<Option<ProcessTree>>,
    tasks: Vec<JoinHandle<()>>,
}

impl Conn {
    fn set_models(&self, options: &Value) {
        let mut info = lock(&self.info);
        match select_option(options, "model") {
            Some(o) => {
                info.models = o
                    .choices
                    .iter()
                    .map(|(id, name)| AgentModel {
                        id: id.clone(),
                        name: name.clone(),
                    })
                    .collect();
                info.current_model = Some(o.current).filter(|c| !c.is_empty());
            }
            None => {
                info.models.clear();
                info.current_model = None;
            }
        }
        self.models_known.store(true, Ordering::SeqCst);
    }

    /// Kill the process tree now; every request and session on it fails with `Crashed`.
    pub(super) fn kill(&self) {
        if let Some(mut tree) = lock(&self.tree).take() {
            tree.kill();
        }
        for t in &self.tasks {
            t.abort();
        }
        self.rpc.die();
    }

    async fn shutdown(&self) {
        let _ = self.rpc.out.send(Out::Close);
        let tree = lock(&self.tree).take();
        if let Some(tree) = tree {
            tree.shutdown(SHUTDOWN_GRACE).await;
        }
        self.kill();
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The channel the reader routes `id`'s messages to; None once the connection is gone.
pub(super) fn session_sender(conn: &Conn, id: &str) -> Option<mpsc::UnboundedSender<Incoming>> {
    lock(&conn.rpc.sessions).get(id).cloned()
}

pub(super) fn forget_session(conn: &Conn, id: &str) {
    lock(&conn.rpc.sessions).remove(id);
}

pub(super) fn auth_methods(conn: &Conn) -> Vec<AuthMethod> {
    lock(&conn.info).auth_methods.clone()
}

pub(super) fn set_context_size(inner: &Inner, size: u64) {
    *lock(&inner.context_size) = Some(size);
}

/// A JSON-RPC error from the agent.
#[derive(Debug, Clone)]
pub(super) struct RpcError {
    pub(super) code: i64,
    pub(super) message: String,
}

pub(super) enum CallError {
    Rpc(RpcError),
    Acp(AcpError),
}

/// Where the response to one of our requests goes.
pub(super) enum Pending {
    Reply(oneshot::Sender<Result<Value, RpcError>>),
    /// `session/prompt`: the response ends the session's event stream for this turn.
    Prompt(mpsc::UnboundedSender<Incoming>),
    /// A `session/new` that timed out: close the session if it opens after all.
    LateSession,
    Ignore,
}

/// What the reader hands a session, in the order it arrived.
pub(super) enum Incoming {
    /// `session/update` params' `update`.
    Update(Value),
    /// `session/request_permission`: answer with the JSON-RPC `id`.
    Permission {
        id: Value,
        params: Value,
    },
    PromptDone(Result<Value, RpcError>),
}

enum Out {
    Line(String),
    /// Close the agent's stdin.
    Close,
}

/// The JSON-RPC side of a connection, shared with the reader task.
pub(super) struct Rpc {
    out: mpsc::UnboundedSender<Out>,
    next_id: AtomicU64,
    pending: StdMutex<HashMap<u64, Pending>>,
    pub(super) sessions: StdMutex<HashMap<String, mpsc::UnboundedSender<Incoming>>>,
    alive: AtomicBool,
}

impl Rpc {
    fn new(out: mpsc::UnboundedSender<Out>) -> Self {
        Self {
            out,
            next_id: AtomicU64::new(1),
            pending: StdMutex::new(HashMap::new()),
            sessions: StdMutex::new(HashMap::new()),
            alive: AtomicBool::new(true),
        }
    }

    pub(super) fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn send(&self, v: &Value) {
        let _ = self.out.send(Out::Line(v.to_string()));
    }

    pub(super) fn notify(&self, method: &str, params: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    pub(super) fn respond(&self, id: Value, result: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    fn respond_error(&self, id: Value, code: i64, message: &str) {
        self.send(
            &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        );
    }

    /// Send a request; its response goes to `pending`.
    pub(super) fn start_call(
        &self,
        method: &str,
        params: Value,
        pending: Pending,
    ) -> Result<u64, AcpError> {
        if !self.alive() {
            return Err(AcpError::Crashed);
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        lock(&self.pending).insert(id, pending);
        // `die` may have cleared the map just before the insert
        if !self.alive() {
            lock(&self.pending).remove(&id);
            return Err(AcpError::Crashed);
        }
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        Ok(id)
    }

    pub(super) async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        label: &'static str,
    ) -> Result<Value, CallError> {
        let (tx, rx) = oneshot::channel();
        let id = self
            .start_call(method, params, Pending::Reply(tx))
            .map_err(CallError::Acp)?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(r)) => r.map_err(CallError::Rpc),
            Ok(Err(_)) => Err(CallError::Acp(AcpError::Crashed)),
            Err(_) => {
                let mut pending = lock(&self.pending);
                if method == "session/new" {
                    if let Some(p) = pending.get_mut(&id) {
                        *p = Pending::LateSession;
                    }
                } else {
                    pending.remove(&id);
                }
                Err(CallError::Acp(AcpError::Timeout(label)))
            }
        }
    }

    /// The connection is gone: every waiting request and session gets `Crashed`.
    fn die(&self) {
        self.alive.store(false, Ordering::SeqCst);
        lock(&self.pending).clear();
        lock(&self.sessions).clear();
    }

    fn dispatch(&self, v: Value) {
        let id = v.get("id").filter(|i| !i.is_null()).cloned();
        let Some(method) = v.get("method").and_then(Value::as_str) else {
            let Some(n) = id.as_ref().and_then(Value::as_u64) else {
                return;
            };
            let Some(pending) = lock(&self.pending).remove(&n) else {
                return;
            };
            let result = match v.get("error") {
                Some(e) => Err(RpcError {
                    code: e["code"].as_i64().unwrap_or(0),
                    message: e["message"].as_str().unwrap_or("").to_string(),
                }),
                None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
            };
            match pending {
                Pending::Reply(tx) => {
                    let _ = tx.send(result);
                }
                Pending::Prompt(tx) => {
                    let _ = tx.send(Incoming::PromptDone(result));
                }
                Pending::LateSession => {
                    if let Some(sid) = result
                        .ok()
                        .and_then(|r| Some(r["sessionId"].as_str()?.to_string()))
                    {
                        // an agent without `session/close` answers with an error, which is ignored
                        let _ = self.start_call(
                            "session/close",
                            json!({ "sessionId": sid }),
                            Pending::Ignore,
                        );
                    }
                }
                Pending::Ignore => {}
            }
            return;
        };
        let params = v.get("params").cloned().unwrap_or(Value::Null);
        let session = |p: &Value| {
            let sid = p["sessionId"].as_str()?;
            lock(&self.sessions).get(sid).cloned()
        };
        match (method, id) {
            ("session/request_permission", Some(id)) => match session(&params) {
                Some(tx) => {
                    if let Err(mpsc::error::SendError(Incoming::Permission { id, .. })) =
                        tx.send(Incoming::Permission {
                            id: id.clone(),
                            params,
                        })
                    {
                        self.respond(id, json!({ "outcome": { "outcome": "cancelled" } }));
                    }
                }
                None => self.respond(id, json!({ "outcome": { "outcome": "cancelled" } })),
            },
            // No fs or terminal capability was offered; anything else is unknown to us.
            (_, Some(id)) => self.respond_error(id, -32601, "method not found"),
            ("session/update", None) => {
                if let Some(tx) = session(&params) {
                    let _ = tx.send(Incoming::Update(params["update"].clone()));
                }
            }
            _ => {}
        }
    }
}

/// Longest message line taken from the agent; a longer one is cut there (and then fails to
/// parse and is skipped), so an agent can't make the app hold an endless line.
const MAX_LINE: u64 = 64 * 1024 * 1024;

async fn read_loop(rpc: Arc<Rpc>, r: BoxRead) {
    let mut r = BufReader::new(r);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut r).take(MAX_LINE).read_until(b'\n', &mut line).await {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                log::debug!("agent: reading its output failed: {e}");
                break;
            }
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice::<Value>(&line) {
            Ok(v) => rpc.dispatch(v),
            Err(_) => log::debug!("agent: skipped an output line that isn't JSON"),
        }
    }
    rpc.die();
}

/// Writes queued messages to the agent's stdin. When that fails (the agent closed its stdin
/// or exited), the connection is dead: pending requests fail now instead of timing out, and
/// the next request starts the agent again.
async fn write_loop(rpc: Arc<Rpc>, mut rx: mpsc::UnboundedReceiver<Out>, mut w: BoxWrite) {
    while let Some(out) = rx.recv().await {
        match out {
            Out::Line(mut s) => {
                s.push('\n');
                if w.write_all(s.as_bytes()).await.is_err() || w.flush().await.is_err() {
                    log::debug!("agent: writing to its input failed");
                    rpc.die();
                    break;
                }
            }
            Out::Close => break,
        }
    }
    let _ = w.shutdown().await;
}

async fn stderr_loop(r: BoxRead, ring: Arc<StdMutex<VecDeque<u8>>>) {
    let mut r = BufReader::new(r);
    let mut line = Vec::new();
    loop {
        line.clear();
        // at most the ring's size per "line": progress output without line breaks (only
        // carriage returns) mustn't grow without bound
        match (&mut r)
            .take(STDERR_RING as u64)
            .read_until(b'\n', &mut line)
            .await
        {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        log::debug!(
            "agent stderr: {}",
            String::from_utf8_lossy(&line).trim_end()
        );
        let mut ring = lock(&ring);
        ring.extend(&line);
        let excess = ring.len().saturating_sub(STDERR_RING);
        ring.drain(..excess);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_config_options() {
        let options = json!([
            { "id": "model", "name": "Model", "category": "model", "type": "select",
              "currentValue": "sonnet",
              "options": [
                { "group": "a", "name": "Fast", "options": [{ "value": "haiku", "name": "Haiku" }] },
                { "value": "sonnet", "name": "Sonnet" },
              ] },
            { "id": "effort", "name": "Effort", "category": "thought_level", "type": "select",
              "currentValue": "default",
              "options": [{ "value": "minimal" }, { "value": "default" }, { "value": "max" }] },
            { "id": "web", "name": "Web", "category": "other", "type": "boolean", "currentValue": true },
        ]);
        let m = select_option(&options, "model").unwrap();
        assert_eq!(m.current, "sonnet");
        assert_eq!(
            m.choices,
            [
                ("haiku".into(), "Haiku".into()),
                ("sonnet".into(), "Sonnet".into())
            ]
        );
        assert_eq!(pick_value(&m, "HAIKU", false).as_deref(), Some("haiku"));
        assert_eq!(pick_value(&m, "Sonnet", false).as_deref(), Some("sonnet"));
        assert_eq!(pick_value(&m, "opus", false), None);
        let e = select_option(&options, "thought_level").unwrap();
        assert_eq!(pick_value(&e, "low", true).as_deref(), Some("minimal"));
        assert_eq!(pick_value(&e, "medium", true).as_deref(), Some("default"));
        assert_eq!(pick_value(&e, "high", true).as_deref(), Some("max"));
        // a value wins over another choice's name, and an exact value over a case-blind one
        let clash = SelectOption {
            id: "model".into(),
            current: String::new(),
            choices: vec![
                ("provider/fast".into(), "slow".into()),
                ("SLOW".into(), "Shouty".into()),
                ("slow".into(), "Slow (local)".into()),
            ],
        };
        assert_eq!(pick_value(&clash, "slow", false).as_deref(), Some("slow"));
        assert_eq!(pick_value(&clash, "Slow", false).as_deref(), Some("SLOW"));
        assert_eq!(
            pick_value(&clash, "Slow (LOCAL)", false).as_deref(),
            Some("slow")
        );
        assert!(select_option(&options, "mode").is_none());
        assert!(select_option(&Value::Null, "model").is_none());
    }

    #[test]
    fn reads_initialize_replies() {
        let (caps, info) = parse_initialize(json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "promptCapabilities": { "image": true },
                "sessionCapabilities": { "close": {}, "systemPrompt": { "mode": { "override": {} } } },
            },
            "authMethods": [{ "id": "chat-gpt", "name": "ChatGPT" }],
            "agentInfo": { "name": "codex-acp", "title": "Codex", "version": "0.9.1" },
        }))
        .unwrap();
        assert!(caps.image && !caps.audio && caps.close);
        assert_eq!(caps.system_prompt, SystemPromptSupport::Override);
        assert_eq!(
            (info.name.as_str(), info.version.as_str()),
            ("Codex", "0.9.1")
        );
        assert_eq!(info.auth_methods[0].id, "chat-gpt");
        // only "append": systemPrompt without the override mode
        let (caps, info) = parse_initialize(json!({
            "protocolVersion": 2,
            "agentCapabilities": { "sessionCapabilities": { "systemPrompt": {} } },
            "agentInfo": { "name": "antigravity", "version": "1.0" },
        }))
        .unwrap();
        assert_eq!(caps.system_prompt, SystemPromptSupport::Append);
        assert_eq!(info.name, "antigravity");
        // nothing optional at all
        let (caps, _) = parse_initialize(json!({ "protocolVersion": 1 })).unwrap();
        assert_eq!(caps, Caps::default());
        assert!(parse_initialize(json!({ "protocolVersion": 0 })).is_err());
        assert!(parse_initialize(json!({ "nope": 1 })).is_err());
    }

    // --- AgentClient against the scripted fake agent ---

    use crate::acp::fake::{fake_config, FakeAgent, FakeLog};
    use crate::acp::render::JSON_SUFFIX;
    use crate::acp::Block;

    fn fake(v: Value) -> FakeAgent {
        FakeAgent::from_json(&v).unwrap()
    }

    fn seen(log: &FakeLog, method: &str) -> Vec<Value> {
        log.lock()
            .unwrap()
            .iter()
            .filter(|m| m["method"] == method)
            .cloned()
            .collect()
    }

    /// The client's answers to the fake's permission requests.
    fn permission_answers(log: &FakeLog) -> Vec<Value> {
        log.lock()
            .unwrap()
            .iter()
            .filter(|m| m.get("method").is_none() && m["result"]["outcome"].is_object())
            .map(|m| m["result"]["outcome"].clone())
            .collect()
    }

    async fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
        for _ in 0..500 {
            if cond() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out waiting for {what}");
    }

    fn acp_err(e: anyhow::Error) -> AcpError {
        e.downcast::<AcpError>().expect("an AcpError")
    }

    static NO: AtomicBool = AtomicBool::new(false);

    #[tokio::test]
    async fn handshake_and_completion() {
        let agent = fake(json!({
            "image": true, "models": ["small", "large"], "systemPrompt": "override",
            "script": [{ "steps": [{ "thought": "hmm" }, { "text": "Hel" }, { "text": "lo" }] }],
        }));
        let mut cfg = fake_config();
        cfg.model = Some("large".into());
        cfg.effort = Some("high".into());
        let (client, log) = agent.client(cfg, false);
        assert!(
            !client.is_running(),
            "nothing starts before the first request"
        );
        let msgs = [Msg::system("Be brief."), Msg::user("Hi")];
        let (text, usage) = client.complete(&msgs, true, &NO).await.unwrap();
        assert_eq!(text, "Hello");
        assert_eq!(usage.unwrap().cost, Some(0.001));
        assert!(client.is_running());

        let init = &seen(&log, "initialize")[0]["params"];
        assert_eq!(init["protocolVersion"], 1);
        assert_eq!(init["clientCapabilities"]["terminal"], false);
        assert_eq!(init["clientCapabilities"]["fs"]["readTextFile"], false);
        assert_eq!(init["clientInfo"]["name"], "what-was-that-about");
        let new = &seen(&log, "session/new")[0]["params"];
        assert_eq!(new["mcpServers"], json!([]));
        assert_eq!(new["systemPrompt"]["mode"], "override");
        assert_eq!(new["systemPrompt"]["content"][0]["text"], "Be brief.");
        assert!(
            new.get("_meta").is_none(),
            "Claude's options go to Claude only"
        );
        let set: Vec<(Value, Value)> = seen(&log, "session/set_config_option")
            .iter()
            .map(|m| {
                (
                    m["params"]["configId"].clone(),
                    m["params"]["value"].clone(),
                )
            })
            .collect();
        assert_eq!(
            set,
            [
                (json!("model"), json!("large")),
                (json!("effort"), json!("high"))
            ]
        );
        let prompt = &seen(&log, "session/prompt")[0]["params"]["prompt"];
        assert_eq!(
            prompt,
            &json!([{ "type": "text", "text": format!("Hi\n\n{JSON_SUFFIX}") }])
        );

        let info = client.info().await.unwrap();
        assert_eq!((info.name.as_str(), info.image), ("Fake agent", true));
        assert_eq!(info.system_prompt, SystemPromptSupport::Override);
        let models: Vec<&str> = info.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(models, ["small", "large"]);
        assert_eq!(info.current_model.as_deref(), Some("large"));
        assert_eq!(info.context_size, Some(200_000));
        assert_eq!(info.auth_methods[0].id, "fake-login");
        // one process for both requests, and the session was closed
        assert_eq!(seen(&log, "initialize").len(), 1);
        wait_for("session/close", || seen(&log, "session/close").len() == 1).await;
    }

    #[tokio::test]
    async fn system_prompt_as_the_agent_allows() {
        // no support: the system text goes in front of the prompt
        let (client, log) = fake(json!({ "script": [{ "steps": [{ "text": "ok" }] }] }))
            .client(fake_config(), false);
        let msgs = [Msg::system("SYS"), Msg::user("Q")];
        client.complete(&msgs, false, &NO).await.unwrap();
        assert!(seen(&log, "session/new")[0]["params"]
            .get("systemPrompt")
            .is_none());
        let p = &seen(&log, "session/prompt")[0]["params"]["prompt"];
        assert_eq!(
            (p[0]["text"].as_str(), p[1]["text"].as_str()),
            (Some("SYS"), Some("Q"))
        );
        // append only
        let (client, log) = fake(json!({ "systemPrompt": "append" })).client(fake_config(), false);
        client.complete(&msgs, false, &NO).await.unwrap();
        assert_eq!(
            seen(&log, "session/new")[0]["params"]["systemPrompt"]["mode"],
            "append"
        );
        assert_eq!(
            seen(&log, "session/prompt")[0]["params"]["prompt"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn claude_sessions_turn_off_built_in_tools() {
        let mut cfg = fake_config();
        cfg.preset = "claude".into();
        let (client, log) = fake(json!({})).client(cfg, false);
        client
            .complete(&[Msg::user("Q")], false, &NO)
            .await
            .unwrap();
        let opts = &seen(&log, "session/new")[0]["params"]["_meta"]["claudeCode"]["options"];
        assert_eq!(opts["tools"], json!([]));
        assert!(opts["disallowedTools"]
            .as_array()
            .unwrap()
            .contains(&json!("Bash")));
    }

    #[tokio::test]
    async fn sign_in_required() {
        let (client, log) =
            fake(json!({ "authRequired": true, "script": [{ "steps": [{ "text": "hi" }] }] }))
                .client(fake_config(), false);
        let AcpError::Auth { hint, methods } = client.info().await.unwrap_err() else {
            panic!("expected Auth")
        };
        assert_eq!(hint, presets::CUSTOM_LOGIN_HINT);
        assert_eq!(methods[0].id, "fake-login");
        let known = client.known_info().unwrap();
        assert_eq!(known.auth_methods, methods);
        let e = acp_err(
            client
                .complete(&[Msg::user("Q")], false, &NO)
                .await
                .unwrap_err(),
        );
        assert!(e.to_string().starts_with("agent needs sign-in"));
        client.authenticate("fake-login").await.unwrap();
        assert_eq!(
            seen(&log, "authenticate")[0]["params"]["methodId"],
            "fake-login"
        );
        let (text, _) = client
            .complete(&[Msg::user("Q")], false, &NO)
            .await
            .unwrap();
        assert_eq!(text, "hi");
    }

    #[tokio::test]
    async fn refusal_is_an_error() {
        let (client, _) =
            fake(json!({ "script": [{ "steps": [{ "text": "no" }], "stop": "refusal" }] }))
                .client(fake_config(), false);
        let e = acp_err(
            client
                .complete(&[Msg::user("Q")], false, &NO)
                .await
                .unwrap_err(),
        );
        assert!(matches!(e, AcpError::Refused));
        // max_tokens keeps the text
        let (client, _) =
            fake(json!({ "script": [{ "steps": [{ "text": "{\"a\":" }], "stop": "max_tokens" }] }))
                .client(fake_config(), false);
        let (text, _) = client
            .complete(&[Msg::user("Q")], false, &NO)
            .await
            .unwrap();
        assert_eq!(text, "{\"a\":");
    }

    #[tokio::test]
    async fn crash_mid_turn_then_restart() {
        let (client, log) = fake(json!({ "script": [
            { "steps": [{ "text": "partial" }, "crash"] },
            { "steps": [{ "text": "fine" }] },
        ] }))
        .client(fake_config(), false);
        let e = acp_err(
            client
                .complete(&[Msg::user("Q")], false, &NO)
                .await
                .unwrap_err(),
        );
        assert!(matches!(e, AcpError::Crashed), "{e}");
        assert!(!client.is_running());
        // the next request starts the agent again
        let (text, _) = client
            .complete(&[Msg::user("Q")], false, &NO)
            .await
            .unwrap();
        assert_eq!(text, "fine");
        assert_eq!(seen(&log, "initialize").len(), 2);
    }

    #[tokio::test]
    async fn completions_refuse_permission_requests() {
        let (client, log) = fake(json!({ "script": [{ "steps": [
            { "foreignPermission": { "title": "Run whoami" } }, { "text": "done" },
        ] }] }))
        .client(fake_config(), false);
        let (text, _) = client
            .complete(&[Msg::user("Q")], false, &NO)
            .await
            .unwrap();
        assert_eq!(text, "done");
        assert_eq!(
            permission_answers(&log),
            [json!({ "outcome": "selected", "optionId": "reject-once" })]
        );
    }

    #[tokio::test]
    async fn session_events_and_permit() {
        let (client, log) = fake(json!({ "script": [{ "steps": [
            { "thought": "t" },
            { "foreignPermission": { "title": "Read a file" } },
            { "text": "ok" },
        ], "stop": "max_turn_requests" }] }))
        .client(fake_config(), false);
        let mut s = client
            .open_session(SessionRequest::default())
            .await
            .unwrap();
        assert!(s.id().starts_with("fake-session-"));
        s.prompt(vec![Block::Text("go".into())]).await.unwrap();
        assert!(s.prompt(vec![]).await.is_err(), "one turn at a time");
        let mut events = vec![];
        loop {
            let e = s.next().await.unwrap();
            if let SessionEvent::Permission {
                request,
                title,
                tool_name,
                ..
            } = &e
            {
                assert_eq!((title.as_str(), tool_name), ("Read a file", &None));
                s.permit(request.clone(), true).await.unwrap();
            }
            let done = matches!(e, SessionEvent::Done { .. });
            events.push(e);
            if done {
                break;
            }
        }
        assert_eq!(events[0], SessionEvent::Thought);
        assert!(
            matches!(&events[1], SessionEvent::ToolCall { title, .. } if title == "Read a file")
        );
        assert!(events.contains(&SessionEvent::Text("ok".into())));
        assert!(events.contains(&SessionEvent::Usage {
            used: 1000,
            size: 200_000,
            cost_usd: Some(0.001)
        }));
        assert_eq!(
            events.last(),
            Some(&SessionEvent::Done {
                stop: StopReason::MaxTurnRequests
            })
        );
        assert_eq!(
            permission_answers(&log),
            [json!({ "outcome": "selected", "optionId": "allow-once" })]
        );
        assert!(s.next().await.is_err(), "the turn is over");
    }

    #[tokio::test]
    async fn cancel_answers_pending_permissions() {
        let (client, log) = fake(json!({ "script": [{ "steps": [
            { "foreignPermission": { "title": "Run whoami" } }, { "text": "after" },
        ] }] }))
        .client(fake_config(), false);
        let mut s = client
            .open_session(SessionRequest::default())
            .await
            .unwrap();
        s.prompt(vec![Block::Text("go".into())]).await.unwrap();
        loop {
            if let SessionEvent::Permission { .. } = s.next().await.unwrap() {
                break;
            }
        }
        s.cancel().await;
        let stop = loop {
            match s.next().await.unwrap() {
                SessionEvent::Done { stop } => break stop,
                SessionEvent::Text(t) => panic!("text after cancel: {t}"),
                _ => {}
            }
        };
        assert_eq!(stop, StopReason::Cancelled);
        assert_eq!(
            seen(&log, "session/cancel")[0]["params"]["sessionId"],
            s.id()
        );
        assert_eq!(
            permission_answers(&log),
            [json!({ "outcome": "cancelled" })]
        );
    }

    #[tokio::test]
    async fn the_cancel_flag_stops_a_completion() {
        let (client, log) = fake(json!({ "script": [{ "steps": [{ "sleep": 60000 }] }] }))
            .client(fake_config(), false);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            flag.store(true, Ordering::Relaxed);
        });
        let started = std::time::Instant::now();
        let e = acp_err(
            client
                .complete(&[Msg::user("Q")], false, &cancel)
                .await
                .unwrap_err(),
        );
        assert!(matches!(e, AcpError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
        wait_for("cancel and close", || {
            !seen(&log, "session/cancel").is_empty() && !seen(&log, "session/close").is_empty()
        })
        .await;
    }

    #[tokio::test]
    async fn dropping_a_session_mid_turn_cancels_and_closes_it() {
        let (client, log) = fake(json!({ "script": [{ "steps": [{ "sleep": 60000 }] }] }))
            .client(fake_config(), false);
        let mut s = client
            .open_session(SessionRequest::default())
            .await
            .unwrap();
        s.prompt(vec![Block::Text("go".into())]).await.unwrap();
        drop(s);
        wait_for("cancel and close", || {
            !seen(&log, "session/cancel").is_empty() && !seen(&log, "session/close").is_empty()
        })
        .await;
        assert!(
            client.is_running(),
            "the process stays for the next request"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_agent_times_out() {
        let (client, log) =
            fake(json!({ "script": [{ "steps": [{ "sleep": 600000 }, { "text": "late" }] }] }))
                .client(fake_config(), false);
        let started = tokio::time::Instant::now();
        let e = acp_err(
            client
                .complete(&[Msg::user("Q")], false, &NO)
                .await
                .unwrap_err(),
        );
        assert!(matches!(e, AcpError::Timeout("prompt")), "{e}");
        let waited = started.elapsed();
        assert!(
            waited >= INACTIVITY && waited < INACTIVITY + Duration::from_secs(5),
            "{waited:?}"
        );
        wait_for("session/cancel", || {
            !seen(&log, "session/cancel").is_empty()
        })
        .await;
    }

    use crate::acp::session::{CANCEL_KILL, INACTIVITY_TIMEOUT as INACTIVITY};

    /// An agent that answers the handshake and then ignores everything, cancels included.
    fn deaf_agent() -> AgentClient {
        AgentClient::with_streams(fake_config(), || {
            let (client_w, agent_r) = tokio::io::duplex(1 << 16);
            let (mut agent_w, client_r) = tokio::io::duplex(1 << 16);
            tokio::spawn(async move {
                let mut lines = BufReader::new(agent_r).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let v: Value = serde_json::from_str(&l).unwrap();
                    let result = match v["method"].as_str() {
                        Some("initialize") => json!({ "protocolVersion": 1 }),
                        Some("session/new") => json!({ "sessionId": "s" }),
                        _ => continue,
                    };
                    let reply = json!({ "jsonrpc": "2.0", "id": v["id"], "result": result });
                    let _ = agent_w.write_all(format!("{reply}\n").as_bytes()).await;
                }
            });
            (client_r, client_w)
        })
    }

    /// An agent that answers `session/new` only once `gate` opens, and `initialize` only if
    /// told so; `closed` counts how often its connection ended.
    fn gated_agent(
        answers_initialize: bool,
        gate: Arc<tokio::sync::Notify>,
        closed: Arc<AtomicUsize>,
    ) -> (AgentClient, FakeLog) {
        let log = FakeLog::default();
        let seen = log.clone();
        let client = AgentClient::with_streams(fake_config(), move || {
            let (client_w, agent_r) = tokio::io::duplex(1 << 16);
            let (mut agent_w, client_r) = tokio::io::duplex(1 << 16);
            let (gate, closed, seen) = (gate.clone(), closed.clone(), seen.clone());
            tokio::spawn(async move {
                let mut lines = BufReader::new(agent_r).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let v: Value = serde_json::from_str(&l).unwrap();
                    seen.lock().unwrap().push(v.clone());
                    let result = match v["method"].as_str() {
                        Some("initialize") if answers_initialize => json!({
                            "protocolVersion": 1,
                            "agentCapabilities": { "sessionCapabilities": { "close": {} } },
                        }),
                        Some("session/new") => {
                            gate.notified().await;
                            json!({ "sessionId": "late" })
                        }
                        _ => continue,
                    };
                    let reply = json!({ "jsonrpc": "2.0", "id": v["id"], "result": result });
                    let _ = agent_w.write_all(format!("{reply}\n").as_bytes()).await;
                }
                closed.fetch_add(1, Ordering::SeqCst);
            });
            (client_r, client_w)
        });
        (client, log)
    }

    #[tokio::test]
    async fn a_session_that_opens_after_the_cancel_is_closed() {
        let gate = Arc::new(tokio::sync::Notify::new());
        let (client, log) = gated_agent(true, gate.clone(), Arc::default());
        let c = client.clone();
        let opening =
            tokio::spawn(async move { c.open_session(SessionRequest::default()).await.is_ok() });
        wait_for("session/new", || !seen(&log, "session/new").is_empty()).await;
        opening.abort();
        assert!(opening.await.unwrap_err().is_cancelled());
        assert!(seen(&log, "session/close").is_empty());
        gate.notify_one();
        wait_for("session/close", || !seen(&log, "session/close").is_empty()).await;
        assert_eq!(
            seen(&log, "session/close")[0]["params"]["sessionId"],
            "late"
        );
        wait_for("the slot", || {
            client.inner.slots.available_permits() == client.config().max_sessions
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_that_opens_after_the_timeout_is_closed() {
        let gate = Arc::new(tokio::sync::Notify::new());
        let (client, log) = gated_agent(true, gate.clone(), Arc::default());
        let e = client.open_session(SessionRequest::default()).await.err();
        assert!(matches!(e, Some(AcpError::Timeout("session/new"))));
        assert!(seen(&log, "session/close").is_empty());
        gate.notify_one();
        wait_for("session/close", || !seen(&log, "session/close").is_empty()).await;
        assert_eq!(
            seen(&log, "session/close")[0]["params"]["sessionId"],
            "late"
        );
    }

    /// A real process that never answers and ignores SIGTERM, with a child of its own: all of
    /// it is gone when `shutdown` returns, since the app may exit right after.
    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_ends_a_hanging_start_and_its_children() {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let d = tempfile::tempdir().unwrap();
        let mut cfg = fake_config();
        cfg.program = "/bin/sh".into();
        cfg.args = vec![
            "-c".into(),
            "trap '' TERM; echo $$ > pid.tmp; mv pid.tmp pid; while :; do sleep 0.2; done".into(),
        ];
        cfg.cwd = d.path().to_path_buf();
        let client = AgentClient::new(cfg);
        let c = client.clone();
        let run = tokio::spawn(async move { c.info().await });
        let pid_file = d.path().join("pid");
        wait_for("the process", || pid_file.exists()).await;
        let pid: i32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // SAFETY: signal 0 only checks that the process group exists.
        let alive = || unsafe { kill(-pid, 0) } == 0;
        assert!(alive());
        let started = std::time::Instant::now();
        client.shutdown().await;
        let took = started.elapsed();
        assert!(took < Duration::from_secs(3), "{took:?}");
        // killed already; init may take a moment to collect an orphan
        for _ in 0..20 {
            if !alive() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!alive(), "the process group outlived shutdown");
        assert!(matches!(run.await.unwrap(), Err(AcpError::Crashed)));
    }

    #[tokio::test]
    async fn shutdown_gives_up_a_start_that_hangs() {
        let closed = Arc::new(AtomicUsize::new(0));
        let (client, log) = gated_agent(false, Arc::default(), closed.clone());
        // one request starts the agent, the other waits behind it
        let runs: Vec<_> = (0..2)
            .map(|_| {
                let c = client.clone();
                tokio::spawn(async move { c.info().await })
            })
            .collect();
        wait_for("initialize", || !seen(&log, "initialize").is_empty()).await;
        tokio::time::timeout(Duration::from_secs(3), client.shutdown())
            .await
            .expect("shutdown doesn't wait for the start");
        for r in runs {
            assert!(matches!(r.await.unwrap(), Err(AcpError::Crashed)));
        }
        wait_for("the connection to end", || {
            closed.load(Ordering::SeqCst) == 1
        })
        .await;
        assert_eq!(seen(&log, "initialize").len(), 1);
        assert!(!client.is_running());
    }

    #[tokio::test(start_paused = true)]
    async fn an_ignored_cancel_kills_the_agent() {
        let client = deaf_agent();
        let mut s = client
            .open_session(SessionRequest::default())
            .await
            .unwrap();
        s.prompt(vec![Block::Text("go".into())]).await.unwrap();
        s.cancel().await;
        let started = tokio::time::Instant::now();
        assert_eq!(
            s.next().await.unwrap(),
            SessionEvent::Done {
                stop: StopReason::Cancelled
            }
        );
        assert!(started.elapsed() >= CANCEL_KILL);
        assert!(!client.is_running());
        // and the next session starts a new process
        drop(s);
        client
            .open_session(SessionRequest::default())
            .await
            .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn sessions_wait_for_a_free_slot() {
        let (client, log) =
            fake(json!({ "script": [{ "steps": [{ "sleep": 50 }, { "text": "x" }] }] }))
                .client(fake_config(), false);
        let runs = (0..5).map(|_| {
            let c = client.clone();
            async move { c.complete(&[Msg::user("Q")], false, &NO).await.unwrap().0 }
        });
        let texts = futures_util::future::join_all(runs).await;
        assert_eq!(texts, ["x"; 5]);
        wait_for("all closed", || seen(&log, "session/close").len() == 5).await;
        let (mut open, mut most) = (0i32, 0i32);
        for m in log.lock().unwrap().iter() {
            match m["method"].as_str() {
                Some("session/new") => open += 1,
                Some("session/close") => open -= 1,
                _ => {}
            }
            most = most.max(open);
        }
        assert_eq!(most, 2, "max_sessions is 2");
    }

    #[tokio::test]
    async fn accepts_protocol_version_2_with_a_v1_body() {
        // Antigravity's initialize reply
        let (client, _) =
            fake(json!({ "protocolVersion": 2, "script": [{ "steps": [{ "text": "ok" }] }] }))
                .client(fake_config(), false);
        assert_eq!(client.info().await.unwrap().name, "Fake agent");
        assert_eq!(
            client
                .complete(&[Msg::user("Q")], false, &NO)
                .await
                .unwrap()
                .0,
            "ok"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stops_when_idle_and_restarts_on_demand() {
        let (client, log) = fake(json!({ "script": [{ "steps": [{ "text": "ok" }] }] }))
            .client(fake_config(), false);
        client
            .complete(&[Msg::user("Q")], false, &NO)
            .await
            .unwrap();
        assert!(client.is_running());
        tokio::time::sleep(IDLE_SHUTDOWN - Duration::from_secs(10)).await;
        assert!(client.is_running());
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert!(!client.is_running());
        client
            .complete(&[Msg::user("Q")], false, &NO)
            .await
            .unwrap();
        assert_eq!(seen(&log, "initialize").len(), 2);
        client.shutdown().await;
        assert!(!client.is_running());
    }

    #[tokio::test]
    async fn a_closed_client_never_starts_the_agent_again() {
        let (client, log) = fake(json!({ "script": [{ "steps": [{ "text": "ok" }] }] }))
            .client(fake_config(), false);
        let clone = client.clone();
        client
            .complete(&[Msg::user("Q")], false, &NO)
            .await
            .unwrap();
        client.close().await;
        assert!(!clone.is_running());
        let e = clone
            .complete(&[Msg::user("Q")], false, &NO)
            .await
            .unwrap_err();
        assert!(
            matches!(e.downcast_ref::<AcpError>(), Some(AcpError::Crashed)),
            "{e}"
        );
        assert!(matches!(clone.info().await, Err(AcpError::Crashed)));
        assert_eq!(seen(&log, "initialize").len(), 1);
    }

    #[tokio::test]
    async fn missing_or_failing_programs() {
        let mut cfg = fake_config();
        cfg.preset = "gemini".into();
        cfg.program = "wwta-test-no-such-agent".into();
        let e = AgentClient::new(cfg).info().await.unwrap_err();
        let AcpError::Missing { hint } = e else {
            panic!("{e}")
        };
        assert_eq!(hint, presets::get("gemini").unwrap().install_hint);
        #[cfg(unix)]
        {
            // starts, then exits before answering
            let mut cfg = fake_config();
            cfg.program = "/bin/sh".into();
            cfg.args = vec!["-c".into(), "echo oops >&2; exit 3".into()];
            let client = AgentClient::new(cfg);
            let e = client.info().await.unwrap_err();
            assert!(matches!(e, AcpError::Crashed), "{e}");
            wait_for("stderr", || client.stderr_tail().contains("oops")).await;
        }
    }

    /// A2's turn loop runs these in `Send` tasks.
    #[allow(dead_code)]
    fn futures_are_send(client: &AgentClient, s: &mut Session) {
        fn send<T: Send>(_: T) {}
        send(client.info());
        send(client.authenticate("x"));
        send(client.complete(&[], false, &NO));
        send(client.open_session(SessionRequest::default()));
        send(client.shutdown());
        send(s.prompt(vec![]));
        send(s.next());
        send(s.permit(crate::acp::PermissionId("1".into()), false));
        send(s.cancel());
    }

    #[test]
    fn handles_are_send_and_sync() {
        fn both<T: Send + Sync>() {}
        both::<AgentClient>();
        fn send<T: Send>() {}
        send::<Session>();
    }
}
