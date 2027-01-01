# Slides and exports

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How slide detection works](How-slide-detection-works.md).

This page explains two related features. **Slides**: the app can look through a recording's
video, find each slide the presenter showed, save one picture per distinct slide, and remember
every time it was on screen. **Exports**: a transcript can be saved as PDF, Word, Markdown, plain
text, CSV, JSON or subtitles, and the slides can go into those documents or be exported on their
own. Both live mostly in the core library (`crates/wwta-core`), with thin Tauri commands on top.

## The big picture

Slide detection does not decode video itself. It runs an **ffmpeg** program that is already
installed on the computer (ffmpeg is not bundled) as a child process, asks it for small grayscale
frames, and does all the "is this the same slide?" work in Rust. The results go into three
SQLite tables. Exports then read those tables together with the transcript.

```mermaid
flowchart LR
    UI["Slides tab (React)"] -->|"scan_slides"| CMD["src-tauri/src/slides.rs"]
    CMD -->|"background thread"| EXTRACT["slides::extract"]
    EXTRACT --> SAMPLE["ffmpeg: 320x180 gray frames, 1 per second"]
    SAMPLE --> DETECT["detect.rs: stills, builds, repeats"]
    DETECT --> GRAB["ffmpeg: one JPEG per slide"]
    GRAB --> STORE["store.rs: slides, slide_appearances, slide_scans"]
    CMD -.->|"slides://progress"| UI
    STORE --> SEXP["export_slides: PDF / images ZIP / Markdown ZIP"]
    STORE --> TEXP["export_transcript: slides inside PDF / Word / Markdown"]
```

The Slides tab calls the `scan_slides` command. The command starts a background thread, which
samples frames with ffmpeg, runs the detector, captures a full-size picture of each slide and
saves everything to the database. Progress events flow back to the UI on `slides://progress`.
Later, either export path reads the stored slides.

## Finding ffmpeg

[`ffmpeg.rs`](../../crates/wwta-core/src/slides/ffmpeg.rs) finds a working ffmpeg in this order
(`locate`):

1. The path set in Settings (`Settings.ffmpeg_path`, set with the `set_ffmpeg_path` command).
   If a path is set, only that path is tried.
2. Every folder on `PATH`.
3. Common install folders that a desktop app's `PATH` may not include, for example
   `/opt/homebrew/bin/ffmpeg` on macOS, `/usr/bin/ffmpeg`, `/snap/bin/ffmpeg` and
   `~/.nix-profile/bin/ffmpeg` on Linux, and the winget, scoop and Chocolatey locations on Windows.

A candidate counts only if running it with `-version` succeeds and the first line starts with
`ffmpeg version` (`check`). Every ffmpeg child process is created with stdin closed and, on
Windows, with `CREATE_NO_WINDOW` so no console window flashes (`command`).

`Ffmpeg::probe` runs `ffmpeg -i <file>` and parses the stream summary it prints
(`parse_media_info`): duration, the size of the first video stream and its codec. Cover art in
audio files (`(attached pic)`) is ignored, so an MP3 with a picture does not count as video.

## Where the video comes from

`video_sources` in [`slides/mod.rs`](../../crates/wwta-core/src/slides/mod.rs) turns a recording
into a list of `VideoSource`s. Each one is a file plus an `offset` (seconds to add to the video's
own time to get the recording's time):

| Recording | Sources | `source` kind stored |
|---|---|---|
| Normal video file | The file itself, offset 0 | `video` |
| Adobe Connect ZIP or folder | Each screen-share stream (`adobe_connect::screen_shares`), extracted to a scratch folder when inside a ZIP | `connect-screenshare` |
| BigBlueButton recording with a screen share | `library/<id>/deskshare.<ext>`, downloaded with the recording, offset 0 | `bbb-deskshare` |

A Connect recording with no screen share fails with a clear message (documents shared in a Share
pod are not part of the downloaded archive). The Tauri side (`video_file` in
[`src-tauri/src/slides.rs`](../../src-tauri/src/slides.rs)) uses a BigBlueButton screen share
when the recording has one (`bbb::deskshare_file`; the webcam video has no slides), else prefers
the library's copy of the file and falls back to the original source path; audio the app decoded itself (file names
starting with `pcm16k`) is never used as video. Each preview, scan and capture gets its own
scratch folder (`Scratch`), deleted when it is no longer needed.

