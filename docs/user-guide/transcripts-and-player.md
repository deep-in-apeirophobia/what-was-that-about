# Transcripts and the player

[Wiki home](../README.md) › User guide

This page explains the recording view: where you read a transcript, play the audio, jump
around with the keyboard, fix mistakes and see who is speaking. The transcript and the player
are linked: the sentence being spoken is highlighted as it plays, and clicking any sentence
plays it. That makes it quick to check what was really said.

![A recording open: transcript in the middle, player at the bottom, side panel on the right](../images/recording.png)

## The layout

Open a recording from the **Library** (or from **Recent** in the sidebar). The page has four
parts:

| Part | Where | What it's for |
|---|---|---|
| **Header** | Top | The title (click it to rename), length, date and status, plus **Export** and the **More actions** (**⋯**) menu. |
| **Transcript** | Middle | The text, one sentence per row, with its start time on the left. Has its own toolbar. |
| **Side panel** | Right | Tabs: **Ask AI**, **Notes**, **Summary**, **Docs** and, for videos, **Slides**. |
| **Player** | Bottom | Waveform, play controls, speed and volume. |

To go back, click **Library** above the title.

## How do I transcribe or re-transcribe?

- **New recording:** if a model for your language is installed, transcription starts on its
  own after import. Otherwise the page shows **Ready to transcribe** (or **Install a speech
  model**). Click **Transcribe**.
- **Choose a different model for this run:** click the small arrow next to **Transcribe** and
  pick a model under **Speech model**. Models that don't support your language say so.
- **While it runs:** a card shows the stage (*Decoding audio*, *Loading model*, *Transcribing*,
  *Saving*) and a progress bar. Sentences appear as they are recognized and can be read and
  played straight away. Click **Cancel** (or **Cancel transcription** in the header) to stop.
- **Re-transcribe a finished recording:** open **⋯** in the header. It shows which model made
  the transcript ("Transcribed with …") and offers **Re-transcribe**, or
  **Re-transcribe with *model*** for each installed model.
- **After a failure:** the page shows **Transcription failed** with the error and a button to
  try again.

Your notes survive re-transcription because they are tied to times in the recording, not to
the text.

## Reading along

- **Follow along:** while playing, the current sentence is highlighted and the transcript
  scrolls to keep it in view. Within that sentence, the word being spoken is highlighted too
  ("karaoke" style).
- **Scroll away freely:** if you scroll by hand during playback, the transcript stops
  following. A **Back to the current sentence** button appears; click it to catch up.
- **Chapters:** after an AI analysis, chapter headings appear in the transcript. Click a
  heading to play that chapter.
- **Text size:** use **Smaller text** and **Larger text** in the transcript toolbar. The size is remembered.
- **More room:** **Hide side panel** in the toolbar gives the transcript the full width.
  On narrow windows the sidebar also collapses by itself; <kbd>Ctrl</kbd>+<kbd>B</kbd> shows or
  hides it.
- **Right-to-left languages:** Persian and Arabic text is laid out right to left
  automatically, sentence by sentence.

![A Persian transcript shown right to left](../images/rtl.png)

### More precise word highlighting

For Whisper models you can turn on **Settings → Transcription → Precise word timings**. Word
highlighting is then more accurate, but transcription is slower.

## Playing audio and video

### The player bar

| Control | What it does |
|---|---|
| Play / Pause | Starts or stops playback. |
| Back 5 seconds / Forward 5 seconds | Skip by 5 seconds. |
| Previous sentence / Next sentence | Jump to the start of the previous or next sentence. |
| Speed (shows e.g. `1×`) | Choose 0.75×, 1×, 1.25×, 1.5×, 1.75× or 2×. |
| Volume / Mute | Adjust or silence the sound. |
| Show video / Hide video | For videos only. |

You can also click the **start time** of any sentence, or the sentence itself, to play from
there.

### The waveform

The waveform above the controls is a picture of the recording's loudness over time.

- **Click anywhere** on it to jump there.
- **Chapters** (after an AI analysis) appear as shaded bands with their titles. Click a title
  to play that chapter.
