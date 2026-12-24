//! [`Session`]: one ACP session on an [`super::AgentClient`]'s process. It holds one of the
//! client's session slots; dropping it cancels a running turn (answering pending permission
//! requests `cancelled`), closes the session and frees the slot.
//!
//! Timing rules (design 4.7): a prompt fails with `Timeout("prompt")` after 180 s without
//! any event (each call of [`Session::next`] starts the wait anew, so time spent running a
//! tool between calls doesn't count), or 30 minutes in all. After a cancel the agent has 5 s
//! to end the turn, or its process is killed (and restarted with the next request).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::client::{Conn, Incoming, Pending, Rpc, Slot, AUTH_REQUIRED};
use super::render::{self, RenderOptions};
use super::{AcpError, Block, PermissionId, SessionEvent, StopReason};

/// No event for this long during a prompt: the agent is taken to have stopped responding.
pub const INACTIVITY_TIMEOUT: Duration = Duration::from_secs(180);
/// Longest a single prompt turn may run.
pub const PROMPT_CAP: Duration = Duration::from_secs(30 * 60);
/// After a cancel: the slot is freed after this long even if the agent hasn't ended the turn…
pub const CANCEL_SLOT: Duration = Duration::from_secs(2);
/// …and its process is killed after this long.
pub const CANCEL_KILL: Duration = Duration::from_secs(5);

pub struct Session {
    id: String,
    conn: Arc<Conn>,
    slot: Option<Slot>,
    rx: Option<mpsc::UnboundedReceiver<Incoming>>,
    /// The system prompt, for agents that can't take one: sent in front of the first prompt.
    system_prefix: Option<String>,
    login_hint: &'static str,
    turn: Option<Turn>,
}

struct Turn {
    started: Instant,
    cancelled_at: Option<Instant>,
    /// Permission requests not answered yet, by [`PermissionId`].
    asked: HashMap<String, Asked>,
    done: bool,
}

struct Asked {
    rpc_id: Value,
    /// (optionId, kind)
    options: Vec<(String, String)>,
}

fn cancelled_outcome() -> Value {
    json!({ "outcome": { "outcome": "cancelled" } })
}

fn answer_all_cancelled(rpc: &Rpc, turn: &mut Turn) {
    for (_, a) in turn.asked.drain() {
        rpc.respond(a.rpc_id, cancelled_outcome());
    }
}

impl Session {
    pub(super) fn new(
        id: String,
        conn: Arc<Conn>,
        slot: Slot,
        rx: mpsc::UnboundedReceiver<Incoming>,
        system_prefix: Option<String>,
        login_hint: &'static str,
    ) -> Self {
        Self {
            id,
            conn,
            slot: Some(slot),
            rx: Some(rx),
            system_prefix,
            login_hint,
            turn: None,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// How to [`render::render`] messages for this agent (what media it accepts).
    pub fn render_options(&self, json_mode: bool) -> RenderOptions {
        RenderOptions {
            image: self.conn.caps.image,
            audio: self.conn.caps.audio,
            json_mode,
        }
    }

    /// Starts a prompt turn; events then arrive through [`Session::next`].
    pub async fn prompt(&mut self, mut blocks: Vec<Block>) -> Result<(), AcpError> {
        if self.turn.as_ref().is_some_and(|t| !t.done) {
            return Err(AcpError::Protocol("a prompt is already running".into()));
        }
        if let Some(system) = self.system_prefix.take() {
            blocks.insert(0, Block::Text(system));
        }
        let tx = super::client::session_sender(&self.conn, &self.id).ok_or(AcpError::Crashed)?;
        let prompt: Vec<Value> = blocks.iter().map(render::block_json).collect();
        self.conn.rpc.start_call(
            "session/prompt",
            json!({ "sessionId": self.id, "prompt": prompt }),
            Pending::Prompt(tx),
        )?;
        self.turn = Some(Turn {
            started: Instant::now(),
            cancelled_at: None,
            asked: HashMap::new(),
            done: false,
        });
        Ok(())
    }

    /// Next event of the running turn; [`SessionEvent::Done`] ends it. Cancel-safe (use it
    /// in `select!`).
    pub async fn next(&mut self) -> Result<SessionEvent, AcpError> {
        loop {
            let Some(turn) = self.turn.as_ref().filter(|t| !t.done) else {
                return Err(AcpError::Protocol("no prompt is running".into()));
            };
            let deadline = match turn.cancelled_at {
                Some(at) => at + CANCEL_KILL,
                None => (Instant::now() + INACTIVITY_TIMEOUT).min(turn.started + PROMPT_CAP),
            };
            let cancelled = turn.cancelled_at.is_some();
            let Some(rx) = self.rx.as_mut() else {
                return Err(AcpError::Crashed);
            };
            let msg = match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(m)) => m,
                Ok(None) => {
                    self.finish_turn();
                    return Err(AcpError::Crashed);
                }
                Err(_) if cancelled => {
                    log::warn!("agent: ignored a cancel for 5 s; stopping it");
                    self.finish_turn();
                    self.conn.kill();
                    return Ok(SessionEvent::Done {
                        stop: StopReason::Cancelled,
                    });
                }
                Err(_) => {
                    log::warn!("agent: no reply during a prompt; cancelling it");
                    self.cancel_now();
                    return Err(AcpError::Timeout("prompt"));
                }
            };
            if let Some(event) = self.handle(msg)? {
                return Ok(event);
            }
        }
    }