## The slide detection algorithm, step by step

All of this is in [`detect.rs`](../../crates/wwta-core/src/slides/detect.rs). The defaults come
from `DetectParams::default()`:

| Parameter | Default | Meaning |
|---|---|---|
| `interval` | 1.0 s | Time between sampled frames |
| `dwell` | 2.0 s | How long a picture must hold still to count as a slide |
| `noise` | 0.025 | Share of blocks that may differ between "the same" picture |
| `cell_delta` | 7.0 | Average cell change (0–255) that marks a block as changed |
| `spread_delta` | 7.0 | Change in a block's standard deviation that marks it as changed |
| `blank_spread` | 5.0 | Blocks flatter than this are empty background |
| `busy_rate` | 0.35 | Blocks that change in more than 35% of frame pairs are ignored |

```mermaid
flowchart TD
    A["1. Sample frames (ffmpeg, 1 per second, 320x180 gray)"] --> B["2. Signature per frame (144 blocks)"]
    B --> C["3. Busy mask (webcam, clock, chat)"]
    C --> D["4. Still runs (picture holds for about 2 s)"]
    D --> E["Drop blank runs"]
    E --> F["5. Merge runs into slides (builds, short gaps)"]
    F --> G["6. Fold repeats within the source"]
    G --> H["7. Shift to recording time, fold across sources"]
    H --> I["8. Capture one JPEG per slide"]
```

### 1. Sample frames

`Ffmpeg::sample_gray` starts ffmpeg with a filter chain of: the optional crop, `fps=1/<interval>`,
`scale=320:180:flags=area`, and `format=gray`. It reads only the first real video stream
(`-map 0:V:0` skips cover pictures), uses `-skip_frame noref` so ffmpeg decodes less, and writes
raw 8-bit pixels to stdout. The app reads exactly 320 × 180 bytes per frame. Frame *n* gets the time
*n* × `interval`.

If ffmpeg stops with an error after some frames, `scan` checks how far it got. Stopping close to
the end (within `2 × interval + 10` seconds of the probed length) is treated as a damaged tail and
accepted. Stopping earlier is an error, so a half-read video never replaces slides found before.

### 2. Build a signature for each frame

`Signature::from_gray` divides the 320 × 180 frame into 20 × 20-pixel **blocks** (16 columns × 9
rows = 144 blocks). For each block it keeps:

- the mean brightness,
- the **spread** (standard deviation of brightness), which is high where there is text or lines,
- a 5 × 5 grid of **cells**, each the mean of 4 × 4 pixels. Two blocks with the same average
  brightness but different text still have different cells.

It also records the frame's **background**: the most common cell brightness (the histogram is
smoothed over neighbouring values, so a background split across two values still wins).

A block has **changed** between two frames when its cells differ by more than `cell_delta` on
average, or its spread differs by more than `spread_delta` (`Compare::changed`).

### 3. Mask busy areas

Some parts of the screen change all the time: a webcam tile, a clock, a live chat. `busy_mask`
counts, for each block, how often it changed between consecutive frames. Blocks that changed in
more than `busy_rate` (35%) of frame pairs are masked out and ignored from then on. This needs at
least four frames. If more than 70% of the blocks would be masked, the whole video is moving (it
is not a slide deck), so nothing is masked and stills are judged on the full frame.

### 4. Compare two pictures and find "still runs"

`Compare::classify(from, to)` sorts a change into one of three kinds:

| Result | When |
|---|---|
| `Same` | At most `noise` × (unmasked blocks) blocks changed (at least 1 is always allowed). This absorbs a moving cursor and compression noise. |
| `Added` | More blocks changed, but almost none were **rewritten**: content only appeared where there was background before. A bullet point appearing is an `Added` change. |
| `Different` | Many blocks were rewritten. This is a new slide. |

A changed block counts as rewritten when more than one of its cells both moved by more than 24
levels and was not background in the earlier frame (it differed from the background by more than
12).

`detect` then walks the frames and cuts them into **still runs**: stretches where each frame is
`Same` as the previous one *and* as the first frame of the run. A run is kept only if it has at
least two frames and lasts at least `dwell − interval / 2` (1.5 s with the defaults). Short
flashes are dropped. Runs whose last frame is **blank** (all block means within 12 of each other
and every block flat) are dropped too, for example a black screen before sharing starts.

