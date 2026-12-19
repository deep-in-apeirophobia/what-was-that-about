# Local agents

[Wiki home](Home.md) › Developer reference. For users, read [Using a local agent](Using-a-local-agent.md).

With `aiProvider: "agent"` the chat-model AI features run on a coding agent installed on the
user's computer (Claude Code, Codex, Gemini CLI, Antigravity or a custom one) instead of
OpenRouter. The app is an [Agent Client Protocol](https://agentclientprotocol.com) (ACP) v1
client: it starts the agent as a child process and speaks JSON-RPC to it over stdin and stdout.
All protocol code is in [`crates/wwta-core/src/acp/`](../../crates/wwta-core/src/acp) (no
Tauri), so the `core` CI job tests it.

Prompts, parsers, tools, citations and storage are the same as with OpenRouter; see
[AI and agent](AI-and-agent-reference.md). This page covers what differs.

## The big picture

```mermaid
flowchart TB
    ai["src-tauri ai.rs<br/>Ai { backend: llm::Backend }"]
    ai -->|"OpenRouter(llm::Client)"| or["OpenRouter, HTTPS"]
    ai -->|"Agent(acp::AgentClient)"| client["AgentClient"]
    client -->|"ACP v1, JSON-RPC over stdio"| agent["Agent process<br/>claude-agent-acp, codex-acp,<br/>gemini --acp, antigravity acp, …"]
    agent -->|"starts, per Ask/Docs session,<br/>the stdio MCP server it was given"| relay["what-was-that-about --wwta-tool-relay &lt;port&gt;<br/>(a byte pipe)"]
    relay -->|"loopback TCP + one-time token"| bridge["acp::bridge::ToolBridge (in the app)"]
    bridge --> host["Host::run_tool → ToolBox → SQLite"]
```

There are two paths:

1. **One-shot completions** (Analyze, Fix transcript, speaker naming, condensing, history
   summaries): `AgentClient::complete` opens a session with no tools, sends one prompt and
   collects the text. It has the same shape as `llm::Client::complete`.
2. **Tool-using turns** (Ask, Docs): `acp::turn::run_turn` replaces `Agent::run`. The agent runs
   its own tool loop; the app serves the run's `ToolBox` to it as a private MCP server and drives
   the same `Host` as the OpenRouter loop.

## Backend and dispatcher

| Item | Where | What it does |
|---|---|---|
| `llm::Backend` | [`llm.rs`](../../crates/wwta-core/src/llm.rs) | `enum Backend { OpenRouter(Client), Agent(AgentClient) }`. `complete(model, messages, json_mode, max_tokens)` dispatches; the agent arm ignores `model` and `max_tokens`. `is_agent()`, `model_label()` (`agent:<preset>/<model>` for analytics and stored results). `Clone + Send + Sync`, so the fix batches' spawned tasks keep working. |
| `agent::run_with` | [`agent/mod.rs`](../../crates/wwta-core/src/agent/mod.rs) | Takes a `RunRequest` and a `Host`, returns `RunOutcome`. The OpenRouter arm is `Agent::new(...).run(host)` unchanged; the agent arm is `acp::turn::run_turn`. |
| `Ai::new` | [`ai.rs`](../../src-tauri/src/ai.rs) | Builds the backend from `settings.ai_provider`: an OpenRouter client from the key, or `state.agent_client()`. |
| `Settings::ai_ready()` | [`types.rs`](../../crates/wwta-core/src/types.rs) | A key with OpenRouter, a non-empty `agent.preset` with a local agent. The UI's `hasApiKey`/`aiReady` in [`settings.ts`](../../src/store/settings.ts) mirror it; `hasOpenRouterKey` gates semantic search, which stays on OpenRouter. |

`caps()` for an agent: the context size is the last `usage_update.size` the agent reported,
else 128,000 tokens; `image` and `audio` come from the agent's `promptCapabilities`.

## Settings

```ts
aiProvider: "openrouter" | "agent";
agent: {
  preset: "" | "claude" | "codex" | "gemini" | "antigravity" | "custom";
  command: string;           // custom only
  args: string[];            // custom only
  env: [string, string][];   // extra environment, any preset
  allowNpx: boolean;         // run the preset's npm adapter with npx when it isn't installed
  model: string;             // "" = the agent's default
}
```

`save_settings` drops the running `AgentClient` when `aiProvider` or `agent` changes, so a
switch takes effect without a restart.

## Presets and finding the program

Presets are compiled in ([`acp/presets.rs`](../../crates/wwta-core/src/acp/presets.rs)).

| Preset | Tried in order | Notes |
|---|---|---|
| `claude` | `claude-agent-acp` on `PATH`; with **Run with npx**, `npx -y @agentclientprotocol/claude-agent-acp` | Node.js 22+. Uses the Claude Code login. The old `@zed-industries/claude-code-acp` isn't probed. |
| `codex` | `codex-acp`; with npx, `@agentclientprotocol/codex-acp` | The app sets `INITIAL_AGENT_MODE=read-only` |
| `gemini` | `gemini --acp` | Retried once with `--experimental-acp` if `--acp` exits with a usage error |
| `antigravity` | `antigravity acp --process-per-session` | Experimental. Its `initialize` may answer `protocolVersion: 2` with a v1 body; any version ≥ 1 that parses is accepted |
| `custom` | The user's program, args and env | OpenCode (`opencode acp`), Goose (`goose acp`), Copilot (`npx @github/copilot --acp`), … |

`process::resolve(program)` looks in this order:

1. An absolute path is used as is.
2. `PATH`. On Windows every `PATHEXT` extension is tried, `.exe` before `.cmd`.
3. Well-known folders: on Windows `%APPDATA%\npm`, `%LOCALAPPDATA%\Programs`,
   `%USERPROFILE%\.local\bin` and the Volta, fnm and nvm-windows shim folders; on Unix
   `~/.local/bin`, `~/.npm-global/bin`, `~/.bun/bin`, `~/.volta/bin`, `/opt/homebrew/bin`,
   `/usr/local/bin`.
4. On Unix, the login shell's `PATH` (`$SHELL -lc 'printf %s "$PATH"'`, 2-second timeout, once
   per run), because GUI apps, notably on macOS, don't inherit it.

