# How slide detection works

## In short

The app looks at one small gray picture per second of video. When the picture stays the same for about two seconds, it's a slide. Then it compares the slides it found, so one that is shown twice is kept once. No AI is involved.

```mermaid
flowchart TD
    v["Video"] -->|"ffmpeg"| f["One small gray frame<br/>per second"]
    f --> m["Ignore areas that<br/>never stop moving"]
    m --> s["Find stretches where<br/>the picture holds still"]
    s --> b["Join bullets that<br/>appear one by one"]
    b --> d["Fold repeated slides"]
    d -->|"ffmpeg"| c["Grab each slide<br/>at full size"]
    c --> l[("Library")]
```

## Comparing two frames

Comparing pixel by pixel would fail, because a moving mouse pointer and video compression change pixels all the time. So each 320×180 frame is divided into a grid of 16 by 9 blocks. For every block the app notes how bright it is, how much detail it has, and the brightness of 25 small cells inside it.

Two frames then differ in one of three ways:

| Result | Meaning |
|---|---|
| Same | Only a few blocks changed, about 2.5%. That's the pointer or noise. |
| Added | Something appeared where the background was empty. That's the next bullet. |
| Different | Something that was there has changed or gone. That's a new slide. |

"Added" is what makes bullets work. Five bullets that appear one by one are one slide, and the app keeps the picture with all five.

## Webcams and clocks

In a recorded video call, part of the picture never stops moving. Blocks that change in more than 35% of the frames are ignored. If that would ignore most of the picture, the video isn't a presentation and the app uses the whole frame. Selecting the area yourself, with **Only part of the screen**, is more reliable.

## Repeats

Every new slide is compared with the ones before it. If they match, or one is a fuller version of the other, they become one slide with several times. The fullest picture is kept.

## Adobe Connect

A Connect meeting can have several screen shares, each with its own clock. The app puts them on the recording's timeline, using the same start times as for [the voices](How-audio-decoding-works.md#adobe-connect), and then folds repeats across all of them.

## If something goes wrong

If ffmpeg stops well before the end of a video, the scan fails with a message and earlier results stay. The app doesn't present half a video as complete. Slides you added by hand survive a new scan.

ffmpeg runs as a separate program. The app looks for it on the system path, in the folders where package managers put it, and at the path you chose.

## Where it is in the code

| File | What it does |
|---|---|
| [`slides/detect.rs`](../../crates/wwta-core/src/slides/detect.rs) | Comparing frames and finding slides, with all limits in `DetectParams` |
| [`slides/ffmpeg.rs`](../../crates/wwta-core/src/slides/ffmpeg.rs) | Finding and running ffmpeg |
| [`slides/store.rs`](../../crates/wwta-core/src/slides/store.rs) | Slides in the database |
| [`slides/export.rs`](../../crates/wwta-core/src/slides/export.rs), [`slides/pdf.rs`](../../crates/wwta-core/src/slides/pdf.rs) | Exports |
| [`slides.rs`](../../src-tauri/src/slides.rs) | Background scans and their progress |

## Every detail

The developer reference goes deeper: [Slides and exports](Slides-and-exports-reference.md).