### 5. Merge runs into slides

Consecutive runs are joined into one slide when both hold:

- the new run is not `Different` from the current slide's capture frame (so it is the same slide,
  or a **build** of it with more bullets), and
- the gap since the slide's last still frame is at most `gap_limit = max(2 × dwell, 4)` seconds
  (4 s by default), which bridges brief interruptions such as a menu.

When runs merge, the capture frame moves to the last frame of the newest run, so a slide that is
built up bullet by bullet is captured complete. When a slide closes, its appearance ends where the
next still picture starts if the gap was short, otherwise one `interval` after its last still frame.

### 6. Fold repeats

Presenters often go back to an earlier slide. `fold_repeats` compares each slide with the ones
already kept, using `same_slide`: two pictures are the same slide if either direction is not
`Different` (one may be a build of the other). A repeat is folded into the first one: its
appearances are added to the list (and sorted), and if it shows more content (more unmasked,
non-blank blocks) it becomes the capture.

### 7. Several sources (Adobe Connect)

`scan` runs steps 1–6 for each source separately. It then shifts each appearance onto the
recording's timeline with `on_timeline`: add the source's offset and cut at 0, because a Connect
share can start before the audio does. Finally `merge_sources` sorts all slides by first
appearance and folds repeats across sources (with no busy mask), so a presenter who shared the
same deck several times gets one slide per page. The result is sorted by first appearance and each
slide gets a 64-bit **difference hash** (`Signature::dhash`: the block means resampled to a 9 × 8
grid, one bit per "is the right neighbour brighter?") stored as hex in `slides.hash`.

### 8. Capture the pictures

`extract` asks ffmpeg for one frame per slide at its capture time (`Ffmpeg::grab`): the same crop,
scaled to at most `IMAGE_MAX_WIDTH` (1920 px) wide with even dimensions, saved as a high-quality
JPEG to a temporary file and then renamed into place as
`<recording dir>/slides/<slide id>.jpg`. Width and height are read back from the JPEG header
(`jpeg_size`). Scanning reports progress from 0 to 0.9 and the captures fill 0.9 to 1.0. On cancel
or error, any images already written are removed.

### Testing the detector without the app

[`examples/slides.rs`](../../crates/wwta-core/examples/slides.rs) runs the whole pipeline on a
file with the ffmpeg on `PATH`:

```sh
cargo run -p wwta-core --example slides -- <video|connect.zip|folder> <out-dir> [--crop x,y,w,h]
```

The unit tests in `detect.rs` use synthetic frames (a build, a cursor moving, a webcam tile,
blank frames, pure noise). `extracts_slides_with_ffmpeg` in `slides/mod.rs` renders a small test
video with ffmpeg and checks the slide count and times; it is skipped when ffmpeg is missing.

## Cropping

The user can limit detection to part of the frame (for example, only the shared screen in a video
that also shows the speaker). The Slides tab gets an uncropped preview frame from
`slide_preview_frame` (a JPEG at most 1280 px wide) and lets the user drag a rectangle
(`CropPicker` in [`SlidesTab.tsx`](../../src/components/recording/SlidesTab.tsx)). A `Crop` is
stored as fractions of the width and height. `Crop::clamped` keeps it inside the frame and at
least 5% in each direction; a crop that covers the whole frame is treated as no crop. ffmpeg gets
it as a `crop=w=iw*…:h=ih*…:x=iw*…:y=ih*…` filter.

## Storage

Slides are stored in three tables created in [`db.rs`](../../crates/wwta-core/src/db.rs) and used
by [`slides/store.rs`](../../crates/wwta-core/src/slides/store.rs).

```mermaid
erDiagram
    recordings ||--o{ slides : "has"
    recordings ||--o| slide_scans : "last scan"
    slides ||--o{ slide_appearances : "shown at"
    slides {
        TEXT id PK
        TEXT recording_id FK
        INTEGER idx
        TEXT image_path
        INTEGER width
        INTEGER height
        TEXT hash
        TEXT origin
        INTEGER hidden
        TEXT created_at
    }
    slide_appearances {
        TEXT slide_id FK
        TEXT recording_id FK
        REAL start
        REAL end
    }
    slide_scans {
        TEXT recording_id PK
        TEXT crop
        TEXT source
        INTEGER frames
        TEXT created_at
    }
```

