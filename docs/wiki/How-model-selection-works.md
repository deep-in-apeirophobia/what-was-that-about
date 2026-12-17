# How model selection works

## In short

The app knows how accurate each model is in your language, from public tests. It knows how fast each one was on a reference computer. It measures how your computer compares, which gives an estimated speed here. Then it recommends the most accurate model that is fast enough.

```mermaid
flowchart TD
    cat["Catalog<br/>accuracy per language,<br/>speed on a reference computer"] --> est
    bench["Half-second CPU test"] --> est["Estimated speed<br/>on this computer"]
    gpu["Graphics card<br/>name and memory"] --> est
    real["Your own transcriptions<br/>longer than a minute"] -->|"replaces the estimate"| est
    est --> pick{"Faster than<br/>real time?"}
    cat --> pick
    pick -->|"yes"| best["Most accurate<br/>is recommended"]
    pick -->|"none is"| fast["Fastest<br/>is recommended"]
```

## Accuracy

Accuracy is an error rate: of 100 words, how many come out wrong. For Chinese and Japanese it counts characters. Each language uses one public test, so numbers can be compared within a language and not between languages. The sources are in the [README](../../README.md#speech-models).

## Speed

**CPU models.** The catalog speeds come from a cloud server with eight virtual cores. The app multiplies small grids of numbers for about half a second, which is the kind of work a speech model does, and compares the score with that server's. Twice the score means twice the speed. This runs once per app version, and only when nothing is transcribing.

**GPU models.** The catalog speeds come from an RTX 3070 Laptop GPU. The app guesses how your card compares from its name and memory. This is a rough guess.

**Reality wins.** After you transcribe something longer than a minute, the measured speed replaces the estimate for that model. Speeds are kept apart per device, thread count and word timing setting, because each changes the result.

**Memory.** A Whisper model needs about 1.5 times its file size on the graphics card, plus headroom. If it doesn't fit, it runs on the CPU and the estimate says so. The estimate and the code that loads the model use the same rule, so they can't disagree.

## The choice

Among the installed models that handle the language:

1. If you picked a default and it handles the language, use it.
2. Otherwise take the models that keep up with real time. An estimate must reach 1.3× to count, since it can be off. A measured speed counts from 1.0×.
3. Pick the most accurate. Models within half a percentage point are treated as equally accurate, and the fastest of them wins.
4. If no model keeps up, use the fastest.
5. If no installed model handles the language, stop and say so.

This logic exists twice, in Rust for running a job and in TypeScript for the page that shows the recommendation. If you change one, change the other.

## Downloading a model

```mermaid
sequenceDiagram
    participant U as You
    participant A as App
    participant H as Hugging Face
    U->>A: Install
    loop each file
        A->>H: get the file, from where it stopped
        H-->>A: bytes, saved as name.part
        Note over A: retries up to 8 times
        A->>A: check the SHA-256
        A->>A: rename to its final name
    end
    opt Taraneh only
        A->>A: convert to whisper.cpp format
    end
    A->>A: write installed.json
```

Every address points at one fixed version of the file, so a model can't change after a release. A model counts as installed only once `installed.json` exists, so a half-finished download is never used.

Taraneh is published in a research format. Converting it normally takes Python scripts from the whisper.cpp project. The app has its own converter in Rust that produces the same bytes.

## Where it is in the code

| File | What it does |
|---|---|
| [`models.rs`](../../crates/wwta-core/src/models.rs) | The catalog, choosing, downloading, importing |
| [`hardware.rs`](../../crates/wwta-core/src/hardware.rs) | The benchmark and the estimates |
| [`ggml.rs`](../../crates/wwta-core/src/ggml.rs) | The Taraneh converter |
| [`modelRanking.ts`](../../src/lib/modelRanking.ts) | The same ranking for the interface |

## Every detail

The developer reference goes deeper: [Models and hardware](Models-and-hardware-reference.md).