    /// Answer a [`SessionEvent::Permission`]: `allow` picks the agent's allow-once option,
    /// otherwise its reject-once option (or `cancelled` when it has none). Requests already
    /// answered because of a cancel are ignored.
    pub async fn permit(&mut self, request: PermissionId, allow: bool) -> Result<(), AcpError> {
        let Some(turn) = self.turn.as_mut() else {
            return Err(AcpError::Protocol("no such permission request".into()));
        };
        let Some(asked) = turn.asked.remove(&request.0) else {
            if turn.done || turn.cancelled_at.is_some() {
                return Ok(());
            }
            return Err(AcpError::Protocol("no such permission request".into()));
        };
        let want = if allow { "allow_once" } else { "reject_once" };
        let outcome = asked
            .options
            .iter()
            .find(|(_, kind)| kind == want)
            .map(|(id, _)| json!({ "outcome": { "outcome": "selected", "optionId": id } }))
            .unwrap_or_else(cancelled_outcome);
        self.conn.rpc.respond(asked.rpc_id, outcome);
        Ok(())
    }

    /// Cancel the running turn (`session/cancel`); [`Session::next`] then ends with
    /// `Done { stop: Cancelled }`.
    pub async fn cancel(&mut self) {
        self.cancel_now();
    }

    fn cancel_now(&mut self) {
        let Some(turn) = self
            .turn
            .as_mut()
            .filter(|t| !t.done && t.cancelled_at.is_none())
        else {
            return;
        };
        turn.cancelled_at = Some(Instant::now());
        self.conn
            .rpc
            .notify("session/cancel", json!({ "sessionId": self.id }));
        answer_all_cancelled(&self.conn.rpc, turn);
    }

    fn finish_turn(&mut self) {
        if let Some(turn) = self.turn.as_mut() {
            turn.done = true;
            answer_all_cancelled(&self.conn.rpc, turn);
        }
    }