`presets::detect()` runs this for every preset and returns `PresetStatus` (`found` path,
`npx_available`, install and login hints) for the `detect_agents` command.

## Starting the process

`process::spawn` uses `tokio::process`, with `kill_on_drop(true)` everywhere.

- **Windows `.exe`**: started directly with `CREATE_NO_WINDOW`, so no console flashes.
- **Windows `.cmd`/`.bat`** (npm shims, `npx.cmd`): Rust refuses to pass unsafe arguments to
  batch files, and `cmd.exe` re-parses them. So, first, if the shim is an npm shim (it names a
  `node_modules\…\*.js` script), the app runs `node.exe <script.js> args…` itself. Otherwise it
  runs `cmd.exe /d /s /c "<path> args…"`, and only when every argument matches
  `[A-Za-z0-9_@%+=:,./\\-]+`; else it fails with a message asking for an `.exe`.
- **Windows job object** with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: the child is assigned right
  after spawning, so the whole tree dies with the app even if the app is killed.
- **Unix**: `process_group(0)`; shutdown sends SIGTERM to the group, then SIGKILL after 2 s.
- **Environment**: the app's, plus the preset's, plus the user's `env` entries. `NO_BROWSER=1`
  is set only while detecting and testing, so a probe never opens a browser.
- **Working directory**: `<app data dir>/agent-workdir/`, created empty.
- **stderr** goes into a 16 KB ring buffer and the log at `debug`. It is never put into an error
  shown in the UI or sent to Sentry, since it can contain paths and prompt text.

`npx -y` is the only download involved, and only after the user turns on **Run with npx**. The
app itself makes no network request on this path.

## Lifecycle

- **One process per configuration**, owned by the `AgentClient` in `AppState.agent`
  (`Mutex<Option<AgentClient>>`, keyed by a hash of the settings), started on the first request.
- **One ACP session per completion or per Ask/Docs turn** on that process, closed afterwards
  (`session/close` when the agent supports it). Sessions are not reused across user actions: a
  new Ask turn sends the stored thread (summary and recent messages) as text.
- **Concurrency**: a semaphore of `max_sessions` (2; `WWTA_ACP_MAX_SESSIONS` overrides it).
  Callers keep their own limits; extra calls wait inside `complete`.
- **Idle shutdown** after 5 minutes without a session.
- **Crash**: the reader sees EOF, every pending session fails with `AcpError::Crashed`, the
  state resets. The failed request isn't retried; the next one starts the agent again.
- **App exit**: the `RunEvent::Exit` handler calls `AgentClient::shutdown`.
- **Timeouts**: `initialize` 30 s (120 s through npx), `session/new` 60 s, 180 s without any
  `session/update` or tool call during a prompt, 30 minutes per prompt.
