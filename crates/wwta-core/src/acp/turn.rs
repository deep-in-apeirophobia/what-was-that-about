//! [`run_turn`]: a tool-using turn (Ask, Docs) on a local agent, the counterpart of
//! [`crate::agent::Agent::run`] over the same [`Host`] (design sections 4.3 and 4.4). The
//! agent runs its own loop; our tools reach it through a [`ToolBridge`], and every call it
//! makes there runs on the host, one at a time, in this task.
//!
//! What `Agent::run` does that this does not: context pruning and compaction. The agent
//! manages its own context, so `RunOutcome::summary`/`folded` stay None/0.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::bridge::{BridgeCall, ToolBridge, SERVER_NAME};
use super::render::{render, RenderOptions};
use super::{
    AcpError, AgentClient, AgentInfo, Block, PermissionId, Session, SessionEvent, SessionRequest,
    StopReason,
};
use crate::agent::{
    clip, Context, Host, RunOutcome, RunRequest, Stats, ANSWER_NOW, MAX_ROUNDS, MAX_TOOL_CHARS,
};
use crate::llm::{Msg, Usage};

/// Added to the system prompt of every tool-using turn.
pub const TOOLS_ADDENDUM: &str =
    "Use only the `wwta_session` tools. Do not read files, run commands \
or browse. If a tool is refused, continue without it.";

/// Time limits of one prompt (design section 4.7).
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// Without any session update or tool call for this long, the agent is given up on.
    idle: Duration,
    /// One prompt may not take longer than this.
    prompt: Duration,
    /// After a tool call finished the task (`finish_doc`) the agent may still end its turn, so
    /// that it reports the cost, but no longer than this.
    finish: Duration,
    /// How often the cancel flag is looked at.
    poll: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(180),
            prompt: Duration::from_secs(30 * 60),
            finish: Duration::from_secs(10),
            poll: Duration::from_millis(100),
        }
    }
}

/// What the turn loop needs from a session: [`Session`], or a scripted one in tests.
pub(crate) trait TurnSession: Send {
    fn prompt(&mut self, blocks: Vec<Block>) -> impl Future<Output = Result<(), AcpError>> + Send;
    fn next(&mut self) -> impl Future<Output = Result<SessionEvent, AcpError>> + Send;
    fn permit(
        &mut self,
        request: PermissionId,
        allow: bool,
    ) -> impl Future<Output = Result<(), AcpError>> + Send;
    fn cancel(&mut self) -> impl Future<Output = ()> + Send;
}

impl TurnSession for Session {
    fn prompt(&mut self, blocks: Vec<Block>) -> impl Future<Output = Result<(), AcpError>> + Send {
        Session::prompt(self, blocks)
    }
    fn next(&mut self) -> impl Future<Output = Result<SessionEvent, AcpError>> + Send {
        Session::next(self)
    }
    fn permit(
        &mut self,
        request: PermissionId,
        allow: bool,
    ) -> impl Future<Output = Result<(), AcpError>> + Send {
        Session::permit(self, request, allow)
    }
    fn cancel(&mut self) -> impl Future<Output = ()> + Send {
        Session::cancel(self)
    }
}

/// Run one Ask or Docs turn on the agent: the agent loops, the host runs the tools.
pub async fn run_turn(
    client: &AgentClient,
    req: RunRequest<'_>,
    host: &mut impl Host,
) -> RunOutcome {
    let info = match client.info().await {
        Ok(info) => info,
        Err(e) => return Turn::new(&req, vec![]).outcome(Err(e.into())),
    };
    let relay = client.config().relay.clone();
    run_turn_with(&info, &relay, req, host, Limits::default(), |r| {
        client.open_session(r)
    })
    .await
}

/// [`run_turn`] with the session opened by `open`.
async fn run_turn_with<S, F, Fut>(
    info: &AgentInfo,
    relay: &(PathBuf, Vec<String>),
    req: RunRequest<'_>,
    host: &mut impl Host,
    limits: Limits,
    open: F,
) -> RunOutcome
where
    S: TurnSession,
    F: FnOnce(SessionRequest) -> Fut,
    Fut: Future<Output = Result<S, AcpError>> + Send,
{
    let tools = host.tools();
    let names = tools
        .iter()
        .filter_map(|t| t["function"]["name"].as_str().map(String::from))
        .collect();
    let mut turn = Turn::new(&req, names);
    let answer = turn.run(info, relay, tools, &req, host, limits, open).await;
    turn.outcome(answer)
}

/// What a `tool_call` update said about a call.
struct CallIdentity {
    name: Option<String>,
    title: String,
    raw_input: Option<Value>,
    kind: Option<String>,
    mcp: Option<(String, String)>,
}

/// Why waiting for the next session event stopped. Short-lived, one at a time: its size
/// doesn't matter.
#[allow(clippy::large_enum_variant)]
enum Waited {
    Event(Result<SessionEvent, AcpError>),
    /// A tool call from the bridge was run.
    ToolCall,
    Cancelled,
    Idle,
    TooLong,
}

struct Turn {
    stats: Stats,
    /// Session cost so far, from the last `usage_update` that had one (it is cumulative).
    cost: Option<f64>,
    /// Text since the last reset: the answer once the turn ends.
    answer: String,
    /// This run's tool names, for the permission policy.
    names: Vec<String>,
    /// What `tool_call` updates said about each call (name, title, raw input), so a later
    /// permission request that names only the `toolCallId` can be judged.
    calls_seen: HashMap<String, CallIdentity>,
    max_calls: u32,
    /// Calls past `max_calls` were answered with [`ANSWER_NOW`].
    limit_hit: bool,
}

impl Turn {
    fn new(req: &RunRequest<'_>, names: Vec<String>) -> Self {
        Self {
            stats: Stats::default(),
            cost: None,
            answer: String::new(),
            names,
            calls_seen: HashMap::new(),
            max_calls: req.max_rounds.unwrap_or(MAX_ROUNDS),
            limit_hit: false,
        }
    }

