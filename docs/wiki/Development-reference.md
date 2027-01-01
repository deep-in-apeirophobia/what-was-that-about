# Development

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [Building and releasing](Building-and-releasing.md).

This page is for developers who want to build What Was That About from source, run it, test it
and change it. It covers the prerequisites, the three ways to run the app, the tests and linters
that CI enforces, the `wwta` command-line tool, how CI builds and publishes releases, and a map of
the repository. For how the pieces fit together, read [Architecture](Architecture-reference.md) first.

## Prerequisites

You need Rust (the version is pinned in [`rust-toolchain.toml`](../../rust-toolchain.toml), so
`rustup` picks it up by itself), Node 22 with pnpm, CMake and a C/C++ toolchain. Then, per
platform (from the README):

| Platform | Extra requirements |
|---|---|
| Windows | Visual Studio 2022 Build Tools (C++), the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home) with `VULKAN_SDK` set, LLVM/Clang for bindgen. Clone into a short path such as `C:\src\wwta`: whisper.cpp's nested CMake build otherwise goes past the 260-character path limit. |
| Linux | `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libsoup-3.0-dev libssl-dev clang libclang-dev`, plus the Vulkan SDK (or `libvulkan-dev` and `glslc` from a recent distribution; Ubuntu 22.04's are too old) |
| macOS | Xcode command line tools |
| NixOS / Nix | `nix develop` gives a shell with everything |

### The Nix dev shell

[`flake.nix`](../../flake.nix) defines a dev shell for `x86_64-linux` and `aarch64-linux` with the
compilers, Node 22, pnpm, WebKitGTK, GTK 3, libsoup 3, OpenSSL, the Vulkan headers and loader,
`shaderc` (for `glslc`) and the GStreamer plugins the web view uses for audio. Its shell hook also:

- puts `/run/opengl-driver/lib` and the Vulkan loader on `LD_LIBRARY_PATH`, so NixOS GPU drivers
  are found;
- sets `WEBKIT_DISABLE_DMABUF_RENDERER=1`;
- adds the GSettings schemas to `XDG_DATA_DIRS` (GTK's file chooser aborts without them).

Run every command on this page inside `nix develop`, **including the built app**, so it finds
WebKitGTK, GStreamer and the GPU drivers.

## Three ways to run it

```mermaid
flowchart LR
  subgraph Fast["UI only"]
    D1["pnpm dev"] --> V1["Vite on port 1420"] --> B1["Your browser<br/>+ lib/mock.ts"]
  end
  subgraph Full["Desktop app, dev"]
    D2["pnpm tauri dev"] --> V2["runs pnpm dev"]
    D2 --> C2["cargo build<br/>(src-tauri)"]
    C2 --> W2["App window loads<br/>http://localhost:1420"]
    V2 --> W2
  end
  subgraph Rel["Installers"]
    D3["pnpm tauri build"] --> V3["runs pnpm build<br/>(tsc + vite build into dist/)"]
    V3 --> C3["cargo build --release<br/>embeds dist/"]
    C3 --> O3["target/release/bundle/"]
  end
```

First install the JavaScript dependencies:

```sh
pnpm install
```

### 1. UI only, in a browser (`pnpm dev`)

```sh
pnpm dev     # then open http://localhost:1420
```

This starts only Vite. Because the page is not inside Tauri, `isTauri()` in
[`src/lib/api.ts`](../../src/lib/api.ts) is false and every command goes to the in-memory mock
backend in [`src/lib/mock.ts`](../../src/lib/mock.ts). It starts with a few sample recordings and
simulates model installs, transcription, AI answers, docs, speakers and slide scans, with the same
events as the real backend. For local agents it detects Claude Code as installed, Codex as
runnable with npx (its test asks for sign-in until you press **Sign in with ChatGPT**), and Gemini
CLI and Antigravity as missing; a Custom program whose name contains `crash` or `hang` fails the
test as crashed or timed out. Nothing touches your disk; reloading the page starts over.

Use this for most UI work: it starts in seconds and needs no Rust build. Its limits: there is no
real audio decoding, transcription or AI, file pickers return made-up paths, and anything
platform-specific (the Linux media server, the `wwta-doc://` protocol) is not exercised. See
[Frontend → The API layer and the browser mock](Frontend-reference.md#the-api-layer-and-the-browser-mock).

The screenshots in the README and this wiki are taken from this build, with the demo recordings
translated to English.

### 2. The desktop app in development (`pnpm tauri dev`)

```sh
pnpm tauri dev
```

The Tauri CLI runs `beforeDevCommand` (`pnpm dev`) from
[`tauri.conf.json`](../../src-tauri/tauri.conf.json), builds the `src-tauri` crate in debug mode,
and opens a window that loads `http://localhost:1420`. UI edits hot-reload; Rust edits rebuild and
restart the app. Vite is told not to watch `src-tauri/`, `crates/` and `target/`
([`vite.config.ts`](../../vite.config.ts)).

The **first build takes several minutes**: it downloads sherpa-onnx's prebuilt libraries and
compiles whisper.cpp. Later builds are incremental. Dependencies are always compiled with
`opt-level = 3`, even in debug builds, because speech recognition is unusably slow unoptimized
(see the root [`Cargo.toml`](../../Cargo.toml)), so transcription speed in dev is realistic.

A debug build's channel is `dev` (see `CHANNEL` in
[`telemetry.rs`](../../src-tauri/src/telemetry.rs)), so it never updates itself.

### 3. Installers (`pnpm tauri build`)

```sh
pnpm tauri build    # installers in target/release/bundle
```

This runs `beforeBuildCommand` (`pnpm build`: a TypeScript check, then `vite build` into `dist/`),
then a release build of the app with `dist/` embedded. Bundle targets are set in
`tauri.conf.json` (`"targets": "all"`): NSIS `.exe` and `.msi` on Windows, `.AppImage`, `.deb` and
`.rpm` on Linux, `.dmg` on macOS.

The app crate's [`build.rs`](../../src-tauri/build.rs) reads `../dist` to record which UI files are
compiled in (the self-updater needs that list), and reads the version from `package.json`. Run
`pnpm build` before compiling `src-tauri` with plain `cargo` so `dist/` is current.

### Environment variables at build time

Telemetry keys and updater settings are compiled in with `option_env!`. `build.rs` reads them
from the environment, or from a repo-root `.env` file for local builds (environment variables
win). Copy [`.env.example`](../../.env.example) to `.env` to set them; `.env` is gitignored.

| Variable | Effect |
|---|---|
| `POSTHOG_KEY`, `POSTHOG_HOST` | Usage statistics (PostHog). Empty: the build sends none. |
| `SENTRY_DSN` | Crash reports (Sentry). Empty: the build sends none. |
| `WWTA_CHANNEL` | `stable`, `nightly`, `ci` or `dev`. Defaults to `dev` in debug builds and `local` in release builds. Only `stable` and `nightly` builds update themselves. |
| `WWTA_BUILD`, `WWTA_NATIVE_ID` | Build number and executable fingerprint, set by CI |
| `WWTA_UPDATE_REPO`, `WWTA_UPDATE_PUBKEY` | Where to look for updates and the key manifests must be signed with. Without the key a build never updates. |
| `SENTRY_AUTH_TOKEN` | Vite only: uploads hidden source maps to Sentry in release builds, then deletes them. Off when empty. |

See [Telemetry](Telemetry-reference.md) and [Updates and releases](Updates-and-releases-reference.md) for what these
switch on.

### Debug-only hooks for end-to-end runs

Debug builds read these variables (the first two at startup, in `setup` in
[`lib.rs`](../../src-tauri/src/lib.rs)):

- `WWTA_E2E_IMPORT`: a list of files (in the platform's `PATH` format) to import as soon as the
  app starts.
- `WWTA_E2E_EVAL_FIFO`: the path of a FIFO. Every block of text written to it is evaluated as
  JavaScript in the main web view. Useful for driving the UI headlessly. A first line
  `@<label>` evaluates the rest in that web view instead, such as `@browser-ui` or
  `@browser-site` in the [sign-in window](Sign-in-window-reference.md). The result is logged as
  `e2e eval <label>: <json>`.
- `WWTA_ACP_AGENT`: a command line (`"program arg arg…"`, split on whitespace) that replaces the
  configured local agent's command each time the app builds the agent's config (`state.rs`), the
  counterpart of `WWTA_OPENROUTER_BASE`. It runs as a custom agent, so results are labelled
  `agent:custom`. The settings must still have a local agent chosen, for example
  `"aiProvider": "agent", "agent": {"preset": "custom", "command": "x"}` in `settings.json`.
  Point it at `<path to wwta> fake-acp-agent --script s.json` to run Analyze, Fix transcript, Ask
  and Docs end to end against the scripted fake agent. See
  [Local agents](Local-agents-reference.md#testing).

Every build also reads `WWTA_ACP_MAX_SESSIONS`: how many sessions one agent process runs at once
(default 2; more requests wait). It is meant for testing.

### Where to find logs and data

- The app logs at `Info` level through `tauri-plugin-log` (`whisper_rs` only at `Warn`). Log
  directories per platform are listed in the README's Troubleshooting section.
- The startup log line `data dir: …` shows the app data folder; the **Models** page shows it too.
  Its layout is in [Architecture → Data directory](Architecture-reference.md#data-directory). A dev build
  uses the same folder as an installed app, so your test recordings show up in both.

## Tests and checks

| What | Command | Notes |
|---|---|---|
| Core library tests | `cargo test -p wwta-core` | Builds without the native engines (the `asr` feature is off), so it is quick and needs no GPU SDK |
| Updater tests | `cargo test -p wwta-update --all-features` | Packs, deltas, signatures, manifests |
| MCP server tests | `cargo test -p wwta-mcp --all-features` | The tool catalogue against a fake backend, the read-only database backend, stdio and forwarding. See [MCP server](MCP-reference.md#testing) |
| UI tests | `pnpm test` | Vitest with jsdom, files `src/**/*.test.{ts,tsx}` |
| UI type check | `pnpm typecheck` | `tsc --noEmit` |
| Rust formatting | `cargo fmt --all --check` | |
| Lints | `cargo clippy --locked -p wwta-core --all-targets -- -D warnings` and `cargo clippy --locked -p wwta-update --all-features --all-targets -- -D warnings` and `cargo clippy --locked -p wwta-mcp --all-features --all-targets -- -D warnings` | CI fails on any warning |

Rust tests are unit tests next to the code (`#[cfg(test)] mod tests`) in the crates and in a few
`src-tauri` modules (`docproto.rs`, `media_server.rs`, `linux_dpi.rs`, `telemetry.rs`,
`attachments.rs`). The `src-tauri` tests pull in the native engines and the web view libraries,
and CI doesn't run them; run them with `cargo test -p what-was-that-about` when you change those
modules.

The [`tests/fixtures/`](../../tests/fixtures) folder holds one file:
`radio-geek-002-excerpt.mp3`, a 12-second Persian excerpt (CC BY-SA 4.0, see its README) used by
CI's transcription smoke test.

Before you push, the CI checks above are the ones to run. A good minimal set:

```sh
cargo fmt --all --check
cargo clippy --locked -p wwta-core --all-targets -- -D warnings
cargo test -p wwta-core
pnpm typecheck && pnpm test
```

## The `wwta` command-line tool

[`crates/wwta-cli`](../../crates/wwta-cli/src/main.rs) builds a `wwta` binary on the same engine as
the app. It is handy for testing engine changes without the UI, and CI uses it as a smoke test.

```sh
cargo run --release -p wwta-cli -- <command> …
```

| Command | Does |
|---|---|
| `info` | Prints the version, the GPU backend, and the GPUs whisper.cpp can see |
| `install <model-id> --models-dir <dir> [--f16]` | Downloads and verifies a model with the app's downloader (converting Taraneh to GGML), then prints the model file path on the last line |
| `transcribe <audio> --model <id> --model-file <path> [--language xx\|auto] [--cpu] [--json] [--no-dtw] [--no-digits]` | Transcribes a file. `--json` prints segments, `--cpu` disables the GPU, `--no-dtw` turns off precise word timings (DTW alignment), `--no-digits` turns off Persian digits for spoken numbers |
| `bench` | CPU benchmark score and the speed estimates for this computer |
| `convert <hf-model-dir> <out.bin> [--f16]` | Hugging Face safetensors → whisper.cpp GGML (Q8_0 by default) |
| `decode <input> <out.wav>` | Decodes any supported input, including Adobe Connect archives, to a 16 kHz WAV |
| `mcp [--data-dir <dir>]` | MCP server on stdin/stdout over the app's library (default: the app's data folder). Forwards to the app when it runs, else serves the library read-only. See [MCP server](MCP-reference.md) |
| `speakers <audio> --speaker-model <onnx> (--segments <json> \| --model <id> --model-file <path>) [--speakers N] [--thresholds 0.5,0.6] [--segments-out <json>]` | Speaker detection on a file |
| `agent detect` | Lists the agent presets: where each was found, whether it can run with npx, or that it isn't installed |
| `agent probe (--preset <id> [--npx] \| --command <program> [--arg <a>]…) [--model <id>] [--effort low\|medium\|high] [--prompt <text>] [--tool-roundtrip]` | Starts a local agent over ACP (with `NO_BROWSER=1`), prints what it says about itself (name, version, images, audio, system prompt support, models, sign-in methods) and its reply to one prompt (default "Reply with the single word: ready"), then stops it. `--tool-roundtrip` also has it call a tool through the real relay process (this binary's `tool-relay`) and prints `tool roundtrip: ok · …`. Exits 1 with the error kind on failure |
| `fake-acp-agent [--script <file>]` | A scripted ACP agent on stdin/stdout, for tests. Without a script it answers "ready" to every prompt, after one tool call when the session has an MCP server; see [Local agents](Local-agents-reference.md#testing) for the script format |
| `tool-relay <port>` | The stdio ↔ loopback pipe that agents started by `agent probe` run as their MCP server, with the token in `WWTA_RELAY_TOKEN` (not in the usage text; the app does the same with `--wwta-tool-relay`) |

Examples from the README:

```sh
cargo run --release -p wwta-cli -- install tinyasr-fa --models-dir ./models
cargo run --release -p wwta-cli -- transcribe talk.mp3 --model tinyasr-fa --model-file ./models/tinyasr-fa/fa.tzf.gz
cargo run --release -p wwta-cli -- transcribe talk.mp3 --model whisper-large-v3-turbo --model-file ./models/whisper-large-v3-turbo/ggml-large-v3-turbo-q8_0.bin --language de
```

The CLI logs through `env_logger` at `warn` by default; set `RUST_LOG=info` (or `debug`) for more.
`/models/` and `ci-models/` are gitignored, so downloaded models in the repo root stay out of git.

## Continuous integration

Everything runs in one workflow, [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml), on
pushes to `main` and `dev`, on pull requests, and by hand.

```mermaid
flowchart LR
  Meta["meta<br/>channel, build number,<br/>native_id"]
  FE["frontend<br/>typecheck, test, build"]
  Core["core<br/>fmt, clippy, tests"]
  CLI["cli x4<br/>build + smoke test"]
  App["app x4<br/>pnpm tauri build"]
  Pub["publish<br/>(main and dev only)"]
  Meta --> App
  Meta --> Pub
  FE --> Pub
  Core --> Pub
  CLI --> Pub
  App --> Pub
```

| Job | What it does |
|---|---|
| `meta` | Works out the channel (`stable` for `main`, `nightly` for `dev`, `ci` otherwise), the build number (the workflow's run number), the release tag, and `native_id`: a hash of everything compiled into the executable. Release runs fail here if the update signing secret or public key is missing. |
| `frontend` | `pnpm install --frozen-lockfile`, `pnpm typecheck`, `pnpm test`, `pnpm build` |
| `core` | `cargo fmt --check`, clippy with `-D warnings`, and the tests for `wwta-core`, `wwta-update` and `wwta-mcp` |
| `cli` | On Windows x64, Linux x64, macOS arm64 and macOS x64: builds `wwta`, installs TinyASR Persian with the app's downloader, transcribes the test fixture and checks that the Persian word for "news" appears. Then pipes `initialize`, `notifications/initialized`, `tools/list` and a `get_status` call into `wwta mcp --data-dir ci-mcp`, and checks that `get_status` is listed, that it reports the app as not running, and that stdout carries only JSON-RPC. Runs the `wwta-mcp` discovery and stdio tests (the pid check and forwarding differ per OS). Then runs `wwta agent detect` and `wwta agent probe --command wwta --arg fake-acp-agent --tool-roundtrip`, checks that no `wwta` process is left running, and so exercises real pipes, the relay process, `CREATE_NO_WINDOW`, the job object and, on Windows, the same through a generated `.cmd` shim. Uploads the CLI binaries. |
| `app` | On the same four platforms: `pnpm tauri build`, uploads the installers and Sentry debug symbols, and on release runs saves the inputs for the update packs |
| `publish` | Only on `main` and `dev`: builds `wwta-release`, makes update packs and binary deltas against the channel's previous release, signs the manifest, creates the GitHub release and points the `channel-<name>` release at it |

When a push to `main` or `dev` fails only because GitHub found no runner for a job (it happens with
macOS arm64), [`retry-release.yml`](../../.github/workflows/retry-release.yml) starts the missing
jobs again. Jobs that ran and failed are left for you.

Native jobs use the composite action
[`.github/actions/setup-native`](../../.github/actions/setup-native/action.yml): it installs the
Linux system packages, a trimmed Vulkan SDK on Windows and Linux (cached), the sherpa-onnx prebuilt
libraries (cached, resolved from `Cargo.lock`) and the Node toolchain.
[`.github/actions/sentry-symbols`](../../.github/actions/sentry-symbols/action.yml) uploads debug
files and skips itself without a token.

Release builds set `GGML_NATIVE=OFF` so whisper.cpp targets a portable CPU baseline rather than the
CI machine's, and `MACOSX_DEPLOYMENT_TARGET=11.0`. Keep the workflow file's name: build numbers are
its run numbers, and installed apps compare them. Release setup (signing keys, channels) is in
[Updates and releases](Updates-and-releases-reference.md).

## Repository map

```text
Cargo.toml              Rust workspace: members, shared dependencies, profiles
rust-toolchain.toml     pinned Rust version
.cargo/config.toml      Linux C++ ABI flag, Windows static CRT
package.json            UI dependencies and scripts (dev, build, typecheck, test, tauri)
vite.config.ts          Vite and Vitest config
index.html              the page that loads src/main.tsx
flake.nix               Nix dev shell
.env.example            build-time telemetry and updater variables
assets/                 brand icon, Vazirmatn fonts (PDF export), Silero VAD model
crates/
  wwta-core/src/        the engine and everything that isn't UI
    audio.rs              decode, resample, peaks
    asr/                  VAD, sherpa-onnx and whisper.cpp engines, speaker embeddings
    chunking.rs           grouping VAD regions into chunks, word timings
    models.rs, ggml.rs    model catalog, downloads, safetensors -> GGML
    hardware.rs           benchmarks and speed estimates
    db.rs, search.rs      SQLite library and search
    text.rs               search normalization, Persian numbers, word joining
    llm.rs, context.rs    OpenRouter client and context sizing
    agent/                Ask/Docs agent, tools, doc skills
    export/               PDF, DOCX and text exports
    slides/               slide detection, ffmpeg, slide store and export
    speakers.rs           speaker clustering
    adobe_connect.rs, flv.rs   Adobe Connect archives
    remote.rs, bbb.rs     imports from links; BigBlueButton recordings
    tasks.rs, types.rs    tasks; types shared with the UI
  wwta-cli/src/main.rs  the wwta command-line tool
  wwta-update/src/      self-update format, client and the wwta-release publisher
  wwta-mcp/src/         MCP server: tool catalogue, backends, stdio entry and proxy
src-tauri/              the desktop app (see Architecture)
  src/                  lib.rs, commands.rs, worker.rs, ai.rs, ...
  tauri.conf.json       window, CSP, asset scope, bundles
  capabilities/         plugin permissions
  build.rs              Windows/macOS link flags, .env forwarding, UI file table
src/                    the React UI (see Frontend)
  views/ components/ store/ hooks/ lib/
tests/fixtures/         audio used by the CI smoke test
.github/                CI workflow and composite actions
```

## Contributing

### Adding a backend command

1. Write the function in [`commands.rs`](../../src-tauri/src/commands.rs) (or `ai.rs` /
   `slides.rs`) with `#[tauri::command]`. Return `CmdResult<T>` so errors reach the UI as text.
   Make it `async` or `#[tauri::command(async)]` unless it is very quick: plain synchronous
   commands run on the main thread.
2. Put the logic in `wwta-core` when it isn't about the window or app state, so it can be tested
   with `cargo test -p wwta-core`.
3. Register it in `tauri::generate_handler![…]` in [`lib.rs`](../../src-tauri/src/lib.rs).
4. Add a typed wrapper to `api` in [`src/lib/api.ts`](../../src/lib/api.ts). Arguments are
   camelCase on the JavaScript side and snake_case in Rust.
5. Add new types to both [`types.rs`](../../crates/wwta-core/src/types.rs) (with
   `#[serde(rename_all = "camelCase")]`) and [`src/lib/types.ts`](../../src/lib/types.ts).
6. Add a handler with the same name to [`src/lib/mock.ts`](../../src/lib/mock.ts), so `pnpm dev`
   keeps working.

### Adding an event

1. Add a constant to [`events.rs`](../../src-tauri/src/events.rs) and emit it with
   `app.emit(NAME, payload)`.
2. Add it to `EVENTS` and an `onX` helper in `api.ts`.
3. Subscribe in `useBackendEvents` in
   [`useAppEffects.ts`](../../src/hooks/useAppEffects.ts) and route it to a store.
4. Emit it from the mock too, if the UI depends on it.

### Habits that keep the codebase healthy

- When you change a recording row, call `events::recording_updated` so every view refreshes.
- Long work runs off the main thread and reports through events. Use an `Arc<AtomicBool>` cancel
  flag like the existing jobs.
- Don't hold the `db` mutex across an `await` or a long computation.
- Never send transcript text, file names or other user content in analytics events (see
  [Telemetry](Telemetry-reference.md)).
- Keep the UI usable by keyboard: shortcuts must not fire while typing (`isTypingTarget`), and
  overlays register their Escape handler with `pushEscape`.
- Comments in this codebase explain *why*. Follow the same style.

## Where to look in the code

| File | What's there |
|---|---|
| [`package.json`](../../package.json) | UI scripts and dependencies |
| [`vite.config.ts`](../../vite.config.ts) | Dev server port, build targets, Sentry source maps, Vitest config |
| [`Cargo.toml`](../../Cargo.toml) | Workspace members and build profiles |
| [`.cargo/config.toml`](../../.cargo/config.toml) | Platform compiler flags |
| [`rust-toolchain.toml`](../../rust-toolchain.toml) | Pinned Rust version |
| [`flake.nix`](../../flake.nix) | Nix dev shell |
| [`src-tauri/tauri.conf.json`](../../src-tauri/tauri.conf.json) | Dev and build commands, window, bundles |
| [`src-tauri/build.rs`](../../src-tauri/build.rs) | Build-time variables and the embedded UI file list |
| [`.env.example`](../../.env.example) | Build-time variables for local builds |
| [`crates/wwta-cli/src/main.rs`](../../crates/wwta-cli/src/main.rs) | The `wwta` CLI |
| [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) | CI and release pipeline |
| [`.github/actions/setup-native/action.yml`](../../.github/actions/setup-native/action.yml) | Native toolchain setup for CI |
| [`src/lib/mock.ts`](../../src/lib/mock.ts) | Browser mock backend |
| [`tests/fixtures/`](../../tests/fixtures) | Test audio |

## See also

- [Architecture](Architecture-reference.md): how the app is put together
- [Frontend](Frontend-reference.md): the React app and the mock backend
- [Updates and releases](Updates-and-releases-reference.md): signing keys, channels, the publish job
- [Transcription pipeline](Transcription-pipeline-reference.md): what the CLI's `transcribe` runs
