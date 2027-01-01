# What Was That About

A desktop app for Windows, Linux and macOS that turns recordings into text you can read, search and ask questions about. Speech recognition runs on your own computer. The AI features are optional and use the network, through OpenRouter or through a coding agent such as Claude Code that you already use. The app also downloads speech models, checks for updates and sends anonymous statistics and crash reports, which you can turn off. [Privacy](Privacy.md) lists all of it.

![A recording open in the app: the transcript on the left, an AI answer with clickable timestamps on the right, the waveform below](images/recording-light.png)

## Use the app

| Page | What it covers |
|---|---|
| [Getting started](Getting-started.md) | Install, pick a speech model, transcribe your first recording |
| [Speech models](Speech-models.md) | Which model to use for your language, installing without internet |
| [Importing recordings](Importing-recordings.md) | File formats, links, Adobe Connect and BigBlueButton meetings, Moodle courses, and recordings behind a login |
| [Reading and playback](Reading-and-playback.md) | The transcript, the player, correcting text |
| [Speakers](Speakers.md) | Who said what, naming people, saved voices |
| [Notes and tasks](Notes-and-tasks.md) | Notes on a moment, and a to-do list across recordings |
| [Search and topics](Search-and-topics.md) | Finding a moment in any recording |
| [AI features](AI-features.md) | Summaries, transcript fixes, Ask and Docs |
| [Using a local agent](Using-a-local-agent.md) | Running the AI features through Claude Code, Codex, Gemini CLI or Antigravity |
| [Slides](Slides.md) | Getting the slides out of a video |
| [Exporting](Exporting.md) | PDF, Word, Markdown, subtitles and data formats |
| [Connecting agents](Connecting-agents.md) | Let Claude Code, Codex, Cursor and other agents use your library |
| [Settings](Settings.md) | Every setting and its default |
| [Keyboard shortcuts](Keyboard-shortcuts.md) | All of them on one page |
| [Privacy](Privacy.md) | What leaves your computer, and when |
| [Troubleshooting](Troubleshooting.md) | Fixes for common problems |

## How it works inside

The technical docs explain each part of the app with a diagram, in plain language first and in detail after. You don't need to know Rust or machine learning to follow the first half of each page.

Start with [How it works](How-it-works.md). It follows one recording from file to answer and links to the rest:

| Page | The question it answers |
|---|---|
| [Audio decoding](How-audio-decoding-works.md) | How does any file become sound a model can read? |
| [Transcription](How-transcription-works.md) | How does sound become timed sentences? |
| [Choosing a model](How-model-selection-works.md) | How does the app know what runs well on my computer? |
| [Speaker detection](How-speaker-detection-works.md) | How does it tell voices apart? |
| [Storage](How-storage-works.md) | Where does everything live on disk? |
| [Search](How-search-works.md) | How does it find words, and meanings? |
| [AI features](How-the-AI-features-work.md) | What exactly is sent to the AI model? |
| [Interactive docs](How-interactive-docs-work.md) | How can AI-written pages run safely inside the app? |
| [Slide detection](How-slide-detection-works.md) | How are slides found in a video? |
| [The app shell](How-the-app-shell-works.md) | How do the interface and the engine talk to each other? |
| [Updates](How-updates-work.md) | How can a 110 MB app update with a small download? |
| [Building and releasing](Building-and-releasing.md) | How do I build it, test it and ship it? |

## Developer reference

For people who change the code. These pages go through the same parts in full, with the constants, data structures and file names.

| Page | What it covers |
|---|---|
| [Architecture](Architecture-reference.md) | Processes, crates, every command and event, the data folder. Start here |
| [Frontend](Frontend-reference.md) | Views, stores, the browser mock, the player, drawing long transcripts |
| [Data and search](Data-and-search-reference.md) | Tables, notes and tasks, text normalization, embeddings |
| [Transcription pipeline](Transcription-pipeline-reference.md) | Decoding, VAD settings, windows, both engines, word times, the queue |
| [Models and hardware](Models-and-hardware-reference.md) | The catalog, downloads, speed estimates, the recommendation rule |
| [Speakers](Speakers-reference.md) | Voice windows, clustering, remembered voices |
| [Adobe Connect](Adobe-Connect-reference.md) | The archive, Flash codecs, one timeline |
| [BigBlueButton](BigBlueButton-reference.md) | Links, the recording's files, protected servers, slides from `shapes.svg` |
| [Sign-in window](Sign-in-window-reference.md) | The browser window for sites with a login: its two web views, how results reach the app, the threat model, cookies |
| [Moodle](Moodle-reference.md) | Sign-in, the web service calls, finding recordings, BigBlueButton, web sessions |
| [AI and agent](AI-and-agent-reference.md) | The agent loop, its tools, context limits, attachments |
| [MCP server](MCP-reference.md) | The tools agents get, both transports, the security checks |
| [Local agents](Local-agents-reference.md) | ACP client, the tool bridge and relay, permission policy, Windows spawning, the fake agent |
| [Docs sandbox](Docs-sandbox-reference.md) | The frame, its security policy and the `window.WWTA` bridge |
| [Slides and exports](Slides-and-exports-reference.md) | The slide algorithm step by step, and each export format |
| [Updates and releases](Updates-and-releases-reference.md) | The manifest, deltas, rollback, publishing |
| [Telemetry](Telemetry-reference.md) | Every event and its properties, and how reports are scrubbed |
| [Development](Development-reference.md) | Running, testing, the CLI, CI, a map of the repository |

The screenshots in this wiki show the app's interface with a made-up demo library.
