# Getting started

Installing takes a few minutes, plus the time to download one speech model (136 MB to 6.2 GB, depending on the language and model).

## 1. Install the app

Download the file for your system from [Releases](https://github.com/deep-in-apeirophobia/what-was-that-about/releases).

| System | File | Note |
|---|---|---|
| Windows 10 or 11 | `.exe` (recommended) or `.msi` | The installers aren't code-signed, so SmartScreen may warn. Choose **More info → Run anyway**. Only the `.exe` install can update itself. |
| Linux | `.AppImage`, `.deb` or `.rpm` | Whisper models need `libvulkan1` (`vulkan-loader` on Fedora). On NixOS use `appimage-run`. |
| macOS 11 or newer | `.dmg` (Apple Silicon or Intel) | The app isn't notarized. Right-click it and choose **Open** the first time. |

If macOS still refuses to open the app, run this once:

```sh
xattr -dr com.apple.quarantine "/Applications/What Was That About.app"
```

## 2. Install a speech model

The app doesn't include speech models. On first launch it asks which language your recordings are in and offers the models that fit that language and your computer.

![The first-run screen with a language picker and two model cards, one marked as recommended for this computer](images/onboarding.png)

Take the one marked **Recommended for this computer** unless you have a reason not to. You can add others later from **Settings → Speech models**. If this computer has no internet, see [installing without internet](Speech-models.md#installing-without-internet).

The next step sets up the AI features. Paste an OpenRouter key, or choose **Use an agent installed on this computer** to use Claude Code, Codex, Gemini CLI or Antigravity if you have one signed in; the app lists the ones it finds ([Using a local agent](Using-a-local-agent.md)). You can skip this step. Transcription, search, notes, speakers, slides and exports all work without AI.

## 3. Add a recording

Drop an audio or video file onto the window, or choose **Audio or video files…** in the sidebar. The app reads the sound, draws the waveform and starts transcribing. Sentences appear as they are recognized, and you can read and play them before the rest is done.

![A recording being transcribed, with a progress bar above the sentences recognized so far](images/transcribing.png)

## 4. Use it

- Click any sentence to play it.
- Press <kbd>Ctrl</kbd>+<kbd>K</kbd> (<kbd>⌘</kbd>+<kbd>K</kbd> on a Mac) to search everything.
- Press <kbd>N</kbd> to write a note on the current sentence.
- With an OpenRouter key or a local agent set up, choose **Fix transcript & analyze** for a summary, chapters, topics and action items.

Press <kbd>?</kbd> for the full list of [keyboard shortcuts](Keyboard-shortcuts.md).

## Next

[Reading and playback](Reading-and-playback.md) covers the main screen. [AI features](AI-features.md) explains what the AI features do and what they cost.
