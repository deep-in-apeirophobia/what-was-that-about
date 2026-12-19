# Slides

If your recording is a video of a presentation, the app can find the slides in it, keep one picture of each, and note every time it was on screen.

![The Slides tab, with six slides and the times each one was shown](images/slides.png)

## Before you start

This needs [ffmpeg](https://ffmpeg.org/download.html), a free program that reads video. The app doesn't include it. It looks for ffmpeg in the usual places, and you can point to it yourself in the **Slides** tab.

| System | Install ffmpeg with |
|---|---|
| Windows | `winget install ffmpeg` |
| macOS | `brew install ffmpeg` |
| Debian, Ubuntu | `sudo apt install ffmpeg` |

## Finding slides

Open a video's **Slides** tab and choose **Find slides**. Anything that stays on screen for about two seconds counts. Bullets that appear one at a time become one slide, the complete one. A slide that is shown twice is listed once with both times.

If the video also shows webcams or a chat, turn on **Only part of the screen** and drag a box around the area with the slides.

You can hide or delete slides you don't want, and add the current picture by hand with **Add** and the time.

Screen shares in Adobe Connect and BigBlueButton recordings work too. A BigBlueButton recording brings its slides with it, so you don't need to find them; see [Importing recordings](Importing-recordings.md#bigbluebutton-recordings).

## Exporting slides

| Format | What you get |
|---|---|
| Slides PDF | One page per slide |
| Slide images | A ZIP with JPEGs and a table of when each was shown |
| Slides in Markdown | A ZIP with each slide next to what was said about it |

You can also put the slides into a PDF, Word or Markdown export of the transcript. See [Exporting](Exporting.md).
