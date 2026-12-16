# FAQ and troubleshooting

[Wiki home](../README.md) › User guide

Short answers to the questions people ask most, plus fixes for common problems. Each answer
links to the page with the full story. If your problem isn't here, the app's log files (see
[Where are the logs?](#where-are-the-logs)) usually say what went wrong.

On a Mac, read <kbd>⌘</kbd> wherever this page says <kbd>Ctrl</kbd>.

## General

### What does the app do, in one sentence?

It transcribes audio and video on your own computer, then helps you find what was said: read
along while it plays, click any sentence to hear it, search across all recordings, keep notes,
and (optionally, with an OpenRouter key) get summaries, chapters, tasks and answers with
clickable citations.

### Does it need the internet?

Only for three things:

- **Downloading a speech model** the first time. You can avoid even that with a manual install
  (see [Getting started](getting-started.md#installing-a-model-offline-manual-install)).
- **The optional AI features** (Analyze, Fix transcript, Ask, Docs, semantic search, naming
  speakers with AI), which use OpenRouter.
- **Update checks**, which fail silently when you are offline.

Importing, transcribing, playing, searching, related moments, notes, speaker detection and
exporting all work offline.

### Which languages are supported?

Dedicated models cover **English, Chinese, Arabic, German, Dutch, Japanese and Persian**, and
the Whisper models handle **99 languages**. Pick your language on the first-run screen, on the
**Speech models** page (**I transcribe in**) or in **Settings → Transcription → Language**. The
app only lists and uses models that support it. The full model table is in the
[project README](../../README.md#speech-models).

### Which speech model should I use?

The one marked **Recommended for this computer**. It is the most accurate model for your
language that still transcribes faster than real time on your hardware. Leave **Settings →
Transcription → Default speech model** on **Automatic** to keep using whatever is best as you
install more models. See [How the app picks a model](getting-started.md#how-the-app-picks-a-model).

### How long does transcription take?

It depends on the model and your computer. Each model card shows how long an hour of audio is
expected to take here, first as an estimate and, after you have used the model on a recording
longer than a minute, as a measured value. As a rough guide from the project's own
measurements on an 8-core cloud server: the fastest CPU models run about 10 to 30 times faster
than real time (an hour in 2 to 6 minutes), while Whisper models need a graphics card to be
fast.

### Can I keep working while it transcribes?

Yes. Transcription runs in the background, one recording at a time, in the order you imported
them. You can open a recording while it is being transcribed and read the sentences done so
far. A **Transcript ready** message tells you when one finishes.

### Can it record a meeting or lecture live?

No. The app transcribes files you import. (The only microphone use is in **Ask**, where you can
record a short voice message as a question.) Record with any other app, then import the file.

### Can I transcribe Adobe Connect recordings?

Yes: paste the link with **Adobe Connect link…**, drop the downloaded source ZIP, or import an
MP4 export. See [Importing recordings](importing.md#adobe-connect-recordings).

### What file formats work?

Common audio (MP3, M4A/AAC, WAV, FLAC, Ogg, Opus…) and video (MP4, MKV, MOV, WebM…), plus
Adobe Connect archives. Formats the built-in decoder can't read are decoded with your system's
codecs as a fallback. The full list is in [Importing recordings](importing.md#supported-formats).

### Can I fix mistakes in the transcript?

Yes. Right-click a sentence and choose **Edit text**. With an OpenRouter key, the AI can also
correct recognition errors across the whole transcript, and you can undo its changes. See
[Transcripts and the player](transcripts-and-player.md#correcting-the-transcript).

### Can it tell who is speaking?

Yes, with the optional speaker model (about 30 MB, runs offline). You can rename speakers and
have the app recognize the same voice in other recordings. See
[Speakers](transcripts-and-player.md#speakers).

## Privacy and data

### Does my audio leave my computer?

**No.** Recordings are always transcribed on your computer, and their audio is never sent
anywhere.

When you use an AI feature, only what that feature needs is sent to OpenRouter: transcript
text, your notes and chat messages, and any images or voice messages you attach to a question.
A voice message is only sent if the chosen AI model accepts audio; otherwise it is transcribed
on your computer first. When semantic search is set up, your search text is also sent to
OpenRouter to be turned into an embedding. Nothing is sent to OpenRouter until you add a key.
See [AI features](ai-features.md).

### What usage statistics does the app send?

Official builds send **anonymous** usage statistics and crash reports. Both are on by default
and can be turned off in **Settings → Privacy** (**Share anonymous usage statistics**, **Send
crash reports**) or on the first-run screen.

- **Sent:** a random install id, app version, operating system, CPU, memory and GPU model, which
  models and features are used, file formats, rounded recording lengths, transcription speed,
  and counts (searches, notes, exports and so on).
- **Never sent:** audio, transcripts, notes, task text, chat, attachments, generated docs,
  recording titles, file names or paths, search text, or API keys.

Builds you compile yourself contain no telemetry unless you add the keys. Full details are in
[Settings and privacy](settings-and-privacy.md).

### Where is my data stored?

Everything lives in one **data folder**. The exact path is shown on the **Speech models** page,
in the **This computer** panel, under **Data folder**. By default it is:

| System | Data folder |
|---|---|
| Windows | `%APPDATA%\com.whatwasthatabout.desktop` |
| Linux | `~/.local/share/com.whatwasthatabout.desktop` |
| macOS | `~/Library/Application Support/com.whatwasthatabout.desktop` |

Inside it:

| Item | What it holds |
|---|---|
| `library.sqlite` | The library database: recordings, transcripts, notes, tasks, AI analyses, chats and docs. |
| `library/` | One folder per recording: the copy of the imported file (when copying is on), the decoded audio and the waveform, among other files. |
| `models/` | Installed speech models. |
| `attachments/` | Images and voice messages attached in Ask. |
| `settings.json` | Your settings, including your OpenRouter key. |

### Is my OpenRouter key safe?

It is stored in `settings.json` in your data folder (on Linux and macOS the file is readable
only by your user account). It is never included in usage statistics or crash reports. Anyone
with access to your user account can read it, so treat that folder like any other private
files. You can remove the key in **Settings → AI features** at any time.

### How do I back up my library?

Quit the app and copy the whole data folder. To restore, put it back in the same place
before starting the app. If **Copy imported files into the library** was off, also keep your
original recordings where they were, because the library only points to them.

### What happens when I delete a recording?

**⋯ → Delete recording…** removes its transcript, analysis, chat and docs from the library. If
the app made a copy of the file, that copy is deleted. **Your original file is never touched.**
Tasks you added to the Tasks page stay.

### What happens when I delete a speech model?

Its files are removed from the `models` folder, freeing disk space. Your existing transcripts
are kept, and you can reinstall the model any time.

## Problems

### The app says "No speech model installed yet" or "Needs a model"

Install one: click **Open speech models** (or the **Needs a model** chip in the sidebar) and
click **Install** on the recommended model. See [Getting started](getting-started.md).

### A model won't download

Click **Retry install**; downloads resume where they stopped. If your network blocks the
download, use the manual install: download the listed files elsewhere and click **Import
files…**. See [Installing a model offline](getting-started.md#installing-a-model-offline-manual-install).

### Transcription is very slow

- Check the model card: a model marked as slower than real time on your computer will take
  longer than the recording itself. Pick one marked as fast.
- Whisper models (including Kotoba-Whisper and Taraneh) are meant for a graphics card. Make sure
  **Settings → Transcription → Use GPU** is on. If it shows **No usable GPU**, choose a CPU model
  instead.
- The **first** Whisper run on an NVIDIA card can take a couple of extra minutes while the
  driver prepares itself. Later runs are fast.
- **Precise word timings** makes Whisper slower; turn it off if you don't need exact word
  highlighting.

### The GPU isn't used

- On the **Speech models** page, the **This computer** panel shows **GPU acceleration** as
  **Available** or **Unavailable**, and which device was found.
- **Windows:** GPU transcription uses Vulkan, which comes with current NVIDIA, AMD and Intel
  drivers. Update your graphics driver.
- **Linux:** install `libvulkan1` (Debian/Ubuntu) or `vulkan-loader` (Fedora).
- **macOS:** the GPU is used through Metal; nothing to install.
- **Laptops with two GPUs:** the app picks the dedicated one with the most memory.

### The transcript is in the wrong language or full of nonsense

The app transcribes in the language set in **Settings → Transcription → Language**. Change it,
make sure a model for that language is installed, then use **⋯ → Re-transcribe**.

### "No speech was detected in this recording."

The file may be silent, very quiet, or contain only music. Check that it plays with sound.

### A file was skipped on import, or "Couldn't decode this file"

The format isn't supported or the file is damaged. Convert it to MP3, M4A or WAV with another
program and import it again. See [Importing recordings](importing.md#troubleshooting).

### An Adobe Connect link won't import

If the error mentions a login page, the recording needs you to be signed in. Open it in your
browser, sign in, and copy the link from the address bar (it should contain `?session=…`). Or
download the ZIP yourself. See [Importing recordings](importing.md#adobe-connect-recordings).

### There's no sound on Linux

The Linux app plays audio through GStreamer. Install `gst-plugins-good` and `gst-libav`, or use
the AppImage, which includes them. The app also falls back to its own decoded copy of the
audio.

### "Can't play audio" for an older recording

If **Copy imported files into the library** was off when you imported it, the app plays the
original file. If you moved or deleted it, playback stops working, though the transcript is
still there. Put the file back, or import it again.

### Windows or macOS won't open the app

- **Windows SmartScreen:** click **More info → Run anyway**. The installers aren't code-signed
  yet.
- **macOS:** right-click the app and choose **Open** the first time, or run
  `xattr -dr com.apple.quarantine "/Applications/What Was That About.app"`. The builds aren't
  notarized yet.

### An update broke something

The app checks itself after an update. If a new version fails to open a working window three
times, it is rolled back and that update is skipped. On Windows, if the app won't start at all
after an update, reinstall it. You can also switch between **Stable** and **Nightly**, or turn
off automatic updates, in **Settings → Updates**. See [Settings and privacy](settings-and-privacy.md).

### The AI features don't work

- Check that the key is saved in **Settings → AI features**, and use **Test** there.
- **Ask** and **Docs** need a model that supports tool calling; the model list only shows those.
- AI features need an internet connection and credit on your OpenRouter account.

See [AI features](ai-features.md).

### Where are the logs?

| System | Log folder |
|---|---|
| Windows | `%LOCALAPPDATA%\com.whatwasthatabout.desktop\logs` |
| Linux | `~/.local/share/com.whatwasthatabout.desktop/logs` |
| macOS | `~/Library/Logs/com.whatwasthatabout.desktop` |

## For advanced users

### Can I build the app myself?

Yes. The app is open source (MIT licence). You need Rust, Node 22 with pnpm, CMake and a C/C++
toolchain, plus a few system libraries per platform. The short version is `pnpm install` and
then `pnpm tauri build`. Your own builds contain no telemetry unless you configure it, and they
don't update themselves. See [Development](../technical/development.md) and the
[README](../../README.md#build-from-source).

### Is there a command-line version?

Yes: the `wwta` command-line tool uses the same engine. It can install models, transcribe a
file, run the speed test, convert the Taraneh model and decode Adobe Connect archives to WAV.
See the [README](../../README.md#command-line-tool).

## See also

- [Getting started](getting-started.md)
- [Importing recordings](importing.md)
- [Settings and privacy](settings-and-privacy.md)
- [AI features](ai-features.md)
