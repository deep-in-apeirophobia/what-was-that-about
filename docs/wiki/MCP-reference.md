# MCP server

What Was That About is an [MCP](https://modelcontextprotocol.io) server, so agents on the same
computer can read the library and start jobs. This page covers how it is built: the two
transports, the catalogue, the security checks, and how to add a tool. The user's side is in
[Connecting agents](Connecting-agents.md).

Off by default. Nothing listens until **Settings → Connect your agents (MCP) → Let agents on this
computer connect** is on.

## The big picture

```mermaid
flowchart LR
  subgraph clients["MCP clients"]
    H["Claude Code, Codex,<br/>Cursor, … (HTTP)"]
    S["Claude Desktop, … (stdio)"]
  end
  subgraph app["App process"]
    G["guard<br/>path, Host, Origin, token"]
    R["rmcp StreamableHttpService"]
    W1["WwtaServer&lt;AppBackend&gt;"]
    C["commands.rs, ai.rs,<br/>worker, AppState"]
    G --> R --> W1 --> C
  end
  subgraph stdio["what-was-that-about --mcp<br/>(or wwta mcp)"]
    P["router"]
    W2["WwtaServer&lt;DbBackend&gt;"]
  end
  DB[("library.sqlite<br/>read-only")]
  H -- "HTTP 127.0.0.1:47821/mcp" --> G
  S -- "stdin / stdout" --> P
  P -- "app running:<br/>forward over HTTP" --> G
  P -- "app closed" --> W2 --> DB
```

- **One catalogue, two backends.** `WwtaServer<B: Backend>` defines every tool, resource and
  prompt once. `AppBackend` (in the app) calls the same command functions the UI calls, so events,
  asset scope and telemetry behave as if the user had clicked. `DbBackend` (stdio with the app
  closed) opens `library.sqlite` read-only per request; job and write tools answer "What Was That
  About isn't running. Open it to …".
- **HTTP** (Streamable HTTP) is served by the running app on `127.0.0.1:<port>/mcp`, with a bearer
  token.
- **stdio** is started by the client: `what-was-that-about --mcp` (the app's executable, always
  installed) or `wwta mcp [--data-dir <dir>]` (the CLI). It answers the handshake itself, at once,
  then routes each request on its own: when the discovery file names a live process whose port
  answers, the request goes to the app over HTTP, with the token from `settings.json` and the
  header `x-wwta-via: stdio`; otherwise the library is served read-only. If the app stops
  answering, it serves locally for 5 seconds before trying the app again. With MCP turned off,
  lists still answer (so the client's startup doesn't fail) and every call returns "MCP access
  is turned off in What Was That About → Settings." It never writes anything but JSON-RPC to
  stdout and logs to stderr.

- **Protocol versions.** Both transports accept clients that start with `initialize` (2024-11-05 to
  2025-11-25) and clients on 2026-07-28, which has no handshake or sessions: each request
  carries its version and client info in `_meta`, and `server/discover` says what the server
  offers. rmcp picks by request, so there is nothing to configure.

The settings snippets use the app's executable because the CLI is a separate download. The CLI
entry exists so CI can test stdio on Windows, Linux and macOS without a GUI.

## Where the code is

| Part | Location |
|---|---|
| `Backend` trait, DTOs, errors, discovery file | [`crates/wwta-mcp/src/`](../../crates/wwta-mcp/src) `backend.rs`, `types.rs`, `error.rs`, `discovery.rs` |
| Catalogue (`WwtaServer`): tools, resources, prompts | `crates/wwta-mcp/src/server/` |
| `DbBackend`, stdio entry, forwarding proxy | `crates/wwta-mcp/src/` `db_backend.rs`, `stdio.rs`, `proxy.rs` |
| Test double `FakeBackend` (feature `test-util`) | `crates/wwta-mcp/src/testing.rs` |
| `wwta mcp` | [`crates/wwta-cli/src/main.rs`](../../crates/wwta-cli/src/main.rs) |
| App side: lifecycle, `mcp_status`, `mcp_regenerate_token`, telemetry | [`src-tauri/src/mcp/mod.rs`](../../src-tauri/src/mcp/mod.rs) |
| HTTP listener (hyper) and the `mcp request` count | [`src-tauri/src/mcp/http.rs`](../../src-tauri/src/mcp/http.rs) |
| Request guard: path, Host, Origin, token, body size | [`src-tauri/src/mcp/guard.rs`](../../src-tauri/src/mcp/guard.rs) |
| `AppBackend` (calls the app's commands) | [`src-tauri/src/mcp/app_backend.rs`](../../src-tauri/src/mcp/app_backend.rs) |
| Job tracker | [`src-tauri/src/mcp/jobs.rs`](../../src-tauri/src/mcp/jobs.rs) |
| `--mcp` early exit (before the updater, no window) | `run()` in [`src-tauri/src/lib.rs`](../../src-tauri/src/lib.rs) |
| Settings section | [`src/components/settings/McpSection.tsx`](../../src/components/settings/McpSection.tsx) |
| Client snippets | [`src/lib/mcpSnippets.ts`](../../src/lib/mcpSnippets.ts) and its tests |
| Status store | [`src/store/mcp.ts`](../../src/store/mcp.ts) |

`wwta-mcp` is its own crate so `rmcp`, `schemars` and the HTTP server code stay out of
`wwta-core`, the app and the CLI share one catalogue, and CI can test it without Tauri. Its
`http` feature (only the app turns it on) adds `http_service`.

## Lifecycle

**HTTP.** `mcp::start` runs in `setup` when `settings.mcp.enabled`. It binds `127.0.0.1:<port>`
(IPv4 loopback only), runs the accept loop on `tauri::async_runtime`, and writes the discovery
file. `save_settings` calls `mcp::settings_changed`, which restarts the listener when `enabled`,
`port` or `token` changed and emits `mcp://status`. On exit the discovery file is removed (best
effort; readers also check the pid).

**Settings** (`McpSettings` in [`types.rs`](../../crates/wwta-core/src/types.rs), `settings.mcp`):

| Field | Default | Meaning |
|---|---|---|
| `enabled` | `false` | Listen over HTTP and let the stdio entry answer |
| `port` | `47821` | Fixed, so saved client configs stay valid. A busy port gives `portInUse` |
| `token` | `""` | Bearer token; created on first enable (`mcp::before_save`) |
| `allowWrite` | `true` | Expose the write tools |
| `allowAi` | `false` | Expose the AI tools (only together with `allowWrite`, since they save what they make) |

**Token.** 32 random bytes from the OS (`getrandom`), base64url without padding, stored in
`settings.json` (mode 0600 on Unix). `mcp_regenerate_token` replaces it. The stdio process reads
it from `settings.json` when it forwards, so stdio configs carry no token.

**Discovery file** `<data dir>/mcp-endpoint.json`, written atomically, mode 0600 on Unix. It holds
no token. Its format is frozen, because an older installed executable may read what a newer app
writes:

```json
{ "port": 47821, "pid": 12345, "appVersion": "0.1.0", "startedAt": "2026-12-19T10:00:00Z" }
```

**Status.** `mcp_status` returns, and `mcp://status` sends, an `McpStatus`:

| Field | Meaning |
|---|---|
| `state` | `off`, `listening`, `portInUse` or `error` |
| `message` | Human-readable error, or null |
| `url` | `http://127.0.0.1:<port>/mcp` while listening |
| `exePath` | What stdio snippets start: `$APPIMAGE` for the Linux AppImage (the executable itself lives in a temporary mount), else `current_exe()` |
| `recentRequests` | Requests in the last 60 seconds |

## Security

`guard::check` in [`src-tauri/src/mcp/guard.rs`](../../src-tauri/src/mcp/guard.rs) runs before
a request reaches rmcp (rmcp's HTTP server has had unauthenticated DoS advisories, so
authentication goes first). It is a pure function over the request head, with unit tests:

1. The path is exactly `/mcp`, else `404`. Method `POST`, plus `GET` and `DELETE` for older
   clients' session streams, else `405` with an `Allow` header.
2. `Host` must be `127.0.0.1:<port>` or `localhost:<port>`, else `403`. This stops DNS
   rebinding, where a web page's hostname is pointed at 127.0.0.1. rmcp's `with_allowed_hosts`
   checks it again.
3. `Origin`, when present, must be `http://127.0.0.1:<port>` or `http://localhost:<port>`, else
   `403`. Native clients send none; browsers always do.
4. `Authorization: Bearer <token>`, compared in constant time, else `401` with
   `WWW-Authenticate: Bearer`. An empty token refuses every request.
5. Request bodies are limited to 4 MiB (`MAX_REQUEST_BODY_BYTES`): a larger `Content-Length`
   gets `413` (an unreadable one `400`), and the listener stops reading a body past the limit.
6. No CORS headers, ever.

Rules in the catalogue:

- Access is read on every request (the stdio process reads `settings.json` each time), so a
  switch turned off applies to clients that are already connected.
- `allowWrite == false`: write tools are not listed, and calling one is rejected.
  `export_transcript` with a `path` counts as a write.
- AI tools need `allowAi` and `allowWrite`: they save analyses, docs, fixed transcripts and
  chats. Otherwise they are not listed and are rejected.
- Without the AI tools, `search` is lexical only: semantic hits would send the query to the AI
  provider.
- `import_recordings` needs absolute paths to existing files. Exports with a `path` need an
  absolute path whose folder exists, outside the app's data folder, and refuse to overwrite
  (the file, or a Markdown export's slide folder) without `overwrite: true`. The file itself,
  a Markdown export's slide folder and the files in it can't be symlinks, which could lead into
  that folder. The folder in `path` may be reached through one, as long as it really is outside
  the data folder. Exports without a
  path return the content inline.
- No tool returns `settings.json`, the OpenRouter key, the MCP token or the library's file paths.
  Recording errors, job messages, failures from the app's commands, and the Moodle tools' notes,
  notices and per-item errors pass through `wwta_mcp::scrub::paths`, which replaces absolute
  paths (Windows, UNC, POSIX) and redacts the query string of every link plus `token=`,
  `session=`, `key=`, `signature=`, `sig=`, `checksum=` and `x-amz-…=` values.
- Moodle item ids are opaque (`item-…`): the app's own ids can hold a link's query string. The
  app maps them back on import, listing the course again if it has to.
- While MCP is off, the stdio entry still lists tools, prompts and templates (so a client's
  startup doesn't fail) but lists no resources, and refuses every call and read.
- Docs HTML is model output and untrusted; `get_doc` says so in its description.

Refusals are short `text/plain` bodies ("missing or wrong access token", "only local clients may
connect", …).

The server makes no outbound requests of its own. Tools that already contact a service in the UI
do the same here: `import_url` (the server in the link), the Moodle tools (the user's connected
Moodle site, and its BigBlueButton or Adobe Connect server for an import),
`install_speech_model` (Hugging Face) and the AI tools (the app's AI provider). These tools carry
`openWorldHint`.

Two of the app's features stay out of MCP because they need the user to sign in themselves:
connecting a Moodle site (username and password) and the sign-in window (browsing a site with
its cookies). An agent can use Moodle sites the user already connected, and import links that
need no sign-in.

## Catalogue

Server name `wwta`, title "What Was That About". Tool names are snake_case, arguments camelCase.
Every tool but `get_slide_image` (an MCP image) returns `structuredContent` with an
`outputSchema`, plus a short text rendering. Schemas leave out schemars' numeric `format`s
(`uint32`, …), which aren't JSON Schema formats and make Ajv-based clients warn.
R = `readOnlyHint`, D = `destructiveHint`, I = `idempotentHint`, O = `openWorldHint` (contacts a
server outside the computer). 55 tools: 27 read, 21 write, 7 AI.

The tool list below follows the `tools/list` snapshot test in
`crates/wwta-mcp/tests/snapshots/tools.json`, which fails on any rename. Update this table with
the snapshot.

### Read tools (always; both backends)

`export_transcript` is listed with them, since inline exports work while changes are off, but
it is annotated D I: with a `path` and `overwrite` it replaces a file.

| Tool | Input | Returns |
|---|---|---|
| `get_status` R | | App version, whether the app runs, access flags, AI availability, recording count, running jobs, installed speech models, default language |
| `list_recordings` R | `query?`, `status?`, `topic?`, `limit?` (≤ 100, default 50), `cursor?` | A page of recordings, newest first, without file paths |
| `get_recording` R | `recordingId` | The recording plus summary, counts of chapters, notes and slides, docs, speakers, whether semantic search is on, the running job |
| `get_transcript` R | `recordingId`, `fromSegment?`, `toSegment?`, `speakers?`, `format?` (`text` or `segments`), `maxChars?` (≤ 100k, default 24k) | Lines like `[12] (03:21) Sara: …`, or segments; `nextSegment` when cut, `totalSegments` |
| `search` R | `query`, `recordingId?`, `limit?` (≤ 100, default 20) | Search hits; with the AI tools allowed and the app running, also semantic hits for indexed recordings |
| `related_segments` R | `recordingId`, `segmentId`, `limit?` | Search hits |
| `list_topics` R, `get_topic` R | `topic` for `get_topic` | Topics with counts; the segments of one topic |
| `get_analysis` R | `recordingId` | Summary, key points, chapters, topics, action items, or null |
| `list_speakers` R | `recordingId` | Speakers and turns |
| `list_voice_profiles` R | | Saved voices |
| `list_slides` R, `get_slide_image` R | `recordingId`; `slideId` | Slides; one slide as an MCP image |
| `list_notes` R | `recordingId?` | Notes with their segment ranges |
| `list_tasks` R | `done?`, `recordingId?`, `category?` | Tasks |
| `list_docs` R, `get_doc` R | `recordingId`; `docId` | Docs; one doc's title and HTML |
| `list_chats` R, `get_chat` R | `recordingId?`; `threadId` | Ask conversations; one conversation's messages as text |
| `list_speech_models` R | | Speech models, installed or not: languages with word error rates, size, GPU support |
| `export_transcript` D I | `recordingId`, `format` (`txt`, `md`, `srt`, `vtt`, `csv`, `json`, `docx`, `pdf`), `options?`, `path?`, `overwrite?` | Text inline, or the path written (`docx` and `pdf` need a `path`; a `path` needs changes to be allowed) |
| `list_jobs` R, `get_job` R | `kind`, `id` for `get_job` | Queued and running jobs |
| `wait_for_job` R | `kind`, `id`, `timeoutSec?` (1–50, default 25) | The job at its next terminal state, or as it is at the timeout |
| `list_moodle_sites` R | | The Moodle sites the user connected in the app: id, address, name, whether it needs a new sign-in. No tokens or usernames. App only |
| `list_moodle_courses` R O | `siteId` | The user's courses on that site, most recently opened first. App only |
| `list_moodle_recordings` R O | `siteId`, `courseId` | The course's recordings by section: item id, title, kind, duration, whether it can be imported, the recording already imported from it. App only |

### Write tools (`allowWrite`; app must run)

| Tool | Input | Returns |
|---|---|---|
| `import_recordings` | `paths` (absolute) | Recordings; transcription queues itself when a model is installed |
| `import_url` O | `url`, `title?` | Recording. A link to a media file, or a BigBlueButton or Adobe Connect recording; it downloads, then transcribes |
| `import_moodle_recordings` O | `siteId`, `courseId`, `itemIds` (at most 50) | One result per item: the new recording, or why it failed |
| `transcribe` D | `recordingId`, `modelId?`, `language?` (ISO 639-1 or `auto`) | Job (queued). Again on a transcribed recording, it replaces the transcript |
| `detect_speakers`, `scan_slides` | `recordingId` | Job |
| `install_speech_model` I O | `modelId` | Job; downloads from Hugging Face |
| `cancel_job` I | `kind`, `id` | Job |
| `rename_recording` I | `recordingId`, `title` | Recording |
| `edit_segment` I | `recordingId`, `segmentId`, `text` | Segment |
| `rename_speaker` I, `merge_speakers` D | `recordingId`, `speaker`, `name`; `from`, `into` | Speakers |
| `add_note`, `update_note` I, `delete_note` D I | `recordingId`, `text`, `fromSegment?`, `toSegment?`; `noteId` | Note, or `{deleted: true}` |
| `create_task` | `text`, `due?`, `priority?`, `category?`, `recordingId?`, `segmentId?` | Task |
| `update_task` I | `taskId`, `title?`, `details?`, `due?`, `owner?`, `priority?`, `category?` | Task |
| `set_task_done` I, `delete_task` D I | `taskId`, `done`; `taskId` | Task, or `{deleted: true}` |
| `add_action_items_to_tasks` I | `recordingId`, `indexes?` | The tasks added |
| `export_slides` I | `recordingId`, `path`, `format?` (`pdf`, `images`, `md`), `layout?` (`unique`, `timeline`), `overwrite?` | `{path, bytes}` |

### AI tools (`allowAi` and `allowWrite`; app must run)

Each description starts with "Uses the app's AI provider; may cost money and sends transcript
text to it."

| Tool | Input | Returns |
|---|---|---|
| `analyze_recording` O | `recordingId` | Analysis |
| `fix_transcript` O | `recordingId` | Fix summary |
| `name_speakers` O | `recordingId` | Speakers |
| `ask` O | `question`, `recordingId?`, `threadId?` | `{threadId, answer}`; a progress notification every few seconds while it runs |
| `generate_doc` O | `recordingId`, `prompt`, `template?` | `{docId, title}` |
| `revise_doc` O | `docId`, `instruction` | `{docId, title}` |
| `enable_semantic_search` I O | `recordingId` | `{indexed: true}` |

### Resources and prompts

| Resource | Content |
|---|---|
| `wwta://recordings`, `wwta://tasks`, `wwta://topics` | The first 200 recordings, open tasks, topics (JSON) |
| `wwta://recording/{id}` | The recording, as `get_recording` |
| `wwta://recording/{id}/transcript` | The whole transcript as text, up to 400k characters |
| `wwta://recording/{id}/analysis`, `…/notes`, `…/slides` | JSON |
| `wwta://doc/{id}` | `text/html` |

`resources/list` returns the three fixed URIs plus the newest 100 recordings.

Prompts are templates that tell the agent which tools to use: `summarize_recording`,
`meeting_minutes`, `find_action_items`, `ask_library`, `transcribe_file`.

### Long jobs

1. A start tool (`transcribe`, `detect_speakers`, `scan_slides`, `install_speech_model`)
   returns a job at once. The import tools (`import_recordings`, `import_url`,
   `import_moodle_recordings`) return the new recordings; their job is kind `import` with the
   recording's id, followed by kind `transcription`.
2. The agent calls `wait_for_job` (at most 50 s per call, under Codex's 60 s tool limit) again
   while the state is `queued` or `running`. `done`, `error`, `cancelled` and `idle` are final.
   `idle` means nothing is running or was started; for a new import the message says that no
   installed model fits, so install one (`install_speech_model`), then call `transcribe`. With a `progressToken` the call sends
   `notifications/progress` on every change, at most twice a second.
3. `get_job` and `list_jobs` poll; `cancel_job` stops.

The job tracker in `src-tauri/src/mcp/` listens to the existing progress events
(`transcription://progress`, `speakers://progress`, `slides://progress`, `model://progress`,
`library://recording-*`), so `worker.rs` didn't change. Finished jobs are dropped after 10 minutes.

Cancelling `wait_for_job` only stops the wait. Cancelling an AI tool cancels the AI request, like
`cancel_llm`.

## Telemetry

One event per tool call, `mcp request`, sent by the HTTP listener
([`http.rs`](../../src-tauri/src/mcp/http.rs)) when the call's response ends: `tool` (its name),
`transport` (`stdio` when the request carries `x-wwta-via: stdio`, else `http`), `success`,
`latency_ms`, and `client` (the name from the session's `initialize` `clientInfo`, or from the request's `_meta` on 2026-07-28). A tool name
that isn't in the catalogue is recorded as `other`. Client names keep letters, digits and `-_. `
(at most 64); one with a slash or backslash is recorded as `other`. Never arguments, results,
ids, paths or query text. A stdio process serving the library itself (app closed) records nothing. `app opened` and
`settings changed` carry `mcp_enabled`. See [Telemetry](Telemetry-reference.md).

## Adding a tool

1. Add the method to `Backend` in `backend.rs`. A default body that returns `McpFail::NeedsApp`
   suits a method only the app can answer (as for `export_slides` and the Moodle methods). Implement it in `AppBackend` by calling the existing command function, and in `DbBackend`
   (a read) or as `McpFail::NeedsApp` (anything that needs the app).
2. Add the tool to the right file in `server/` with a `schemars` input struct, an output type,
   annotations, and a description an agent can act on. Gate it on `access().write` or
   `access().ai` if it changes things or uses the AI provider.
3. Add a happy-path test in `tests/` against `FakeBackend`, and update
   `tests/snapshots/tools.json`.
4. Add it to the tables above, and to [Connecting agents](Connecting-agents.md) if users would
   notice.
5. If it contacts anything outside the computer, add it to [Privacy](Privacy.md).

## Testing

| What | Command |
|---|---|
| Catalogue, `DbBackend`, stdio and proxy | `cargo test -p wwta-mcp --all-features` |
| Lints | `cargo clippy -p wwta-mcp --all-features --all-targets -- -D warnings` |
| Snippets and the Settings section | `pnpm test` (`mcpSnippets.test.ts`, `McpSection.test.tsx`) |
| stdio by hand | Pipe `initialize`, `notifications/initialized` and `tools/list` into `wwta mcp --data-dir <dir>` (the CI smoke step does this on all platforms) |

By hand, with MCP on:

```sh
curl -i -X POST http://127.0.0.1:47821/mcp                                   # 401
curl -i -X POST -H "Origin: https://evil.example" http://127.0.0.1:47821/mcp # 403
curl -i -X POST -H "Host: evil.example" http://127.0.0.1:47821/mcp           # 403
npx @modelcontextprotocol/inspector                                          # both transports
```

The browser build's mock (`pnpm dev`) reports `listening` when MCP is on and treats port 8080 as
taken, so the Settings section's states can be checked without the backend.

## See also

- [Connecting agents](Connecting-agents.md): the user's guide
- [Architecture](Architecture-reference.md): commands, events, the data directory
- [Privacy](Privacy.md): what leaves the computer
