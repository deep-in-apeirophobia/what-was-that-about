# Architecture

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How it works](How-it-works.md).

What Was That About is a [Tauri v2](https://v2.tauri.app/) desktop app: a Rust process that does
the heavy work (decoding, speech recognition, storage, search, AI calls) and a React user
interface that runs inside the operating system's web view. This page is the entry point to the
technical docs. It shows how the pieces fit together and how a recording travels from a file on
disk to a transcript and on to the AI features, then links to the pages that go deeper.

If you are new to the codebase, read this page first, then [Development](Development-reference.md) to get
it building, then whichever deep-dive page matches what you want to change.

## The big picture

```mermaid
flowchart LR
  subgraph Webview["Web view (React 19 + TypeScript, src/)"]
    UI["Views and components"]
    Stores["zustand stores"]
    Api["lib/api.ts"]
  end
  subgraph Native["Rust process (src-tauri)"]
    Cmds["commands.rs, ai.rs, slides.rs<br/>(Tauri commands)"]
    Events["events.rs<br/>(Tauri events)"]
    Worker["worker.rs<br/>(transcriber thread)"]
    State["AppState<br/>(state.rs)"]
    Proto["wwta-doc:// protocol<br/>(docproto.rs)"]
    Media["media_server.rs<br/>(Linux only)"]
    Updater["updater.rs"]
  end
  Core["wwta-core<br/>(audio, ASR, DB, search, LLM, exports)"]
  Update["wwta-update<br/>(manifests, packs, deltas)"]
  Disk[("App data dir<br/>library.sqlite, models, library")]
  OR["OpenRouter<br/>(optional)"]

  UI --> Stores --> Api
  Api -- "invoke" --> Cmds
  Events -- "emit" --> Api
  Cmds --> State
  Cmds --> Worker
  Worker --> Events
  Cmds --> Core
  Worker --> Core
  Core --> Disk
  Core --> OR
  Updater --> Update
  UI -. "iframe" .-> Proto
  UI -. "audio/video over HTTP" .-> Media
```

How to read it:

- The **web view** draws everything you see. Components read and write small
  [zustand](https://github.com/pmndrs/zustand) stores (a minimal state library). Stores never talk
  to Rust directly; they go through the typed wrappers in [`src/lib/api.ts`](../../src/lib/api.ts).
- `api.ts` sends **commands** to Rust with Tauri's `invoke` (a request/response call over Tauri's
  IPC, "inter-process communication") and subscribes to **events** that Rust pushes back.
- On the Rust side, command handlers in [`commands.rs`](../../src-tauri/src/commands.rs),
  [`ai.rs`](../../src-tauri/src/ai.rs) and [`slides.rs`](../../src-tauri/src/slides.rs) do quick work
  themselves and hand long jobs to background tasks: the **transcriber thread** in
  [`worker.rs`](../../src-tauri/src/worker.rs), async tasks for AI calls, a thread per slide scan.
- Almost all real logic lives in the **`wwta-core`** library crate. The `src-tauri` crate is a thin
  shell that wires it to the window, the file system locations and the event bus.
- Generated AI docs load in a sandboxed iframe from a custom `wwta-doc://` URL scheme. On Linux,
  audio and video stream from a small loopback HTTP server (see [Platform notes](#platform-notes)).

## The Rust workspace

The repository is a Cargo workspace ([`Cargo.toml`](../../Cargo.toml)) with four members.

| Crate | Kind | What it does | Notable features |
|---|---|---|---|
| [`crates/wwta-core`](../../crates/wwta-core) | library | Audio decode and resample (Symphonia), Silero VAD and the speech engines (sherpa-onnx, whisper.cpp), the safetensors→GGML converter, the model catalog and downloads, the SQLite library, search, the OpenRouter client, the ACP client for local agents (`acp`), the Ask/Docs agent, exports, slide detection, speaker clustering, Adobe Connect and FLV parsing | `asr` turns on the native engines; `vulkan` / `metal` pick the whisper.cpp GPU backend. Without `asr` it builds and tests with no native engines. |
| [`crates/wwta-cli`](../../crates/wwta-cli) | binary `wwta` | Headless command-line tool on the same engine: `info`, `decode`, `convert`, `transcribe`, `bench`, `install`, `speakers`. CI uses it as a smoke test. | `asr` on by default; Metal on macOS, Vulkan elsewhere |
| [`crates/wwta-update`](../../crates/wwta-update) | library + binary `wwta-release` | Self-update format: release manifests, frontend packs, zstd binary deltas, signatures; the `wwta-release` publisher used by CI | `client` (download and stage, used by the app), `publish` (build releases, used by CI), `codec` (shared) |
| [`crates/wwta-mcp`](../../crates/wwta-mcp) | library | The MCP server agents connect to: the tool catalogue (`WwtaServer`), the `Backend` trait, `DbBackend` (the library read-only, when the app is closed), the stdio entry and its forwarding proxy, the discovery file. See [MCP server](MCP-reference.md). | `http` adds the Streamable HTTP service (only the app turns it on); `test-util` exports a fake backend |
| [`src-tauri`](../../src-tauri) | binary `what-was-that-about` (lib `wwta_app`) | The desktop app: Tauri setup, commands, events, the transcription queue, the `wwta-doc://` protocol, the updater, telemetry | Depends on `wwta-core` with `asr` plus `vulkan` or `metal`, and on `wwta-update` with `client` |

Some build facts worth knowing early (all from the workspace config):

- **Native code is always optimized.** `[profile.dev.package."*"] opt-level = 3` in the root
  `Cargo.toml`, because speech recognition is unusably slow unoptimized.
- **Release builds use per-crate LTO only** (`lto = false`); whole-program LTO made the final link
  take minutes in CI.
- **Linux C++ ABI.** [`.cargo/config.toml`](../../.cargo/config.toml) compiles C++ with
  `-D_GLIBCXX_USE_CXX11_ABI=0` so whisper.cpp matches sherpa-onnx's prebuilt libraries.
- **Windows static CRT.** The same file sets `+crt-static` for MSVC targets, so the app needs no
  Visual C++ redistributable. [`src-tauri/build.rs`](../../src-tauri/build.rs) also delay-loads
  `vulkan-1.dll`, so the app starts on machines without GPU drivers.
- **Pinned toolchain.** [`rust-toolchain.toml`](../../rust-toolchain.toml) pins the Rust version so
  new lints don't break CI unannounced.

## Processes and threads

The app is one operating-system process with one window (label `main`, defined in
[`tauri.conf.json`](../../src-tauri/tauri.conf.json)). The window's web view is the system's own:
WebKitGTK on Linux, WebView2 on Windows, WKWebView on macOS. The web view runs the React app; the
Rust side runs the following threads and tasks. A second window, `browser`, opens on request: the
[sign-in window](Sign-in-window-reference.md), with the app's toolbar and a web view for an
outside site.

| Where it runs | What runs there | Source |
|---|---|---|
| Main thread | Tauri's event loop and the window. Plain synchronous commands (`#[tauri::command] fn …`) also run here, so they must stay quick. | [`lib.rs`](../../src-tauri/src/lib.rs) |
| Async runtime (Tokio, via `tauri::async_runtime`) | `async` commands and `#[tauri::command(async)]` commands, OpenRouter requests, the update checker, the telemetry flusher, the "decode then queue" step after an import | [`commands.rs`](../../src-tauri/src/commands.rs), [`ai.rs`](../../src-tauri/src/ai.rs), [`updater.rs`](../../src-tauri/src/updater.rs), [`telemetry.rs`](../../src-tauri/src/telemetry.rs) |
| Blocking pool (`spawn_blocking`) | CPU-bound work started from async code: decoding a fresh import (at most two at once, see `decode_slots`), copying files, export rendering | [`commands.rs`](../../src-tauri/src/commands.rs) |
| `transcriber` thread | The job queue: one transcription or speaker detection at a time | [`worker.rs`](../../src-tauri/src/worker.rs) |
| One thread per slide scan | Finding slides in a video with ffmpeg | [`slides.rs`](../../src-tauri/src/slides.rs) |
| `media-server` and `media-conn` threads (Linux only) | Loopback HTTP server that streams media to the player | [`media_server.rs`](../../src-tauri/src/media_server.rs) |
| MCP listener task (only with **Let agents on this computer connect** on) | Accepts connections on `127.0.0.1:<port>`, checks them, and serves MCP over HTTP; tool calls run on the async runtime and call the same command functions as the UI | [`mcp/`](../../src-tauri/src/mcp) |
| A one-off thread at startup | Detects the GPU and records the "app opened" analytics event | `telemetry_app_opened` in [`lib.rs`](../../src-tauri/src/lib.rs) |
| A **child process** per local agent configuration | With **Local agent** selected: the coding agent (for example `claude-agent-acp` or `codex-acp`, which start their own CLI), started on the first AI request and stopped after 5 minutes idle, on a settings change and on exit. **Test** in Settings starts one more, stopped when the test ends. On Windows it is in a job object that kills it with the app; on Unix it runs in its own process group, and on Linux it also gets SIGTERM when the app dies. | `acp::process`, `acp::client` in [`wwta-core`](../../crates/wwta-core/src/acp), held in `AppState.agent` |
| A **child process of the agent** per Ask or Docs turn | The tool relay: the agent starts the app's own executable with `--wwta-tool-relay <port>` as an MCP server. It only copies bytes between its stdin/stdout and the app's loopback tool bridge. | `acp::relay`, the early-exit block in [`lib.rs`](../../src-tauri/src/lib.rs); see [Local agents](Local-agents-reference.md) |
| A short-lived **child process** | GPU probe: the app re-runs its own executable with `--wwta-probe-gpus`. Listing GPUs loads the graphics drivers (often hundreds of MB) for the life of the process, so this happens in a child that exits right away. | `gpu_probe_main` / `probe_gpus_in_child` in [`sysinfo.rs`](../../src-tauri/src/sysinfo.rs) |

Shared data is protected with ordinary `Mutex` / `RwLock` locks in `AppState` (next section). The
database is a single `Mutex<Db>`: lock it, do the query, drop the guard. Don't hold it across an
`await` or a long computation.

## Startup

`main.rs` calls `wwta_app::run()` in [`lib.rs`](../../src-tauri/src/lib.rs). In order, it:

1. Exits early if this process is the GPU probe child or the local agent's tool relay
   (`--wwta-tool-relay`; see above), or if it was started with
   `--mcp` by an MCP client: then it serves MCP on stdin/stdout without a window, the updater,
   logging plugin or Sentry, and exits when stdin closes (see [MCP server](MCP-reference.md)).
2. On Linux, sets `WEBKIT_DISABLE_MEMORY_PRESSURE_MONITOR=1` unless the user set it, because
   WebKitGTK's memory poller is most of what the app costs while idle.
3. Runs `updater::early`, which may hand over to a newer downloaded executable before anything
   else happens (see [Updates and releases](Updates-and-releases-reference.md)).
4. Reads the telemetry switches and starts Sentry crash reporting (see [Telemetry](Telemetry-reference.md)).
5. On Linux, runs `linux_dpi::ensure_font_dpi` before any web view exists (see
   [Platform notes](#platform-notes)).
6. Wraps the compiled-in UI assets with `updater::wrap_assets`, so a downloaded UI can be served
   over them.
7. Builds Tauri with the log, dialog and opener plugins, allows microphone access (used only for
   Ask voice messages), and registers the `wwta-doc` URI scheme.
8. In `setup`: creates the data directory layout (`Paths::new`), opens `library.sqlite`, resets
   recordings that were mid-transcription when the app last closed (`reset_interrupted`), allows
   every recording's files in the asset scope, loads `settings.json`, starts analytics, creates
   the worker channel and puts `AppState` into Tauri's managed state.
9. Starts background work: the transcriber thread (`worker::spawn`), the attachment sweep
   (`attachments::sweep` deletes Ask attachment files no message refers to), the update checks
   (`updater::spawn_checks`) and, when it is turned on, the MCP listener (`mcp::start`).
10. Registers every command in `tauri::generate_handler![…]` and runs the app.

Debug builds also read two environment variables for headless end-to-end runs:
`WWTA_E2E_IMPORT` (files to import on startup) and `WWTA_E2E_EVAL_FIFO` (a FIFO; text written
to it is evaluated as JavaScript in the main web view, or in the web view named on a first line
`@<label>`).

## AppState

`AppState` ([`state.rs`](../../src-tauri/src/state.rs)) is the one object every command can reach,
through `State<'_, AppState>` or `app.state::<AppState>()`.

| Field | Type | Purpose |
|---|---|---|
| `paths` | `Paths` | Locations in the data directory (see [Data directory](#data-directory)) |
| `db` | `Mutex<Db>` | The SQLite library (`wwta_core::db::Db`) |
| `settings` | `RwLock<Settings>` | Current settings; `state.settings()` returns a clone |
| `worker` | `Worker` | The transcription queue: a sender, the queued ids and the running job with its cancel flag |
| `engine` | `Mutex<CachedEngine>` | The loaded speech engine, kept between jobs. The worker holds the lock for a whole job; voice-message transcription for Ask uses it too. |
| `decode_slots` | `Slots` | A small counting semaphore: at most 2 imports decode at once |
| `model_jobs` | `Mutex<HashMap<String, Arc<AtomicBool>>>` | Running model installs: model id → cancel flag |
| `model_status` | `Mutex<HashMap<…>>` | Temporary model status (downloading, converting, error) that overrides what is on disk |
| `llm_jobs` | `Mutex<HashMap<String, Arc<AtomicBool>>>` | Running AI requests: request id → cancel flag (`cancel_llm` sets it) |
| `slide_jobs` | `Mutex<HashMap<String, Arc<AtomicBool>>>` | Running slide scans: recording id → cancel flag |
| `analytics` | `Arc<Analytics>` | Usage statistics client; a no-op when off or not compiled in |
| `llm_models` | `tokio::sync::Mutex<Option<Vec<LlmModelInfo>>>` | Cached OpenRouter model list |
| `agent` | `Mutex<AgentSlot>` | The local agent client for the saved settings. `agent_client()` returns it while its `AgentConfig` equals the one the settings give, else replaces it and shuts the old one down; `save_settings` drops it when `aiProvider` or `agent` changes (or the effort, with a local agent); `shutdown_agent()` stops it on exit |

Cancellation follows one pattern everywhere: a job gets an `Arc<AtomicBool>`, the cancel command
sets it, and the long-running code checks it between steps and stops with an error that reads
`"cancelled"`.

The updater keeps its own managed state (`updater::Updater`), separate from `AppState`.

## IPC: commands and events

### Commands

A command is a Rust function marked `#[tauri::command]` and listed in `generate_handler!` in
[`lib.rs`](../../src-tauri/src/lib.rs). The UI calls it through `api.ts`:

```ts
// src/lib/api.ts
transcribe: (id: string, modelId: string | null) => invoke<void>("transcribe", { id, modelId }),
```

```rust
// src-tauri/src/commands.rs
#[tauri::command]
pub fn transcribe(app: AppHandle, id: String, model_id: Option<String>, language: Option<String>) -> CmdResult<()>
```

Conventions:

- **Names and shapes mirror each other.** The Rust file header says so: "Names and argument
  shapes mirror `src/lib/api.ts`." Tauri maps camelCase argument names from JavaScript
  (`modelId`) to snake_case in Rust (`model_id`). Shared types are `serde` structs in
  [`wwta-core/src/types.rs`](../../crates/wwta-core/src/types.rs) with
  `#[serde(rename_all = "camelCase")]`, mirrored by hand in
  [`src/lib/types.ts`](../../src/lib/types.ts).
- **Errors are strings.** Commands return `CmdResult<T> = Result<T, String>`; the UI shows the
  message.
- **Big binary payloads skip JSON.** `submit_decoded_audio` and `add_chat_attachment` take a raw
  request body (`tauri::ipc::Request`) with metadata in headers such as `x-recording-id` and
  `x-sample-rate`.
- **Long work returns early.** Commands such as `transcribe`, `install_model`, `scan_slides` and
  `detect_speakers` only queue the job; progress arrives as events. AI commands (`analyze`, `ask`,
  `generate_doc`) stay pending until done but stream progress on `llm://stream`, keyed by a
  `requestId` the UI chooses.

The commands, grouped the way `api.ts` groups them:

| Area | Commands | Implemented in |
|---|---|---|
| System and settings | `get_system_info`, `get_hardware_report`, `send_hardware_profile`, `get_settings`, `save_settings`, `track_ui` | `commands.rs` |
| Updates | `get_update_status`, `check_for_updates`, `apply_update`, `mark_update_healthy` | `commands.rs` → `updater.rs` |
| Speech models | `list_models`, `install_model`, `cancel_model_install`, `import_model_files`, `delete_model` | `commands.rs` |
| Library and playback | `list_recordings`, `get_recording`, `import_files`, `import_link`, `import_url`, `submit_decoded_audio`, `rename_recording`, `delete_recording`, `transcribe`, `cancel_transcription`, `update_segment_text`, `get_waveform`, `media_url`, `prepare_playback_wav` | `commands.rs` |
| Export | `export_transcript`, `preview_export`, `pdf_unsupported` | `commands.rs` |
| Notes and tasks | `add_note`, `update_note`, `delete_note`, `list_all_notes`, `list_tasks`, `add_action_items`, `create_task`, `update_task`, `set_task_done`, `delete_task`, `restore_task` | `commands.rs` |
| Search and topics | `search`, `related_segments`, `list_tags`, `segments_for_tag` | `commands.rs` |
| Local agents | `detect_agents`, `probe_agent`, `authenticate_agent` | `commands.rs` → `wwta_core::acp` |
| AI | `list_llm_models`, `test_api_key`, `analyze`, `fix_transcript`, `revert_transcript_fixes`, `index_embeddings`, `ask`, `list_chat_threads`, `list_chat_messages`, `rename_chat_thread`, `delete_chat_thread`, `add_chat_attachment_file`, `add_chat_attachment`, `discard_chat_attachment`, `generate_doc`, `revise_doc`, `delete_doc`, `cancel_llm` | `commands.rs` → `ai.rs`, `attachments.rs` |
| Speakers | `detect_speakers`, `cancel_speakers`, `set_speaker_count`, `merge_speakers`, `split_speaker`, `set_segment_speaker`, `rename_speaker`, `name_speakers`, `clear_speakers`, `list_speaker_profiles`, `rename_speaker_profile`, `delete_speaker_profile` | `commands.rs` |
| Moodle | `moodle_check_site`, `moodle_add_site`, `moodle_list_sites`, `moodle_remove_site`, `moodle_list_courses`, `moodle_list_recordings`, `moodle_import` | `moodle.rs` (see [Moodle](Moodle-reference.md)) |
| MCP server | `mcp_status`, `mcp_regenerate_token` (turning it on and off is `save_settings` with `mcp.enabled`) | `mcp/` |
| Slides | `slides_tool_status`, `set_ffmpeg_path`, `get_slides`, `slide_preview_frame`, `scan_slides`, `cancel_slide_scan`, `add_slide_at`, `set_slide_hidden`, `delete_slide`, `export_slides`, `relink_source` | `slides.rs` |
| Sign-in window | `browser_open` (main window); `browser_state`, `browser_navigate`, `browser_go`, `browser_set_bar`, `browser_clear`, `browser_import` (its toolbar only) | `browser.rs`, see [Sign-in window](Sign-in-window-reference.md) |

To add a command: write the function, add it to `generate_handler!`, add a wrapper to `api` in
`api.ts`, and add a handler with the same name to the browser mock in
[`src/lib/mock.ts`](../../src/lib/mock.ts) (otherwise `pnpm dev` throws
`mock: no handler for …`). See [Frontend](Frontend-reference.md#the-api-layer-and-the-browser-mock).

### Events

Events are one-way messages from Rust to the UI, sent with `app.emit(name, payload)`. Their names
are constants in [`events.rs`](../../src-tauri/src/events.rs) (plus `update://status` in
[`updater.rs`](../../src-tauri/src/updater.rs)) and are mirrored in the `EVENTS` object in
[`api.ts`](../../src/lib/api.ts). The hook `useBackendEvents` in
[`src/hooks/useAppEffects.ts`](../../src/hooks/useAppEffects.ts) subscribes once, when the app
mounts, and routes each event to a store.

| Event | Rust constant | Payload | Sent when | Handled by (UI) |
|---|---|---|---|---|
| `model://progress` | `MODEL_PROGRESS` | `ModelProgress`: model id, stage, file, done/total bytes, message | A model downloads, verifies, converts, finishes or fails | `useModels.applyProgress` |
| `model://replaced` | `MODEL_REPLACED` | `ModelReplaced`: old and new model names, freed bytes | An old model was deleted after its replacement transcribed a recording | `useModels.applyReplaced` |
| `transcription://progress` | `TRANSCRIPTION_PROGRESS` | `TranscriptionProgress`: recording id, stage (`queued`, `decoding`, `loadingModel`, `transcribing`, `saving`, `done`, `error`, `cancelled`), progress 0–1, message, `newSegments` | Every step of decoding and transcription. While transcribing, `newSegments` carries freshly recognized sentences so the transcript fills in live. | `useLibrary.applyProgress`, `useRecording.appendSegments` |
| `speakers://progress` | `SPEAKER_PROGRESS` | `SpeakerProgress`: recording id, stage, progress, message | Speaker detection steps | `useLibrary.applySpeakerProgress`; reloads the open recording when done |
| `transcript://fix-progress` | `TRANSCRIPT_FIX` | `FixProgress`: recording id, batches done/total, the segments this batch changed | Each batch of an AI transcript fix | `useLibrary.applyFixProgress`, `useRecording.updateSegments` |
| `llm://stream` | `LLM_STREAM` | `LlmStreamEvent`: request id, text `delta`, `done`, `error`, optional `status` line, `reset` flag | Streaming AI output and agent status for Ask and Docs | `useStreams.apply` |
| `library://recording-updated` | `RECORDING_UPDATED` | The full `Recording` row | Any change to a recording row: status, duration, title, segment count, analysis | `useLibrary.upsert`, `useRecording.applyRecording`; shows a "Transcript ready" toast |
| `library://recording-deleted` | `RECORDING_DELETED` | The recording id (string) | `delete_recording` finished | `useLibrary.remove`; leaves the recording page if it was open |
| `slides://progress` | `SLIDES_PROGRESS` | `SlideProgress`: recording id, stage (`running`, `done`, `error`, `cancelled`), fraction, message, slide count | A slide scan advances or ends | `useSlides.applyProgress` |
| `tasks://changed` | `TASKS_CHANGED` | none | Action items were added to the Tasks list outside a task command (after an automatic analysis) | `useTasks.load` |
| `update://status` | `updater::STATUS_EVENT` | `UpdateStatus` | The updater's state changes | `useUpdates.apply` |
| `browser://state` | `browser::STATE_EVENT` | `BrowserView`: address, title, loading flag, found items with their import state | The sign-in window's page or list changes. Sent to its toolbar only (`emit_to`). | `BrowserBar` in `src/browser/` |
| `library://recording-changed` | `mcp::app_backend::RECORDING_CHANGED` | The recording id (string) | An agent changed a recording's notes, transcript, speakers or docs through MCP (changes the UI hears about otherwise send their own events) | `useRecording.reload` when that recording is open; `NotesView` reloads |
| `mcp://status` | `MCP_STATUS` | `McpStatus`: state (`off`, `listening`, `portInUse`, `error`), message, URL, the executable stdio clients start, requests in the last minute | The MCP listener starts, stops or fails, or its settings change | `useMcp.apply` |

The helper `events::recording_updated(app, db, id)` reloads the row and emits
`library://recording-updated`. Call it after any change to a recording, so every open view stays
in sync without polling.

## How a recording flows

This is the core path of the app: a file goes in, a transcript comes out, and the AI features work
from the transcript.

```mermaid
sequenceDiagram
  autonumber
  actor User
  participant UI as React UI
  participant Cmd as commands.rs
  participant Pool as Blocking pool
  participant W as Transcriber thread
  participant Core as wwta-core
  participant DB as library.sqlite

  User->>UI: Drop a file on the window
  UI->>Cmd: invoke import_files(paths)
  Cmd->>DB: insert_recording (status new)
  Cmd-->>UI: new Recording rows
  Cmd->>Pool: prepare_and_queue
  Pool->>Core: decode_to_16k_mono
  Pool->>Pool: write pcm16k.wav and peaks.u8
  Pool-->>UI: library://recording-updated (duration)
  Pool->>W: Worker.enqueue(job) if a model is installed
  W-->>UI: transcription://progress (loadingModel)
  W->>Core: asr::transcribe (VAD, engine)
  loop each finished chunk
    Core-->>W: new segments
    W-->>UI: transcription://progress (newSegments)
    UI->>UI: append sentences to the open transcript
  end
  W->>DB: replace_segments
  W-->>UI: library://recording-updated (status ready)
  UI->>Cmd: invoke get_recording(id)
  Cmd-->>UI: RecordingDetail (segments, notes, analysis...)
```

Step by step:

1. **Import.** The UI calls `import_files` with absolute paths (from drag and drop or the file
   picker). For each file the command creates a recording id (a UUID), a folder
   `library/<id>/`, and a row with status `new`. With the **copy into library** setting on, the
   file is copied to `library/<id>/source.<ext>`; otherwise the original path is used. Adobe
   Connect archives and FLV files are "containers": they play from the decoded WAV instead. The
   files are added to Tauri's asset scope so the web view may load them. `import_url`
   ([`remote_import.rs`](../../src-tauri/src/remote_import.rs)) does the same for a link (a media
   file, an Adobe Connect or a [BigBlueButton](BigBlueButton-reference.md) recording),
   downloading it in the background first. At most three link downloads run at once; the rest
   show "Waiting for other downloads…". Deleting a recording cancels its download, and the
   download task removes what it wrote.
2. **Decode.** `prepare_and_queue` runs `worker::prepare_audio` on the blocking pool (at most two
   at once). It decodes the file to 16 kHz mono with `wwta_core::audio::decode_to_16k_mono`,
   writes `pcm16k.wav` (the cached audio every later step reuses) and `peaks.u8` (waveform peaks,
   50 per second, one byte each), and stores the duration.
3. **Fallback decode in the web view.** If the native decoder can't read the format, the status
   becomes `needsDecode`. The UI then decodes the file with the browser's Web Audio API
   ([`src/lib/audio.ts`](../../src/lib/audio.ts)), downmixes and resamples it to 16 kHz, and sends
   the raw float samples back with `submit_decoded_audio`.
4. **Queue.** If a speech model for the transcription language is installed, the recording is
   queued (status `queued`). Otherwise it stays `new` until the user picks a model and presses
   Transcribe, which calls `transcribe`.
5. **Transcribe.** The transcriber thread takes the job, sets the status to `transcribing`, loads
   (or reuses) the speech engine and runs `wwta_core::asr::transcribe`: voice activity detection
   splits the audio into speech regions, the engine recognizes each one, and text clean-up runs.
   Finished sentences stream to the UI as they come. See
   [Transcription pipeline](Transcription-pipeline-reference.md).
6. **Save.** The segments replace any earlier transcript in one call (`replace_segments`) and the
   status becomes `ready`. The UI reloads the recording with `get_recording`.
7. **After the transcript.** If speaker detection is on and a speaker model is installed, it runs
   in the same job (see [Speakers](Speakers-reference.md)). If **auto analyze** is on and an OpenRouter key
   is set, `ai::analyze` starts on the async runtime.

The status of a recording (`RecordingStatus` in
[`types.rs`](../../crates/wwta-core/src/types.rs)) moves like this:

```mermaid
stateDiagram-v2
  [*] --> new: import_files
  new --> needsDecode: native decoder can't read it
  needsDecode --> new: submit_decoded_audio
  new --> queued: model installed, or Transcribe pressed
  queued --> transcribing: worker picks the job
  new --> error: decoding failed
  queued --> new: cancelled while queued
  transcribing --> ready: segments saved
  transcribing --> error: failure
  transcribing --> new: cancelled, no earlier transcript
  transcribing --> ready: cancelled, earlier transcript kept
  ready --> queued: transcribe again
  error --> queued: transcribe again
```

A cancelled or interrupted job never leaves a half-written transcript: segments are only replaced
at the end. On startup, `remote_import::mark_interrupted_downloads` first turns recordings whose
link download didn't finish (source file missing from their folder) into `error`, removing
partial `.part` files. Then `Db::reset_interrupted` sets recordings left `queued` or `transcribing`
back to `ready` (if they have segments) or `new`.

### From transcript to AI

All AI features read the stored segments from the database and talk to OpenRouter, or to a
local agent over ACP, through [`ai.rs`](../../src-tauri/src/ai.rs) and the `llm`, `context`,
`agent` and `acp` modules of `wwta-core` (see [Local agents](Local-agents-reference.md)).

- **Analyze** (`analyze` command → `ai::analyze`): fits the transcript into the model's context
  (condensing it section by section when it's too long), asks for one JSON answer, and saves the
  analysis: summary, chapters, tags, action items, and AI speaker names. It may also add action
  items to the Tasks list (then emits `tasks://changed`) and finishes with
  `library://recording-updated`. When the user presses Analyze on a transcript with no AI fixes
  yet, the UI runs **Fix transcript** first (`analyzeRecording` in
  [`actions.ts`](../../src/components/recording/actions.ts)).
- **Fix transcript** (`fix_transcript`): corrects batches of segments and reports each batch on
  `transcript://fix-progress`. Re-queueing a transcription cancels a running fix.
- **Ask and Docs** (`ask`, `generate_doc`, `revise_doc`): a tool-using agent that looks things up
  instead of receiving whole transcripts, streaming on `llm://stream`.

Details are in [AI and agent](AI-and-agent-reference.md) and [Docs sandbox](Docs-sandbox-reference.md).

## The background worker

[`worker.rs`](../../src-tauri/src/worker.rs) runs one job at a time, because speech recognition
saturates the CPU or GPU on its own.

- **Queue.** `Worker::enqueue` sends a `Msg::Job` over an `mpsc` channel and records the
  recording id in `queue`. Queuing a recording that is already queued does nothing. A `Job` has a
  kind (`Transcribe` or `Speakers`), and optional model and language. When those are empty, the
  job uses the defaults **at the moment it starts**, so changing the default model applies to jobs
  already waiting.
- **Cancel.** `Worker::cancel` removes a queued id, or sets the running job's cancel flag.
- **Engine cache.** Loading a large model takes seconds, so the loaded engine stays in
  `AppState.engine` between jobs. It is reloaded only when its key changes (model, file, GPU use,
  word timing option, threads, and for language-bound models the language) or when the default
  model or language changed (`defaults_changed` bumps a counter).
- **Idle unload.** A loaded model holds hundreds of MB to a few GB. While nothing uses it, the
  thread waits on the channel with a timeout and frees the engine after `UNLOAD_IDLE` (60 seconds)
  of idleness. Ask voice messages use the same engine and send `Msg::EngineUsed` to restart the
  clock.
- **Memory.** After each job (and after unloading) the worker calls
  `sysinfo::release_free_memory`, which on Linux with glibc runs `malloc_trim(0)` to give freed
  pages back to the system.
- **Measured speed.** After a recording longer than a minute, the measured speed of the model on
  this machine is saved (`sysinfo::record_speed`) and replaces the estimate in the model list (see
  [Models and hardware](Models-and-hardware-reference.md)).

## Data directory

Everything the app stores lives in Tauri's app data directory for the identifier
`com.whatwasthatabout.desktop` (on Linux `~/.local/share/com.whatwasthatabout.desktop`). The
**Models** page shows the exact path (`SystemInfo.dataDir`). `Paths::new` in
[`state.rs`](../../src-tauri/src/state.rs) creates the folders.

```text
<app data dir>/
  library.sqlite            the library: recordings, segments, notes, tasks, analyses, chats, docs,
                            embeddings, speakers, slides (wwta-core/src/db.rs)
  settings.json             Settings, written atomically (temp file + rename), mode 0600 on Unix.
                            Holds the OpenRouter key and the local agent's extra environment
                            variables
  moodle-sites.json         Connected Moodle sites with their tokens, mode 0600 on Unix
  models/<model-id>/        one folder per installed speech or speaker model
    installed.json          manifest: which files make up the installed model
  library/<recording-id>/   one folder per recording
    source.<ext>            copy of the original file (only with "copy into library")
    source.zip              Adobe Connect archive downloaded from a link
    deskshare.<ext>         BigBlueButton screen share downloaded with the recording (slide scans read it)
    pcm16k.wav              decoded 16 kHz mono audio (transcription, playback fallback)
    peaks.u8                waveform peaks, 50 per second, one byte each
    slides/                 slide images, preview frames, scan scratch files
  attachments/              images and voice clips attached to Ask messages
  agent-workdir/            empty working folder for the local agent (its project-scoped
                            files land here)
  vad/silero_vad.onnx       the bundled Silero VAD model, written out on startup
  hardware.json             cached hardware report (CPU benchmark)
  speeds.json               measured model speeds on this machine
  hardware-profile.json     marks that the hardware profile was sent (once per version)
  telemetry.json            random install id for usage statistics
  telemetry-queue.jsonl     usage events waiting to be sent
  browser-profile/          the sign-in window's cookies and site storage (Linux; on Windows it is
                            in the local app data folder; macOS 14+ uses a separate data store)
  mcp-endpoint.json         while the MCP listener runs: its port, the app's pid and version (no
                            token), so `--mcp` processes can forward to it; mode 0600 on Unix
```

Two more locations are separate from the data directory:

- **Updates** go to `<local data dir>/com.whatwasthatabout.desktop/updates/` (`frontend/`,
  `native/`, `downloads/`); see [Updates and releases](Updates-and-releases-reference.md).
- **Logs** go to the platform's log directory (paths are listed in the README's
  Troubleshooting section), written by `tauri-plugin-log` at `Info` level (`whisper_rs` at
  `Warn`).

The SQLite schema is described in [Data and search](Data-and-search-reference.md).

## Security boundaries

- **Content Security Policy** (CSP, the browser's list of what a page may load) for the main
  window is set in [`tauri.conf.json`](../../src-tauri/tauri.conf.json): scripts only from the
  app itself, media and images from `asset:`, frames only from `wwta-doc:`. The Linux override
  [`tauri.linux.conf.json`](../../src-tauri/tauri.linux.conf.json) additionally allows media from
  `http://127.0.0.1:*` for the media server.
- **Asset scope.** The web view may only load files under `$APPDATA/library/**` and
  `$APPDATA/attachments/**`, plus files the app allows one by one (`allow_asset` on import, and
  at startup for every recording).
- **Generated docs** are untrusted HTML. They are served by
  [`docproto.rs`](../../src-tauri/src/docproto.rs) from their own `wwta-doc://` origin with a CSP
  that blocks all network access, in an iframe with `sandbox="allow-scripts"`. They reach the
  transcript and player only through a small `window.WWTA` bridge. See
  [Docs sandbox](Docs-sandbox-reference.md). The protocol answers only the `main` web view.
- **The sign-in window's site view** shows outside web pages. No capability names it, and
  `guard_commands` in [`lib.rs`](../../src-tauri/src/lib.rs) refuses every command it sends. It
  may load only web pages, never the app's own URLs, and the app's pages don't render inside a
  frame. Results come back only when the app asks. See the threat model in
  [Sign-in window](Sign-in-window-reference.md#threat-model).
- **MCP server.** Off by default. When on, it listens on IPv4 loopback only and checks every
  request's path, `Host` and `Origin` (against DNS rebinding) and a bearer token from
  `settings.json` before rmcp sees it. Tools can't read settings, keys, the token or the library's
  file paths, and write and AI tools can be switched off. See
  [MCP server](MCP-reference.md#security).
- **Local agents.** The agent process runs as the user. The app advertises no file or terminal
  capabilities to it, refuses every permission request that is not for its own tools, and
  exposes those tools only through a loopback server per Ask or Docs turn that serves one
  connection at a time and only after it sends that turn's random token. See
  [Local agents](Local-agents-reference.md#permission-policy).
- **Capabilities.** [`capabilities/default.json`](../../src-tauri/capabilities/default.json) grants
  the main window the core, dialog, opener, log and sentry plugin permissions.
  [`capabilities/browser.json`](../../src-tauri/capabilities/browser.json) lets the sign-in
  window's toolbar (web view `browser-ui`) listen for events, and nothing else.

## Platform notes

- **Linux media playback.** WebKitGTK can't play `<audio>`/`<video>` from Tauri's `asset://`
  scheme. [`media_server.rs`](../../src-tauri/src/media_server.rs) serves recordings over HTTP on
  `127.0.0.1` with a random port. Each file gets a random token, issued only for files the asset
  scope allows, and tied to that exact version of the file. The player asks for a URL with the
  `media_url` command and reads with range requests, so only what plays is loaded. See
  [Frontend](Frontend-reference.md#playback-and-the-media-element).
- **Linux font DPI.** When GDK can't learn the desktop's DPI it reports -1, and WebKitGTK turns
  that into a negative zoom that collapses the layout.
  [`linux_dpi.rs`](../../src-tauri/src/linux_dpi.rs) sets a DPI (GTK's own `gtk-xft-dpi`, or 96)
  before the first web view exists.
- **Linux web view tweaks.** At setup the app turns on media streams (needed for recording voice
  messages) and sets WebKit's cache model to `DocumentViewer`, the smallest one.
- **Windows.** Static CRT and a delay-loaded `vulkan-1.dll` (see [The Rust workspace](#the-rust-workspace)).
  The NSIS installer is per-user (`installMode: currentUser`), which lets the updater replace the
  executable in place.
- **macOS.** whisper.cpp uses Metal; `build.rs` links `libclang_rt.osx.a` for the `@available`
  checks in whisper.cpp's Metal backend.

## Where to look in the code

| File | What's there |
|---|---|
| [`src-tauri/src/lib.rs`](../../src-tauri/src/lib.rs) | Startup, plugins, `AppState` creation, the full command list |
| [`src-tauri/src/state.rs`](../../src-tauri/src/state.rs) | `AppState`, `Paths`, `Slots`, settings load/save |
| [`src-tauri/src/commands.rs`](../../src-tauri/src/commands.rs) | Most commands: import, transcribe, playback, export, notes, tasks, search, speakers |
| [`src-tauri/src/events.rs`](../../src-tauri/src/events.rs) | Event names and `recording_updated` |
| [`src-tauri/src/worker.rs`](../../src-tauri/src/worker.rs) | Transcription queue, engine cache, `prepare_audio`, speaker detection job |
| [`src-tauri/src/ai.rs`](../../src-tauri/src/ai.rs) | Analyze, fix, embeddings, Ask agent, docs |
| [`src-tauri/src/slides.rs`](../../src-tauri/src/slides.rs) | Slide commands and scans |
| [`src-tauri/src/docproto.rs`](../../src-tauri/src/docproto.rs) | `wwta-doc://` protocol, doc CSP, `window.WWTA` bridge |
| [`src-tauri/src/browser.rs`](../../src-tauri/src/browser.rs) | The sign-in window: layout, reading the page, cookies, imports |
| [`src-tauri/src/media_server.rs`](../../src-tauri/src/media_server.rs) | Linux loopback media server |
| [`src-tauri/src/linux_dpi.rs`](../../src-tauri/src/linux_dpi.rs) | WebKitGTK font-DPI guard |
| [`src-tauri/src/sysinfo.rs`](../../src-tauri/src/sysinfo.rs) | GPU probe child process, memory, measured speeds |
| [`src-tauri/src/updater.rs`](../../src-tauri/src/updater.rs) | Self-update, asset overlay, `update://status` |
| [`src-tauri/src/moodle.rs`](../../src-tauri/src/moodle.rs) | Moodle connector commands and the sites file |
| [`src-tauri/src/telemetry.rs`](../../src-tauri/src/telemetry.rs) | PostHog analytics and Sentry |
| [`src-tauri/src/mcp/`](../../src-tauri/src/mcp) | The MCP listener, its guard, `AppBackend`, the job tracker, `mcp_status` |
| [`crates/wwta-mcp/src/lib.rs`](../../crates/wwta-mcp/src/lib.rs) | The MCP catalogue, backends and stdio entry |
| [`src-tauri/tauri.conf.json`](../../src-tauri/tauri.conf.json) | Window, CSP, asset scope, bundle targets |
| [`crates/wwta-core/src/lib.rs`](../../crates/wwta-core/src/lib.rs) | The core library's module list |
| [`crates/wwta-core/src/types.rs`](../../crates/wwta-core/src/types.rs) | Types shared with the UI (`Recording`, `Segment`, progress payloads, `Settings`) |
| [`src/lib/api.ts`](../../src/lib/api.ts) | The UI side of every command and event |
| [`src/hooks/useAppEffects.ts`](../../src/hooks/useAppEffects.ts) | Event subscriptions and initial load |

## See also

- [Frontend](Frontend-reference.md): the React side of the commands and events
- [Transcription pipeline](Transcription-pipeline-reference.md): what happens inside `asr::transcribe`
- [Data and search](Data-and-search-reference.md): the SQLite schema and search
- [Development](Development-reference.md): building, running and testing