- **Notes** appear as small coloured pins. Click a pin to open that note. See
  [Search, notes and topics](search-notes-topics.md#notes).
- **Speakers**, once detected, appear as a thin coloured strip under the waveform: each colour
  is one person. Click it to jump there.

### Video

A video plays in a small window that floats over the page, so you can watch and read at the
same time. Drag it to move it, drag its top-left corner to resize it, double-click it (or use **Full
screen**) for full screen, and press <kbd>Esc</kbd> to leave full screen. **Hide video** hides
the picture but **the sound keeps playing**; use **Show video** in the player to bring it back.

## Keyboard shortcuts

Press <kbd>?</kbd> anywhere (or click **Keyboard shortcuts** at the bottom of the sidebar) to see
the full list in the app. On a Mac, use <kbd>⌘</kbd> wherever this table says
<kbd>Ctrl</kbd>.

| Keys | Action |
|---|---|
| **Everywhere** | |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> | Search everything |
| <kbd>?</kbd> | Show the shortcut list |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | Show or hide the sidebar |
| <kbd>Esc</kbd> | Close dialogs and panels |
| **Playback** (in an open recording) | |
| <kbd>Space</kbd> | Play / pause |
| <kbd>←</kbd> / <kbd>→</kbd> | Back / forward 5 seconds |
| <kbd>Shift</kbd>+<kbd>←</kbd> / <kbd>Shift</kbd>+<kbd>→</kbd> | Previous / next sentence |
| **Transcript** | |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Find in transcript |
| <kbd>Enter</kbd> / <kbd>Shift</kbd>+<kbd>Enter</kbd> | Next / previous match (while finding) |
| Click | Play from that sentence |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Move between sentences (when a sentence has focus) |
| <kbd>Shift</kbd>+<kbd>↓</kbd> / <kbd>Shift</kbd>+<kbd>↑</kbd> | Select whole sentences |
| <kbd>Shift</kbd>+<kbd>F10</kbd> | Open the focused sentence's menu |
| <kbd>N</kbd> | Add a note on the selection, or on the current sentence |
| <kbd>Ctrl</kbd>+<kbd>Enter</kbd> | Save a note |
| **Recent recordings** (sidebar list) | |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Move between recordings |
| Letters | Jump to a title starting with them (Latin or Persian letters) |
| <kbd>Enter</kbd> | Open the recording |

Shortcuts that are single keys (<kbd>Space</kbd>, arrows, <kbd>N</kbd>, <kbd>?</kbd>) are ignored
while you are typing in a text box, so they never get in the way of writing.

## Finding words in a transcript

1. Press <kbd>Ctrl</kbd>+<kbd>F</kbd> (or click **Find in transcript** in the toolbar).
2. Type. The box shows how many matches there are, for example `3 / 12`, or **No matches**.
3. Press <kbd>Enter</kbd> for the next match and <kbd>Shift</kbd>+<kbd>Enter</kbd> for the
   previous one, or use the arrow buttons.
4. Press <kbd>Esc</kbd> (or **Close find**) when done.

To search **all** recordings at once, use <kbd>Ctrl</kbd>+<kbd>K</kbd> instead; see
[Search, notes and topics](search-notes-topics.md).

## The sentence menu

Every sentence has a menu with more actions. Open it by **right-clicking** the sentence, by
hovering it and clicking **More actions** (**⋯**, where its time was), or with
<kbd>Shift</kbd>+<kbd>F10</kbd> when the sentence has keyboard focus.

| Item | What it does |
|---|---|
| **Play from here** | Plays from the start of the sentence. |
| **Add note** | Opens a note on this sentence (same as <kbd>N</kbd>). |
| **Find related moments** | Shows other places, in this and other recordings, that talk about the same thing. See [Search, notes and topics](search-notes-topics.md#related-moments). |
| **Copy sentence** | Copies its text (or just the part you selected). |
| **Copy link to this moment** | Copies a link you can paste into a note. Clicking it later jumps to this moment. |
| **Edit text** | Lets you correct the sentence. |
| **Undo the AI fix** | Only on sentences the AI corrected: brings back what speech recognition heard. |
| **Show only *speaker*** / **Show everyone** | Filters the transcript by speaker. |
| **Change speaker…** | Says this sentence was spoken by someone else. |
| **Detect speakers** | Shown when speakers haven't been detected yet. |

## Correcting the transcript

Speech recognition makes mistakes, especially with names and technical terms.

1. Open the sentence menu and choose **Edit text**.
2. Fix the text in the box.
3. Press <kbd>Enter</kbd> (or **Save**) to save. <kbd>Shift</kbd>+<kbd>Enter</kbd> adds a new
   line; <kbd>Esc</kbd> (or **Cancel**) discards the change.

The message **Sentence updated** confirms it. Search, AI answers and exports all use your
corrected text.

**Fixing with AI.** If you've set up OpenRouter, the AI can correct recognition errors across
the whole transcript. Corrected words are highlighted; hover one to see what speech
recognition originally heard. The **Highlight AI fixes** / **Hide AI fix highlights** button in
the transcript toolbar turns the highlighting on and off. To undo the AI's changes, use
**Undo the AI fix** on a sentence, or **⋯ → Restore original transcript…** for the whole
recording. Details are in [AI features](ai-features.md).

## Speakers

The app can work out **who speaks when** and label each sentence with a speaker. This runs on
your computer and needs the small speaker model (about 30 MB), installed from **Settings →
Speech models → Speaker detection**.

### Detecting speakers

1. Click the **Speakers** button (the people icon) in the transcript toolbar to open the
   speakers panel.
2. Click **Detect speakers**. If the speaker model isn't installed, the panel offers **Open
   Models** instead.
3. Progress is shown in the panel (*Listening for voices*, *Grouping voices…*). It takes a few
   seconds.

To detect speakers automatically after every transcription, turn on
**Settings → Speakers → Detect speakers after transcribing**.

### Working with speakers

Once detected, each speaker appears as a coloured chip ("Speaker 1", "Speaker 2"…), with how
long they spoke. Their name appears above each change of speaker in the transcript.

| To… | Do this |
|---|---|
| Rename a speaker | Open the chip's arrow and choose **Rename…**, or click the name above a turn. |
| Recognize a person in other recordings | In the rename dialog, turn on **Remember this voice**. The voice print stays on your computer. Saved voices are listed in **Settings → Speakers → Saved voices**. |
| Show only one speaker | Click their chip. A filter bar appears with **Only** / **Hiding**, a **Play only what's shown** switch (playback skips the hidden sentences) and **Show everyone**. |
| Merge two speakers that are the same person | Chip arrow → under **Same person as**, pick the other speaker. |
| Split a speaker who is really two people | Chip arrow → **Split in two**. |
| Fix the number of speakers | Click the **… speakers** button and pick **Find automatically** or a number from 1 to 8. |
| Fix one sentence | Sentence menu → **Change speaker…**, then pick a speaker or **Someone else (new speaker)**. |
| Let the AI name speakers | **More speaker actions** (**⋯**) → **Name speakers with AI** (needs an OpenRouter key). It uses names mentioned in the conversation. |
| Start over | **More speaker actions** → **Detect again** (keeps names), or **Remove speakers…**. |

## Tips

- **Click, don't scrub.** Clicking a sentence is the fastest way to replay something.
- **Use <kbd>Shift</kbd>+<kbd>←</kbd> / <kbd>→</kbd>** to step sentence by sentence while
  checking a transcript.
- **Slow it down** to 0.75× for fast speakers, or speed it up to 2× to skim a long lecture.
- **Long recordings are fine.** The transcript only draws what is on screen, so even long
  lectures stay responsive.

## Troubleshooting

| Problem | What to do |
|---|---|
| "No speech was detected in this recording." | The recording may be silent or very quiet, or in a language the model doesn't handle. Check **Settings → Transcription → Language** and re-transcribe. |
| "Can't play audio: …" | The original file may have been moved or deleted (when **Copy imported files into the library** is off), or the system can't play the format. |
| "Preparing a playable copy…" | The app is making a version it can play. Wait a moment. |
| "Playback starts working once the file is decoded." | The file needed the fallback decoder. Wait for decoding to finish. |
| Word highlighting is slightly off | For Whisper models, turn on **Precise word timings** and re-transcribe. |
| "Speaker detection needs a speaker model" | Install it from **Settings → Speech models**. |

## See also

- [Search, notes and topics](search-notes-topics.md)
- [AI features](ai-features.md)
- [Exporting](exporting.md)
- [Importing recordings](importing.md)
