# Importing recordings

[Wiki home](../README.md) › User guide

Before the app can transcribe anything, the recording has to be in your **Library**. This page
covers every way to bring audio and video in: dragging files, the file picker, and Adobe
Connect meeting recordings. It also lists which formats work and what happens behind the
scenes after an import.

## The quick version

- **Drag** audio or video files anywhere onto the app window, or
- click **Audio or video files…** under **Import** in the sidebar and pick one or more files.

Each file becomes one recording in the Library. If a speech model for your language is
installed, transcription starts on its own.

![Library view with three recordings](../images/library.png)

## How do I import files?

### Drag and drop

1. Drag one or more files from your file manager over the app window.
2. The window shows **Drop to import**.
3. Let go. A message confirms **Imported** (with an **Open** button), or
   **Imported *N* files** when you dropped several.

You can drop files on any page. The one exception is an **Ask** chat: files dropped there are
attached to your question instead (the overlay then says **Drop to attach to your question**).
See [AI features](ai-features.md).

### The file picker

- In the sidebar, under **Import**, click **Audio or video files…**.
- When the sidebar is collapsed to a narrow rail, click the **Import** button and choose
  **Audio or video files…** from its menu.
- When the Library is empty, the large **Drop audio or video files here** area is also a
  button: click it to open the picker.
- On the last step of the first-run setup, **Import audio** opens the same picker.

You can select several files at once.

### What happens after an import

```
Import → Decoding (waveform and length) → Queued → Transcribing → Transcribed
```

1. The app reads the file to work out its length and draw the waveform. At most two files are
   decoded at a time.
2. If a speech model for your language is ready, the recording is **Queued** and then
   **Transcribing**. Recordings are transcribed **one at a time**, in order, because speech
   recognition uses the whole processor or graphics card.
3. If no model is ready, the recording waits as **Not transcribed**. Its card says **Install a
   speech model to transcribe it.** Once you have a model, open it and click **Transcribe**.

You can open a recording while it is being transcribed: sentences appear as they are
recognized, and you can already read and play them.

### Status labels

| Label | Meaning |
|---|---|
| **Not transcribed** | Imported, no transcript yet. Open it to transcribe. |
| **Queued** | Waiting for the recording ahead of it to finish. |
| **Transcribing** | In progress; the card shows a percentage and progress bar. |
| **Transcribed** | Done. |
| **Transcription failed** | Something went wrong. Open the recording to see the error and retry. |

## Supported formats

The import picker accepts these file types:

| Kind | Extensions |
|---|---|
| Audio | `mp3`, `m4a`, `aac`, `wav`, `flac`, `ogg`, `opus`, `oga`, `wma`, `amr` |
| Video | `mp4`, `mkv`, `mov`, `webm`, `3gp` |
| Adobe Connect | `zip` (source archive), `flv`, `f4a`, or an extracted archive folder |

The app's built-in decoder reads MP3, AAC/M4A, FLAC, WAV, Ogg Vorbis, ALAC, AIFF, CAF and
the MP4 and MKV containers directly. For a video, only its sound is transcribed.

**Other formats.** When the built-in decoder can't read a file, the app falls back to the
operating system's own media codecs, through its built-in web view. You'll see a panel titled
**Decoding this file in the app** with four steps: *Reading the file*, *Decoding with the
system's codecs*, *Converting to 16 kHz mono* and *Handing audio to the transcriber*. This starts
on its own when you open the recording; you don't need to do anything. If it fails, the panel
shows **Couldn't decode this file** and a **Try again** button.

Files the app can't use at all are skipped, with a message such as **1 file skipped —
Unsupported or unreadable files were ignored.** A ZIP that is not an Adobe Connect archive is
rejected too.

## Should the app copy my files?

By default the app **copies each imported file into its own library folder**. That way the
recording keeps playing even if you later move or delete the original. You can change this in
**Settings → Library → Copy imported files into the library**.

| Setting | Uses extra disk space | If you move or delete the original |
|---|---|---|
| On (default) | Yes, one copy per recording | Nothing changes; the app plays its copy. |
| Off | No | The recording can't be played any more (the transcript is still there). |

