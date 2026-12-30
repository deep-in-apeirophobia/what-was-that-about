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
| `llm::Backend` | [`llm.rs`](../../crates/wwta-core/src/llm.rs) | `enum Backend { OpenRouter(Client), Agent(AgentClient) }`. `complete(model, messages, json_mode, max_tokens)` dispatches; the agent arm ignores `model` and `max_tokens`, and callers stop it by dropping the future. `is_agent()`, `model_label()`: the label stored with results and sent in telemetry, `agent:<preset>` or `agent:<preset>/<model>`, and always just `agent:custom` for a custom command, so no program name or path is ever included. The model id comes from the agent, so `acp::safe_model_id` turns one that looks like free text or a full path into `other`: spaces, a backslash, a drive letter, more than two `/`, a leading `/`, `.` or `~`, or over 64 characters. A short relative path has the shape of a normal id (`openai/gpt-6`) and passes. `Clone + Send + Sync`, so the fix batches' spawned tasks keep working. |
| `agent::run_with` | [`agent/mod.rs`](../../crates/wwta-core/src/agent/mod.rs) | Takes a `RunRequest` and a `Host`, returns `RunOutcome`. The OpenRouter arm is `Agent::new(...).run(host)` unchanged; the agent arm is `acp::turn::run_turn`. |
| `Ai::new` | [`ai.rs`](../../src-tauri/src/ai.rs) | Builds the backend from `settings.ai_provider`: an OpenRouter client from the key, or `state.agent_client()`. |
| `Settings::ai_ready()` | [`types.rs`](../../crates/wwta-core/src/types.rs) | A key with OpenRouter, a non-empty `agent.preset` with a local agent. The UI's `hasApiKey`/`aiReady` in [`settings.ts`](../../src/store/settings.ts) mirror it; `hasOpenRouterKey` gates semantic search, which stays on OpenRouter. |

`caps()` for an agent: the context size is the last `usage_update.size` the agent reported,
else 128,000 tokens; `image` and `audio` come from the agent's `promptCapabilities`. An agent that
takes images also describes them where the OpenRouter path would ask a small vision model.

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

`save_settings` drops the running `AgentClient` when `aiProvider` or `agent` changes, or
`llmEffort` changes while a local agent is the provider (`state::agent_changed`). The old client
is closed (`AgentClient::close`): its process is shut down in the background, and the client
never starts it again, so a request still running on it fails with "agent stopped
unexpectedly", and so do its later steps (the rest of a Fix transcript's batches). The next
request starts the agent as now configured, so a switch takes effect without a restart.

## Presets and finding the program

Presets are compiled in ([`acp/presets.rs`](../../crates/wwta-core/src/acp/presets.rs)).

| Preset | Tried in order | Notes |
|---|---|---|
| `claude` | `claude-agent-acp` on `PATH`; with **Run with npx**, `npx -y @agentclientprotocol/claude-agent-acp` | Node.js 22+. Uses the Claude Code login. The old `@zed-industries/claude-code-acp` isn't probed. |
| `codex` | `codex-acp`; with npx, `@agentclientprotocol/codex-acp` | The app sets `INITIAL_AGENT_MODE=read-only` |
| `gemini` | `gemini --acp` | If the process exits before answering `initialize`, it is started once more with `--experimental-acp` (older versions), and that choice is kept for the client's lifetime |
| `antigravity` | `antigravity acp --process-per-session` | Experimental. Its `initialize` may answer `protocolVersion: 2` with a v1 body; any version ≥ 1 that parses is accepted |
| `custom` | The user's program, args and env | OpenCode (`opencode acp`), Goose (`goose acp`), Copilot (`npx @github/copilot --acp`), … |

`process::find(program)` looks in this order:

