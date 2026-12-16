# What Was That About: Wiki

Welcome to the documentation for **What Was That About**, a desktop app for Windows, Linux and
macOS. It turns recordings (lectures, meetings, podcasts, videos) into searchable, clickable
transcripts on your own computer. Optional AI features can then summarize them, list tasks,
answer questions and build small interactive study docs.

The wiki has two parts:

- **[User guide](#user-guide)**: how to use the app, written for everyone.
- **[Technical docs](#technical-docs)**: how the app works inside, written for developers who
  want to understand, build or change it.

![A recording open in the app: transcript on the left, AI overview on the right, player at the bottom](images/recording.png)

## The app in one picture

```mermaid
flowchart LR
    A["Audio or video file<br/>(or Adobe Connect link)"] --> B["Decode and clean up audio"]
    B --> C["Speech model<br/>(runs on your computer)"]
    C --> D["Transcript<br/>sentences + word timings"]
    D --> E["Library<br/>(SQLite on disk)"]
    E --> F["Read along and play"]
    E --> G["Search, topics, notes"]
    E --> H["Export<br/>PDF, Word, subtitles…"]
    E -. "optional, needs an<br/>OpenRouter key" .-> I["AI: summary, tasks,<br/>Ask, Docs, fixes"]
```

Everything left of the dotted line runs **offline**. The AI features only send text (never
your audio) to OpenRouter, and only when you use them.

## User guide

| Page | What you'll learn |
|---|---|
| [Getting started](user-guide/getting-started.md) | Install the app, first-run setup, pick and download a speech model, install models offline |
| [Importing recordings](user-guide/importing.md) | Add audio and video, supported formats, Adobe Connect meetings |
| [Transcripts and the player](user-guide/transcripts-and-player.md) | Read along, play any sentence, waveform, chapters, keyboard shortcuts, editing, speakers |
| [Search, topics and notes](user-guide/search-notes-topics.md) | Find anything across your library, browse by topic, take notes on any moment |
| [AI features](user-guide/ai-features.md) | Set up OpenRouter; Analyze, Fix transcript, Ask, Docs, semantic search; costs and what is sent |
| [Tasks](user-guide/tasks.md) | The library-wide to-do list built from your recordings |
| [Slides](user-guide/slides.md) | Find the slides shown in a video and export them |
| [Exporting](user-guide/exporting.md) | PDF, Word, Markdown, text, CSV, JSON and subtitles |
| [Settings and privacy](user-guide/settings-and-privacy.md) | Every setting, telemetry, updates, where your data lives |
| [FAQ and troubleshooting](user-guide/faq.md) | Common questions and fixes |

## Technical docs

Start with **Architecture**; every other page goes deeper into one part.

| Page | What it covers |
|---|---|
| [Architecture](technical/architecture.md) | The big picture: processes, crates, data flow, commands and events, app state, data folder |
| [Frontend](technical/frontend.md) | The React app: views, stores, the API layer and browser mock, player, waveform, transcript rendering |
| [Data and search](technical/data-and-search.md) | The SQLite library, notes and tasks storage, search and text normalization, embeddings |
| [Transcription pipeline](technical/transcription-pipeline.md) | Decoding, resampling, voice activity detection, chunking, the speech engines, word timings |
| [Models and hardware](technical/models-and-hardware.md) | Model catalog, downloads and verification, recommendations, speed estimates, the GGML converter |
| [Speakers](technical/speakers.md) | How the app tells speakers apart |
| [Adobe Connect](technical/adobe-connect.md) | Reading Connect archives: FLV streams, old Flash codecs, one mixed timeline |
| [AI and the agent](technical/ai-and-agent.md) | The OpenRouter client, Analyze, Fix, context sizing, the Ask/Docs agent and its tools |
| [Docs sandbox](technical/docs-sandbox.md) | How generated docs are written, stored and shown safely |
| [Slides and exports](technical/slides-and-exports.md) | Slide detection in video, and how each export format is built |
| [Updates and releases](technical/updates-and-releases.md) | The self-updater, signing, binary deltas, release channels, CI publishing |
| [Telemetry](technical/telemetry.md) | Anonymous analytics and crash reports: what is sent and how it is scrubbed |
| [Development](technical/development.md) | Build from source, run the UI without the backend, tests, the CLI, CI, repo map |

## Screenshots

| | |
|---|---|
| ![Library](images/library.png) **Library**: all your recordings | ![Ask](images/ask.png) **Ask**: answers with clickable citations |
| ![Docs](images/docs.png) **Docs**: interactive pages made from a transcript | ![Tasks](images/tasks.png) **Tasks**: to-dos picked out of recordings |
| ![Search](images/search.png) **Search** across every recording | ![Models](images/models.png) **Models** ranked for your computer |
| ![Persian transcript](images/rtl.png) **Right-to-left** languages | ![Dark theme](images/dark.png) **Dark theme** |

## Contributing to the docs

These pages live in [`docs/`](.) in the repository. Fix a mistake or add a page with a normal
pull request. Diagrams are written in [Mermaid](https://mermaid.js.org/), which GitHub renders
inline. Screenshots come from the browser build of the UI, which runs on built-in demo data
(see [Development](technical/development.md#1-ui-only-in-a-browser-pnpm-dev)).