- `slides.origin` is `detected` (found by a scan), `manual` (captured by the user with
  `add_slide_at`) or `imported` (came with the recording: BigBlueButton's own slide list, see
  [BigBlueButton](BigBlueButton-reference.md#slides)). `hidden` slides stay in the list but are left out of transcript exports.
- `slides.idx` is the order of first appearance. `renumber` recomputes it after every change.
- `slide_scans` remembers how the last scan ran: the crop (as JSON), the source kind and how many
  frames were sampled. A new scan replaces this row.
- All three tables cascade-delete with their recording.

Important rules in `store.rs`:

- **A rescan keeps manual and imported slides.** `replace_detected_slides` runs in one
  transaction: delete the detected slides, insert the new ones, stretch manual slides' appearances back to the end of the
  recording, then cut everything at the next start. It returns the image paths that are no longer
  used, and the caller deletes those files.
- **Imported slides are replaced on their own.** `replace_imported_slides` deletes the
  recording's `imported` slides, inserts the new ones and applies the next two rules. It writes no
  `slide_scans` row.
- **One slide on screen at a time.** `end_at_next_start` ends every appearance no later than the
  next appearance in the same recording starts, so nothing said is counted under two slides.
- **A manual slide takes over until the next slide.** `add_slide_at` grabs the frame at the
  requested time (with the last scan's crop) and gives it an appearance that runs to the end of the
  recording; `end_at_next_start` then cuts it at the next slide. Deleting a manual slide gives its
  time back to the slide it had cut short.

## Tauri commands and events

All slide commands are in [`src-tauri/src/slides.rs`](../../src-tauri/src/slides.rs) and are
called from [`src/store/slides.ts`](../../src/store/slides.ts) through `api.ts`.

| Command | What it does |
|---|---|
| `slides_tool_status` | The ffmpeg that will be used, and the custom path from Settings |
| `set_ffmpeg_path` | Save a custom ffmpeg path (checked with `-version` first), or clear it |
| `get_slides` | Last scan, slides, whether a scan is running, whether the video file is missing |
| `slide_preview_frame` | Full-size frame at a time, for the crop picker |
| `scan_slides` | Start a background scan (one per recording at a time) |
| `cancel_slide_scan` | Set the scan's cancel flag |
| `add_slide_at` | Capture the frame at a time as a manual slide |
| `set_slide_hidden`, `delete_slide` | Edit the list |
| `export_slides` | Export chosen slides in the given order |
| `relink_source` | Point a recording at its moved video file |

Running scans are tracked in `AppState.slide_jobs` (recording id → cancel flag). Progress is sent
on the `slides://progress` event as a `SlideProgress` with `stage` `running`, `done`, `error` or
`cancelled`, at most every 250 ms while running. When a scan ends, the app records a
`slides scanned` analytics event (outcome, slide count, whether it was cropped, seconds, file
format; see [Telemetry](Telemetry-reference.md)).

```mermaid
sequenceDiagram
    participant UI as Slides tab
    participant Cmd as scan_slides
    participant Job as scan thread
    participant FF as ffmpeg
    participant DB as SQLite
    UI->>Cmd: scan_slides(id, crop)
    Cmd->>Cmd: register cancel flag in slide_jobs
    Cmd-->>UI: Ok (returns at once)
    Cmd->>Job: spawn
    Job->>FF: sample_gray (raw frames on stdout)
    Job-->>UI: slides://progress running
    Job->>FF: grab one JPEG per slide
    Job->>DB: replace_detected_slides
    Job->>Job: delete images no longer used
    Job-->>UI: slides://progress done (slide count)
```

The command returns as soon as the job is registered. The thread does the slow work and reports
progress. A cancel that arrives after the last capture still throws the new images away and keeps
the old slides.

## Exporting slides on their own

[`slides/export.rs`](../../crates/wwta-core/src/slides/export.rs) handles the slide export dialog
([`SlideExport.tsx`](../../src/components/recording/SlideExport.tsx)). `SlideExportOptions` has a
format, a layout and a transcript switch:

| Format | Output |
|---|---|
| `pdf` | One page per entry. Written by a small hand-made PDF writer in [`slides/pdf.rs`](../../crates/wwta-core/src/slides/pdf.rs): each page embeds the JPEG as-is (DCTDecode) with a one-line Helvetica caption such as "Slide 3 · 1:34–2:10". Pages are 842 pt wide; height follows the image. The document title is stored as UTF-16 so Persian titles work; captions are ASCII. |
| `images` | ZIP with `images/slide-01.jpg`, … (stored, not recompressed) and `slides.csv` (one row per appearance: slide, file, start/end in seconds and as text). |
| `md` | The same ZIP plus `slides.md`: a heading per slide with its times and the image. |

| Layout | Meaning |
|---|---|
| `unique` | Each slide once, with every time it was shown |
| `timeline` | Every appearance in order; a slide shown twice appears twice |

With `includeTranscript` (Markdown only), each appearance is followed by the sentences said while
it was on screen: segments whose midpoint falls inside the appearance (`spoken_during`). PDF
captions list at most five times and then "+N more".

The file is written to a hidden temporary name next to the target (`.<name>.<uuid>.part`, created
with `create_new`) and renamed into place only when complete, so a failed export never leaves a
half-written file under the real name.

## Transcript exports

[`export/mod.rs`](../../crates/wwta-core/src/export/mod.rs) writes the transcript formats. The
Tauri commands are `export_transcript`, `preview_export` and `pdf_unsupported` in
[`commands.rs`](../../src-tauri/src/commands.rs); the dialog is
[`ExportDialog.tsx`](../../src/components/recording/ExportDialog.tsx).

### Options

`ExportOptions` (all switches; formats ignore the ones that don't apply):

| Option | Default | Effect |
|---|---|---|
| `timestamps` | on | Times before sentences, notes and chapters; AI citations like `[12]` become times like `[1:05]` |
| `speakers` | on | Speaker names, when speakers were detected |
| `analysis` | on | AI summary, key points, action items and chapter headings |
| `notes` | on | The user's notes |
| `slides` | off | Slides (not hidden) placed in the transcript (Markdown, Word, PDF only) |

### Two kinds of format

```mermaid
flowchart LR
    SRC["Source: segments, analysis, notes, speakers, slides"] --> DIRECT["Written straight from segments"]
    SRC --> DOC["build_doc: Doc model (blocks)"]
    DIRECT --> TXT["txt"]
    DIRECT --> SRT["srt / vtt"]
    DIRECT --> CSV["csv"]
    DIRECT --> JSON["json"]
    DOC --> MD["md"]
    DOC --> DOCX["docx (docx.rs)"]
    DOC --> PDF["pdf (pdf.rs)"]
    DOC --> PREV["Export dialog preview"]
```

Plain text, subtitles, CSV and JSON are written directly from the segments. Markdown, Word and PDF
are all rendered from one **document model** (`Doc`: a title, a meta line, a right-to-left flag
and a list of `Block`s: headings, speaker turns, paragraphs, list items and slides). The export
dialog previews that same model for Word and PDF, so the preview matches the file.

| Format | Details |
|---|---|
| `txt` | One line per sentence: optional `[time]`, optional `Speaker:`, text |
| `srt` | Numbered cues with `HH:MM:SS,mmm` times; speaker name as a `Name:` prefix |
| `vtt` | `WEBVTT` header, `HH:MM:SS.mmm` times; speaker as a `<v Name>` voice span |
| `csv` | RFC 4180 (CRLF rows, quoted fields) with a UTF-8 byte-order mark so Excel reads it correctly; columns `start,end,speaker,text` depending on options |
| `json` | `title`, `segments` (with word timings when timestamps are on), plus `analysis`, `notes` and `speakers` when included. A segment that an AI fix changed also carries the recognizer's text in `originalText`. |
| `md` | Headings, bullets and paragraphs from the document model. With slides, images are copied to a folder next to the file named `<file name> slides` (`slide_dir_name`) and linked with percent-encoded paths. |
| `docx` | A minimal WordprocessingML package written by hand in [`docx.rs`](../../crates/wwta-core/src/export/docx.rs). Right-to-left paragraphs get `w:bidi` and runs `w:rtl`. Fonts are Calibri and Tahoma. Slides are inline JPEGs in `word/media/`. |
| `pdf` | A4 pages laid out by [`export/pdf.rs`](../../crates/wwta-core/src/export/pdf.rs) with the `krilla` PDF library and the bundled Vazirmatn font (`assets/fonts/`). Text is shaped with `rustybuzz` (so Persian letters join) and reordered with the Unicode bidi algorithm; text stays selectable. Right-to-left glyphs that stand for several letters (lam-alef) carry them in visual order, because PDF readers turn such lines around letter by letter; otherwise "سلام" is copied as "سالم". Fonts are subset. |

### Where slides go in a document

`build_doc` lists every appearance of every non-hidden slide in time order. While it walks the
sentences, it puts a slide block before the first sentence that starts later than half a second
before the slide came up (`slide start < sentence start + 0.5`). Slides are sampled once a second,
so a slide found at 10.25 s changed somewhere in the second before and belongs with a sentence
that started at 10.0 s. Slides after the last sentence are added at the end, except in the
dialog's shortened preview.

### PDF and unsupported scripts

Vazirmatn covers Latin, Persian and Arabic. Before writing a PDF, `pdf_unsupported` checks whether
more than 5% of the letters belong to a script the font lacks entirely (Greek, Cyrillic, Hebrew,
Indic scripts, Thai, Han, kana, Hangul and others; see `unsupported_script`). It checks the
transcript alone and the whole document, so a short Chinese transcript with long English notes is
still caught. If so, the PDF export refuses with a message suggesting Word or Markdown. The dialog
asks the same question through the `pdf_unsupported` command before offering PDF.

### Preview

`preview_export` takes a `limit` and builds the export from only the first `limit` segments.
Text formats return the file text (`Preview::Text`); Word and PDF return the document model
(`Preview::Document`), which the dialog renders. Citations still resolve against the whole
transcript.

## Where to look in the code

| File | What's there |
|---|---|
| [`crates/wwta-core/src/slides/mod.rs`](../../crates/wwta-core/src/slides/mod.rs) | Types (`Slide`, `Appearance`, `Crop`, `SlideScan`), `video_sources`, `scan`, `extract`, JPEG header reading |
| [`crates/wwta-core/src/slides/detect.rs`](../../crates/wwta-core/src/slides/detect.rs) | The detector: signatures, busy mask, still runs, builds, folding repeats |
| [`crates/wwta-core/src/slides/ffmpeg.rs`](../../crates/wwta-core/src/slides/ffmpeg.rs) | Finding ffmpeg, probing, sampling gray frames, grabbing a JPEG |
| [`crates/wwta-core/src/slides/store.rs`](../../crates/wwta-core/src/slides/store.rs) | Database access for slides, rescans, manual slides, renumbering |
| [`crates/wwta-core/src/slides/export.rs`](../../crates/wwta-core/src/slides/export.rs) | Slide export: PDF, images ZIP, Markdown ZIP, CSV index |
| [`crates/wwta-core/src/slides/pdf.rs`](../../crates/wwta-core/src/slides/pdf.rs) | Minimal image-page PDF writer |
| [`crates/wwta-core/examples/slides.rs`](../../crates/wwta-core/examples/slides.rs) | Command-line example that runs detection on a file |
| [`crates/wwta-core/src/export/mod.rs`](../../crates/wwta-core/src/export/mod.rs) | Transcript formats, options, the `Doc` model, slide placement, preview |
| [`crates/wwta-core/src/export/pdf.rs`](../../crates/wwta-core/src/export/pdf.rs) | Transcript PDF layout, shaping, bidi, unsupported-script check |
| [`crates/wwta-core/src/export/docx.rs`](../../crates/wwta-core/src/export/docx.rs) | Word export |
| [`src-tauri/src/slides.rs`](../../src-tauri/src/slides.rs) | Slide commands, background scan, progress events |
| [`src-tauri/src/commands.rs`](../../src-tauri/src/commands.rs) | `export_transcript`, `preview_export`, `pdf_unsupported` |
| [`src/store/slides.ts`](../../src/store/slides.ts) | Frontend slide state and progress per recording |
| [`src/components/recording/SlidesTab.tsx`](../../src/components/recording/SlidesTab.tsx), [`SlideExport.tsx`](../../src/components/recording/SlideExport.tsx), [`ExportDialog.tsx`](../../src/components/recording/ExportDialog.tsx) | Slides tab, crop picker, slide export dialog, transcript export dialog |

## See also

- [Finding slides in a video (user guide)](Slides.md)
- [Exporting (user guide)](Exporting.md)
- [Adobe Connect recordings](Adobe-Connect-reference.md)
- [Data and search](Data-and-search-reference.md)
