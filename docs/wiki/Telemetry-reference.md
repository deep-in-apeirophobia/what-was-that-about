# Telemetry

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [Privacy](Privacy.md).

Official builds send **anonymous usage statistics** to PostHog and **crash reports** to Sentry.
This page explains how both work inside the app, what exactly is sent, how private data is kept
out, and how the opt-outs work. Read it before adding a new event, so the privacy promise in the
README stays true.

## The big picture

Both systems live on the Rust side, in
[`src-tauri/src/telemetry.rs`](../../src-tauri/src/telemetry.rs). The React UI has no analytics
SDK of its own: it can only ask the backend to record a few allow-listed events.

| | Usage statistics | Crash reports |
|---|---|---|
| Service | PostHog | Sentry |
| Code | `Analytics` struct in `telemetry.rs` | `init_sentry`, `scrub_event`, `report_error` in `telemetry.rs`, the `sentry` crate and `tauri-plugin-sentry` |
| Compiled in when | `POSTHOG_KEY` is set at build time (`POSTHOG_HOST` optional, default `https://us.i.posthog.com`) | `SENTRY_DSN` is set at build time |
| Setting | `Settings.analytics_enabled` (default on) | `Settings.crash_reports_enabled` (default on) |
| Turning it off | Takes effect at once and deletes the unsent queue | Stops new reports at once (one already queued for sending can still go out); turning it on takes effect after a restart |

The keys are read with `option_env!` when the app is compiled. CI passes them from repository
variables and secrets; for a local build you can put them in a `.env` file (see `.env.example`
and `forward_dotenv` in [`build.rs`](../../src-tauri/build.rs)). A build without them contains
no telemetry at all: `Analytics::capture` does nothing without a key, and Sentry is never
initialized without a DSN.

```mermaid
flowchart LR
    subgraph Rust["Rust backend (src-tauri)"]
        CMDS["commands, worker, ai, slides, updater"] -->|"capture(event, props)"| AN["Analytics"]
        TRACK["track_ui (allow-list)"] --> AN
        AN --> Q["telemetry-queue.jsonl"]
        Q -->|"every 60 s, up to 500 events"| PH["PostHog /batch/"]
        PANIC["panics, minidumps, report_error"] --> SCRUB["scrub_event"]
        SCRUB --> TR["ScrubbingTransport"]
        TR --> SE["Sentry"]
    end
    UI["React UI"] -->|"api.trackUi"| TRACK
```

Commands, the transcription worker, the AI code, slides and the updater call
`state.analytics.capture(...)`. The UI can only call the `track_ui` command, which checks the
event name against an allow-list. Events are written to a queue file and sent in batches. Crashes
and reported errors go through a scrubbing step before they reach Sentry.

## Startup order and the opt-outs

Crash reporting must start before almost anything else, so it can catch early crashes. That
happens before Tauri is built, when Tauri's path helpers aren't available yet. So `run()` in
[`lib.rs`](../../src-tauri/src/lib.rs) reads the two switches straight from `settings.json` with
`telemetry::early_settings` (a missing file or value counts as on).

```mermaid
sequenceDiagram
    participant Main as run() in lib.rs
    participant Upd as updater early
    participant Tel as telemetry
    participant Tauri as Tauri setup
    Main->>Upd: early() (may hand over to a new executable)
    Main->>Tel: early_settings() reads settings.json
    Main->>Tel: init_sentry(crash_reports_on)
    Note over Tel: only with a DSN and the switch on
    Main->>Tauri: build app, register Sentry plugin
    Tauri->>Tel: Analytics::new(data dir, analytics on)
    Tauri->>Tel: set_build() (a newer downloaded UI counts)
    Tauri->>Tel: spawn_flusher()
    Tauri->>Tel: "app opened" event (background thread)
```

1. The self-updater runs first, because it may replace the process (see
   [Updates and releases](Updates-and-releases-reference.md)).
2. `early_settings` reads `analyticsEnabled` and `crashReportsEnabled`.
3. `init_sentry` starts Sentry only if a DSN was compiled in and crash reports are on.
4. In Tauri's `setup`, `Analytics::new` loads or creates the install id and the queue. Analytics
   is active only if both the saved setting and the early read say yes.
5. `spawn_flusher` starts the sending loop, and `telemetry_app_opened` records `app opened` from a
   background thread.