1. A program given as a path (absolute, or containing `/`, or `\` on Windows) is used as is.
2. `PATH`. On Windows only `.exe`, `.com`, `.cmd` and `.bat` count: `.exe` first, then the others
   in `PATHEXT` order. npm's extensionless shell script next to a `.cmd` is never picked.
3. Well-known folders. On Windows: `%APPDATA%\npm`, `%LOCALAPPDATA%\Programs`,
   `%LOCALAPPDATA%\Volta\bin`, `%LOCALAPPDATA%\pnpm`, `%USERPROFILE%\.local\bin`,
   `%USERPROFILE%\.bun\bin`, `%USERPROFILE%\.volta\bin`, `%NVM_SYMLINK%`,
   `%ProgramFiles%\nodejs` and `%APPDATA%\fnm\aliases\default`. On Unix: `~/.local/bin`,
   `~/.npm-global/bin`, `~/.bun/bin`, `~/.volta/bin`, `/opt/homebrew/bin` and `/usr/local/bin`.
4. On Unix, the login shell's `PATH` (`$SHELL -lc`, 2-second limit, read once per run), because
   GUI apps, notably on macOS, don't inherit it. Its output is read on a thread of its own, so a
   profile that leaves a background process holding the pipe can't hold up the lookup.

`process::resolve(program)` adds the npm-shim handling below. `presets::detect()` runs `find` for
every preset and returns `PresetStatus` (`found` path, `npx_available`, install and login hints)
for the `detect_agents` command. `npx_available` means the preset has an npm adapter, it isn't
installed, and `npx` was found.

## Starting the process

`process::spawn` uses `tokio::process`, with `kill_on_drop(true)` everywhere.

- **Windows `.exe`**: started directly with `CREATE_NO_WINDOW`, so no console flashes.
- **Windows `.cmd`/`.bat`** (npm shims, `npx.cmd`): Rust refuses to pass unsafe arguments to
  batch files, and `cmd.exe` re-parses them. So, first, if the shim is an npm or pnpm shim (its
  last line that passes `%*` on names a `.js`, `.mjs` or `.cjs` script under `%~dp0`, with
  `SET` variables filled in, as `npx.cmd` does), the app runs `node.exe <script> args…` itself,
  preferring a `node.exe` next to the shim over the one on `PATH`. Without Node it fails with
  "This agent needs Node.js 22 or newer." Otherwise it runs
  `cmd.exe /d /s /c ""<path>" args…"`, and only when every argument matches
  `[A-Za-z0-9_@+=:,./\\-]+` (no `%`, since cmd expands `%NAME%`) and the path has no `"`, `%` or
  line break. Else it fails with "this agent's arguments contain characters that can't be passed
  safely on Windows; use an .exe or a script without them" (or the same about the path).
- **Windows job object** with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: the child is assigned right
  after spawning, so the whole tree dies with the app even if the app is killed. If the job
  can't be made, the app logs a warning and only the agent itself is stopped.
- **Unix**: `process_group(0)`. Dropping the process kills the group: SIGTERM, then SIGKILL after
  2 s. On Linux the agent also gets SIGTERM when the app dies (`PR_SET_PDEATHSIG`), so it is
  spawned from a thread that lives as long as the app.
- **Environment**: the app's, plus the preset's, plus the user's `env` entries. `PATH` (unless the
  user sets it) is the agent's own folder first, so an adapter's `#!/usr/bin/env node` finds the
  Node next to it, then the app's `PATH`, the login shell's and the well-known folders.
  `NO_BROWSER=1` is added for **Test** (`probe_agent`) of Gemini CLI, which would otherwise
  open a browser to sign in by itself, and for every `wwta agent probe`. Not for the others in
  Settings: Codex's adapter, for one, leaves out its ChatGPT sign-in method under it, and
  **Sign in** needs that method.
- **Working directory**: `<app data dir>/agent-workdir/`, created empty.
- **stderr** goes into a 16 KB ring buffer and the log at `debug`, read at most 16 KB at a time
  so output without line breaks can't grow. Message lines on stdout are cut at 64 MB. It is never put into an error
  shown in the UI or sent to Sentry, since it can contain paths and prompt text.

`npx -y` is the only download involved, and only after the user turns on **Run with npx**. The
app itself makes no network request on this path.

## Lifecycle

- **One process per configuration**: `AppState.agent` (`Mutex<AgentSlot>`) holds the
  `AgentClient` for the saved settings, and `AppState::agent_client()` returns it while its
  `AgentConfig` (preset, program, arguments, environment, model, effort, …) is equal to the one
  the settings give now; otherwise it makes a new client and shuts the old one down. The process
  starts on the first request. **Test** uses a client and process of its own, stopped afterwards.
- **One ACP session per completion or per Ask/Docs turn** on that process, closed afterwards
  (`session/close` when the agent supports it). Sessions are not reused across user actions: a
  new Ask turn sends the stored thread (summary and recent messages) as text.
- **Concurrency**: a semaphore of `max_sessions` (2; `WWTA_ACP_MAX_SESSIONS` overrides it).
  Callers keep their own limits; extra calls wait inside `complete`.
- **Idle shutdown** after 5 minutes without a session.
- **Crash**: the reader sees EOF, every pending session fails with `AcpError::Crashed`, the
  state resets. The failed request isn't retried; the next one starts the agent again.
