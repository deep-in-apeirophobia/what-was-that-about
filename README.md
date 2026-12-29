# What Was That About

A desktop app for Windows, Linux and macOS that transcribes audio and video **on your own
computer** (English, Chinese, Arabic, German, Dutch, Japanese and Persian, plus the 99 languages
Whisper knows), then helps you find out what was said: read along while it plays,
click any sentence to hear it, search across all your recordings, and (optionally, with an
OpenRouter key) get summaries, chapters, tags, answers with clickable citations, and small
interactive HTML docs generated from the transcript.

Everything except the optional AI features works **offline**. Speech models are not bundled;
the app downloads them on first use, or you can import files you downloaded yourself.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/wiki/images/recording-dark.png">
  <img alt="A recording open in the app: the transcript on the left, an AI answer with clickable timestamps on the right, the waveform below" src="docs/wiki/images/recording-light.png">
</picture>

**[Download](https://github.com/deep-in-apeirophobia/what-was-that-about/releases)** ·
**[User guide](docs/wiki/Home.md)** · **[How it works](docs/wiki/How-it-works.md)** ·
**[Build from source](#build-from-source)**

## Screenshots

| | |
|---|---|
| ![Summary tab with action items](docs/wiki/images/summary.png) | ![Speaker list with three named people](docs/wiki/images/speakers.png) |
| **Summary, chapters and action items** from the AI model you choose | **Who said what**, worked out on your computer |
| ![Ask page with an answer citing recordings](docs/wiki/images/ask-library.png) | ![Search results for a word](docs/wiki/images/search.png) |
| **Ask your whole library**, with links to the exact moments | **Search** transcripts, notes and topics |
| ![Slides found in a video](docs/wiki/images/slides.png) | ![Export window with a PDF preview](docs/wiki/images/export.png) |
| **Slides** found in a video, with the times they were shown | **Export** to PDF, Word, Markdown, subtitles and more |
| ![Tasks page](docs/wiki/images/tasks.png) | ![Speech models page](docs/wiki/images/models.png) |
| **Tasks** from all recordings in one list | **Speech models** ranked for your language and computer |

The screenshots show a made-up demo library.

## Speech models

Pick the language you transcribe in (**Models**, **Settings** or the first-run screen; English
by default). The app then lists the models for that language, ranked by accuracy and by what
runs well on your computer, and marks the one it recommends: the most accurate model that
transcribes faster than real time here (an hour of audio in under an hour; while a speed is
only estimated, it needs a 1.3× margin to count; models within half a point of accuracy count as
equal, and the faster one wins). Unless you pick
a default model, that's the one transcriptions use; a default you pick applies whenever the
language is one it handles, and the app never falls back to a model for another language. Each model shows
its accuracy for your language and how long an hour of audio takes on this computer, at first
estimated (see below), then measured from your own transcriptions.

| Model | Languages | Runs on | Download | License |
|---|---|---|---|---|
| [Parakeet TDT 0.6B v2](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) (NVIDIA) | English | CPU | 661 MB | CC-BY-4.0 |
| [Parakeet Ultra](https://huggingface.co/moondream/parakeet-ultra) (Moondream, from NVIDIA Parakeet v3) | 25 European languages incl. German, Dutch | CPU | 671 MB | CC-BY-4.0 |
| [Cohere Transcribe](https://huggingface.co/CohereLabs/cohere-transcribe-03-2026) | 14 languages incl. English, German, Dutch, Chinese, Japanese, Arabic | CPU | 2.9 GB | Apache-2.0 |
| [Qwen3-ASR 0.6B](https://huggingface.co/Qwen/Qwen3-ASR-0.6B) | 30 languages + 22 Chinese dialects | CPU | 987 MB | Apache-2.0 |
| [X-ASR Zipformer](https://github.com/Gilgamesh-J/X-ASR) | Mandarin, English | CPU | 176 MB | Apache-2.0 |
| [FireRedASR2](https://github.com/FireRedTeam/FireRedASR2S) | Mandarin, Chinese dialects, English | CPU | 1.2 GB | Apache-2.0 |
| [FastConformer Arabic](https://huggingface.co/nvidia/stt_ar_fastconformer_hybrid_large_pc_v1.0) (NVIDIA) | Arabic (MSA) | CPU | 136 MB | CC-BY-4.0 |
| [Parakeet Japanese](https://huggingface.co/nvidia/parakeet-tdt_ctc-0.6b-ja) (NVIDIA) | Japanese | CPU | 656 MB | CC-BY-4.0 |
| [Kotoba-Whisper v2.0](https://huggingface.co/kotoba-tech/kotoba-whisper-v2.0) | Japanese | GPU (or CPU, slowly) | 538 MB | Apache-2.0 |
| [Whisper large-v3 turbo](https://huggingface.co/openai/whisper-large-v3-turbo) (OpenAI) | 99 languages | GPU (or CPU, slowly) | 874 MB | MIT |
| [Whisper large-v3](https://huggingface.co/openai/whisper-large-v3) (OpenAI) | 99 languages | GPU (or CPU, slowly) | 1.1 GB | MIT (Apache-2.0 on its HF card) |
| [Taraneh-WLarge](https://huggingface.co/areffarhadi/Taraneh-WLarge) | Persian | GPU (or CPU, slowly) | 6.2 GB → 1.7 GB on disk | MIT |
| [TinyASR Persian](https://huggingface.co/TelegramMessenger/TinyASR) (Telegram) | Persian | CPU | 38 MB | Apache-2.0 |

TinyASR Persian replaces Shenava Koochik. If Shenava is installed, the app downloads TinyASR when it
starts and deletes Shenava after TinyASR has transcribed a recording.

All of them may be used commercially. TinyASR runs through its own
[Rust library](https://github.com/dkaraush/tinyasr); the other CPU models run through
[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) as int8 ONNX exports made by the sherpa-onnx
project (the FastConformer Arabic export is a community one whose repository declares no licence of
its own; NVIDIA's CC-BY-4.0 still covers the weights); GPU models run through whisper.cpp
with **Vulkan** (Windows/Linux, any modern GPU) or **Metal** (macOS). CC-BY-4.0 models are
NVIDIA's (or Moondream's) work, converted to ONNX and quantized; the model cards in the app say
so, and neither NVIDIA nor Moondream endorses this app. Every file is downloaded from a pinned
Hugging Face commit; model weights (and every file of the new models) are checked against their
SHA-256, while a few small text files of the Persian models are only size-checked.

Models considered and left out: Moonshine for non-English languages (its Community License
requires registration and a "Powered by Moonshine AI" notice for commercial use),
Belle-whisper (research-only), Haas-ja (needs a newer sherpa-onnx than the app uses), Canary-1B,
Granite Speech, Voxtral and Kyutai STT (no export for the app's runtimes).

**How accuracy is compared.** Error rates only compare within a language, each from one public
benchmark: English, German and Dutch from the [Open ASR
Leaderboard](https://huggingface.co/spaces/hf-audio/open_asr_leaderboard) (2026 method), Chinese
from WenetSpeech test_meeting (CER), Arabic from the [Open Universal Arabic ASR
Leaderboard](https://huggingface.co/spaces/elmresearchcenter/open_universal_arabic_asr_leaderboard),
Japanese from asr-ja-bench (weighted CER) and Persian from FLEURS. Models without a published
number for a language are listed after those with one.

**How speed is estimated.** CPU speeds in the catalog were measured on an 8-vCPU AMD EPYC cloud
server; the app runs a half-second CPU benchmark once per version and scales them by your CPU's
score. GPU speeds were measured on an RTX 3070 Laptop GPU and scaled by a rough class of your GPU
(name and memory). A model whose memory needs exceed your RAM or GPU memory is marked. After a
model transcribes a recording longer than a minute, its measured speed replaces the estimate.
Measured on the reference CPU (multiples of real time, VAD included): X-ASR 26×,
FastConformer Arabic 23×, Parakeet Japanese 13×, Parakeet v2 and Ultra 10×, Cohere 4×, Qwen3-ASR
3×, FireRedASR2 2×, Whisper models 0.4–0.6× (they need a GPU). TinyASR Persian is listed at 20×,
from a run at 19–24× on an 8-core Ryzen 7 5800H. On the RTX 3070 Laptop GPU, with
word timings: Whisper turbo 8×, large-v3 and Taraneh 5–7×.

Taraneh is published as PyTorch safetensors; the app converts it on your machine into a
whisper.cpp model (Q8_0 by default, or F16). The converter is a Rust port of whisper.cpp's
`convert-h5-to-ggml.py` + `quantize` and produces byte-identical files, so no Python is needed.

**Offline / manual install:** every model card lists the exact file URLs. Download them on any
computer, copy them over, and use **Import files…**. For Taraneh you can also import a
ready-made whisper.cpp `ggml-*.bin`. Downloads resume after interruptions.

## Features

- Import audio or video by drag and drop (mp3, m4a/aac, wav, flac, ogg (Vorbis or Opus), opus,
  webm, mp4, mkv, flv…), or from a link: a media file, an Adobe Connect or a BigBlueButton
  recording. A whole Moodle course's recordings can be imported at once (see below).
  Everything here, Opus included, is decoded natively and streamed, so long lectures don't need
  much memory. Rarer formats the native decoder can't read (wma, amr, 3gp) are decoded through
  the web view.
- Recordings behind a login: **Sign in to a site…** opens a small browser window. Sign in to
  your portal, open the lecture's page, and the window lists the recordings on it (videos,
  audio, media links, Adobe Connect and BigBlueButton links) for import with that window's
  cookies. The sites get no access to the app
  ([details](docs/wiki/Importing-recordings.md#from-a-site-that-needs-a-login)).
- Local transcription with sentence-level segments and word timings (Silero VAD + DTW alignment
  for Whisper), Persian digits for spoken numbers, Chinese and Japanese transcripts without
  stray spaces, editable segments.
- Player with waveform, chapters, speed control and karaoke-style highlighting; click a sentence
  to play it. Keyboard: <kbd>Space</kbd> play/pause, <kbd>←</kbd>/<kbd>→</kbd> ±5 s,
  <kbd>Shift</kbd>+<kbd>←</kbd>/<kbd>→</kbd> previous/next sentence, <kbd>Ctrl/⌘ K</kbd> search,
  <kbd>Ctrl/⌘ F</kbd> find in transcript, <kbd>?</kbd> all shortcuts.
- Library search that ignores Arabic/Persian letter variants, diacritics and ZWNJ; tag browser
  across recordings; "related sections" (lexical offline, semantic with embeddings).
- Notes on any stretch of a recording: select text across sentences (or use a sentence's
  menu) and write a markdown note with links, colors and links to moments in other recordings
  ("Copy link to this moment"). Notes appear inline, in a Notes tab, as waveform pins, on a
  library-wide Notes page, in search, in exports, and as context for AI answers. They are
  anchored by time, so they survive re-transcription.
- Speakers: a small on-device speaker model labels who spoke when. Rename, merge or split
  speakers, show or play only one of them, and let the app recognize a remembered voice in
  other recordings ([details](docs/wiki/Speakers.md)).
- Slides: find the slides shown in a video (or an Adobe Connect or BigBlueButton screen share)
  with ffmpeg, each with every time it was on screen, or take a BigBlueButton recording's own
  slides with their times. Export them as a PDF, images or Markdown with what was said next to
  each one ([details](docs/wiki/Slides.md)).
- Export as PDF, Word, Markdown, plain text, CSV, JSON or SRT/WebVTT subtitles, with a live
  preview. Choose whether timestamps, speaker names, the AI summary, your notes and slides go in.
  PDFs embed the Vazirmatn font (OFL, `assets/fonts/`), so Persian text prints correctly.

### Importing from a link

**Import from link…** in the sidebar takes three kinds of link:

- **A media file:** a direct link to an mp3, mp4, webm or other file the app reads.
- **A BigBlueButton recording:** see below.
- **An Adobe Connect recording:** see below.

### BigBlueButton recordings

Paste the address of the recording's playback page
(`https://<server>/playback/presentation/2.3/<record id>`; older `2.0/playback.html?meetingId=…`
links work too), a link to one of its files (`https://<server>/presentation/<record id>/…`), or the
play link of a recording in a Moodle BigBlueButton activity (`…/mod/bigbluebuttonbn/bbb_view.php?…&href=…`).
The app reads `metadata.xml` for the meeting name, which becomes the title, and downloads the
meeting audio: `video/webcams.webm`, else `video/webcams.mp4`, else `audio/audio.webm`, `.ogg` or
`.opus` for old recordings. Only BBB's "presentation" playback format is supported.

The slides come with it: the app reads `shapes.svg`, which says which slide image was shown when,
downloads each image once and lists it with every time it was on screen, without running slide
detection. If the meeting had a screen share (`deskshare/deskshare.webm`), it is downloaded too,
and **Find slides** in the Slides tab scans it.

Servers with BBB's "protected recordings" turned on answer a pasted link with a login page or an
error; the app says so and stops. See the
[BigBlueButton reference](docs/wiki/BigBlueButton-reference.md) for the details.

### Adobe Connect recordings

Four ways to bring in a Connect meeting. The easiest: open the recording in **Sign in to a
site…** and choose **Import**. The others:

1. **Link:** click **Import from link…** and paste the recording's address. If the recording
   requires a login, open it in your browser first and copy the address from there (it then
   contains `?session=…`); the app downloads the source archive with that session.
2. **Source archive:** add `/output/download.zip?download=zip` to the recording link, download
   the ZIP, and drop it onto the app (an extracted folder works too).
3. **MP4 export:** newer Connect versions can export MP4, which imports like any video.

The archive holds one Flash video (FLV) file per stream; the app reads `mainstream.xml` for
when each speaker's stream started, decodes the voice streams (Speex, Nellymoser, AAC, MP3)
and mixes them onto one timeline, so transcript timestamps follow the meeting. Screen-share
video isn't used for the transcript, but it can be scanned for slides.

### Moodle courses

**Import → Moodle course…** signs in to a Moodle site the way the Moodle app does (address, then
username and password), lists a course's recordings by section and imports the ones you pick:
audio and video files in files, folders and pages, links to media files, Adobe Connect
recordings, and BigBlueButton recordings (these import once BigBlueButton links are supported).
YouTube and Aparat links are listed but not imported. Recordings already in the library are
marked, so the next visit offers only new lectures.

The app stores the site's sign-in token in `moodle-sites.json` (readable only by you on Linux and
macOS), never the password. Sites that sign in through single sign-on aren't supported yet.
BigBlueButton and Adobe Connect recordings need a short web session from Moodle, which requires
https, a non-administrator account, and at most one session per 6 minutes
([details](docs/wiki/Moodle-reference.md)).

### AI features (optional, OpenRouter)

Paste an [OpenRouter](https://openrouter.ai/keys) API key in **Settings** and pick a model.
The model and its reasoning effort can also be changed from the Analyze button's dropdown;
both apply to every AI feature.
Ask and Docs need a model that supports tool calling; the model list only shows those.
Cheap defaults: `deepseek/deepseek-v4-flash`, `openai/gpt-6-luna`, `anthropic/claude-haiku-5.5`.
A one-hour recording is roughly 40k tokens, a fraction of a cent with these models.

- **Analyze:** title, summary, key points, chapters, topic tags with the segments that discuss
  them, action items and suggested questions.
- **Tasks:** Analyze also picks out what someone has to do after the recording: assignments,
  readings, projects, exam prep, follow-ups. Each item gets a kind, a priority (most important
  first), who it's for, the moment it was said, and a deadline when one can be worked out.
  Relative deadlines ("by Friday", "in two weeks") are counted from the day the recording was
  added to the library; ones that depend on an unknown schedule ("next session") keep the
  words without a date. Add items to the library-wide **Tasks** page from the recording's
  Summary, one at a time or all at once, or turn on **Settings → Add action items to Tasks**
  to add them after every analysis. On the Tasks page, tasks are grouped by deadline (overdue,
  today, next 7 days, later, none) and can be ticked off, edited, rescheduled, filtered by kind
  or text, or written by hand; each one links back to where it was said. Tasks stay when their
  recording is deleted.
- **Ask:** chat about one recording or the whole library. The model looks things up instead
  of getting every transcript pasted in: it can list recordings, search transcripts and notes,
  read a recording's overview, its whole transcript or a range of segments, the user's notes
  and earlier docs. The chat shows what it is reading. Answers cite segments like `[12]`, and
  clicking a citation plays that moment. Keep as many separate conversations as you like
  (switch, rename or delete them from the bar above the chat). Attach images (picker, drag and
  drop onto the chat, or paste) and voice messages (record with the mic button or attach an
  audio file):
  - models that accept images or audio get the files themselves;
  - otherwise a voice message is transcribed first with your installed speech model, and an
    image is described by the newest OpenAI Luna model on OpenRouter (`openai/gpt-6-luna` if
    the model list can't be loaded), and the chat model gets that text.
- **Long conversations and long recordings:** the app sizes every request to the model's
  context window (at most ~256k tokens). When a conversation gets long, older messages are
  summarized and the summary is sent instead of them (a divider in the chat marks the spot);
  while the model works, tool output it no longer needs is dropped. Ask and Docs read long
  transcripts in parts. For Analyze, a transcript that doesn't fit is condensed section by
  section into notes that keep segment ids, so citations still work; the notes are cached per
  recording and redone only for edited sections.
- **Fix transcript:** the model corrects recognition errors (misheard words, half-spaces,
  spelling, punctuation) and keeps the spoken style. Analyze runs the fix first when the
  transcript has no AI fixes yet; the Analyze button's menu runs the fix or the analysis on
  its own. The recognized text is kept: corrected
  words are highlighted (toggle in the transcript toolbar), hovering one shows what was heard,
  and a sentence or the whole transcript can be restored. Search, AI answers and exports use
  the corrected text; JSON exports also include the recognized text.
- **Docs:** the model loads a design guide for the kind of doc (mind map, timeline, flashcards,
  quiz, minutes, glossary or a general report; see `crates/wwta-core/src/agent/skills`),
  gathers the content with the same tools, and writes a self-contained HTML/JS page shown
  inside the app. The model writes the doc as a file: it saves a skeleton, reads the
  transcript in parts and adds to the file after each part, then checks it; revisions edit
  the file in place. Docs run in a sandboxed iframe on their own origin with a
  Content-Security-Policy that blocks all network access; they can only read the transcript
  through a small `window.WWTA` bridge and ask the player to seek.
- **Semantic search:** optional embeddings (default `baai/bge-m3`) for meaning-based search and
  related sections.

Only what a feature needs is sent to OpenRouter, and only when you use it: transcript text,
your notes and chat, plus images and audio you attach to a question, and (where semantic search
is on) the words you search for. Voice messages and attached audio go to OpenRouter only when the
chosen model accepts audio (otherwise they're transcribed on your computer). The app never
sends a recording's audio on its own, only a file you attach yourself.

## Privacy and telemetry

Official builds send **anonymous** usage statistics (PostHog) and crash reports (Sentry). Both
are on by default and can be turned off in **Settings → Privacy** (or on the first-run screen).

- **Sent:** a random install id, app version and build number, OS, CPU/RAM/GPU model, app
  opens, the transcription language, which speech and AI models are used, file formats,
  recording lengths (in seconds, and bucketed), transcription speed, AI request latency/token counts/cost, and
  counts (searches, notes, tasks and their kinds, exports, images and voice messages attached
  to questions). Once per
  app version, a hardware profile: a CPU benchmark score, GPU memory and how fast each speech
  model would run on the computer (only after the statistics notice was shown in an earlier
  session, or after you set the switch in Settings yourself).
- **Never sent:** audio, transcripts, notes, task text, chat, attachments, generated docs, recording titles,
  file names or paths, search text, API keys, or Moodle site addresses, course names and tokens. Crash reports are scrubbed of paths and tokens.
- Events queue on disk while offline and are sent later; turning statistics off deletes the queue.
- Builds without `POSTHOG_KEY` / `SENTRY_DSN` (e.g. your own, see `.env.example`) contain no
  telemetry at all.
- Separately from telemetry, release builds check GitHub for updates shortly after launch and
  every 6 hours (Settings → Updates → Update automatically, on by default). The check downloads a
  small signed file and sends nothing about you or your library; offline, it fails silently.

## Install

Get installers from [Releases](https://github.com/deep-in-apeirophobia/what-was-that-about/releases)
or from the artifacts of the latest [CI run](https://github.com/deep-in-apeirophobia/what-was-that-about/actions).
Every push to `main` publishes a **stable** release, every push to `dev` a **nightly** one
(marked pre-release).

- **Windows 10/11:** `.exe` (per-user installer) or `.msi`. The installers aren't code-signed
  yet, so SmartScreen may warn ("More info → Run anyway"). GPU transcription uses Vulkan, which
  ships with current NVIDIA/AMD/Intel drivers. Without it the app still runs, and CPU models work.
- **Linux:** `.AppImage`, `.deb` or `.rpm`. Needs `libvulkan1` (`vulkan-loader` on Fedora) for
  Whisper. On NixOS use `appimage-run`, or build from source with `nix develop`.
- **macOS 11+:** `.dmg` (Apple Silicon and Intel). Builds aren't notarized: right-click the app →
  Open the first time, or run `xattr -dr com.apple.quarantine "/Applications/What Was That About.app"`.

### Updates

Installed apps update themselves from the release channel they came from (switch between
**Stable** and **Nightly** in **Settings → Updates**, where automatic updates can also be turned
off). The app checks GitHub every few hours, downloads in the background and installs on the next
restart; a UI-only update can be applied by reloading the window instead.

Updates are split so they stay small:
- **Interface** (the web UI, ~700 KB): only the files that changed are downloaded, usually a
  couple of hundred KB.
- **App core** (the native executable, ~110 MB): only republished when Rust code changes, and
  then downloaded as a binary delta (a few MB) from the version you have. A full download
  (~25 MB compressed) is the fallback.

Deltas apply to executables the updater installed itself and to the executable of the release
that last changed the app core. An install made from the installer of a UI-only release, an
AppImage (its copy of the executable is patched for the bundled libraries) or an `.rpm` gets one
full download at its first app-core update; later updates are deltas.

Manifests must be signed (builds without the public key never update) and every download is
checked against its SHA-256. An update that fails to reach a working window three times is
rolled back and skipped. Platform notes:
- **Windows** replaces the executable in place, which needs the default per-user `.exe` install
  (an `.msi` install to Program Files gets a download link instead). The previous executable is
  kept until the new one has opened a window. A new executable that crashes before any of the
  app's code runs (a missing system DLL, say) can't roll itself back; reinstall in that case.
- **Linux:** the downloaded executable lives in `~/.local/share/com.whatwasthatabout.desktop/updates`
  and the installed one (AppImage, deb, rpm) hands over to it at launch.
- **macOS:** interface updates install themselves; app-core updates link to the new disk image
  for now.

Local and pull-request builds don't update themselves.

## Troubleshooting

- **First Whisper run is slow on NVIDIA:** the driver compiles Vulkan shaders once (can take a
  couple of minutes) and caches them; later runs are fast.
- **Laptops with two GPUs:** the app picks the discrete GPU with the most memory. The Models page
  shows which device is used.
- **Linux audio playback:** WebKitGTK plays audio through GStreamer. If a format won't play,
  install `gst-plugins-good`/`gst-libav` (or use the AppImage, which bundles them); the app also
  falls back to the decoded WAV.
- **Logs:** see the app's log directory (`%LOCALAPPDATA%\com.whatwasthatabout.desktop\logs` on
  Windows, `~/.local/share/com.whatwasthatabout.desktop/logs` on Linux,
  `~/Library/Logs/com.whatwasthatabout.desktop` on macOS).

## Build from source

Prerequisites: Rust (stable), Node 22 + pnpm, CMake, a C/C++ toolchain, and
- Windows: Visual Studio 2022 Build Tools (C++), the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home)
  (`VULKAN_SDK` set), LLVM/Clang for bindgen. Clone into a short path (e.g. `C:\src\wwta`):
  whisper.cpp's nested CMake build otherwise exceeds the 260-character path limit.
- Linux: `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libsoup-3.0-dev libssl-dev clang
  libclang-dev`, plus the Vulkan SDK (or distro `libvulkan-dev` + `glslc`). NixOS: `nix develop`.
- macOS: Xcode command line tools.
- NixOS / Nix: `nix develop` gives a shell with everything (the flake is pinned; run all the
  commands below inside it, including the built app, so it finds WebKitGTK, GStreamer and the
  GPU drivers).

```sh
pnpm install
pnpm tauri dev          # run the app
pnpm tauri build        # installers in target/release/bundle
pnpm dev                # UI only, in a browser, against an in-memory mock backend
```

The first build downloads sherpa-onnx's prebuilt libraries and compiles whisper.cpp (several
minutes). To compile telemetry into a local build, copy `.env.example` to `.env` and fill it in.

### Command-line tool

`crates/wwta-cli` builds a `wwta` binary that uses the same engine:

```sh
cargo run --release -p wwta-cli -- info
cargo run --release -p wwta-cli -- install tinyasr-fa --models-dir ./models
cargo run --release -p wwta-cli -- transcribe talk.mp3 --model tinyasr-fa --model-file ./models/tinyasr-fa/fa.tzf.gz
cargo run --release -p wwta-cli -- transcribe talk.mp3 --model whisper-large-v3-turbo --model-file ./models/whisper-large-v3-turbo/ggml-large-v3-turbo-q8_0.bin --language de
cargo run --release -p wwta-cli -- bench                                           # CPU benchmark score
cargo run --release -p wwta-cli -- convert ./Taraneh-WLarge ./ggml-model-q8_0.bin   # HF safetensors -> whisper.cpp
cargo run --release -p wwta-cli -- decode meeting.zip meeting.wav                   # Adobe Connect archive -> WAV
```

### Tests

```sh
cargo test -p wwta-core                    # core library (no native engines needed)
cargo test -p wwta-update --all-features   # update packs, deltas, signatures
pnpm test                                  # UI logic
```

### Releases

CI publishes releases from `main` (stable) and `dev` (nightly): the `publish` job in
`.github/workflows/ci.yml` builds the update packs with `wwta-release` (`crates/wwta-update`),
creates the release and then points the channel's `channel-<name>` pre-release at it (its
`channel.json` is what installed apps read; don't delete those releases). One-time setup:

```sh
cargo run -p wwta-update --features publish --bin wwta-release -- keygen
```

Store the private key as the repository secret `WWTA_UPDATE_SIGNING_KEY` and the public key as
the repository variable `WWTA_UPDATE_PUBKEY` before pushing to `main` or `dev`: release runs
fail early without them (builds compiled without the public key would never update). Build numbers are the workflow's run
numbers, so keep `ci.yml`'s name.

## Architecture

[How it works](docs/wiki/How-it-works.md) explains each part in plain language with diagrams, and
the [developer reference](docs/wiki/Home.md#developer-reference) has every detail. In short:

```
crates/wwta-core     audio decode/resample (Symphonia), Silero VAD + engines (sherpa-onnx, whisper.cpp),
                     safetensors→GGML converter, model catalog/downloads, SQLite library, search,
                     speaker detection, slide detection,
                     OpenRouter client, the Ask/Docs agent (tools, context compaction, doc guides),
                     exports
crates/wwta-cli      headless CLI (also the CI smoke test)
crates/wwta-update   self-update: release manifests, frontend packs, zstd binary deltas, signing,
                     the `wwta-release` publisher
src-tauri            Tauri v2 app: commands, transcription queue, wwta-doc:// protocol for docs,
                     updater (serves a downloaded UI over the compiled-in one)
src                  React 19 + TypeScript UI (Vite, Tailwind, wavesurfer.js, zustand)
```

Some implementation notes:
- Whisper runs on VAD-aligned chunks of up to ~20 s. whisper.cpp's built-in VAD doesn't remap
  token timestamps, so this keeps word timings exact.
- On Linux, whisper.cpp is compiled with `-D_GLIBCXX_USE_CXX11_ABI=0` to match sherpa-onnx's
  prebuilt libraries (see `.cargo/config.toml`). On Windows everything uses the static CRT, and
  `vulkan-1.dll` is delay-loaded so the app starts on machines without GPU drivers.

## Credits

- Speex decoding by [oxideav-speex](https://github.com/OxideAV/oxideav-speex) (MIT), Nellymoser
  by [Ruffle's nellymoser-rs](https://github.com/ruffle-rs/nellymoser) (MIT).
- Taraneh-WLarge by Aref Farhadipour (University of Zurich), MIT, based on OpenAI Whisper (MIT).
- [TinyASR](https://github.com/dkaraush/tinyasr) by Telegram, Apache-2.0.
- Shenava Koochik by Reza2kn / PersianML, Apache-2.0 (its rules for writing Persian numbers).
- [whisper.cpp](https://github.com/ggml-org/whisper.cpp) (MIT), [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)
  (Apache-2.0), [Silero VAD](https://github.com/snakers4/silero-vad) (MIT, bundled),
  [Symphonia](https://github.com/pdeljanov/Symphonia) (MPL-2.0), Tauri, React, wavesurfer.js, Vazirmatn font (OFL).
- Test fixture: an excerpt of Radio Geek #2 by Jadi, CC BY-SA 4.0 (see `tests/fixtures/README.md`).

## License

MIT. See [LICENSE](LICENSE). Model weights have their own licenses (above).
