# Speech models

A speech model is the file that does the listening. The app downloads one when you ask it to and runs it on your computer. You choose it once per language in **Settings → Speech models**.

![The Speech models page, with a card per model showing its error rate, its speed on this computer and its download size](images/models.png)

## Which one should I use?

Use the one marked **Recommended for this computer**. It's the most accurate model that transcribes faster than real time on your hardware, so an hour of audio takes less than an hour. [Choosing a model](How-model-selection-works.md) explains how the app works that out.

If you want to choose yourself, these are the differences that matter:

- **CPU or GPU.** Models that run on the CPU work on any computer. Whisper models, including Taraneh and Kotoba, want a graphics card and are slow without one.
- **Word timings.** Cohere, Qwen3 and FireRed models give a time for each sentence but not for each word, so playback highlights the sentence only.
- **Punctuation.** FireRed and Kotoba write none.

## The catalog

| Model | Languages | Runs on | Download | License |
|---|---|---|---|---|
| [Parakeet TDT 0.6B v2](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) | English | CPU | 661 MB | CC-BY-4.0 |
| [Parakeet Ultra](https://huggingface.co/moondream/parakeet-ultra) | 25 European languages, including German and Dutch | CPU | 671 MB | CC-BY-4.0 |
| [Cohere Transcribe](https://huggingface.co/CohereLabs/cohere-transcribe-03-2026) | 14 languages, including English, German, Dutch, Chinese, Japanese and Arabic | CPU | 2.9 GB | Apache-2.0 |
| [Qwen3-ASR 0.6B](https://huggingface.co/Qwen/Qwen3-ASR-0.6B) | 30 languages and 22 Chinese dialects | CPU | 987 MB | Apache-2.0 |
| [X-ASR Zipformer](https://github.com/Gilgamesh-J/X-ASR) | Mandarin, English | CPU | 176 MB | Apache-2.0 |
| [FireRedASR2](https://github.com/FireRedTeam/FireRedASR2S) | Mandarin, Chinese dialects, English | CPU | 1.2 GB | Apache-2.0 |
| [FastConformer Arabic](https://huggingface.co/nvidia/stt_ar_fastconformer_hybrid_large_pc_v1.0) | Arabic (Modern Standard) | CPU | 136 MB | CC-BY-4.0 |
| [Parakeet Japanese](https://huggingface.co/nvidia/parakeet-tdt_ctc-0.6b-ja) | Japanese | CPU | 656 MB | CC-BY-4.0 |
| [Kotoba-Whisper v2.0](https://huggingface.co/kotoba-tech/kotoba-whisper-v2.0) | Japanese | GPU | 538 MB | Apache-2.0 |
| [Whisper large-v3 turbo](https://huggingface.co/openai/whisper-large-v3-turbo) | 99 languages | GPU | 874 MB | MIT |
| [Whisper large-v3](https://huggingface.co/openai/whisper-large-v3) | 99 languages | GPU | 1.1 GB | MIT |
| [Taraneh-WLarge](https://huggingface.co/areffarhadi/Taraneh-WLarge) | Persian | GPU | 6.2 GB, 1.7 GB after conversion | MIT |
| [TinyASR Persian](https://huggingface.co/TelegramMessenger/TinyASR) | Persian | CPU | 38 MB | Apache-2.0 |

Commercial use is allowed for all of them. Detecting speakers needs one more small model, described in [Speakers](Speakers.md).

## Shenava was replaced by TinyASR

TinyASR Persian makes fewer mistakes than Shenava Koochik and is a twelfth of the size. If you have Shenava installed, the app downloads TinyASR (38 MB) the next time it starts. Shenava keeps working until then. After TinyASR has transcribed its first recording, the app deletes Shenava and tells you. If Shenava was your default model, TinyASR becomes the default. Your transcripts aren't changed.

Without internet, the app tries again each time it starts. You can also [install TinyASR from files](#installing-without-internet).

## Languages

Pick the language you record in at the top of the Speech models page or in Settings. The app only transcribes with a model that handles that language. If none is installed, it tells you instead of producing nonsense with another one.

If your recordings are in different languages, switch the language before you import or re-transcribe each one. The [command-line tool](Building-and-releasing.md#the-command-line-tool) can also detect the language, with `--language auto` and a Whisper model.

To transcribe one recording with a different model, open its **…** menu and choose **Re-transcribe with** another installed model.

## Installing without internet

Every model card has a **Details and manual install** section that lists the exact files and their addresses.

1. On any computer with internet, download those files.
2. Copy them to this computer, on a USB stick for example.
3. Choose **Import files…** on the model's card and select them all at once.

The app checks the files before installing them. For Taraneh you can also import a ready-made whisper.cpp `ggml-*.bin` file.

## Good to know

- Downloads resume if the connection drops, and after you restart the app.
- The first transcription with a Whisper model on an NVIDIA card can wait a couple of minutes while the driver compiles shaders. The result is cached, so later runs start at once.
- The speed on a card is an estimate until you transcribe something longer than a minute with that model. After that it is the measured speed.
