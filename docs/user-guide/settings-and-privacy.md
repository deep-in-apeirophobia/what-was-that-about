# Settings and privacy

[Wiki home](../README.md) › User guide

This page goes through every setting in the app, explains what the app sends over the internet
(and what it never sends), how updates work, and where your recordings and transcripts are
stored on disk. In short: transcription happens on your computer, AI features are optional and
send only text you choose to use them on, and anonymous statistics can be switched off.

Open **Settings** from the bottom of the sidebar. Changes save as you make them, except the API
key, which saves when you press **Save**.

![Settings page](../images/settings.png)

## Transcription

Speech models run on this computer, so recordings never leave it to be transcribed.

| Setting | What it does | Default |
|---|---|---|
| **Language** | The language your recordings are in. Models are ranked for it | English |
| **Speech models** | Lists the installed models; **Open speech models** goes to the model page | |
| **Default speech model** | Used for new transcriptions and for voice messages in Ask, in this language. **Automatic** picks the most accurate installed model that runs faster than real time on this computer | Automatic |
| **Use GPU** | Much faster for Whisper models (Taraneh, large-v3, turbo, kotoba). Shows **No usable GPU** when there isn't one; transcription then runs on the CPU | On |
| **Persian digits** | Write spoken numbers as digits in Persian transcripts | On |
| **Precise word timings** | More accurate karaoke-style highlighting with Whisper; transcription is slower | On |

For choosing and downloading models, see [Getting started](getting-started.md).

## AI features

Summaries, chapters, topics, Ask and Docs use OpenRouter, an online AI service. It receives
transcript text, plus any images or voice messages you attach in Ask. All of this is optional.

| Setting | What it does | Default |
|---|---|---|
| **OpenRouter API key** | Your key. Stored on this computer only. **Get a key** opens openrouter.ai; **Test** checks it; **Save** (or <kbd>Enter</kbd>) keeps it | Empty |
| **Language model** | The model used by every AI feature. Quick picks: `deepseek/deepseek-v4-flash`, `openai/gpt-6-luna`, `anthropic/claude-haiku-5.5`; or search the full list, or type any model id | `deepseek/deepseek-v4-flash` |
| **Reasoning effort** | How long reasoning models think before answering: Default, Low, Medium, High. Higher is slower and costs more | Default |
| **AI output language** | **Auto** answers in the language of the recording; or **English** or **فارسی** | Auto |
| **Analyze automatically** | Run the AI analysis as soon as a transcription finishes | Off |
| **Add action items to Tasks** | Put the to-dos an analysis finds straight on your task list. Otherwise you pick them from a recording's Summary | Off |

See [AI features](ai-features.md) for what each feature does and costs.

## Speakers

Who speaks when, found on this computer from the voices in a recording. This needs a speaker
model, which you install from the speech models page.

| Setting | What it does | Default |
|---|---|---|
| **Detect speakers after transcribing** | Adds a few seconds per hour of audio. You can also detect speakers later from the transcript | On |
| **Speaker model** | Which speaker model to use (only shown when there is more than one) | |
| **Saved voices** | People you named. They are recognized in other recordings and can be asked about in **Ask your library**. Rename a voice, or **Forget** it | |

Forgetting a voice makes speakers that were named automatically from it unnamed again. Names
you typed yourself stay.

## Library

| Setting | What it does | Default |
|---|---|---|
| **Copy imported files into the library** | Keeps recordings playable even if you move or delete the originals | On |

With this off, the library points to your original files. If you move one, the app asks you to
locate it (for example, in the [Slides](slides.md) tab). Adobe Connect recordings always play
from the app's decoded audio.

## Privacy