When the user changes the switches later, `save_settings` in
[`commands.rs`](../../src-tauri/src/commands.rs) calls `analytics.set_enabled` and
`telemetry::set_crash_reports`. Turning statistics off clears the in-memory queue and deletes the
queue file. Turning crash reports off makes `scrub_event` drop every event, `ScrubbingTransport` hand nothing more to
Sentry's HTTP transport, and `report_error` send nothing. A report captured just before, still
waiting in that transport's queue, can still go out. Sentry itself stays initialized until the next launch, which is why turning crash reports
*on* needs a restart (the Settings type in [`types.ts`](../../src/lib/types.ts) says so).

The switches are shown in **Settings → Privacy** ([`SettingsView.tsx`](../../src/views/SettingsView.tsx))
and on the last step of the first-run screen (`TelemetryNotice` in
[`Onboarding.tsx`](../../src/components/Onboarding.tsx)), where one switch sets both. While statistics are on and
the user has neither seen that notice nor set the switch, the Library shows a one-time notice
instead (`LibraryView.tsx`).

## Usage statistics (PostHog)

### Identity

| Field | Where it comes from |
|---|---|
| `distinct_id` | A random UUID created on first run and kept in `telemetry.json` in the app's data folder (`installId`) |
| `$session_id` | A new random UUID per launch |
| `$process_person_profile` | Always `false`, so PostHog does not build a person profile |

Both ids are random. The app adds no account, user name or machine name.

### Properties on every event

`Analytics::new` sets base properties that are merged into every event:

| Property | Value |
|---|---|
| `$os`, `arch` | Operating system name and CPU architecture |
| `channel` | `stable`, `nightly`, `ci`, `dev` or `local` (`telemetry::CHANNEL`) |
| `native_build` | CI build number of the executable |
| `$app_version`, `$app_build` | Version as the release tag names it (for example `0.1.0-build.42`), and the build in use. `set_build` moves these forward when a downloaded UI is newer than the executable. |
| `$lib` | `wwta-desktop` |

Later, `set_base` adds hardware facts once they are known: `gpu_backend`, `gpu_available`, `gpu`
(name) and `gpu_discrete` when the app opens, and `cpu`, `cpu_score` and `gpu_vram_gb` when the
hardware profile is computed.

### The event pipeline

```mermaid
flowchart TD
    CAP["capture(event, props)"] --> ACT{"key compiled in and statistics on?"}
    ACT -->|"no"| DROP["do nothing"]
    ACT -->|"yes"| MERGE["merge base props, add ids, timestamp, uuid"]
    MERGE --> MEM["in-memory queue (max 2000, oldest dropped)"]
    MERGE --> FILE["append one JSON line to telemetry-queue.jsonl"]
    MEM --> FLUSH["flusher: 5 s after start, then every 60 s"]
    FLUSH --> POST["POST host/batch/ with up to 500 events"]
    POST -->|"2xx"| DONE["remove sent events, rewrite the file"]
    POST -->|"4xx except 429"| DONE
    POST -->|"429, 5xx or offline"| KEEP["keep them for the next try"]
```

- Every event is written to disk at once, so events survive the app closing and wait while the
  computer is offline. On the next launch, `Analytics::new` loads the file again.
- A rejected batch (a client error other than 429 "too many requests") is dropped instead of
  being retried forever.
- With statistics off at startup, the queue file is deleted instead of loaded.

### Helpers that keep values coarse

These functions in `telemetry.rs` turn raw values into safe categories:

| Function | Output |
|---|---|
| `duration_bucket` | `<1m`, `1-10m`, `10-30m`, `30-60m`, `1-2h`, `>2h` |
| `size_bucket_mb` | `<10MB`, `10-100MB`, `100-500MB`, `0.5-2GB`, `>2GB` |
| `format_of` | The lowercase file extension only (`m4a`), `folder`, or `none`; never the name or path |
| `error_kind` | A category for an error message: `cancelled`, `auth`, `credits`, `rate_limited`, `checksum`, `unsupported_media`, `gpu`, `missing_model`, `network`, `disk`, `agent_missing`, `agent_auth`, `agent_crashed`, `agent_timeout` or `other` |

### Events sent by the backend

The list below is every `analytics.capture` call in `src-tauri/src` at the time of writing. All
properties are counts, flags, ids of models or settings, buckets, timings or error categories.