    fn handle(&mut self, msg: Incoming) -> Result<Option<SessionEvent>, AcpError> {
        match msg {
            Incoming::Update(u) => Ok(self.update(&u)),
            Incoming::Permission { id, params } => {
                let Some(turn) = self
                    .turn
                    .as_mut()
                    .filter(|t| !t.done && t.cancelled_at.is_none())
                else {
                    self.conn.rpc.respond(id, cancelled_outcome());
                    return Ok(None);
                };
                let key = id.to_string();
                let options = params["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| {
                        Some((
                            o["optionId"].as_str()?.to_string(),
                            o["kind"].as_str()?.to_string(),
                        ))
                    })
                    .collect();
                turn.asked.insert(
                    key.clone(),
                    Asked {
                        rpc_id: id,
                        options,
                    },
                );
                let call = &params["toolCall"];
                Ok(Some(SessionEvent::Permission {
                    kind: call["kind"].as_str().map(String::from),
                    mcp: mcp_identity(call),
                    request: PermissionId(key),
                    tool_call_id: call["toolCallId"].as_str().map(String::from),
                    tool_name: call["name"].as_str().map(String::from),
                    title: call["title"].as_str().unwrap_or("").to_string(),
                    raw_input: call.get("rawInput").filter(|v| !v.is_null()).cloned(),
                }))
            }
            Incoming::PromptDone(result) => {
                let cancelled = self.turn.as_ref().is_some_and(|t| t.cancelled_at.is_some());
                self.finish_turn();
                match result {
                    Ok(v) => {
                        let fallback = if cancelled {
                            StopReason::Cancelled
                        } else {
                            StopReason::EndTurn
                        };
                        let stop =
                            serde_json::from_value(v["stopReason"].clone()).unwrap_or(fallback);
                        Ok(Some(SessionEvent::Done { stop }))
                    }
                    // some agents answer a cancelled prompt with an error
                    Err(_) if cancelled => Ok(Some(SessionEvent::Done {
                        stop: StopReason::Cancelled,
                    })),
                    Err(e) if e.code == AUTH_REQUIRED => Err(AcpError::Auth {
                        hint: self.login_hint.into(),
                        methods: super::client::auth_methods(&self.conn),
                    }),
                    Err(e) => {
                        log::debug!("agent: the prompt failed with {}: {}", e.code, e.message);
                        Err(AcpError::Protocol(format!(
                            "the prompt failed (error {})",
                            e.code
                        )))
                    }
                }
            }
        }
    }

    fn update(&mut self, u: &Value) -> Option<SessionEvent> {
        let str_of = |k: &str| u[k].as_str().map(String::from);
        match u["sessionUpdate"].as_str()? {
            "agent_message_chunk" => {
                let c = &u["content"];
                let text = c["text"].as_str().filter(|_| c["type"] == "text")?;
                (!text.is_empty()).then(|| SessionEvent::Text(text.to_string()))
            }
            "agent_thought_chunk" => Some(SessionEvent::Thought),
            "tool_call" => Some(SessionEvent::ToolCall {
                id: str_of("toolCallId").unwrap_or_default(),
                name: str_of("name"),
                title: str_of("title").unwrap_or_default(),
                raw_input: u.get("rawInput").filter(|v| !v.is_null()).cloned(),
                kind: str_of("kind"),
                mcp: mcp_identity(u),
            }),
            "tool_call_update" => Some(SessionEvent::ToolCallUpdate {
                id: str_of("toolCallId").unwrap_or_default(),
                status: str_of("status"),
            }),
            "usage_update" => {
                let used = u["used"].as_u64()?;
                let size = u["size"].as_u64()?;
                let cost = &u["cost"];
                let cost_usd = cost["amount"]
                    .as_f64()
                    .filter(|_| cost["currency"].as_str().is_none_or(|c| c == "USD"));
                if let Some(slot) = &self.slot {
                    super::client::set_context_size(&slot.busy.inner, size);
                }
                Some(SessionEvent::Usage {
                    used,
                    size,
                    cost_usd,
                })
            }
            // plans, commands, modes, session info…: not used
            _ => None,
        }
    }
}

/// The MCP server and tool a tool call names in its `_meta`, under any vendor key: Gemini CLI
/// sends `_meta["gemini-cli"].mcp = {serverName, toolName}` and a title built from the input.
fn mcp_identity(call: &Value) -> Option<(String, String)> {
    let str_at = |o: &Value, keys: &[&str]| {
        keys.iter()
            .find_map(|k| o.get(*k).and_then(Value::as_str))
            .map(String::from)
    };
    call.get("_meta")?.as_object()?.values().find_map(|v| {
        let m = v.get("mcp")?;
        Some((
            str_at(m, &["serverName", "server", "server_name"])?,
            str_at(m, &["toolName", "tool", "tool_name"])?,
        ))
    })
}

impl Drop for Session {
    fn drop(&mut self) {
        let running = self.turn.as_ref().is_some_and(|t| !t.done);
        if running {
            self.cancel_now();
        }
        let conn = self.conn.clone();
        let id = std::mem::take(&mut self.id);
        let slot = self.slot.take();
        let rx = self.rx.take();
        let finish = move |conn: &Conn| {
            super::client::forget_session(conn, &id);
            if conn.caps.close && conn.rpc.alive() {
                let _ = conn.rpc.start_call(
                    "session/close",
                    json!({ "sessionId": id }),
                    Pending::Ignore,
                );
            }
        };
        let rt = tokio::runtime::Handle::try_current();
        let (true, Ok(rt), Some(mut rx)) = (running, rt, rx) else {
            finish(&conn);
            drop(slot);
            return;
        };
        // Wait for the agent to end the cancelled turn before closing the session.
        rt.spawn(async move {
            let mut slot = slot;
            let started = Instant::now();
            let ended = loop {
                let wait = if slot.is_some() {
                    CANCEL_SLOT
                } else {
                    CANCEL_KILL
                };
                match tokio::time::timeout_at(started + wait, rx.recv()).await {
                    Ok(Some(Incoming::PromptDone(_))) | Ok(None) => break true,
                    Ok(Some(Incoming::Permission { id, .. })) => {
                        conn.rpc.respond(id, cancelled_outcome())
                    }
                    Ok(Some(Incoming::Update(_))) => {}
                    Err(_) if slot.is_some() => slot = None,
                    Err(_) => break false,
                }
            };
            if ended {
                finish(&conn);
            } else {
                log::warn!("agent: ignored a cancel for 5 s; stopping it");
                conn.kill();
            }
        });
    }
}