    fn outcome(self, answer: anyhow::Result<String>) -> RunOutcome {
        RunOutcome {
            answer,
            usage: self.cost.map(|cost| Usage {
                prompt_tokens: 0,
                completion_tokens: 0,
                cost: Some(cost),
            }),
            stats: self.stats,
            summary: None,
            folded: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run<S, F, Fut>(
        &mut self,
        info: &AgentInfo,
        relay: &(PathBuf, Vec<String>),
        tools: Vec<Value>,
        req: &RunRequest<'_>,
        host: &mut impl Host,
        limits: Limits,
        open: F,
    ) -> anyhow::Result<String>
    where
        S: TurnSession,
        F: FnOnce(SessionRequest) -> Fut,
        Fut: Future<Output = Result<S, AcpError>> + Send,
    {
        if req.cancel.load(Ordering::Relaxed) {
            return Err(AcpError::Cancelled.into());
        }
        let (bridge, mut calls) = ToolBridge::start(tools, relay).await?;
        let rendered = render(
            &prompt_messages(&req.ctx),
            RenderOptions {
                image: info.image,
                audio: info.audio,
                json_mode: false,
            },
        );
        let mut session = open(SessionRequest {
            system: rendered.system,
            mcp_servers: vec![bridge.server_spec()],
        })
        .await?;
        let mut blocks = rendered.blocks;
        let answer = loop {
            if req.cancel.load(Ordering::Relaxed) {
                return Err(AcpError::Cancelled.into());
            }
            session.prompt(blocks).await?;
            self.stats.requests += 1;
            let stop = self
                .play(&mut session, &mut calls, host, req.cancel, limits)
                .await;
            // the task is done: how the agent ended its turn after that doesn't matter
            if host.finished() && !req.cancel.load(Ordering::Relaxed) {
                if let Err(e) = stop {
                    log::info!("the agent finished the task, then its turn failed: {e:#}");
                }
                break std::mem::take(&mut self.answer);
            }
            let stop = stop?;
            match stop {
                StopReason::Refusal => return Err(AcpError::Refused.into()),
                StopReason::Cancelled => return Err(AcpError::Cancelled.into()),
                StopReason::EndTurn | StopReason::MaxTokens | StopReason::MaxTurnRequests => {}
            }
            // past the round limit (ours or the agent's) the answer is what there is
            if self.limit_hit || stop == StopReason::MaxTurnRequests {
                break std::mem::take(&mut self.answer);
            }
            match host.follow_up(&self.answer) {
                Some(nudge) => {
                    host.on_reset();
                    self.answer.clear();
                    self.stats.nudges += 1;
                    blocks = vec![Block::Text(nudge)];
                }
                None => break std::mem::take(&mut self.answer),
            }
        };
        // the session closes on drop; then the bridge stops
        drop(session);
        drop(bridge);
        Ok(answer)
    }

    /// Handle one prompt turn until the agent ends it; returns why it ended.
    async fn play<S: TurnSession>(
        &mut self,
        session: &mut S,
        calls: &mut mpsc::Receiver<BridgeCall>,
        host: &mut impl Host,
        cancel: &AtomicBool,
        limits: Limits,
    ) -> anyhow::Result<StopReason> {
        let too_long = Instant::now() + limits.prompt;
        // set while the task is finished (an edit after `finish_doc` opens it again)
        let mut finish_by: Option<Instant> = None;
        let mut idle = Instant::now() + limits.idle;
        loop {
            let waited = {
                // Session::next is cancel-safe (nothing is lost when it is dropped), and each
                // call starts its own inactivity wait: start it again after every tool call,
                // which counts as activity
                let next = session.next();
                tokio::pin!(next);
                let mut poll = tokio::time::interval(limits.poll);
                loop {
                    tokio::select! {
                        ev = &mut next => break Waited::Event(ev),
                        Some(call) = calls.recv() => {
                            self.on_call(call, host).await;
                            idle = Instant::now() + limits.idle;
                            finish_by = host.finished().then(|| {
                                finish_by.unwrap_or_else(|| Instant::now() + limits.finish)
                            });
                            break Waited::ToolCall;
                        }
                        _ = poll.tick() => {
                            if cancel.load(Ordering::Relaxed) {
                                break Waited::Cancelled;
                            }
                        }
                        _ = tokio::time::sleep_until(idle) => break Waited::Idle,
                        _ = tokio::time::sleep_until(finish_by.map_or(too_long, |f| f.min(too_long))) => break Waited::TooLong,
                    }
                }
            };
            let event = match waited {
                Waited::Event(ev) => ev?,
                Waited::ToolCall => continue,
                Waited::Cancelled => {
                    session.cancel().await;
                    return Err(AcpError::Cancelled.into());
                }
                Waited::Idle => {
                    session.cancel().await;
                    return Err(AcpError::Timeout("no reply for 3 minutes").into());
                }
                Waited::TooLong => {
                    session.cancel().await;
                    return Err(AcpError::Timeout("the answer took over 30 minutes").into());
                }
            };
            idle = Instant::now() + limits.idle;
            match event {
                SessionEvent::Text(delta) => {
                    host.on_text(&delta);
                    self.answer.push_str(&delta);
                }
                // any tool call: what came before was a preface, not the answer
                SessionEvent::ToolCall {
                    id,
                    name,
                    title,
                    raw_input,
                    kind,
                    mcp,
                } => {
                    if !id.is_empty() {
                        self.calls_seen.insert(
                            id,
                            CallIdentity {
                                name,
                                title,
                                raw_input,
                                kind,
                                mcp,
                            },
                        );
                    }
                    self.reset(host)
                }
                SessionEvent::Permission {
                    request,
                    tool_call_id,
                    tool_name,
                    title,
                    raw_input,
                    kind,
                    mcp,
                } => {
                    // what the request leaves out comes from the call it is about
                    let seen = tool_call_id.and_then(|id| self.calls_seen.get(&id));
                    let tool_name = tool_name.or_else(|| seen.and_then(|s| s.name.clone()));
                    let title = match title.trim() {
                        "" => seen.map(|s| s.title.clone()).unwrap_or_default(),
                        _ => title,
                    };
                    let raw_input = raw_input.or_else(|| seen.and_then(|s| s.raw_input.clone()));
                    let kind = kind.or_else(|| seen.and_then(|s| s.kind.clone()));
                    let mcp = mcp.or_else(|| seen.and_then(|s| s.mcp.clone()));
                    let allow = is_our_call(
                        &Call {
                            name: tool_name.as_deref(),
                            title: &title,
                            raw_input: raw_input.as_ref(),
                            kind: kind.as_deref(),
                            mcp: mcp.as_ref().map(|(s, t)| (s.as_str(), t.as_str())),
                        },
                        &self.names,
                    );
                    if !allow {
                        self.stats.rejected_permissions += 1;
                        log::info!(
                            "refused a permission request of the agent (not one of our tools)"
                        );
                    }
                    session.permit(request, allow).await?;
                }
                SessionEvent::Usage { cost_usd, .. } => {
                    if cost_usd.is_some() {
                        self.cost = cost_usd;
                    }
                }
                SessionEvent::Thought | SessionEvent::ToolCallUpdate { .. } => {}
                SessionEvent::Done { stop } => return Ok(stop),
            }
        }
    }

    fn reset(&mut self, host: &mut impl Host) {
        host.on_reset();
        self.answer.clear();
    }

    /// Run a tool call from the bridge on the host and send back what the agent sees.
    async fn on_call(&mut self, c: BridgeCall, host: &mut impl Host) {
        // the agent cancelled this request while it waited behind another: don't run it (a
        // cancelled edit_draft must not change the draft)
        if c.reply.is_closed() {
            return;
        }
        // agents that report no tool_call for MCP tools still get the preface dropped
        if !self.answer.is_empty() {
            self.reset(host);
        }
        let out = if self.stats.tool_calls >= self.max_calls {
            self.limit_hit = true;
            ANSWER_NOW.to_string()
        } else {
            self.stats.tool_calls += 1;
            clip(&host.run_tool(&c.call).await, MAX_TOOL_CHARS)
        };
        let _ = c.reply.send(out);
    }
}

/// The tool [`probe_tools`] offers.
pub const PROBE_TOOL: &str = "echo";

/// What [`probe_tools`] saw.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolProbe {
    /// Calls of [`PROBE_TOOL`] that reached us.
    pub calls: u32,
    /// The agent's answer repeats what the tool returned.
    pub echoed: bool,
    pub rejected_permissions: u32,
}

/// One tool-using turn with a single [`PROBE_TOOL`] that returns a random word: checks that
/// the agent starts the relay, reaches the bridge, gets its permission request allowed and
/// its call answered. For `wwta agent probe --tool-roundtrip`. Errors when the turn fails or
/// the tool was never called.
pub async fn probe_tools(client: &AgentClient) -> anyhow::Result<ToolProbe> {
    let info = client.info().await?;
    let relay = client.config().relay.clone();
    probe_tools_with(&info, &relay, Limits::default(), |r| client.open_session(r)).await
}

async fn probe_tools_with<S, F, Fut>(
    info: &AgentInfo,
    relay: &(PathBuf, Vec<String>),
    limits: Limits,
    open: F,
) -> anyhow::Result<ToolProbe>
where
    S: TurnSession,
    F: FnOnce(SessionRequest) -> Fut,
    Fut: Future<Output = Result<S, AcpError>> + Send,
{
    struct Echo {
        word: String,
        calls: u32,
    }
    impl Host for Echo {
        fn tools(&self) -> Vec<Value> {
            vec![serde_json::json!({ "type": "function", "function": {
                "name": PROBE_TOOL,
                "description": "Returns a word that proves the tool works.",
                "parameters": { "type": "object", "properties": {
                    "text": { "type": "string", "description": "Any text." },
                } },
            } })]
        }
        async fn run_tool(&mut self, _call: &crate::llm::ToolCall) -> String {
            self.calls += 1;
            self.word.clone()
        }
        fn on_text(&mut self, _delta: &str) {}
        fn on_reset(&mut self) {}
    }
    let word = format!("wwta-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let mut host = Echo {
        word: word.clone(),
        calls: 0,
    };
    let ctx = Context::new(
        "You check that a tool connection works.",
        None,
        vec![],
        Msg::user(format!(
            "Call the `{PROBE_TOOL}` tool of the `{SERVER_NAME}` server once, with any text. Then reply \
             with only the word it returned."
        )),
    );
    let cancel = AtomicBool::new(false);
    let req = RunRequest {
        model: "",
        max_tokens: 0,
        max_rounds: Some(3),
        cancel: &cancel,
        ctx,
    };
    let out = run_turn_with(info, relay, req, &mut host, limits, open).await;
    let answer = out.answer?;
    if host.calls == 0 {
        anyhow::bail!(
            "the agent answered without calling the tool ({} permission requests refused)",
            out.stats.rejected_permissions
        );
    }
    Ok(ToolProbe {
        calls: host.calls,
        echoed: answer.contains(&word),
        rejected_permissions: out.stats.rejected_permissions,
    })
}

/// The context's messages with [`TOOLS_ADDENDUM`] on the system prompt (which already
/// carries the summary of earlier conversation).
fn prompt_messages(ctx: &Context) -> Vec<Msg> {
    let mut messages = ctx.messages();
    if let Some(first) = messages.first_mut().filter(|m| m.role == "system") {
        let system = first.content.text();
        *first = Msg::system(format!("{system}\n\n{TOOLS_ADDENDUM}"));
    }
    messages
}

/// What a permission request (or the `tool_call` it refers to) says about the call.
pub(crate) struct Call<'a> {
    pub name: Option<&'a str>,
    pub title: &'a str,
    pub raw_input: Option<&'a Value>,
    pub kind: Option<&'a str>,
    /// (server, tool) from the agent's `_meta`.
    pub mcp: Option<(&'a str, &'a str)>,
}