| Event | Where | Main properties |
|---|---|---|
| `app opened` | `lib.rs` | Installed model ids; counts of recordings, notes and open tasks; CPU cores; RAM (GB); default model; transcription language; AI model (only when AI is set up: the OpenRouter model id, or the agent label `agent:<preset>[/<model id>]` as in `ai request`); `ai_enabled` (`Settings::ai_ready()`: a key with OpenRouter, a chosen agent with a local agent); AI language; theme; `mcp_enabled` |
| `settings changed` | `commands.rs` | Names of the changed settings, plus the model choices, languages, GPU and quantization choices, theme, whether an OpenRouter key is set (never the key), `ai_provider` (`openrouter` or `agent`) and `agent_preset` (`claude`, `codex`, `gemini`, `antigravity`, `custom`, `none` when no agent is chosen, or `other`; never the program path, arguments or environment), and whether MCP is on (`mcp_enabled`; never the port or token) |
| `hardware profile` | `commands.rs` (`send_hardware_profile`) | CPU threads, RAM, GPUs (name, memory, discrete), Whisper runtime, GPU use, language, estimated speed and fit of each model |
| `recording imported` | `commands.rs` | Source kind (`file`, `media_link`, `adobe_connect_link` or `bbb_link`; a recording the web view decoded keeps the kind it was imported with), file format, duration (rounded seconds and bucket), size bucket, whether the web view had to decode it |
| `recording needs webview decode`, `recording import failed` | `commands.rs`, `remote_import.rs` | Format or error kind, source kind; for a link, whether it hit a login page. A BigBlueButton link that fails before the recording exists (refused or not found) is reported too. Never the link, the server's name or the meeting name |
| `recording deleted` | `commands.rs` | none |
| `sign-in window opened`, `sign-in window closed` | `browser.rs` | On close, counts of items found per kind (`found_media`, `found_bbb`, `found_connect`, `found_stream`, `found_player`) and imported (`imported_media`, `imported_bbb`, `imported_connect`). Never links or hosts. See [Sign-in window](Sign-in-window-reference.md#telemetry). |
| `moodle site checked`, `moodle sign-in failed`, `moodle site connected`, `moodle site removed` | `moodle.rs` | Login type, whether the app service is on, https, Moodle's error code, Moodle major version, whether a private token was sent and the BigBlueButton function exists, whether it was a repeat sign-in; never the address, name or token |
| `moodle course listed`, `moodle items imported` | `moodle.rs` | Counts of sections, items, importable and already imported items, failures, and items per kind ([details](Moodle-reference.md#analytics)) |
| `transcription completed` | `worker.rs` | Model, engine, CPU or GPU, GPU backend, audio length (rounded seconds and bucket), processing time, real-time factor, segment count, format, model load time, options, requested and detected language, the speed estimate and whether it was measured |
| `transcription cancelled`, `transcription failed` | `worker.rs` | Model, format, error kind |
| `speakers detected` | `worker.rs` | Model, number of speakers, audio length, processing time |
| `model installed`, `model install cancelled`, `model install failed` | `commands.rs` | Model id, method (download or import), file format, seconds taken, error kind |
| `ai request` | `ai.rs` (`track_ai`) | Kind (`analyze`, `fix_transcript`, `name_speakers`, `embed`, `semantic_search`, `ask`, `ask_library`, `generate_doc`, `revise_doc`), model (for a local agent `agent:<preset>` or `agent:<preset>/<model id>`, and just `agent:custom` for a custom agent; a model id with spaces, a backslash, a drive letter, more than two `/`, a leading `/`, `.` or `~`, or over 64 characters is sent as `other`), `provider` (`openrouter` or `agent`), success, latency, prompt and completion tokens (0 with an agent), cost in USD (when the agent reports it), error kind; for Ask also counts of attached images and voice messages; for Ask and Docs agent statistics (requests, tool calls, compactions, nudges, pruned results and, with a local agent, `rejected_permissions`: permission requests the app refused) |
| `search performed` | `commands.rs` | Scope, query **length** in characters, result counts by kind, whether semantic search was available |
| `note created`, `note deleted` | `commands.rs` | Length in characters, whether it has a link, color, time span |
| `tasks added`, `task completed`, `task deleted` | `commands.rs` | Count, source, how many have a due date, count per category; for completion the category and whether it was overdue |
| `transcript exported` | `commands.rs` | Format, segment count, which options were on |
| `transcript fixes reverted` | `commands.rs` | Scope (`segments` or `all`), number of segments |
| `speaker renamed` | `commands.rs` | Whether the voice is remembered |
| `doc viewed` | `docproto.rs` | Size of the doc in characters |
| `slides scanned`, `slide added`, `slides exported` | `slides.rs` | Outcome, slide count, whether cropped, seconds, format, layout |
| `update downloaded` | `updater.rs` | From and to build, which components, bytes, channel |
| `mcp request` | `mcp/http.rs` (the listener, once a tool call's response ends) | `tool` (the tool's name), `transport` (`stdio` when a `--mcp` process forwarded it, marked by its `x-wwta-via: stdio` header; else `http`), `success`, `latency_ms`, `client` (the name the client gave in `initialize`, for example `claude-code`). A tool name that isn't in the catalogue is recorded as `other`; client names keep letters, digits and `-_. ` (at most 64), and one with a slash is recorded as `other`. Never arguments, results, ids, paths or query text. Tool errors aren't sent to Sentry. A `--mcp` process with the app closed sends nothing. |

### Events from the UI

`track_ui` in `commands.rs` accepts only these names: `onboarding completed`,
`onboarding skipped`, `doc template used`, `search opened` and `audio played`. It keeps at most 12
properties and only scalar values (booleans, numbers, strings up to 64 characters); anything else
is dropped. The UI calls it through `api.trackUi` in [`api.ts`](../../src/lib/api.ts) from
[`Onboarding.tsx`](../../src/components/Onboarding.tsx) (with the step and whether a model is
ready), [`DocsTab.tsx`](../../src/components/recording/DocsTab.tsx) (which template) and
[`SearchPalette.tsx`](../../src/components/SearchPalette.tsx).

### The hardware profile

Once per app version and computer, the app sends a `hardware profile` event so the developers can
see what the app runs on and which speech models are fast enough there. Consent rules:

- The UI hook `useHardwareProfile` in [`useAppEffects.ts`](../../src/hooks/useAppEffects.ts) asks
  for it only when statistics are on **and** the user either set the switch themselves this
  session, or saw the statistics notice in an *earlier* session (so they had a chance to turn it
  off). Skipping setup doesn't count.
- The backend command `send_hardware_profile` checks again that statistics are on, measures or
  loads the hardware summary (`sysinfo::hardware` in
  [`sysinfo.rs`](../../src-tauri/src/sysinfo.rs), which runs a short CPU benchmark once per app
  version and CPU), and skips sending if the CPU score was measured while a transcription was
  running (`score_reliable`).
- A marker file `hardware-profile.json` stores the key (`hardware_key`: app version, CPU name,
  thread count) it was sent for, so it is sent only once per key.

## Crash reports (Sentry)

`init_sentry` configures the Sentry client with:

- the compiled-in DSN, the release name, and the channel as the **environment**;
- automatic session tracking (release health);
- `tauri-plugin-sentry`, registered both as a Sentry integration and as a Tauri plugin;
- on Windows, macOS and Linux, the **minidump** integration, which catches native crashes (a
  minidump is a small snapshot of the crashed process). Sentry's crash reporter re-runs the same
  executable as a helper process; code before `sentry::init` also runs there, which is why the
  updater's early step checks for `_SENTRY_CRASH_REPORTER_SERVER` and does nothing in that case;
- `before_send` = `scrub_event` and a `before_breadcrumb` hook that drops every breadcrumb of the
  sign-in window (`browser`, `browser-ui`, `browser-site`), whose navigation crumbs would carry the
  user's own sites, and scrubs the messages and data of the rest.

Besides crashes and panics, the app reports some handled failures with `report_error`: failed
imports, failed transcriptions, failed speaker detection, failed model installs (except network
errors) and failed AI requests (except cancelled, auth, credits, rate-limit and network errors,
and a local agent that is missing, needs sign-in, crashed or timed out, which are the user's
situation rather than bugs). Other local agent errors are reported with the app's own error
message only, never the agent's output or its stderr, which can hold prompt text and paths. Each report is a message
`"<what>: <scrubbed error>"` with coarse tags such as the model id or format.

CI builds keep line tables in release binaries (`CARGO_PROFILE_RELEASE_DEBUG: line-tables-only`)
and upload debug symbols to Sentry so native stack traces can be read. For the UI, the Vite build
in CI uploads hidden source maps with `@sentry/vite-plugin` when `SENTRY_AUTH_TOKEN` is set, then
deletes the `.map` files so they are not shipped in the app ([`vite.config.ts`](../../vite.config.ts)).

## Scrubbing: keeping private data out

```mermaid
flowchart LR
    EV["Sentry event or breadcrumb"] --> ON{"crash reports on?"}
    ON -->|"no"| X["dropped"]
    ON -->|"yes"| CLR["remove server name, user, device name"]
    CLR --> MSG["scrub() message, exception values, breadcrumb text and data, extra data; library paths to file names"]
    MSG --> TR["ScrubbingTransport"]
    UIRAW["UI event Sentry can't parse"] --> TR
    TR -->|"crash reports on"| SEND["sent to Sentry"]
```

`scrub_event` drops the event entirely when crash reports are off. Otherwise it removes the
server (machine) name, the user field and the device name, and runs `scrub` over the message,
every exception value, breadcrumb messages, and all strings in breadcrumb data and extra data,
including nested ones (the UI's console breadcrumbs keep their arguments in an array). In UI click
and input breadcrumbs (`ui.*`), the selector of the element and its parents can quote a task or a
file name in an `aria-label`, `title`, `alt` or `name` value. The SDK doesn't escape quotes there,
so nothing marks where such a value ends: everything from the first one to the end of the selector
is replaced with `[aria-label="…"]` (or the attribute it was). Loaded libraries in
`debug_meta` keep only their file name: with a per-user install the full path holds the user name
(`C:\Users\<name>\AppData\Local\…`), and Sentry finds debug files by their id. This covers
panics and `report_error`, not native crashes (below).

Not every event goes through `before_send`. `tauri-plugin-sentry` forwards UI events that
Sentry's Rust types can't parse as raw bytes: those whose stack trace points into the app's own
scripts, in builds with uploaded source maps. So the client sends through `ScrubbingTransport`, a
wrapper around Sentry's own transport. While crash reports are off, it hands nothing to the HTTP
transport. In Sentry's
crash-reporter process, a second copy of the app that uploads native crashes, it reads the switch
from `settings.json` again before each send, since that process doesn't see the switch change. In raw
envelopes, it applies the same scrubbing to each event as JSON and leaves stack frames and
`debug_meta` alone, so source maps still work. It drops an envelope it can't parse.

`scrub(text)` replaces:

| Pattern | Replaced with |
|---|---|
| Windows paths: drive letters (`C:\Users\…`, `D:/…`), network shares (`\\server\share\…`) and `\\?\…` | `<path>` |
| Any absolute Unix path with a folder in it (`/home/…`, `/Volumes/…`, `/data/…`), `~/folder/…` and `file://…` | `<path>` |
| The path in the app's own file URLs (`asset://localhost/…`, `http://asset.localhost/…`, `http://127.0.0.1:<port>/…`) | `asset://localhost/<path>` etc. |
| Text in curly quotes, which the app's own messages use for names and user text (`the attached file “Notes”`, a recording's title), up to the last `”` on the line. This runs before the path rules | `“…”` |
| A double-quoted file name with an extension of up to 10 characters, at least one a letter, without its folder (`"Notes.pdf"`) | `"<file>"` |
| `session=…`, `token=…`, `key=…` in URLs (case-insensitive) | `session=<redacted>` etc. |
| Strings that look like API keys (`sk-…`, `phc-…`, 8+ characters) | `<redacted>` |

Other URLs stay readable, apart from the tokens in them.

File names often contain spaces, so nothing marks where an unquoted path ends. Our errors put the
reason after the path (`opening <path>: <reason>`), and `path_end` relies on that:

- A **quoted** path ends at its closing quote.
- A **Windows** path ends at the first `:` after the drive, because names can't contain one. The
  whole reason is kept.
- A **Unix** name can contain `: ` itself (`Lecture 3: Intro.mp3`), so everything up to the last
  `: ` on the line is removed. If what follows looks like the rest of a name (it has a file
  extension or a slash), it is removed too.
- With no `: ` after the path, the rest of the line is removed, up to the next path or URL.

So `opening /home/ali/My Recording.mp3: No such file or directory (os error 2)` becomes
`opening <path>: No such file or directory (os error 2)`. When it isn't clear where a path ends,
too much is removed rather than too little. Put the reason after `: ` in new error messages, or it
is lost from the report.

What can still get through:

- part of a Unix name that contains `: `, when the message ends with the path and the name has no
  extension with a letter in it (`Lecture: Karimi.001`);
- part of a path in straight quotes whose name contains a quote followed by punctuation, or of a
  name with a line break;
- a file directly in the root folder (`/file.mp3`) or in `~`, and a file name that is neither part of
  a path nor quoted (in curly quotes, or in straight quotes with an extension). Messages that name a
  file without its folder put it in curly quotes (`“{name}” is too large…`);
- native crash reports. Their minidump is a snapshot of the process's memory and its list of
  loaded libraries with full paths, so on a per-user Windows install it holds the user name.

The tests next to `scrub` cover each of these rules, with names in Persian and other scripts. CI
doesn't run them: use `cargo test -p what-was-that-about`.

Analytics events don't go through `scrub`, because they never contain free text in the first
place: every property is a number, a flag, a bucket, a model or setting id, a file extension or an
error category. When you add an event, keep it that way.

## What is never sent

From the README and the code above: audio, transcripts, notes, task text, chat messages,
attachments, generated docs, recording titles, file names or paths, search text, API keys, and
Moodle site addresses, course names, usernames and tokens are never part of usage statistics. Crash
reports have paths, quoted file names and tokens removed, with the exceptions listed under
[Scrubbing](#scrubbing-keeping-private-data-out). The search event sends only the query's length; the note event only its length; the
import events only the file extension; the settings event only whether a key is set.

## Rules for adding telemetry

1. Record events from Rust with `state.analytics.capture("event name", json!({...}))`. From the
   UI, add the name to the `ALLOWED` list in `track_ui` and to the `trackUi` type in `api.ts`.
2. Only send counts, flags, durations (rounded or bucketed), ids of models and settings, file
   extensions (`format_of`) and error categories (`error_kind`). Never send text the user wrote
   or that came from a recording.
3. For handled failures worth investigating, use `telemetry::report_error`, which scrubs the
   message. Skip it for expected conditions (offline, cancelled, bad key).
4. Update the README's "Privacy and telemetry" section if what is sent changes.

## Where to look in the code

| File | What's there |
|---|---|
| [`src-tauri/src/telemetry.rs`](../../src-tauri/src/telemetry.rs) | `Analytics` (queue, flusher, base properties), Sentry setup, `scrub`, buckets, `error_kind`, `report_error` |
| [`src-tauri/src/lib.rs`](../../src-tauri/src/lib.rs) | Startup order, `telemetry_app_opened` |
| [`src-tauri/src/commands.rs`](../../src-tauri/src/commands.rs) | `track_ui` allow-list, `send_hardware_profile`, `save_settings` (switches), most events |
| [`src-tauri/src/sysinfo.rs`](../../src-tauri/src/sysinfo.rs) | Hardware summary, CPU benchmark caching, `hardware_key`, GPU probe |
| [`src-tauri/src/ai.rs`](../../src-tauri/src/ai.rs) | `track_ai`: the `ai request` event and AI error reports |
| [`src-tauri/src/worker.rs`](../../src-tauri/src/worker.rs) | Transcription and speaker detection events |
| [`src-tauri/src/mcp/http.rs`](../../src-tauri/src/mcp/http.rs) | The `mcp request` event |
| [`src-tauri/build.rs`](../../src-tauri/build.rs) | Forwards `POSTHOG_KEY`, `POSTHOG_HOST`, `SENTRY_DSN` from `.env` |
| [`src/lib/api.ts`](../../src/lib/api.ts) | `trackUi`, `sendHardwareProfile` |
| [`src/hooks/useAppEffects.ts`](../../src/hooks/useAppEffects.ts) | `useHardwareProfile` consent logic |
| [`src/components/Onboarding.tsx`](../../src/components/Onboarding.tsx), [`src/views/SettingsView.tsx`](../../src/views/SettingsView.tsx) | The notice and the Privacy switches |
| [`vite.config.ts`](../../vite.config.ts) | Source map upload for UI stack traces |
| [`.env.example`](../../.env.example) | Build-time keys for local builds |

## See also

- [Settings and privacy (user guide)](Privacy.md)
- [Updates and releases](Updates-and-releases-reference.md)
- [Architecture](Architecture-reference.md)
- [Development](Development-reference.md)
