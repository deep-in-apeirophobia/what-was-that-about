# Slides

[Wiki home](../README.md) › User guide

Many recordings are videos of someone presenting: a lecture with slides, a meeting with a
shared screen. The app can go through the video, pick out each slide that was shown, and list
it with every time it was on screen. Clicking a slide plays the recording from there, and you
can export the slides as a PDF, a set of images, or Markdown notes with what was said next to
each slide. Finding slides runs on your computer and needs no AI key.

![Slides tab showing slides found in a video, with their times](../images/slides.png)

## Before you start

- **The recording must have a picture.** The **Slides** tab only appears for recordings that
  may contain video (not for audio-only files like `.mp3` or `.wav`). For
  [Adobe Connect recordings](importing.md), the app looks at the meeting's **screen-share**
  streams.
- **You need ffmpeg.** ffmpeg is a free program that reads video. The app doesn't include it,
  so you install it once:

  | System | Install command |
  |---|---|
  | macOS (Homebrew) | `brew install ffmpeg` |
  | Windows | `winget install ffmpeg` |
  | Linux (Debian/Ubuntu) | `sudo apt install ffmpeg` (or your distribution's package manager) |

  The app looks for ffmpeg on your `PATH` and in common install folders (such as
  `/opt/homebrew/bin` on a Mac). If it doesn't find it, the Slides tab says **Finding slides
  needs ffmpeg**. After installing, click **Check again**. If ffmpeg is somewhere unusual, click
  **Choose ffmpeg…** and pick the program yourself. The app checks that the file really is
  ffmpeg and remembers it.

## Find the slides

1. Open the recording and click the **Slides** tab in the side panel.
2. You see **Find the slides in this video**. Anything that stays on screen for a few seconds
   becomes a slide.
3. Optional: turn on **Only part of the screen** to leave out webcams, chat and meeting
   controls (see [Choose the slide area](#choose-the-slide-area)).
4. Click **Find slides**.
5. A progress bar shows **Looking for slides…** with a percentage. This reads the whole video
   once. You can keep listening, or open other recordings, meanwhile. Click **Cancel** to stop.

When it is done, the slides appear as a grid of cards. If nothing stayed on screen long enough,
you see **No slides found**; try choosing the slide area, or add frames yourself.

### How slides are recognized

The app looks at about one frame per second and treats a picture that holds still for a couple
of seconds as a slide. It is designed to cope with typical presentation videos:

- A moving mouse pointer and video compression noise don't count as changes.
- Parts of the screen that keep changing for most of the video (a webcam tile, a clock, a live
  chat) are ignored automatically.
- **Bullets added one at a time stay one slide**: when a picture only adds content to empty
  areas, it is merged with the slide before it.
- **A slide shown again is listed once**, with each time it was up. If the presenter goes back
  to slide 3, you get one "Slide 3" with two times.

### Choose the slide area

If the video shows more than the slides (a webcam next to them, a meeting's controls), you can
tell the app where to look:

1. Turn on **Only part of the screen**. A frame of the video appears.
2. **Drag over the area that shows the slides.** Everything outside is dimmed.
3. Not a good frame? Click **Another frame** for a different moment. **Reset** clears your
   selection.
4. Click **Find slides**.

The area you chose is remembered and offered again when you search again.

## Use the slides

Each card shows the slide's picture, its number ("Slide 4") and one time chip per appearance.

- **Click the picture** to play from the first time it was shown.
- **Click a time chip** to play from that appearance. Hover it to see from when to when the
  slide was up.
- While the recording plays, the current slide is highlighted, and the list scrolls to it when
  the player is following along.

The bar at the top stays in view while you scroll. It shows how many slides there are and how
many times they were shown in total, plus:

| Control | What it does |
|---|---|
| **Add 12:34** | Adds the frame at the current playback time as a slide (the label shows that time). Use it for slides the search missed |
| **Export…** | Opens the export dialog on the slide formats (see below) |
| **⋯** → **Find slides again…** | Search again, for example with a different slide area |
| **⋯** → **Show hidden slides** | Shows slides you hid (with how many); **Don't show hidden slides** hides them again |

A slide you add yourself is labelled **Added by you**. It counts as shown until the next slide
starts.

### Hide or delete a slide

Hover a card and open its **⋯** menu:

- **Hide** keeps the slide but leaves it out of the list and of exports. Hidden slides are
  marked **Hidden** when shown. Choose **Show again** to bring one back.
- **Delete** removes it.

Hide is the safer choice for a slide you don't want right now: it is easy to undo.

### Searching again

**Find slides again…** replaces the slides found earlier. Slides you added by hand stay.

## Export slides

1. Click **Export…** in the Slides tab (or open the recording's **Export** button and pick a
   format under **Slides**).
2. Choose a format:

   | Format | File | What's inside |
   |---|---|---|
   | **Slides PDF** | `.pdf` | A page per slide, with a caption such as "Slide 3 · 1:20–2:05, 14:10–14:40" |
   | **Slide images** | `.zip` | One JPEG per slide in an `images/` folder, plus `slides.csv` listing every time each slide was shown |
   | **Slides in Markdown** | `.zip` | `slides.md` with each slide's picture and times, optionally what was said, plus the images and `slides.csv` |

3. Pick the slides. All slides that aren't hidden are chosen to start with. Click a slide to
   tick or untick it, or use **Select all** / **Select none**. The header shows "5 of 12
   chosen".
4. Set the options:
   - **Shown more than once**: **Once** (each slide once, with all its times) or **Each time**
     (one entry per appearance, in order; a slide shown twice appears twice). Not shown for
     Slide images, where each picture is stored once.
   - **What was said** (Markdown only, needs a transcript): puts the transcript of each
     appearance under its slide.
5. The footer tells you how many pages or images you will get. Click **Export Slides PDF…**
   (or the matching button), choose where to save, and you're done.

Exported slides are numbered in the order you chose, starting at 1.

### Slides inside a transcript export

You can also put slides **into a transcript**: in the export dialog, choose **PDF**, **Word**
or **Markdown** under **Documents** and switch on **Slides** under **Include**. Each slide then
appears just before what was said while it was on screen. See [Exporting](exporting.md).

## Keyboard tips

- <kbd>Space</kbd> plays or pauses, so you can pause on a slide and click **Add** to capture it.
- <kbd>←</kbd>/<kbd>→</kbd> skip 5 seconds back or forward, handy for finding the right frame
  before adding it.
- In the export dialog's format list, the arrow keys move between formats.

## Troubleshooting

- **"Finding slides needs ffmpeg" even though I installed it.** Apps started from the desktop
  may not see the same `PATH` as your terminal. Click **Choose ffmpeg…** and pick the
  `ffmpeg` program (for example `/opt/homebrew/bin/ffmpeg` on a Mac). If you chose a file that
  later moved, use **Stop using … and look again**.
- **"ffmpeg wasn't found." above slides I already have.** Your slides stay usable. Finding or
  adding more needs ffmpeg again: click **Choose…** or **Check again**.
- **"The video file has moved."** The recording wasn't copied into the library, and the
  original file isn't where you imported it from. Click **Locate the file…** (or **Locate…**)
  and pick it. To avoid this, keep **Settings → Library → Copy imported files into the
  library** on.
- **Too many slides, or slides from a webcam.** Use **Find slides again…** with **Only part of
  the screen** and select just the slide area.
- **A slide is missing.** Pause on it and click **Add**.
- **No Slides tab.** The recording is audio-only.

## See also

- [Exporting](exporting.md): all export formats, including slides inside a transcript
- [Importing](importing.md): adding videos and Adobe Connect recordings
- [Transcripts and player](transcripts-and-player.md): playback and keyboard shortcuts
- [Slides and exports (technical)](../technical/slides-and-exports.md): how detection works inside