/// [`is_our_call`] with only a name, a title and a raw input.
#[cfg(test)]
pub(crate) fn is_our_tool(
    tool_name: Option<&str>,
    title: &str,
    raw_input: Option<&Value>,
    names: &[String],
) -> bool {
    let call = Call {
        name: tool_name,
        title,
        raw_input,
        kind: None,
        mcp: None,
    };
    is_our_call(&call, names)
}

/// The permission policy (design section 4.4): does this permission request run one of
/// this run's own tools on our bridge (server [`SERVER_NAME`])? Only those are allowed
/// (once); everything else is rejected. In every rule below `<tool>` must be one of `names`.
///
/// - Kind `execute` (a shell command) is refused, unless the call names our server
///   explicitly (`_meta`, or an exact invocation as below).
/// - An MCP server and tool the agent states in `_meta` (Gemini CLI) decide alone.
/// - A raw input that names another MCP server is refused: a tool of the user's own servers
///   may be called `search` too.
/// - A reported tool name counts alone (titles are often built from the tool's input, a
///   shell command say, so they could be made to look like ours): `mcp__wwta_session__<tool>`
///   (Claude), `<tool>`, or the qualified forms below.
/// - Without a name, the title counts only in a form that names our server:
///   `wwta_session<sep><tool>` with an optional short label (`Tool: wwta_session/search`) or
///   `<tool> (wwta_session MCP Server)`; never a bare `<tool>`.
/// - With neither, a raw input that is exactly an MCP invocation of our server:
///   `{server, tool, arguments}` (as Codex reports MCP calls).
pub(crate) fn is_our_call(call: &Call<'_>, names: &[String]) -> bool {
    let ours = |n: &str| names.iter().any(|x| x == n);
    // Kind `execute` is refused unless the call names our server explicitly (in `_meta`, or
    // as an exact `{server, tool, arguments}` invocation): a shell command carries neither,
    // and an adapter that files MCP calls under `execute` still gets our tools.
    let explicit = call.mcp.is_some() || call.raw_input.is_some_and(|v| invokes_our_tool(v, names));
    if !explicit && call.kind.is_some_and(|k| k.eq_ignore_ascii_case("execute")) {
        return false;
    }
    if let Some((server, tool)) = call.mcp {
        return server == SERVER_NAME && ours(tool);
    }
    if call
        .raw_input
        .and_then(server_of)
        .is_some_and(|s| s != SERVER_NAME)
    {
        return false;
    }
    if let Some(name) = call.name.map(str::trim).filter(|n| !n.is_empty()) {
        return ours(name) || qualified_tool(name).is_some_and(ours);
    }
    qualified_tool(call.title.trim()).is_some_and(ours)
        || call.raw_input.is_some_and(|v| invokes_our_tool(v, names))
}

