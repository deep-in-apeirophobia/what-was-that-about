# How transcription works

## In short

The app cuts the sound into short windows that contain speech and gives them to the speech model one after another. The model answers with words and the time of each. The app puts the windows back together and cuts the text into sentences.

```mermaid
flowchart TD
    pcm["Sound, 16 kHz"] --> vad["Find speech<br/>Silero VAD"]
    vad --> win["Group into windows<br/>10 to 20 s"]
    win --> eng{"Which kind<br/>of model?"}
    eng -->|"CPU models"| sherpa["sherpa-onnx"]
    eng -->|"Whisper models"| wh["whisper.cpp"]
    sherpa --> words["Words with times"]
    wh --> words
    words --> split["Cut into sentences"]
    split --> db[("Library")]
```

## Finding the speech

[Silero VAD](https://github.com/snakers4/silero-vad) is a 643 KB model that answers one question many times per second: is someone talking? It's the only model built into the app. Silence is skipped, which saves time and avoids a known weakness of speech models, which like to invent text when nobody speaks.

A pause of 0.35 seconds ends a stretch of speech. Each stretch gets a tenth of a second of padding so the first and last sounds aren't cut off.

## Making windows

Stretches that are close together are joined into windows. Longer windows give the model more context. Shorter ones give more precise times when the model doesn't report word times itself.

| Kind of model | Window | Why |
|---|---|---|
| Parakeet, X-ASR, FastConformer (transducers) | up to 20 s | They time every word |
| Parakeet Japanese (CTC) | up to 12 s | They time every word |
| Cohere, Qwen3 | up to 12 s | No word times, so the window sets how precise a sentence's time is |
| FireRedASR2 | up to 10 s | The same, and it invents text on long input |
| Whisper family | up to 20 s | Close to what Taraneh was trained on, and less is lost if the model stops early |

Because the app makes the windows itself, it knows exactly where each one started. A word at 3.2 seconds in a window that began at 60 seconds is at 63.2 seconds.

## CPU models

[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) runs these. The app sends four windows at a time and adds half a second of silence to each, because some models otherwise drop the last syllable.

TinyASR has its own small library instead. It finds the speech and the ends of sentences itself, so the app skips the steps above and hands it up to ten minutes of audio at a time.

## Whisper models

[whisper.cpp](https://github.com/ggml-org/whisper.cpp) runs these on the graphics card, through Vulkan on Windows and Linux and Metal on macOS. Whisper needs some extra care:

- **A prompt for style.** Whisper copies the style of the text before it. The app gives it a short sentence with punctuation, such as "Hello, and welcome. Let's begin.", so the transcript has punctuation too. If the model repeats that sentence back over silence, the app drops it.
- **Word times by alignment.** Whisper's own times are rough. The app looks at which moments of the sound the model paid attention to while writing each word. This is called DTW alignment, and it's the **Precise word timings** setting.
- **Early stops.** Whisper sometimes ends a window too soon. If the last word is well before the end and the VAD still hears speech after it, the app sends the rest again, up to three times.
- **One language.** The whole recording is decoded in the language you chose. If the engine is asked to detect it, which the command-line tool can do, it does so once, on the first window of five seconds or more, and keeps the result.
- **Thorough on the GPU, quick on the CPU.** On a graphics card the model considers five candidates at each step. On a CPU it uses a faster method.

## Making sentences

A window may hold several sentences, or half of one. The app cuts after sentence-ending punctuation in any script and joins pieces that are too short. Anything still longer than nine seconds is cut at its longest pause. Models without word times skip this step.

Chinese, Japanese, Thai and similar scripts don't put spaces between words. There, each character counts as a word for highlighting, and the app doesn't add spaces. For Persian, number words are turned into digits here.

## The job queue

```mermaid
stateDiagram-v2
    [*] --> new: import
    new --> queued: a model is installed
    queued --> transcribing
    transcribing --> ready: saved
    transcribing --> error: something failed
    transcribing --> new: cancelled
    new --> needsDecode: unknown format
    needsDecode --> queued: web view decoded it
    ready --> queued: transcribe again
    error --> queued: try again
```

One thread works through the queue, one recording at a time. Sentences are sent to the interface as they are recognized, so you can start reading. The transcript is saved to the database in one step at the end. If the app closes halfway, the recording goes back to its earlier state at the next start.

Loading a large model takes seconds and up to a few gigabytes of memory. The app keeps it loaded between jobs and lets go of it after 60 seconds without work.

## Where it is in the code

| File | What it does |
|---|---|
| [`asr/mod.rs`](../../crates/wwta-core/src/asr/mod.rs) | The pipeline, and the `Engine` trait that both engines implement |
| [`asr/vad.rs`](../../crates/wwta-core/src/asr/vad.rs) | Finding speech |
| [`chunking.rs`](../../crates/wwta-core/src/chunking.rs) | Windows, and building words from pieces |
| [`asr/sherpa.rs`](../../crates/wwta-core/src/asr/sherpa.rs), [`asr/whisper.rs`](../../crates/wwta-core/src/asr/whisper.rs) | The two engines |
| [`text.rs`](../../crates/wwta-core/src/text.rs) | Sentences, Persian digits, style prompts |
| [`worker.rs`](../../src-tauri/src/worker.rs) | The queue and the loaded model |

## Every detail

The developer reference goes deeper: [Transcription pipeline](Transcription-pipeline-reference.md).
