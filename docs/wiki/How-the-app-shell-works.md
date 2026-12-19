# How the app shell works

## In short

The window you see is a web page. It can't read files or run speech models. For that it sends a *command* to the Rust side, which does the work and returns a result. If the work takes a while, the Rust side sends *events* along the way, and the page updates itself.

```mermaid
sequenceDiagram
    participant P as Page (TypeScript)
    participant S as Shell (Rust)
    participant W as Transcription thread
    P->>S: command: transcribe(recording)
    S->>W: add to the queue
    S-->>P: ok
    W-->>P: event: loading the model
    W-->>P: event: 20%, three new sentences
    W-->>P: event: 45%, four new sentences
    W->>S: save the transcript
    W-->>P: event: done
```

[Tauri](https://tauri.app) provides the window and this connection. It uses the web view that comes with the system (WebView2 on Windows, WebKit on Linux and macOS), so the app doesn't ship a browser.

## What runs where

```mermaid
flowchart TB
    subgraph page["Web view"]
        react["React interface"]
    end
    subgraph rust["Rust process"]
        cmd["Commands"]
        worker["Transcription thread<br/>one job at a time"]
        async["Async tasks<br/>AI requests, downloads"]
        scan["Slide scans"]
        media["Media server<br/>Linux only"]
        state[("Shared state:<br/>database, settings,<br/>loaded model")]
    end
    probe["GPU check<br/>a short-lived copy of the app"]
    ff["ffmpeg"]
    react <--> cmd
    cmd --> worker & async & scan
    worker & async & scan --> state
    media --> react
    rust --> probe
    scan --> ff
```

**The transcription thread** owns the queue and the loaded speech model. Speaker detection runs there as well.

**The GPU check** is a second copy of the app that lists your graphics cards and exits. Asking for that list loads the graphics driver, which can use hundreds of megabytes and wake a sleeping card in a laptop. In a separate process, all of that is gone a moment later. It also means a broken driver can't hang the app.

**The media server** exists because the web view on Linux can't play files through Tauri. It listens only on this computer, on a random port. Each file gets its own random address, and only files in your library can have one.

## Commands and events

Every command is a function in [`commands.rs`](../../src-tauri/src/commands.rs) or [`slides.rs`](../../src-tauri/src/slides.rs), and each has a typed wrapper in [`api.ts`](../../src/lib/api.ts).

| Event | Sent when |
|---|---|
| `transcription://progress` | A job moves on, with any new sentences |
| `speakers://progress` | Speaker detection moves on |
| `slides://progress` | A slide scan moves on |
| `model://progress` | A model is downloading or converting |
| `llm://stream` | Part of an AI answer arrives, or the model does something |
| `transcript://fix-progress` | A batch of AI fixes is saved |
| `library://recording-updated`, `library://recording-deleted` | A recording changed |
| `tasks://changed` | An analysis added tasks |
| `update://status` | The updater's state changed |

### Adding a command

1. Put the work in `wwta-core`, with a test.
2. Add a `#[tauri::command]` function that calls it and list it in `generate_handler!` in [`lib.rs`](../../src-tauri/src/lib.rs).
3. Add a wrapper in `api.ts`, and types in `types.ts` if needed.
4. Add a version to [`mock.ts`](../../src/lib/mock.ts), so the interface also works in a browser.

## The interface

The interface is React with [Zustand](https://github.com/pmndrs/zustand) stores. A store is a small object that holds one subject, such as the player, the open recording or the settings. Components read the parts they need and redraw only when those change. This matters for playback, where the time changes many times per second and thousands of sentences are on the page.

| Folder | Contents |
|---|---|
| `src/views` | One file per page: library, recording, tasks, settings and so on |
| `src/components` | The parts pages are made of |
| `src/store` | The stores |
| `src/lib` | Logic without a screen, most of it tested |

There is no browser-style address bar or router. The `app` store holds which page is open.

### Working on the interface without Rust

`pnpm dev` opens the interface in a normal browser. When it isn't running inside Tauri, `api.ts` sends every command to `mock.ts`, an imitation of the engine with demo recordings. You can import, transcribe, chat and scan for slides there. It's the fastest way to change the interface, and the screenshots in this wiki were made with it.

## Security

- The page's Content Security Policy allows no remote scripts and no direct connections to the internet. All network requests come from the Rust side.
- The page can read files only in the app's library and attachments folders, plus the recordings you imported.
- Generated docs run in [a locked frame](How-interactive-docs-work.md#running-a-doc-safely).
- The sign-in window shows outside sites in a web view that can't send the app any command. The app asks it once a second what recordings it shows and checks the answer. [Sign-in window](Sign-in-window-reference.md) has the details.
- Of the browser's permissions, the app grants only the microphone, for voice messages.

## Telemetry

Anonymous usage events go to a file first and are sent in batches, so they survive being offline. At most 2,000 wait there. Error reports pass through a filter that removes paths and keys. The app contains no keys for either service unless they are set at build time. [Privacy](Privacy.md) lists what is and isn't sent.

## Where it is in the code

| File | What it does |
|---|---|
| [`lib.rs`](../../src-tauri/src/lib.rs) | Startup and the list of commands |
| [`state.rs`](../../src-tauri/src/state.rs) | Shared state |
| [`events.rs`](../../src-tauri/src/events.rs) | Event names |
| [`worker.rs`](../../src-tauri/src/worker.rs) | The transcription thread |
| [`sysinfo.rs`](../../src-tauri/src/sysinfo.rs) | The GPU check and other facts about the computer |
| [`media_server.rs`](../../src-tauri/src/media_server.rs) | Playing media on Linux |
| [`telemetry.rs`](../../src-tauri/src/telemetry.rs) | Usage events and crash reports |

## Every detail

The developer reference goes deeper: [Architecture](Architecture-reference.md), [Frontend](Frontend-reference.md) and [Telemetry](Telemetry-reference.md).