Official builds send **anonymous** usage statistics and crash reports. Both are on by default,
and you can turn them off here or on the first-run screen ("Share anonymous usage statistics
and crash reports").

| Setting | What it does | Default |
|---|---|---|
| **Share anonymous usage statistics** | Counts of app opens, which models, languages and file formats are used, recording lengths and speeds, and this computer's CPU, memory and GPU. Sent to PostHog | On |
| **Send crash reports** | Error details and crash dumps with personal paths removed. Sent to Sentry. Turning it back on takes effect after a restart | On |

### What statistics contain

- A random install id (not linked to you), the app version and build number, and your
  operating system.
- Your computer's CPU, RAM and GPU model.
- App opens, the transcription language, which speech and AI models are used, file formats,
  recording lengths (in rough ranges), and transcription speed.
- For AI requests: how long they took, token counts and cost.
- Counts: searches, notes, tasks and their kinds, exports, and images and voice messages
  attached to questions.
- Once per app version, a hardware profile: a CPU benchmark score, GPU memory, and how fast each
  speech model would run on this computer. This is only sent after the statistics notice was
  shown in an earlier session, or after you set the switch in Settings yourself.

### What is never sent

Audio, transcripts, notes, task text, chat messages, attachments, generated docs, recording
titles, file names or paths, search text, and API keys are never part of statistics or crash
reports. Crash reports are scrubbed of file paths and session tokens.

### Offline and opt-out

- Events wait in a queue on disk while you are offline and are sent later.
- Turning statistics off deletes that queue.
- Builds you compile yourself without the telemetry keys contain no telemetry at all (see
  [Development](../technical/development.md)).

### What else goes over the internet

Apart from statistics and crash reports, the app only connects to the internet when:

| Connection | When | What is sent |
|---|---|---|
| Hugging Face | You download a speech model | A normal file download |
| OpenRouter | You use an AI feature | Only what that feature needs; see [AI features](ai-features.md#what-is-sent-and-when) |
| Adobe Connect server | You import a Connect recording by link | The link you pasted (with its session, if any) |
| GitHub | Update checks (see below) | Nothing about you or your library |

Your recordings' audio never leaves your computer.

## Updates

Installed release builds update themselves from GitHub. The check downloads a small signed file
and sends nothing about you or your library. Offline, it fails silently.

| Setting / control | What it does | Default |
|---|---|---|
| **Version … · build …** | Your version and build, and the update status ("You're up to date.", "Downloading build 42: … of …", "Build 42 is ready.") | |
| **Check now** | Check for an update right away | |
| **Restart to update** / **Reload to update** | Appears when an update is downloaded. Interface-only updates apply with a reload; app-core updates need a restart | |
| **What's new** | Opens the release notes of the available build | |
| **Update automatically** | Check every few hours and download updates in the background. They install when you restart or reload | On |
| **Channel** | **Stable** or **Nightly**. Nightly builds have the newest changes and may be less stable | The channel you installed from |

How it works, in brief:

- The first check runs shortly after the app starts, then every 6 hours.
- Most updates only replace the interface, a few hundred KB. When the app's core changes, it is
  usually downloaded as a small difference from the version you have.
- Every download is checked against its signature and checksum. An update that fails to start
  three times is rolled back and not offered again; Settings then says "Build … didn't start
  and was rolled back".
- If your installation can't update itself (for example, a Windows `.msi` install into
  Program Files), Settings shows **Download** with a link to the new installer.
- Development builds say "This is a development build. It doesn't update itself."

More detail, including per-platform notes, is in the [README](../../README.md#updates) and in
[Updates and releases](../technical/updates-and-releases.md).

## Appearance

| Setting | What it does | Default |
|---|---|---|
| **Theme** | **System** follows your operating system; or always **Light** or **Dark** | System |

![Recording view in the dark theme](../images/dark.png)

## Advanced

This section starts folded. Click its header to open it. The defaults work for most people.

| Setting | What it does | Default |
|---|---|---|
| **CPU threads** | How many CPU threads transcription uses. 0 = automatic (the row shows how many cores you have) | 0 |
| **Whisper model format** | Used when converting Taraneh-WLarge: **q8_0 · smaller** (smaller and faster) or **f16** (marginally more accurate) | q8_0 |
| **Keep source weights** | Keep the original download after converting Taraneh (about 3 GB more disk) | Off |
| **Embedding model** | The OpenRouter model used for [semantic search](ai-features.md#semantic-search). Changing it means enabling semantic search again on each recording | `baai/bge-m3` |

## Where your data lives

Everything the app keeps is in one folder on your computer, the app's data folder:

| System | Data folder |
|---|---|
| Linux | `~/.local/share/com.whatwasthatabout.desktop` |
| Windows | `%APPDATA%\com.whatwasthatabout.desktop` |
| macOS | `~/Library/Application Support/com.whatwasthatabout.desktop` |

Inside it:

| Item | What's in it |
|---|---|
| `library.sqlite` | The library database: recordings, transcripts, AI analyses, notes, tasks, chats, docs, slide lists, speakers, embeddings |
| `library/` | One folder per recording: the decoded audio used for playback and the waveform, a copy of the original file (when **Copy imported files into the library** is on), and found slide images |
| `models/` | Downloaded speech and speaker models |
| `attachments/` | Images and voice messages you attached in Ask |
| `vad/` | The voice-detection model the app ships with |
| `settings.json` | Your settings, including your OpenRouter API key |
| `telemetry.json`, `telemetry-queue.jsonl` | The anonymous install id and statistics waiting to be sent |

Two more places:

- **Updates** are downloaded to an `updates` folder in your local app data
  (`~/.local/share/com.whatwasthatabout.desktop/updates` on Linux).
- **Logs** are in `%LOCALAPPDATA%\com.whatwasthatabout.desktop\logs` (Windows),
  `~/.local/share/com.whatwasthatabout.desktop/logs` (Linux) or
  `~/Library/Logs/com.whatwasthatabout.desktop` (macOS).

Your API key is stored as plain text in `settings.json`, so keep that file private.

### Deleting things

- **Delete a recording** from its **⋯** menu (**Delete recording…**). Its transcript, analysis,
  chats and docs are removed from the library. Tasks that came from it stay on your task list.
- **Delete a doc, conversation, note or task** from its own menu.
- **Forget a saved voice** in **Settings → Speakers → Saved voices**.
- To remove everything, quit the app and delete its data folder.

## Tips

- If you only want offline transcription, simply never add an API key. Nothing is sent to
  OpenRouter then.
- To keep using AI features but limit cost, pick one of the quick-pick models and leave
  **Reasoning effort** on **Default**.
- To share a bug report without statistics, keep **Send crash reports** on and turn
  **Share anonymous usage statistics** off: they are separate switches.

## See also

- [AI features](ai-features.md): what each AI feature sends and costs
- [Getting started](getting-started.md): first run and speech models
- [FAQ](faq.md): troubleshooting
- [Telemetry](../technical/telemetry.md): how statistics and crash reports work inside