- **Cancel** (the UI's Stop): dropping a `Session` sends `session/cancel`, answers pending
  permission requests with `cancelled`, and waits up to 2 s for `stopReason: cancelled`. An agent
  that ignores the cancel for 5 s is killed and restarted on the next request.

### Handshake

`initialize` sends `protocolVersion: 1`, `clientInfo {name: "what-was-that-about", version}`
and **empty** `clientCapabilities`: no `fs`, no `terminal`, no optional update kinds. From the
reply the client keeps `AgentInfo`: name and version, `image`/`audio` from
`promptCapabilities`, MCP support, `systemPrompt` support (`none`, `append` or `override`),
whether sessions can be closed, the model options and `authMethods`.

### Models and effort

After `session/new`, the `configOptions` entry with `category: "model"` lists the models
(`probe_agent` returns them for Settings). The chosen `agent.model` and the `llm_effort`
(mapped to a `thought_level` option) are applied with `session/set_config_option` on each
session, when the agent offers them.

## Permission policy

`session/request_permission` is answered without asking the user:

- A request for one of the bridge's tools gets `allow_once` (never `allow_always`, so nothing
  persists in the agent's settings). A tool is recognised by a name starting with `mcp__wwta__`
  (Claude's form), a `name` or `title` equal to or ending with one of this run's tool names, or
  `rawInput` naming the server `wwta`.
- Anything else gets `reject_once`, or `outcome: cancelled` if there is no reject option. Each
  rejection counts in `Stats.rejected_permissions`.
- After a cancel, every pending request is answered `cancelled`.

Hardening on top of that, per agent: for Claude, `session/new` passes
`_meta.claudeCode.options = { tools: [], disallowedTools: ["Bash", "Read", "Write", "Edit", "Glob", "Grep", "WebFetch", "WebSearch", "Task", "NotebookEdit"] }`;
for Codex, `INITIAL_AGENT_MODE=read-only`. Other agents run in their default mode, where
edits and commands ask for permission, which the policy refuses. An agent the user configured
to bypass permission prompts would not ask; the app never selects such a mode.

## One-shot completions

`AgentClient::complete(messages, json_mode, cancel)`:

1. Take a session slot; `session/new { cwd, mcpServers: [] }` with the hardening `_meta`.
2. Render the messages (next section).
3. Set the model and effort options.
4. `session/prompt`; concatenate `agent_message_chunk` text, ignore thoughts and plans, reject
   every permission request.
5. `end_turn` → the text; `max_tokens` → the text as is (the JSON repair pass handles a cut-off);
   `refusal` → `AcpError::Refused`; `cancelled` → `"cancelled"`.
6. Close the session.

ACP has no structured output. With `json_mode` the prompt ends with "Reply with only the JSON
object: no code fence, no commentary, and do not use any tools." The existing
`llm::extract_json`, the single repair request and the strict parsers (`parse_analysis`,
`parse_fixes`, `tasks::parse_items`) do the rest. Usage carries the agent's reported cost when
there is one; token counts are 0.

## Rendering messages

[`acp/render.rs`](../../crates/wwta-core/src/acp/render.rs):

- `system` messages are joined into the system prompt. It goes as `systemPrompt {mode:
  "override"}` when allowed, `"append"` when only that is, else at the start of the prompt.
- A single user message becomes content blocks: text as `text`, images as `image` if the agent
  accepts them (otherwise a stand-in line), audio likewise.
- Several messages (history, or the JSON repair exchange) become one labelled text block, then
  the last user message's blocks:

  ```text
  Earlier conversation (for context; answer only the last message):
  [summary] …
  [user] …
  [assistant] …
  ```

  Images and audio in earlier messages follow the existing `history_file_plan`: the most recent
  few as blocks after their `[user]` line, the rest as stand-ins.

No other model is called on the agent path: an image the agent can't take becomes its stand-in
text, not a description from OpenRouter.

## Ask and Docs: the tool bridge

`run_turn(client, req, host)`:

1. Start a `ToolBridge` with `host.tools()` (the OpenAI-format definitions). It listens on
   `127.0.0.1` on an ephemeral port, accepts exactly one connection, and requires a random
   32-byte token as the first line. It serves MCP with `rmcp` over that `TcpStream`.
2. `session/new` with one stdio MCP server: `{ name: "wwta", command: <the app's own executable>,
   args: ["--wwta-tool-relay", "<port>"], env: [WWTA_RELAY_TOKEN=<token>] }`. Every ACP agent
   must support stdio MCP servers, so this works everywhere. The executable is
   `std::env::current_exe()` (`$APPIMAGE` for an AppImage). `run()` in
   [`lib.rs`](../../src-tauri/src/lib.rs) handles the flag before anything else and calls
   `acp::relay::run_relay`, which only copies bytes between stdin/stdout and the socket.
3. The system prompt is the usual Ask or Docs one plus: "Use only the `wwta` tools. Do not read
   files, run commands or browse. If a tool is refused, continue without it."
4. The event loop `select!`s over session events, bridge calls and the cancel flag:
   - `agent_message_chunk` → `host.on_text(delta)` (citations are rewritten in `ToolHost` as
     before).
   - any `tool_call` → `host.on_reset()`: the text so far was a preface.
   - a bridge `tools/call` → `host.run_tool(&call)` → the result, clipped to `MAX_TOOL_CHARS`,
     goes back to the agent. `ToolHost` emits the status line as with OpenRouter.
   - a permission request → the policy above.
   - `usage_update` → remembered for `caps()` and usage.
5. After the turn: if `host.finished()` (Docs called `finish_doc`), done. Otherwise
   `host.follow_up(&answer)` may return a nudge, which is sent as another `session/prompt` in the
   same session, up to `ToolBox`'s `MAX_NUDGES`.
6. Limits: the bridge counts calls against `max_rounds`; past it, every call returns "You have
   used all your tool calls. Answer now with what you found." `stopReason: max_turn_requests` is
   treated the same; for Docs, `doc_result` takes the draft.

The agent manages its own context, so `Context` pruning and compaction don't apply on this path;
`RunOutcome.summary` and `folded` stay empty. The doc draft lives in the app's `ToolBox` and is
edited through `write_draft`/`edit_draft` calls, so the agent never needs file access. The
speaker filter stays a hard filter, since the bridge exposes only that run's tools.

## Errors

```rust
pub enum AcpError {
    Missing { hint },          // "agent not installed: {hint}"
    Auth { hint, methods },    // "agent needs sign-in: {hint}"
    Crashed,                   // "agent stopped unexpectedly"
    Timeout(&'static str),     // "agent timed out: {0}"
    Refused,                   // "the agent declined to answer"
    Cancelled,                 // "cancelled"
    Protocol(String),          // "agent error: {0}", never agent output
}
```

AI commands still return strings. The UI recognises agent problems by those prefixes in
[`src/lib/errors.ts`](../../src/lib/errors.ts) (`agentErrorKind`, `isAgentSetupError`); an error
toast for a missing agent or a needed sign-in gets an **Open Settings** action
([`toasts.ts`](../../src/store/toasts.ts)). Telemetry maps them to `agent_missing`,
`agent_auth`, `agent_crashed` and `agent_timeout`, none of which go to Sentry.

## Commands and the Settings UI

| Command | Returns | Used by |
|---|---|---|
| `detect_agents` | `PresetStatus[]` | The agent cards in Settings and onboarding |
| `probe_agent(agent)` | `AgentProbe { ok, info, errorKind, message, hint, replyMs }`; `errorKind` is `missing`, `auth`, `crashed`, `timeout` or `other` | **Test**: start, handshake, one tiny prompt, with the settings being edited (not necessarily saved) |
| `authenticate_agent(methodId)` | nothing | **Sign in** for `authMethods` the agent runs itself (`terminal: false`, such as Codex's ChatGPT login), on the saved agent |

The UI is [`src/components/settings/AgentSection.tsx`](../../src/components/settings/AgentSection.tsx)
(provider switch, cards, npx switch, custom command, test result, model select, environment)
and the AI step of [`Onboarding.tsx`](../../src/components/Onboarding.tsx). A test result is
kept only while the settings it was made with are unchanged.

## Testing

- **`wwta-core` unit tests**: `render` layouts; `process::resolve` with a temporary `PATH`, and
  the Windows-only logic as pure functions (`parse_npm_shim`, `cmd_safe`) so they run on Linux
  too; `AgentClient` against `FakeAgent` over `tokio::io::duplex` (handshake, `complete`, auth
  required, refusal, crash, cancel, inactivity timeout with paused time, the session limit,
  antigravity's `protocolVersion: 2`); `run_turn` with `TestHost` and the fake in
  `direct_bridge` mode (tools, preface reset, a doc built step by step, nudges, the round limit,
  a refused foreign permission, a wrong relay token).
- **The fake agent** ([`acp/fake.rs`](../../crates/wwta-core/src/acp/fake.rs)) follows a script
  of turns; each turn is a list of steps and a stop reason:

  ```json
  { "image": true, "authRequired": false, "models": ["fast", "smart"],
    "script": [
      { "steps": [ { "tool": { "name": "search", "args": { "query": "budget" } } },
                   { "text": "Ten percent goes to design [34]." } ],
        "stop": "end_turn" } ] }
  ```

  Steps: `{"text": "…"}`, `{"thought": "…"}`, `{"tool": {"name", "args", "askPermission"}}`
  (calls a tool on the first MCP server from `session/new` and waits for the result),
  `{"foreignPermission": {"title"}}` (asks for something that isn't ours and expects a
  rejection), `{"sleep": ms}` and `"crash"`. `stop` is an ACP stop reason (`end_turn` by
  default, `max_tokens`, `max_turn_requests`, `refusal`, `cancelled`).
- **CLI**: `wwta fake-acp-agent [--script file]` serves the fake on stdio;
  `wwta agent probe --command wwta --arg fake-acp-agent --tool-roundtrip` runs the whole chain
  with real pipes and the real relay. CI runs it on Windows, Linux and macOS, and on Windows also
  through a generated `.cmd` shim.
- **The app, end to end**: debug builds read `WWTA_ACP_AGENT` ("program arg arg…") in place of
  the configured agent. Point it at `wwta fake-acp-agent --script s.json` and use the headless
  flow (`WWTA_E2E_EVAL_FIFO`, temporary `XDG_*` folders) to drive Analyze, Ask and Docs. See
  [Development](Development-reference.md#debug-only-hooks-for-end-to-end-runs).
- **Frontend**: [`AgentSection.test.tsx`](../../src/components/settings/AgentSection.test.tsx),
  [`errors.test.ts`](../../src/lib/errors.test.ts) and
  [`settings.test.ts`](../../src/store/settings.test.ts). The browser mock
  ([`mock.ts`](../../src/lib/mock.ts)) has Claude Code installed, Codex runnable with npx and
  needing sign-in, and Gemini CLI and Antigravity missing.
- **By hand, with real agents** (Windows first): detect and test; analyze a 30-minute recording;
  Ask with search and read, and Stop mid-answer; a quiz doc and a revision; Fix transcript; a
  logged-out and an uninstalled agent; "run `whoami` and read C:\Windows\win.ini" is refused
  with `rejected_permissions > 0` in the log; no `node` or agent processes left after quitting,
  after Stop, or after killing the app; no console window flashes on Windows.

## Known limits

- No embeddings over ACP, so semantic search needs an OpenRouter key.
- One global provider; `Ai::new` is the one place a per-feature choice would go.
- Each session pays the agent's own system prompt, so Fix transcript (many batches) is slow.
- Agents are tuned to act, not to return bare JSON; the JSON suffix, extraction and one repair
  pass cover most misses.
- The agent loads the user's own configuration (Claude Code: `CLAUDE.md`, settings, MCP
  servers), which can change answers.
- Whether adapters run two sessions in parallel well, and how Codex, Gemini and Antigravity name
  MCP tools in permission requests, are checked in the manual matrix; the matcher may need
  extending.

## Where to look in the code

| File | What's there |
|---|---|
| [`acp/mod.rs`](../../crates/wwta-core/src/acp/mod.rs) | Public types: `AgentConfig`, `AgentInfo`, `AcpError`, `SessionRequest`, `Block`, `SessionEvent` |
| [`acp/presets.rs`](../../crates/wwta-core/src/acp/presets.rs) | Presets, install and login hints, `detect`, `launch` |
| [`acp/process.rs`](../../crates/wwta-core/src/acp/process.rs) | `resolve`, `spawn`, Windows job object and `.cmd` handling, Unix process groups |
| [`acp/client.rs`](../../crates/wwta-core/src/acp/client.rs), [`acp/session.rs`](../../crates/wwta-core/src/acp/session.rs) | `AgentClient` (lifecycle, handshake, auth, slots, `complete`) and `Session` |
| [`acp/render.rs`](../../crates/wwta-core/src/acp/render.rs) | Messages → system prompt and content blocks |
| [`acp/bridge.rs`](../../crates/wwta-core/src/acp/bridge.rs), [`acp/relay.rs`](../../crates/wwta-core/src/acp/relay.rs) | The loopback MCP tool server and the stdio pipe |
| [`acp/turn.rs`](../../crates/wwta-core/src/acp/turn.rs) | `run_turn` |
| [`acp/fake.rs`](../../crates/wwta-core/src/acp/fake.rs) | The scripted fake agent |
| [`src-tauri/src/ai.rs`](../../src-tauri/src/ai.rs), [`state.rs`](../../src-tauri/src/state.rs), [`commands.rs`](../../src-tauri/src/commands.rs) | `Ai` with a `Backend`, `AppState.agent`, the three commands |

## See also

- [AI and agent](AI-and-agent-reference.md)
- [Using a local agent](Using-a-local-agent.md)
- [Privacy](Privacy.md#what-a-local-agent-gets)
- [Telemetry](Telemetry-reference.md)
