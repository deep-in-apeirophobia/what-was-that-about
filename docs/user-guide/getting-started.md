# Getting started

[Wiki home](../README.md) › User guide

This page takes you from a fresh install to your first transcript. What Was That About turns
audio and video into text **on your own computer**. To do that it needs a *speech model*: a
file that recognizes speech in one or more languages. Models are not bundled with the app, so
the first thing you do is pick one and download it (or copy it in by hand if the computer is
offline).

## The big picture

1. **Install the app** for Windows, Linux or macOS.
2. **Pick your language and a speech model** on the first-run screen. The app suggests one.
3. **Optionally add an OpenRouter key** for AI features (summaries, chapters, Ask). You can skip
   this.
4. **Import a recording.** It is transcribed automatically as soon as a model is ready.

Everything except the optional AI features works without an internet connection once the
model is installed.

## Install the app

Download an installer from the project's
[Releases page](https://github.com/deep-in-apeirophobia/what-was-that-about/releases).
Releases marked *pre-release* are **nightly** builds with the newest changes; the others are
**stable**.

| System | File to download | Notes |
|---|---|---|
| Windows 10/11 | `.exe` (per-user installer) or `.msi` | The installers aren't code-signed yet, so SmartScreen may warn you. Click **More info → Run anyway**. Prefer the `.exe`: it can update itself in place. |
| Linux | `.AppImage`, `.deb` or `.rpm` | Whisper models need the Vulkan loader: `libvulkan1` (Debian/Ubuntu) or `vulkan-loader` (Fedora). On NixOS use `appimage-run`. |
| macOS 11 or later | `.dmg` (Apple Silicon and Intel) | Builds aren't notarized. The first time, right-click the app and choose **Open**, or run `xattr -dr com.apple.quarantine "/Applications/What Was That About.app"`. |

Installed apps keep themselves up to date. See
[Settings and privacy](settings-and-privacy.md) for update channels and how to turn automatic
updates off.

## First run: the setup screen

![First-run setup screen with the speech model step](../images/onboarding.png)

The first time you open the app, and as long as no speech model is installed, a window titled
**Welcome to What Was That About** appears. It has three steps, shown as a progress bar at the
top: **Speech model**, **AI features** and **Done**. You can leave at any time with
**Skip setup** (top right); everything it does can also be done later from Settings.

### Step 1: Speech model

1. Under **Which language are your recordings in?**, choose the language you usually record in.
   English is the default.
2. Wait a moment while the app shows "Checking what this computer can run…". It runs a short
   speed test so it can tell which models will be fast enough here.
3. Two model cards appear. The one marked **Recommended for this computer** is selected. Each
   card shows how long an hour of audio is expected to take on this computer and how big the
   download is. Click **Show all … models for …** to see every model for your language.
4. Click **Install *model name*** at the bottom. A progress bar shows the download.
   You can click **Continue** while it downloads; the download keeps going in the background.
5. To stop the download, click **Cancel**.

> **Tip:** If you keep the recommended model, the app stays on "Automatic" and will switch to a
> better model if you install one later. If you pick a different model, it becomes your
> default.

### Step 2: AI features (optional)

AI features use [OpenRouter](https://openrouter.ai), an online service that gives access to
many language models for a small fee per use. Transcription never uses it.

1. Click **Get a key** to open OpenRouter's key page in your browser, create a key, and paste
   it into **OpenRouter API key** (it starts with `sk-or-`).
2. Click **Test** to check that it works.
3. Click **Save key**, or click **Skip for now** to continue without AI.

What is sent to OpenRouter, and what it costs, is explained in [AI features](ai-features.md).

### Step 3: Done

The last step says **You're all set** once a model for your language is installed, or
**Almost there** while it is still downloading. It also shows a switch,
**Share anonymous usage statistics and crash reports**, which you can turn off here or later in
**Settings → Privacy**. Click **Import audio** to choose your first files, or **Close**.

## How the app picks a model

You don't have to understand this to use the app, but it explains the labels you'll see.

- Models are **listed for one language at a time**: the language you chose. A model is only
  used for languages it supports; the app never falls back to a model for another language.
- They are **ranked by accuracy** for that language (from public benchmarks) **and by speed on
  your computer**.
- **Recommended for this computer** marks the most accurate model that transcribes faster than
  real time here, meaning an hour of audio takes less than an hour.
- Speeds start as **estimates** from a quick test of your processor and graphics card. After a
  model has transcribed a recording longer than a minute, the app uses the speed it actually
  measured instead.

Some models (the Whisper family, Kotoba-Whisper and Taraneh) are built to run on a **GPU**
(graphics card). They still work on the processor (CPU), but slowly. The others run well on any
modern CPU. The full model list with sizes and licences is in the
[project README](../../README.md#speech-models).

## The Speech models page

![Speech models page listing models ranked for the chosen language](../images/models.png)

You can install, remove and switch models at any time on the **Speech models** page. To get
there, open **Settings** (bottom of the sidebar) and click **Open speech models**. While no
model is installed, the sidebar also shows a **Needs a model** chip that takes you straight
there.

On this page:

| What you see | What it does |
|---|---|
| **I transcribe in** (top right) | Changes the language the list is ranked for. |
| A model card | Shows its accuracy for your language, how long an hour of audio takes here, and the download size. |
| **Install** / **Retry install** | Downloads the model. Downloads resume if they are interrupted. |
| **Cancel** | Stops a download in progress. |
| **Use by default** | Makes an installed model the one new transcriptions use. |
| **Delete** | Removes the model's files. Your existing transcripts are kept. |
| **Details** / **Details and manual install** | Engine, size, licence, a link to the model page, and the manual install files. |
| **Models for other languages** | Models that don't handle your chosen language. |
| **Speaker detection** | An optional small model that tells voices apart (see [Transcripts and the player](transcripts-and-player.md#speakers)). |
| **This computer** | Your system, CPU, memory, GPU, and the **Data folder** where the app keeps everything. |

The default model can also be chosen in **Settings → Transcription → Default speech model**.
"Automatic" there means "the recommended model".

## Installing a model offline (manual install)

Use this when the computer that runs the app has no internet access, or a download keeps
failing.

1. On the **Speech models** page, open the model's **Details and manual install**. (On the
   setup screen, click **I already downloaded the files…** instead.)
2. The section **Manual install — I downloaded the files myself** lists every file the model
   needs, with its size. Each has a **Download** link.
3. Download those files on any computer that has internet, and copy them to this computer
   (a USB stick works).
4. Click **Import files…** and **select all the files at once**. The app checks them and copies
   them into place.

The app checks each model file against a known fingerprint (a SHA-256 checksum) before using
it, so a damaged or wrong file is rejected rather than silently used. For the Taraneh model
you can also import a ready-made whisper.cpp `ggml-*.bin` file.

## Your first transcript

1. Drag an audio or video file onto the app window, or click **Audio or video files…** under
   **Import** in the sidebar. See [Importing recordings](importing.md) for all the ways.
2. The recording appears in the **Library**. If a model for your language is ready, it is
   queued and transcribed automatically. Its card shows a progress bar.
3. Open the recording to watch sentences appear as they are recognized. You can already read
   and play them.
4. When it finishes, a **Transcript ready** message appears (if you are on another page), with
   an **Open** button.

Then read on in [Transcripts and the player](transcripts-and-player.md).

## Troubleshooting

| Problem | What to do |
|---|---|
| The setup screen says "Couldn't analyze this computer" or shows no time estimates | On the Speech models page, click **Try again**. You can still install a model; only the speed estimates are missing. |
| A model download fails | Click **Retry install**. Downloads resume where they stopped. If it keeps failing, use the manual install above. |
| The first Whisper transcription is very slow on an NVIDIA card | The graphics driver compiles its shaders once, which can take a couple of minutes. Later runs are fast. |
| **GPU acceleration** shows **Unavailable** | The GPU driver or the Vulkan loader is missing. Transcription falls back to the CPU. On Linux, install `libvulkan1` / `vulkan-loader`. |
| A laptop with two graphics cards uses the wrong one | The app picks the dedicated GPU with the most memory. The **This computer** panel shows which device it found. |
| Windows SmartScreen or macOS Gatekeeper blocks the app | See the install table above. |

More answers are in the [FAQ](faq.md).

## See also

- [Importing recordings](importing.md)
- [Transcripts and the player](transcripts-and-player.md)
- [Settings and privacy](settings-and-privacy.md)
- [FAQ and troubleshooting](faq.md)