Deleting a recording in the app (**⋯ → Delete recording…**) removes its transcript, analysis,
chat and docs. If the file was copied, the library copy is deleted; **your original file is
never touched.**

Adobe Connect recordings are always decoded into a single sound file inside the library,
whatever this setting says, because the original archive can't be played directly.

## Adobe Connect recordings

Adobe Connect is a web-meeting and online-class platform. Its recordings are not ordinary
video files: they are stored as a set of separate streams (one per speaker's microphone,
plus screen shares). The app understands that format and mixes all the voices into one
timeline, so transcript times match the meeting.

There are three ways to bring a Connect meeting in.

### 1. Paste the link (easiest)

1. In the sidebar, under **Import**, click **Adobe Connect link…**.
2. The dialog **Import an Adobe Connect recording** opens. Paste the recording's address,
   for example `https://connect.example.edu/p1a2b3c4d5/`.
3. Click **Import**.

The app downloads the meeting's source archive in the background (the progress shows
"Downloading from Adobe Connect…" with the megabytes so far), then decodes, mixes and
transcribes it. A message says **Downloading the recording… It will be transcribed when the
download finishes.**

**If the recording needs a login:** open it in your web browser first and sign in, then copy
the address from the browser's address bar. It now contains `?session=…`, which lets the app
download the recording as you. Without it, the server answers with a login page and the import
fails with a message explaining this.

### 2. Download the archive yourself

1. Take the recording's link and add `/output/download.zip?download=zip` to the end of it, for
   example `https://connect.example.edu/p1a2b3c4d5/output/download.zip?download=zip`.
2. Open that address in your (logged-in) browser to download the ZIP.
3. Drop the ZIP onto the app, or import it with **Audio or video files…**. An extracted folder
   works too: drop the folder itself.

### 3. Use an MP4 export

Newer versions of Adobe Connect can export a recording as MP4. That file imports like any
other video.

### What the app does with a Connect archive

- The archive holds one Flash video (FLV) file per stream, plus a file called `mainstream.xml`
  that records when each stream started in the meeting.
- The app finds the voice streams (`cameraVoip_*.flv`, plus any phone-bridge MP3 files),
  decodes them (Speex, Nellymoser, AAC and MP3 audio are supported), and places each one at
  its start time on a single timeline.
- For transcription, screen-share video is ignored. If the archive has screen shares, the app
  can still pull slides out of them; see [Slides](slides.md).

If the archive has no voice streams, the import fails with "no voice streams (cameraVoip_*.flv)
found in this archive".

## Tips

- **Batch import:** select or drop many files at once. They are transcribed one after another
  while you keep working.
- **Titles** come from the file name. Click the title at the top of an open recording to
  rename it.
- **Wrong language?** Transcription uses the language set in **Settings → Transcription →
  Language**. Change it before importing, or re-transcribe afterwards from the recording's
  **⋯** menu.
- **Find a recording quickly:** use **Filter by title, tag…** at the top of the Library, or
  press <kbd>Ctrl</kbd>+<kbd>K</kbd> (<kbd>⌘</kbd>+<kbd>K</kbd> on a Mac). See
  [Search, notes and topics](search-notes-topics.md).

## Troubleshooting

| Problem | What to do |
|---|---|
| "1 file skipped" | The file type isn't supported, or the file is damaged. Try converting it to MP3 or WAV. |
| A file sits at **Not transcribed** | No model for your language is installed, or the file needed the fallback decoder. Open the recording: it either starts decoding or shows **Install a speech model**. |
| **Couldn't decode this file** | Neither decoder could read it. Convert it to a common format (MP3, M4A, WAV) and import again. |
| An Adobe Connect link fails with "a web page, probably a login page" | The recording needs a login. Copy the link from a logged-in browser so it contains `?session=…`, or download the ZIP yourself. |
| "this Adobe Connect recording has no voice audio" | The archive has no audio streams with sound in them. |
| A recording plays without sound on Linux | Install `gst-plugins-good` and `gst-libav`, or use the AppImage, which bundles them. The app also falls back to its own decoded copy. |

## See also

- [Getting started](getting-started.md)
- [Transcripts and the player](transcripts-and-player.md)
- [Slides](slides.md)
- [FAQ and troubleshooting](faq.md)