/// The tool in a string that names our server with it (see [`is_our_call`]).
fn qualified_tool(s: &str) -> Option<&str> {
    static QUALIFIED: LazyLock<Regex> = LazyLock::new(|| {
        let server = regex::escape(SERVER_NAME);
        Regex::new(&format!(
            r"(?i)^(?:[a-z][a-z ]{{0,20}}:\s*)?(?:mcp__{server}__|{server}(?:__|[./:_-])\s*)([a-z0-9_-]+)$"
        ))
        .unwrap()
    });
    static GEMINI: LazyLock<Regex> = LazyLock::new(|| {
        let server = regex::escape(SERVER_NAME);
        Regex::new(&format!(
            r"(?i)^([a-z0-9_-]+)\s*\({server}(?: mcp server)?\)$"
        ))
        .unwrap()
    });
    [&*QUALIFIED, &*GEMINI]
        .iter()
        .find_map(|re| re.captures(s).and_then(|c| c.get(1)).map(|m| m.as_str()))
}

/// The MCP server a raw input names, if any.
fn server_of(v: &Value) -> Option<&str> {
    let o = v.as_object()?;
    ["server", "serverName", "server_name"]
        .iter()
        .find_map(|k| o.get(*k))
        .and_then(Value::as_str)
}

fn invokes_our_tool(v: &Value, names: &[String]) -> bool {
    let Some(o) = v.as_object() else {
        return false;
    };
    let server = ["server", "serverName", "server_name"]
        .iter()
        .find_map(|k| o.get(*k).map(|s| (*k, s)));
    let tool = ["tool", "toolName", "tool_name"]
        .iter()
        .find_map(|k| o.get(*k).map(|s| (*k, s)));
    let (Some((sk, server)), Some((tk, tool))) = (server, tool) else {
        return false;
    };
    let only_invocation_keys = o
        .keys()
        .all(|k| k == sk || k == tk || k == "arguments" || k == "args");
    only_invocation_keys
        && server.as_str() == Some(SERVER_NAME)
        && tool.as_str().is_some_and(|t| names.iter().any(|n| n == t))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use tokio::sync::Notify;

    use super::*;
    use crate::acp::fake::bridge_client::BridgeClient;
    use crate::acp::fake::{FakeStep, FakeTurn};
    use crate::acp::SystemPromptSupport;
    use crate::agent::tests::{doc_context, doc_host, host, TestHost, SKELETON};
    use crate::agent::tools::Scope;
    use crate::agent::{run_with, Agent};
    use crate::llm::Backend;

    // ------------------------------------------------------------ permission policy

    fn names() -> Vec<String> {
        ["search", "read_transcript", "write_draft"]
            .map(String::from)
            .to_vec()
    }

    #[test]
    fn our_tools_are_recognised_by_name() {
        let n = names();
        let ours = |name: Option<&str>, title: &str| is_our_tool(name, title, None, &n);
        assert!(ours(Some("mcp__wwta_session__search"), "whatever"));
        assert!(ours(Some("search"), ""));
        assert!(ours(Some("wwta_session.search"), ""));
        assert!(ours(None, "mcp__wwta_session__read_transcript"));
        assert!(ours(None, "Tool: wwta_session/search"));
        assert!(ours(None, "wwta_session: write_draft"));
        assert!(ours(None, "search (wwta_session MCP Server)"));
    }

    #[test]
    fn everything_else_is_refused() {
        let n = names();
        let ours = |name: Option<&str>, title: &str| is_our_tool(name, title, None, &n);
        // a named built-in is refused whatever its title says
        assert!(!ours(Some("Bash"), "mcp__wwta_session__search"));
        assert!(!ours(Some("Bash"), "search"));
        assert!(!ours(Some("mcp__other__search"), ""));
        assert!(!ours(Some("google_web_search"), ""));
        assert!(!ours(Some("WebSearch"), ""));
        // a user's own server called plain `wwta` (the app's public MCP server) is not ours
        assert!(!ours(Some("mcp__wwta__search"), ""));
        assert!(!ours(None, "search (wwta MCP Server)"));
        // a bare title may be a shell command (Gemini CLI sends commands as titles)
        assert!(!ours(None, "search"));
        assert!(!ours(None, "search(query: \"x\")"));
        // titles built from a command
        assert!(!ours(None, "Run whoami"));
        assert!(!ours(None, "echo wwta_session.search"));
        assert!(!ours(None, "web_search"));
        assert!(!ours(None, "x; Tool: wwta_session/search"));
        assert!(!ours(None, "search (wwta_session; rm -rf ~)"));
        assert!(!ours(None, "Tool: other/search"));
        assert!(!ours(None, "wwta_session.delete_everything"));
        assert!(!ours(Some("mcp__wwta_session__delete_everything"), ""));
        assert!(!ours(None, ""));
    }

    #[test]
    fn kind_and_meta_decide_first() {
        let n = names();
        let call = |name, title, kind, mcp| Call {
            name,
            title,
            raw_input: None,
            kind,
            mcp,
        };
        // a shell command never passes, whatever it is called
        assert!(!is_our_call(
            &call(Some("search"), "search", Some("execute"), None),
            &n
        ));
        // an MCP call filed under `execute` that names our server explicitly does
        let ours_meta = Some((SERVER_NAME, "search"));
        assert!(is_our_call(
            &call(None, "search", Some("execute"), ours_meta),
            &n
        ));
        let raw = json!({ "server": SERVER_NAME, "tool": "search", "arguments": {} });
        let codex = Call {
            name: None,
            title: "Approve?",
            raw_input: Some(&raw),
            kind: Some("execute"),
            mcp: None,
        };
        assert!(is_our_call(&codex, &n));
        // Gemini CLI: the title is built from the input, the identity is in _meta
        let ours = Some((SERVER_NAME, "write_draft"));
        assert!(is_our_call(
            &call(None, "write_draft(html: …)", Some("other"), ours),
            &n
        ));
        let theirs = Some(("my-notes", "search"));
        assert!(!is_our_call(
            &call(Some("search"), "search", None, theirs),
            &n
        ));
        let unknown = Some((SERVER_NAME, "rm"));
        assert!(!is_our_call(&call(None, "rm", None, unknown), &n));
        // the prompt names the server the bridge really has
        assert!(TOOLS_ADDENDUM.contains(&format!("`{SERVER_NAME}`")));
    }

    #[test]
    fn raw_input_counts_only_as_an_exact_mcp_invocation() {
        let n = names();
        let raw = |v: Value| is_our_tool(None, "Approve?", Some(&v), &n);
        assert!(raw(
            json!({ "server": SERVER_NAME, "tool": "search", "arguments": { "query": "x" } })
        ));
        assert!(!raw(
            json!({ "server": "other", "tool": "search", "arguments": {} })
        ));
        assert!(!raw(
            json!({ "server": "wwta", "tool": "search", "arguments": {} })
        ));
        assert!(!raw(json!({ "server": SERVER_NAME, "tool": "rm" })));
        assert!(!raw(
            json!({ "server": SERVER_NAME, "tool": "search", "command": "rm -rf ~" })
        ));
        assert!(!raw(json!({ "command": "whoami" })));
        // a named tool never falls back to its input
        let v = json!({ "server": SERVER_NAME, "tool": "search" });
        assert!(!is_our_tool(Some("Bash"), "", Some(&v), &n));
        // a tool of another server with one of our names is not ours
        let v = json!({ "serverName": "my-notes", "tool": "search", "arguments": {} });
        assert!(!is_our_tool(Some("search"), "search", Some(&v), &n));
        assert!(!is_our_tool(None, "search", Some(&v), &n));
    }

    // ------------------------------------------------------------ scripted session

    /// What the scripted session saw.
    #[derive(Default)]
    struct Log {
        request: Option<SessionRequest>,
        prompts: Vec<Vec<Block>>,
        /// (request id, allowed)
        permits: Vec<(String, bool)>,
        /// (tool, result text)
        results: Vec<(String, String)>,
        cancelled: bool,
    }

    /// A [`TurnSession`] that plays [`FakeTurn`]s like the fake agent does, calling the
    /// bridge directly with [`BridgeClient`] for tool steps.
    struct Scripted {
        events: mpsc::UnboundedReceiver<SessionEvent>,
        prompts: mpsc::UnboundedSender<()>,
        permits: mpsc::UnboundedSender<bool>,
        cancel: Arc<Notify>,
        log: Arc<Mutex<Log>>,
    }

    impl Scripted {
        fn start(script: Vec<FakeTurn>, req: SessionRequest, log: Arc<Mutex<Log>>) -> Self {
            let spec = req.mcp_servers[0].clone();
            log.lock().unwrap().request = Some(req);
            let (ev_tx, events) = mpsc::unbounded_channel();
            let (prompts, mut prompt_rx) = mpsc::unbounded_channel();
            let (permits, mut permit_rx) = mpsc::unbounded_channel::<bool>();
            let cancel = Arc::new(Notify::new());
            let stop = cancel.clone();
            let task_log = log.clone();
            tokio::spawn(async move {
                let mut client: Option<BridgeClient> = None;
                let mut n = 0;
                for turn in script {
                    if prompt_rx.recv().await.is_none() {
                        break;
                    }
                    let mut stop_reason = turn.stop;
                    for step in turn.steps {
                        n += 1;
                        let id = format!("t{n}");
                        match step {
                            FakeStep::Text(t) => {
                                let _ = ev_tx.send(SessionEvent::Text(t));
                            }
                            FakeStep::Thought(_) => {
                                let _ = ev_tx.send(SessionEvent::Thought);
                            }
                            FakeStep::Tool {
                                name,
                                args,
                                ask_permission,
                            } => {
                                let full = format!("mcp__{SERVER_NAME}__{name}");
                                let _ = ev_tx.send(SessionEvent::ToolCall {
                                    id: id.clone(),
                                    name: Some(full),
                                    title: name.clone(),
                                    raw_input: Some(args.clone()),
                                    kind: Some("other".into()),
                                    mcp: None,
                                });
                                if ask_permission {
                                    // as Codex asks: only the id of the call reported above
                                    let _ = ev_tx.send(SessionEvent::Permission {
                                        request: PermissionId(id.clone()),
                                        tool_call_id: Some(id.clone()),
                                        tool_name: None,
                                        title: String::new(),
                                        raw_input: None,
                                        kind: None,
                                        mcp: None,
                                    });
                                    if !permit_rx.recv().await.unwrap_or(false) {
                                        continue;
                                    }
                                }
                                if client.is_none() {
                                    client =
                                        Some(BridgeClient::connect(&spec, true).await.unwrap());
                                }
                                let (text, _) =
                                    client.as_ref().unwrap().call(&name, &args).await.unwrap();
                                task_log.lock().unwrap().results.push((name, text));
                                let _ = ev_tx.send(SessionEvent::ToolCallUpdate {
                                    id,
                                    status: Some("completed".into()),
                                });
                            }
                            FakeStep::ForeignPermission { title } => {
                                let _ = ev_tx.send(SessionEvent::Permission {
                                    request: PermissionId(id.clone()),
                                    tool_call_id: Some(id),
                                    tool_name: Some("Bash".into()),
                                    raw_input: Some(json!({ "command": title })),
                                    title,
                                    kind: Some("execute".into()),
                                    mcp: None,
                                });
                                let _ = permit_rx.recv().await;
                            }
                            FakeStep::Sleep(ms) => {
                                tokio::select! {
                                    _ = tokio::time::sleep(Duration::from_millis(ms)) => {}
                                    _ = stop.notified() => {
                                        stop_reason = StopReason::Cancelled;
                                        break;
                                    }
                                }
                            }
                            FakeStep::Crash => return,
                        }
                    }
                    let _ = ev_tx.send(SessionEvent::Usage {
                        used: 1_000,
                        size: 200_000,
                        cost_usd: Some(0.01 * n as f64),
                    });
                    let _ = ev_tx.send(SessionEvent::Done { stop: stop_reason });
                }
                if let Some(c) = client {
                    c.close().await;
                }
            });
            Self {
                events,
                prompts,
                permits,
                cancel,
                log,
            }
        }
    }

    impl TurnSession for Scripted {
        async fn prompt(&mut self, blocks: Vec<Block>) -> Result<(), AcpError> {
            self.log.lock().unwrap().prompts.push(blocks);
            self.prompts.send(()).map_err(|_| AcpError::Crashed)
        }
        async fn next(&mut self) -> Result<SessionEvent, AcpError> {
            self.events.recv().await.ok_or(AcpError::Crashed)
        }
        async fn permit(&mut self, request: PermissionId, allow: bool) -> Result<(), AcpError> {
            self.log.lock().unwrap().permits.push((request.0, allow));
            self.permits.send(allow).map_err(|_| AcpError::Crashed)
        }
        async fn cancel(&mut self) {
            self.log.lock().unwrap().cancelled = true;
            self.cancel.notify_one();
        }
    }

    fn info() -> AgentInfo {
        AgentInfo {
            name: "fake".into(),
            version: "1".into(),
            image: false,
            audio: false,
            system_prompt: SystemPromptSupport::Override,
            models: vec![],
            current_model: None,
            auth_methods: vec![],
            context_size: None,
        }
    }

    fn relay() -> (PathBuf, Vec<String>) {
        ("/app/wwta".into(), vec!["--wwta-tool-relay".into()])
    }

    fn turn(steps: Vec<FakeStep>) -> FakeTurn {
        FakeTurn {
            steps,
            stop: StopReason::EndTurn,
        }
    }

    fn text(t: &str) -> FakeStep {
        FakeStep::Text(t.into())
    }

    fn tool(name: &str, args: Value) -> FakeStep {
        FakeStep::Tool {
            name: name.into(),
            args,
            ask_permission: true,
        }
    }

    /// Run a turn on the scripted session.
    async fn run(
        script: Vec<FakeTurn>,
        ctx: Context,
        max_rounds: Option<u32>,
        host: &mut TestHost,
        cancel: &AtomicBool,
        limits: Limits,
    ) -> (RunOutcome, Arc<Mutex<Log>>) {
        let log = Arc::new(Mutex::new(Log::default()));
        let req = RunRequest {
            model: "ignored",
            max_tokens: 1,
            max_rounds,
            cancel,
            ctx,
        };
        let l = log.clone();
        let out = run_turn_with(&info(), &relay(), req, host, limits, |r| async move {
            Ok(Scripted::start(script, r, l))
        })
        .await;
        (out, log)
    }

    fn chat_context(q: &str) -> Context {
        Context::new(
            "You answer questions about a recording.",
            Some("They talked about the budget.".into()),
            vec![Msg::user("hi"), Msg::assistant("hello")],
            Msg::user(q),
        )
    }

    fn prompt_text(blocks: &[Block]) -> String {
        blocks
            .iter()
            .filter_map(|b| match b {
                Block::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ------------------------------------------------------------ run_turn

    #[tokio::test]
    async fn tools_run_and_results_return() {
        let mut h = host(Scope::Recording("uuid-a".into()));
        let cancel = AtomicBool::new(false);
        let script = vec![turn(vec![
            FakeStep::Thought("hmm".into()),
            text("Let me look. "),
            tool("search", json!({ "query": "بودجه" })),
            text("The budget is small [1]."),
        ])];
        let (out, log) = run(
            script,
            chat_context("budget?"),
            None,
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        assert_eq!(out.answer.unwrap(), "The budget is small [1].");
        assert_eq!(h.text, "The budget is small [1].");
        assert!(h.resets >= 1);
        assert_eq!(out.stats.requests, 1);
        assert_eq!(out.stats.tool_calls, 1);
        assert_eq!(out.stats.rejected_permissions, 0);
        assert_eq!(out.usage.unwrap().cost, Some(0.04));
        assert_eq!((out.summary, out.folded), (None, 0));
        let log = log.lock().unwrap();
        assert_eq!(log.permits, [("t3".to_string(), true)]);
        assert_eq!(log.results.len(), 1);
        assert!(log.results[0].1.contains("بودجه"), "{}", log.results[0].1);
        let req = log.request.as_ref().unwrap();
        let system = req.system.as_deref().unwrap();
        assert!(system.starts_with("You answer questions about a recording."));
        assert!(system.contains("They talked about the budget."));
        assert!(system.ends_with(TOOLS_ADDENDUM));
        assert_eq!(req.mcp_servers.len(), 1);
        assert_eq!(req.mcp_servers[0].name, SERVER_NAME);
        assert!(prompt_text(&log.prompts[0]).contains("budget?"));
    }

    #[tokio::test]
    async fn foreign_permissions_are_refused_and_counted() {
        let mut h = host(Scope::Recording("uuid-a".into()));
        let cancel = AtomicBool::new(false);
        let script = vec![turn(vec![
            FakeStep::ForeignPermission {
                title: "whoami".into(),
            },
            tool("get_overview", json!({})),
            FakeStep::ForeignPermission {
                title: "cat C:\\Windows\\win.ini".into(),
            },
            text("I couldn't run that."),
        ])];
        let (out, log) = run(
            script,
            chat_context("run whoami"),
            None,
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        assert_eq!(out.answer.unwrap(), "I couldn't run that.");
        assert_eq!(out.stats.rejected_permissions, 2);
        assert_eq!(out.stats.tool_calls, 1);
        let log = log.lock().unwrap();
        let allowed: Vec<bool> = log.permits.iter().map(|p| p.1).collect();
        assert_eq!(allowed, [false, true, false]);
    }

    #[tokio::test]
    async fn builds_a_doc_like_the_openrouter_path() {
        let edit =
            json!({"old": "  // end: items", "new": "  { q: \"x\", seg: 1 },\n  // end: items"});
        let steps = [
            ("get_overview", json!({})),
            ("read_transcript", json!({})),
            ("write_draft", json!({ "html": SKELETON })),
            ("read_transcript_section", json!({ "from": 2 })),
            ("edit_draft", edit),
            ("finish_doc", json!({})),
        ];
        // the agent's loop
        let mut h = doc_host();
        let cancel = AtomicBool::new(false);
        let script = vec![turn(
            steps
                .iter()
                .map(|(n, a)| tool(n, a.clone()))
                .chain([text("Done.")])
                .collect(),
        )];
        let (out, log) = run(
            script,
            doc_context("quiz"),
            None,
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        let answer = out.answer.unwrap();
        assert!(h.tools.finished());
        assert_eq!(out.stats.requests, 1);
        assert_eq!(out.stats.tool_calls, 6);
        assert_eq!(out.stats.nudges, 0);
        let ours = h.tools.doc_result(&answer).unwrap();
        assert_eq!(ours.source, "draft");
        assert!(ours.html.contains("{ q: \"x\", seg: 1 }"));
        assert_eq!(log.lock().unwrap().results.len(), 6);

        // the same tool sequence on OpenRouter's path
        let (base, _seen) = crate::agent::tests::fake_openrouter(
            steps
                .iter()
                .map(|(n, a)| crate::agent::tests::calls("", &[(*n, a.clone())]))
                .collect(),
        );
        let client = crate::llm::Client::with_base("key", &base).unwrap();
        let mut h2 = doc_host();
        let mut agent = Agent::new(&client, "m", 32_000, &cancel, doc_context("quiz"));
        let theirs_answer = agent.run(&mut h2).await.unwrap();
        let theirs = h2.tools.doc_result(&theirs_answer).unwrap();
        assert_eq!((ours.html, ours.source), (theirs.html, theirs.source));
    }

    #[tokio::test]
    async fn nudges_after_an_early_answer_in_the_same_session() {
        let mut h = doc_host();
        let cancel = AtomicBool::new(false);
        let script = vec![
            turn(vec![text("Here is your quiz!")]),
            turn(vec![
                tool("write_draft", json!({ "html": SKELETON })),
                tool(
                    "edit_draft",
                    json!({"old": "  // end: items", "new": "  { q: \"y\", seg: 1 },\n  // end: items"}),
                ),
                tool("finish_doc", json!({})),
            ]),
        ];
        let (out, log) = run(
            script,
            doc_context("quiz"),
            None,
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        let answer = out.answer.unwrap();
        assert_eq!(out.stats.nudges, 1);
        assert_eq!(out.stats.requests, 2);
        assert!(h.tools.finished());
        assert_eq!(h.tools.doc_result(&answer).unwrap().source, "draft");
        let log = log.lock().unwrap();
        assert_eq!(log.prompts.len(), 2);
        assert!(prompt_text(&log.prompts[1]).starts_with("You haven't written the doc yet."));
    }

    /// What the agent does after `finish_doc` can't lose the finished doc.
    #[tokio::test]
    async fn a_finished_doc_survives_a_crash_or_a_hang() {
        for last in [FakeStep::Crash, FakeStep::Sleep(60_000)] {
            let mut h = doc_host();
            let cancel = AtomicBool::new(false);
            let hangs = last != FakeStep::Crash;
            let script = vec![turn(vec![
                tool("write_draft", json!({ "html": SKELETON })),
                tool(
                    "edit_draft",
                    json!({"old": "  // end: items", "new": "  { q: \"y\", seg: 1 },\n  // end: items"}),
                ),
                tool("finish_doc", json!({})),
                last,
            ])];
            let limits = Limits {
                finish: Duration::from_millis(200),
                ..Limits::default()
            };
            let run = run(script, doc_context("quiz"), None, &mut h, &cancel, limits);
            let (out, log) = tokio::time::timeout(Duration::from_secs(20), run)
                .await
                .expect("ends soon after finish_doc");
            let answer = out.answer.unwrap();
            assert_eq!(h.tools.doc_result(&answer).unwrap().source, "draft");
            assert_eq!(log.lock().unwrap().cancelled, hangs);
        }
    }

    #[tokio::test]
    async fn the_round_limit_makes_the_agent_answer() {
        let mut h = doc_host();
        let cancel = AtomicBool::new(false);
        let script = vec![turn(vec![
            tool("write_draft", json!({ "html": SKELETON })),
            tool("read_draft", json!({})),
            tool("read_draft", json!({})),
            text("I ran out of tool calls."),
        ])];
        let (out, log) = run(
            script,
            doc_context("quiz"),
            Some(1),
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        let answer = out.answer.unwrap();
        assert_eq!(answer, "I ran out of tool calls.");
        assert_eq!(out.stats.tool_calls, 1);
        // no nudge past the limit; the draft is taken as it is
        assert_eq!(out.stats.nudges, 0);
        assert_eq!(out.stats.requests, 1);
        assert_eq!(h.tools.doc_result(&answer).unwrap().source, "draft");
        let log = log.lock().unwrap();
        assert_eq!(log.results[1].1, ANSWER_NOW);
        assert_eq!(log.results[2].1, ANSWER_NOW);
    }

    #[tokio::test]
    async fn max_turn_requests_ends_without_a_nudge() {
        let mut h = doc_host();
        let cancel = AtomicBool::new(false);
        let script = vec![FakeTurn {
            steps: vec![
                tool("write_draft", json!({ "html": SKELETON })),
                text("partial"),
            ],
            stop: StopReason::MaxTurnRequests,
        }];
        let (out, _) = run(
            script,
            doc_context("quiz"),
            None,
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        assert_eq!(out.answer.unwrap(), "partial");
        assert_eq!(out.stats.nudges, 0);
        assert_eq!(h.tools.doc_result("partial").unwrap().source, "draft");
    }

    #[tokio::test]
    async fn refusal_and_crash_are_errors() {
        let cancel = AtomicBool::new(false);
        let mut h = host(Scope::Recording("uuid-a".into()));
        let script = vec![FakeTurn {
            steps: vec![text("No.")],
            stop: StopReason::Refusal,
        }];
        let (out, _) = run(
            script,
            chat_context("q"),
            None,
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        assert_eq!(
            out.answer.unwrap_err().to_string(),
            "the agent declined to answer"
        );

        let script = vec![turn(vec![text("Partial"), FakeStep::Crash])];
        let (out, _) = run(
            script,
            chat_context("q"),
            None,
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        assert_eq!(
            out.answer.unwrap_err().to_string(),
            "agent stopped unexpectedly"
        );
    }

    #[tokio::test]
    async fn stop_cancels_the_session() {
        let mut h = host(Scope::Recording("uuid-a".into()));
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            flag.store(true, Ordering::Relaxed);
        });
        let script = vec![turn(vec![
            text("Thinking"),
            FakeStep::Sleep(30_000),
            text("late"),
        ])];
        let t = std::time::Instant::now();
        let (out, log) = run(
            script,
            chat_context("q"),
            None,
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(out.answer.unwrap_err().to_string(), "cancelled");
        assert!(log.lock().unwrap().cancelled);
        // a flag set before the start: nothing is opened
        let (out, log) = run(
            vec![],
            chat_context("q"),
            None,
            &mut h,
            &cancel,
            Limits::default(),
        )
        .await;
        assert_eq!(out.answer.unwrap_err().to_string(), "cancelled");
        assert!(log.lock().unwrap().request.is_none());
    }

    #[tokio::test]
    async fn a_silent_agent_times_out() {
        let mut h = host(Scope::Recording("uuid-a".into()));
        let cancel = AtomicBool::new(false);
        let limits = Limits {
            idle: Duration::from_millis(150),
            ..Limits::default()
        };
        let script = vec![turn(vec![
            text("a"),
            FakeStep::Sleep(100),
            text("b"),
            FakeStep::Sleep(5_000),
        ])];
        let (out, log) = run(script, chat_context("q"), None, &mut h, &cancel, limits).await;
        let e = out.answer.unwrap_err().to_string();
        assert!(e.starts_with("agent timed out"), "{e}");
        assert_eq!(h.text, "ab");
        assert!(log.lock().unwrap().cancelled);
    }

    #[tokio::test]
    async fn the_tool_probe_needs_a_call() {
        let l = Arc::new(Mutex::new(Log::default()));
        let script = vec![turn(vec![
            crate::acp::fake::bridge_client::roundtrip_step(),
            text("done"),
        ])];
        let probe = probe_tools_with(&info(), &relay(), Limits::default(), |r| async move {
            Ok(Scripted::start(script, r, l))
        })
        .await
        .unwrap();
        assert_eq!(probe.calls, 1);
        assert!(!probe.echoed);
        assert_eq!(probe.rejected_permissions, 0);

        let l = Arc::new(Mutex::new(Log::default()));
        let script = vec![turn(vec![text("I can't.")])];
        let e = probe_tools_with(&info(), &relay(), Limits::default(), |r| async move {
            Ok(Scripted::start(script, r, l))
        })
        .await
        .unwrap_err();
        assert!(e.to_string().contains("without calling the tool"), "{e}");
    }

    #[tokio::test]
    async fn run_with_dispatches_to_the_agent() {
        // A configured agent that can't start: the error comes back as the answer.
        let cfg = crate::acp::AgentConfig {
            preset: "custom".into(),
            program: "/nonexistent/wwta-test-agent".into(),
            args: vec![],
            env: vec![],
            cwd: std::env::temp_dir(),
            model: None,
            effort: None,
            max_sessions: 1,
            relay: relay(),
        };
        let backend = Backend::Agent(AgentClient::new(cfg));
        let cancel = AtomicBool::new(false);
        let mut h = host(Scope::Recording("uuid-a".into()));
        let req = RunRequest {
            model: "m",
            max_tokens: 1,
            max_rounds: None,
            cancel: &cancel,
            ctx: chat_context("q"),
        };
        let fut = run_with(&backend, req, &mut h);
        fn assert_send<T: Send>(_: &T) {}
        assert_send(&fut);
        let out = fut.await;
        assert!(out.answer.is_err());
        assert_eq!(out.stats.requests, 0);
    }
}