- **Shutdown** (`AgentClient::shutdown`, on a settings change, when idle and on exit): close the
  agent's stdin and give it 1 s to exit, then on Unix SIGTERM to the group and SIGKILL 1 s later,
  on Windows end the job. About 2.2 s at most. An agent that hasn't answered `initialize` yet
  is stopped the same way without waiting for that answer, and the requests waiting for it fail
  with `AcpError::Crashed`.
- **`session/new`** runs in a task of its own. If the request is cancelled before the agent
  answers, the task still takes the reply and closes that session; its slot is taken until then.
  A session that opens after the 60 s timeout is closed too.
- **App exit**: the `RunEvent::Exit` handler in [`lib.rs`](../../src-tauri/src/lib.rs) calls
  `AppState::shutdown_agent` and waits for it up to 3 s.
- **Timeouts**:

  | What | Limit | Error |
  |---|---|---|
  | `initialize` | 30 s, 120 s when the program is `npx` | `agent timed out: initialize` |
  | `session/new` | 60 s | `agent timed out: session/new` |
  | `session/set_config_option` | 30 s | none: the agent's default stays |
  | `authenticate` (**Sign in**) | 5 minutes | `agent timed out: authenticate` |
  | No `session/update` during a one-shot prompt | 180 s | `agent timed out: prompt` |
  | No `session/update` or tool call during an Ask or Docs turn | 180 s | `agent timed out: no reply for 3 minutes` |
  | One Ask or Docs prompt in all | 30 minutes | `agent timed out: the answer took over 30 minutes` |
  | **Test** in all | 5 minutes | `agent timed out: test` |

