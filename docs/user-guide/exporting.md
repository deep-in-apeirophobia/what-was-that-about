# Exporting

[Wiki home](../README.md) › User guide

Exporting turns a recording's transcript into a file you can share, print, edit or load into
another program: a PDF or Word document, Markdown for a notes app, plain text, a spreadsheet,
JSON for developers, or subtitles for a video player. You choose what goes in (timestamps,
speaker names, the AI summary, your notes, slides) and see a live preview before saving.
Exporting runs on your computer and needs no internet.

![Export dialog with the format list, Include options and a live preview](../images/export.png)

## Export a transcript

1. Open the recording.
2. Click **Export** in the header (top right).
3. In the **Export transcript** dialog, pick a format on the left.
4. Under **Include**, switch on or off what you want in the file.
5. Check the **Preview** on the right. It updates as you change things.
6. Click **Export PDF…** (the button names the chosen format), pick where to save, and you're
   done. A message confirms "Transcript exported" with the file's location.

The dialog remembers your last format and options for next time.

## Formats

The formats are grouped in the dialog:

### Documents

| Format | Good for | What it can include |
|---|---|---|
| **PDF** | Printing or sharing | Timestamps, speaker names, AI summary, your notes, slides |
| **Word** (`.docx`) | Editing in Word or Google Docs | Timestamps, speaker names, AI summary, your notes, slides |
| **Markdown** (`.md`) | Notes apps | Timestamps, speaker names, AI summary, your notes, slides |
| **Plain text** (`.txt`) | Simple text, one line per sentence | Timestamps, speaker names |

PDF, Word and Markdown are built from the same layout, so they read the same:

1. The title, with the recording's length and the date it was added.
2. **Summary**, **Key points** and **Action items** (if you include the AI summary).
3. **Notes**, each with its time range (if you include your notes).
4. **Transcript**, with each chapter's title as a heading (from the AI analysis), the speaker's
   name each time the speaker changes, and the time of each sentence.

In the summary and notes, references to sentences (the `[12]` citations the AI writes) are
replaced by their times, such as `[1:25]`, so they make sense outside the app.

Plain text looks like this:

```text
[0:00] Sara: Good morning, everyone.
[0:04] Sara: Today we'll look at chapter three.
```

### Data

| Format | Good for | What it can include |
|---|---|---|
| **CSV** | Spreadsheets: a row per sentence | Timestamps (`start`, `end` columns), speaker names (`speaker` column), always `text` |
| **JSON** | Developers and other tools: everything, with word timings | Timestamps (with word timings), speaker names, AI summary, your notes |

The JSON export includes each sentence's text and, when you include timestamps, its start, end
and word timings. If the transcript was corrected by the
[AI fix](ai-features.md#fix-the-transcript), each corrected sentence also carries the text
speech recognition originally produced. With the AI summary on, the whole analysis (chapters,
topics, action items and so on) is included; with speaker names on, a list of speakers.

### Subtitles

| Format | Good for | What it can include |
|---|---|---|
| **SRT** | Most video players | Speaker names (as "Name: " before the line) |
| **WebVTT** (`.vtt`) | Web video | Speaker names (as WebVTT voice tags) |

Subtitles always carry timings, so the **Timestamps** switch doesn't apply. Each sentence of
the transcript becomes one subtitle.

### Slides

For recordings with video, a fourth group, **Slides**, exports the slides found in the video:
**Slides PDF**, **Slide images** and **Slides in Markdown**. See [Slides](slides.md#export-slides).

## What to include

The **Include** row above the preview has five switches:

| Option | Adds |
|---|---|
| **Timestamps** | The time of each sentence |
| **Speaker names** | Who said each sentence |
| **AI summary** | The AI summary, key points, action items and chapter headings |
| **Your notes** | Your notes, with their times |
| **Slides** | Each slide from the video, before what was said while it was shown |

A switch is greyed out when it can't apply. Hover it to see why:

| Message | Meaning |
|---|---|
| **Detect speakers first** | The recording has no detected speakers |
| **Analyze with AI first** | There is no AI analysis yet |
| **No notes yet** | You haven't written notes on this recording |
| **Find slides first** | The video's slides haven't been found (or all are hidden) |
| **No video** | The recording is audio-only |
| **Only in PDF, Word and Markdown** | Slides can only go into documents |
| **Only in documents and JSON** | Plain text, CSV and subtitles hold only the transcript |
| **Subtitles always have timings** | Timestamps can't be turned off for SRT and WebVTT |

Your choices are kept even while a switch is greyed out, so switching back to a format that
supports it restores what you had.

### Slides in a transcript

With **Slides** on, a PDF, Word or Markdown export puts each slide just before the sentence
that was spoken when it appeared, captioned like "Slide 3 · 4:12". Hidden slides are left out.

A **Markdown** export with slides also writes the slide images into a folder next to the `.md`
file, named after it with " slides" added (for example `Lecture 5 slides/`). Keep the folder
with the file so the images keep showing.

## The preview

- For PDF and Word, the preview shows the document's layout; for the other formats, the file's
  text as it will be written.
- To stay fast, the preview shows only the first 150 sentences ("first 150 of 900 sentences").
  The exported file always contains the whole transcript.
- The preview reads right-to-left text (Persian, Arabic) the way the PDF and Word exports will.

## Languages and PDF

PDFs embed the Vazirmatn font, which covers Latin, Persian and Arabic letters, so Persian text
prints correctly. It does not cover scripts such as Chinese, Japanese, Korean, Cyrillic, Greek,
Hebrew or Indic scripts.

If a transcript is mostly in such a script, the **PDF** entry is greyed out with **Can't show
this language yet; use Word**, and the dialog picks **Word** instead. A stray foreign word or
symbol in an otherwise supported transcript doesn't block the PDF; it may just show as a box.

## Exporting with corrections and edits

Exports always use the transcript as it is now: your own edits and any
[AI fixes](ai-features.md#fix-the-transcript). Speaker names are the names you (or the AI)
gave. Only the JSON export also keeps the originally recognized text.

## Keyboard tips

- In the format list, <kbd>↑</kbd>/<kbd>↓</kbd> (or <kbd>←</kbd>/<kbd>→</kbd>) move between
  formats and select them.
- <kbd>Esc</kbd> closes the dialog.

## Troubleshooting

- **The Export button is greyed out.** The transcript isn't ready yet. (For videos, you can
  still export slides once they are found.)
- **"Transcribe first" next to every transcript format.** The recording has no transcript yet;
  only the slide formats are available.
- **The AI summary switch is greyed out.** Run [Analyze](ai-features.md#analyze-a-recording)
  first.
- **The Speaker names switch is greyed out.** Detect speakers first (see
  [Transcripts and player](transcripts-and-player.md)).
- **"Export failed".** Check that you can write to the folder you chose and that there is
  enough disk space, then try again.
- **Images are missing from a Markdown export.** The images are in the "… slides" folder next
  to the `.md` file. Move or share both together.

## See also

- [Slides](slides.md): finding slides and exporting them on their own
- [AI features](ai-features.md): the summary, chapters and transcript fix that exports can include
- [Search, notes and topics](search-notes-topics.md): writing the notes that go into exports
- [Slides and exports (technical)](../technical/slides-and-exports.md): how the formats are built