- **Cancel** (the UI's Stop, `cancel_llm`): the turn sends `session/cancel` and answers pending
  permission requests `cancelled`. Dropping a `Session` does the same and closes it. The session
  slot is freed after 2 s even if the agent hasn't ended the turn, and an agent that hasn't ended
  it after 5 s is killed and started again with the next request.

### Handshake

`initialize` sends `protocolVersion: 1`, `clientInfo {name: "what-was-that-about", version}`
and `clientCapabilities` with `fs.readTextFile`, `fs.writeTextFile` and `terminal` all `false`,
and nothing else. Any `protocolVersion` of 1 or more in the reply is accepted if the rest parses.
From the reply the client keeps `AgentInfo`: name and version, `image`/`audio` from
`promptCapabilities`, `systemPrompt` support (`none`, `append` or `override`), whether sessions
can be closed, and `authMethods`. The first `AgentClient::info()` on a new process (Test,
`caps()` before Analyze, every Ask or Docs turn) also opens and closes one session, which is where
agents list their models and where a missing sign-in shows up (JSON-RPC error `-32000` on
`session/new`, "agent needs sign-in").

### Models and effort

After `session/new`, the `configOptions` entry with `category: "model"` lists the models
(`probe_agent` returns them for Settings). The chosen `agent.model` and the `llm_effort`
(mapped to a `thought_level` option) are applied with `session/set_config_option` on each
session, when the agent offers them.

## Permission policy

`session/request_permission` is answered without asking the user:

- A request for one of the bridge's tools gets `allow_once` (never `allow_always`, so nothing
  persists in the agent's settings). `turn::is_our_call` decides, from what the request says
  about the call and, for what it leaves out, from the `tool_call` the agent reported earlier
  with the same `toolCallId` (Codex asks with only the id). The bridge's MCP server is named
  `wwta_session`, not `wwta`, so it can't be confused with the app's public MCP server a user
  may have configured under that name (Codex skips a client-supplied server whose name it
  already has). In order, with `<tool>` always one of this run's tool names:
  1. Kind `execute` (a shell command) is refused, unless the call names our server explicitly
     (rule 2's `_meta`, or rule 6's exact invocation), which a shell command never does.
  2. An MCP server and tool the agent states in `_meta` (Gemini CLI sends
     `_meta["gemini-cli"].mcp`, and a title built from the input) decide alone: ours only for
     server `wwta_session`.
  3. A `rawInput` that names another MCP server (`server`, `serverName` or `server_name`) is
     refused.
  4. A reported tool name decides alone, since a title is often built from the tool's input and
     could be made to look like ours. Ours: `<tool>` itself, `mcp__wwta_session__<tool>`
     (Claude's form), or a qualified form below.
  5. Without a name, the title counts only when it names our server: `wwta_session` plus a
     separator (`__`, `.`, `/`, `:`, `_` or `-`) plus `<tool>`, optionally after a short label
     such as `Tool: `, or `<tool> (wwta_session MCP Server)`. A bare `<tool>` title is not
     enough: Gemini CLI sends a shell command as the title.
  6. Otherwise a `rawInput` that is exactly an MCP invocation of `wwta_session` (`server`,
     `tool` and `arguments` keys and nothing else, as Codex reports them) counts.
- Anything else gets `reject_once`, or `outcome: cancelled` if there is no reject option. In Ask
  and Docs each rejection counts in `Stats.rejected_permissions` (sent with the `ai request`
  event) and is logged. One-shot completions refuse every request.
- After a cancel, and when a turn ends, every pending request is answered `cancelled`.

Hardening on top of that, per agent: for Claude, `session/new` passes
`_meta.claudeCode.options = { tools: [], disallowedTools: ["Bash", "Read", "Write", "Edit", "Glob", "Grep", "WebFetch", "WebSearch", "Task", "NotebookEdit"] }`;
for Codex, `INITIAL_AGENT_MODE=read-only`. Other agents run in their default mode, where
edits and commands ask for permission, which the policy refuses. The policy can only refuse what
the agent asks about: Codex's read-only mode reads files without asking, and an agent the user
configured to bypass permission prompts would not ask at all (the app never selects such a
mode). The empty working folder is not a sandbox.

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
text, not a description from OpenRouter, and the answer gets a note saying so (the chat
message's `contextNote`).

## Ask and Docs: the tool bridge

`run_turn(client, req, host)`:

1. Start a `ToolBridge` with `host.tools()` (the OpenAI-format definitions). It listens on
   `127.0.0.1` on an ephemeral port and serves one connection at a time. A connection must send
   the run's token (64 hex characters from two random v4 UUIDs) as its first line within 5 s, or
   it is closed before any MCP is spoken. It then serves MCP with `rmcp` over that `TcpStream`.
   After an authenticated connection ends, the next may authenticate the same way, so an agent
   that restarts its MCP server gets the tools back. A call that arrives after the run has ended
   gets "This tool isn't available any more." Dropping the bridge stops it.
2. `session/new` with one stdio MCP server: `{ name: "wwta_session", command: <the app's own executable>,
   args: ["--wwta-tool-relay", "<port>"], env: [WWTA_RELAY_TOKEN=<token>] }`. Every ACP agent
   must support stdio MCP servers, so this works everywhere. The executable is
   `std::env::current_exe()` (`$APPIMAGE` for an AppImage). `run()` in
   [`lib.rs`](../../src-tauri/src/lib.rs) handles the flag before anything else and calls
   `acp::relay::run_relay`, which only copies bytes between stdin/stdout and the socket.
3. The system prompt is the usual Ask or Docs one plus: "Use only the `wwta_session` tools. Do not read
   files, run commands or browse. If a tool is refused, continue without it."
4. The event loop `select!`s over session events, bridge calls and the cancel flag:
   - `agent_message_chunk` → `host.on_text(delta)` (citations are rewritten in `ToolHost` as
     before).
   - any `tool_call` → `host.on_reset()`: the text so far was a preface.
   - a bridge `tools/call` → `host.run_tool(&call)` → the result, clipped to `MAX_TOOL_CHARS`,
     goes back to the agent. `ToolHost` emits the status line as with OpenRouter. Calls run one
     at a time; one the agent cancelled while it waited is skipped, so a cancelled `edit_draft`
     never changes the draft.
   - a permission request → the policy above.
   - `usage_update` → remembered for `caps()` and usage.
5. Once `host.finished()` (Docs called `finish_doc`), the agent has 10 s to end its turn, which
   is when it reports the cost; after that the turn is cancelled. The doc counts as done
   however that turn ends, also when the agent crashes. If the task isn't finished,
   `host.follow_up(&answer)` may return a nudge, which is sent as another `session/prompt` in the
   same session, up to `ToolBox`'s `MAX_NUDGES`.
6. Limits: the turn counts tool calls against `max_rounds`; past it, every call returns "You
   have used all your tool calls. Answer now with what you found; say what you couldn't check."
   and the turn ends after that prompt. `stopReason: max_turn_requests` is treated the same; for
   Docs, `doc_result` takes the draft.

The agent manages its own context, so `Context` pruning and compaction don't apply on this path;
`RunOutcome.summary` and `folded` stay empty. The doc draft lives in the app's `ToolBox` and is
edited through `write_draft`/`edit_draft` calls, so the agent never needs file access. The
speaker filter stays a hard filter for tool results, since the bridge exposes only that run's
tools (as on the OpenRouter path, a scoped `list_recordings` also leaves out each recording's
topics and blurb, which come from everyone's words). It doesn't cover the rest of what the agent gets: earlier messages in the thread can quote
other speakers, and an agent that reads files without asking (see the permission policy above)
isn't limited by it.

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

The texts never include the agent's output or stderr; what the agent sent with a JSON-RPC
error is only logged at `debug`. `Protocol` covers the rest, for example "agent error: the prompt
failed (error -32603)" or "agent error: could not start the agent: …".

AI commands still return strings, so an AI action that fails shows this text in its error toast,
sometimes after the command's own context ("analysis failed: agent not installed: …"). The UI
recognises agent problems by these prefixes, at the start or after a colon, in
[`src/lib/errors.ts`](../../src/lib/errors.ts) (`agentErrorKind`, `isAgentSetupError`); an error
toast for a missing agent or a needed sign-in gets an **Open Settings** action
([`toasts.ts`](../../src/store/toasts.ts)) that opens **Settings → AI features**. Telemetry maps
the four to `agent_missing`, `agent_auth`, `agent_crashed` and `agent_timeout`, none of which go
to Sentry; other agent errors do, with this text only.

## Commands and the Settings UI

| Command | Returns | Used by |
|---|---|---|
| `detect_agents` | `PresetStatus[]` | The agent cards in Settings and onboarding |
| `probe_agent(agent)` | `AgentProbe { ok, info, errorKind, message, hint, replyMs }`; `errorKind` is `missing`, `auth`, `crashed`, `timeout` or `other`; `message` is the error text and `hint` the install or sign-in text | **Test**: start, handshake, the prompt "Reply with the single word: ready" (an empty reply fails as `other`), with the settings being edited (not necessarily saved), in a process of its own (with `NO_BROWSER=1` for Gemini CLI), 5 minutes at most |
| `authenticate_agent(methodId)` | nothing | **Sign in** for `authMethods` the agent runs itself (`terminal: false`, such as Codex's ChatGPT login), on the saved agent. API-key methods get no button: the app doesn't pass a key along (keys go under **Environment variables**) |

The UI is [`src/components/settings/AgentSection.tsx`](../../src/components/settings/AgentSection.tsx)
(provider switch, cards, npx switch, custom command, test result, model select, environment)
and the AI step of [`Onboarding.tsx`](../../src/components/Onboarding.tsx). A test result is
kept only while the settings that start the process (preset, command, arguments, environment,
npx) are unchanged; choosing another model keeps it. A failed test shows the hint for a missing
agent or a needed sign-in, and plain words for a crash or a timeout (`probeMessage`).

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
- **The app, end to end**: debug builds read `WWTA_ACP_AGENT` ("program arg arg…", split on
  whitespace with no quoting) each time they build the agent's config, and run it as a custom
  agent in place of the configured one; the model and environment from Settings stay, and
  results are labelled `agent:custom`. The settings still need a chosen agent (`ai_ready`), for
  example `"aiProvider": "agent", "agent": {"preset": "custom", "command": "x"}` in
  `settings.json`. Point it at `<path to wwta> fake-acp-agent --script s.json` and use the
  headless flow (`WWTA_E2E_EVAL_FIFO`, temporary `XDG_*` folders) to drive Analyze, Fix
  transcript, Ask and Docs. The fake keeps one turn counter per process, so a script lists the
  turns in the order the requests come, and a new process (after a settings change) starts it
  over. See [Development](Development-reference.md#debug-only-hooks-for-end-to-end-runs).
- **Frontend**: [`AgentSection.test.tsx`](../../src/components/settings/AgentSection.test.tsx),
  [`errors.test.ts`](../../src/lib/errors.test.ts) and
  [`settings.test.ts`](../../src/store/settings.test.ts). The browser mock
  ([`mock.ts`](../../src/lib/mock.ts)) has Claude Code installed, Codex runnable with npx and
  needing sign-in, and Gemini CLI and Antigravity missing, with the backend's hint texts and
  probe results shaped like `AgentProbe::failed`.
- **By hand, with real agents** (Windows first): detect and test; analyze a 30-minute recording;
  Ask with search and read, and Stop mid-answer; a quiz doc and a revision; Fix transcript; a
  logged-out and an uninstalled agent; "run `whoami`" doesn't run: Claude Code declines it
  without asking (its `Bash` tool is turned off), and an agent that asks gets refused, which
  logs "refused a permission request of the agent (not one of our tools)" and counts in the
  `ai request` event's `rejected_permissions`; "read C:\Windows\win.ini" is declined on Claude
  Code (its file tools are turned off), while Codex's read-only mode may read it without
  asking; no `node` or agent processes left after quitting, after Stop, or after killing the
  app; no console window flashes on Windows.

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
