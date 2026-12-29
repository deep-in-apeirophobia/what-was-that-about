# Models and hardware

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How model selection works](How-model-selection-works.md).

Speech models are not bundled with the app. They are listed in a catalog compiled into the
binary, downloaded on demand from pinned Hugging Face commits, and checked before use. This page
explains how the catalog is described, how downloads resume and get verified, how the app
estimates and then measures each model's speed on the user's computer, and how it picks the
model it recommends. It also covers the GPU probe and the safetensors-to-GGML converter used for
Taraneh.

![Speech models page with the recommended model first](images/models.png)

## The big picture

```mermaid
flowchart LR
    CAT["models::catalog()<br/>ModelSpec list"] --> INFO["list_models<br/>ModelInfo for the UI"]
    HW["sysinfo::hardware()<br/>CPU benchmark, RAM, GPUs"] --> EST["hardware::estimate()<br/>per model"]
    SPD["speeds.json<br/>measured speeds"] --> EST
    CAT --> EST
    EST --> REP["get_hardware_report"]
    INFO --> RANK["rankModels (UI)"]
    REP --> RANK
    RANK --> PAGE["Models page:<br/>recommended first"]
    CAT --> RES["resolve_default (Rust)"]
    EST --> RES
    RES --> JOB["Model a job uses"]
    JOB -->|"audio of 60 s or more"| SPD
```

Walk-through:

- The **catalog** ([`models.rs`](../../crates/wwta-core/src/models.rs)) describes every model:
  its files, its published accuracy per language, and its speed and memory on reference
  hardware.
- The **hardware summary** ([`sysinfo.rs`](../../src-tauri/src/sysinfo.rs) and
  [`hardware.rs`](../../crates/wwta-core/src/hardware.rs)) measures this computer once.
- **Estimates** scale the reference speeds to this computer, or use a speed measured here
  earlier.
- The UI ranks models with `rankModels`
  ([`modelRanking.ts`](../../src/lib/modelRanking.ts)). The backend picks the default model with
  `resolve_default`. **Both use the same rule**, so the model marked "Recommended" is the one a
  transcription actually uses (unless the user picked a default).
- Each long enough transcription writes its measured speed back, and that replaces the
  estimate.

## The catalog

### `ModelSpec`

Each entry in `models::catalog()` is a `ModelSpec`:

| Field | Meaning |
|---|---|
| `id`, `name`, `description`, `homepage`, `params` | Identity and display text |
| `engine` | `EngineKind::Onnx` (sherpa-onnx, CPU), `Whisper` (whisper.cpp) or `Speakers` |
| `kind` | `ModelKind`: which loader and file layout (see below) |
| `license`, `license_note` | Shown on the model card |
| `languages` | `LangScore { code, error_rate, benchmark }` for languages with a published score, main language first |
| `other_languages` | Languages the model handles without a comparable score |
| `perf` | `Perf { cpu_speed, gpu_speed, mem_bytes }` measured on the reference hardware |
| `files` | `FileSpec { name, url, size, sha256 }`. The URL points at a pinned Hugging Face commit |
| `disk_bytes` | Size on disk after install |
| `alignment_heads` | Whisper decoder `(layer, head)` pairs for DTW word timings |

`ModelKind` decides how a model is loaded and installed:

| `ModelKind` | Files | Used by |
|---|---|---|
| `SherpaNemoCtc` | one `.onnx` + `tokens.txt` | Parakeet Japanese, Shenava Koochik (replaced) |
| `SherpaTransducer` | encoder, decoder, joiner + `tokens.txt` | Parakeet TDT v2, Parakeet Ultra, X-ASR, FastConformer Arabic |
| `SherpaFireRed` | encoder, decoder + `tokens.txt` | FireRedASR2 |
| `SherpaQwen3` | conv_frontend, encoder, decoder + `tokenizer/` folder | Qwen3-ASR 0.6B |
| `SherpaCohere` | encoder (+ external `.onnx.data` weights), decoder + `tokens.txt` | Cohere Transcribe |
| `WhisperGgml` | one ready-made whisper.cpp `ggml-*.bin` | Whisper large-v3 turbo, large-v3, Kotoba-Whisper |
| `WhisperHf` | Hugging Face safetensors checkpoint, converted locally | Taraneh-WLarge |
| `TinyAsr` | `.tzf.gz` recognizer + `silero_vad.onnx.gz`, unpacked in memory when loading | TinyASR Persian |
| `SpeakerEmbedding` | one `.onnx` | CAM++ speaker embeddings |

The speaker model lives in a separate list, `models::speaker_catalog()`, because it is not a
speech recognizer. `models::all_models()` joins both lists for installation. Ranking and
default selection only look at `catalog()`. See [Speakers](Speakers-reference.md).

### Replaced models

`models::REPLACEMENTS` lists `(old, new)` model ids. Today it has one entry: Shenava Koochik is
replaced by TinyASR Persian.

1. On startup, `commands::download_replacements` downloads the new model when the old one is
   installed and the new one isn't. If that fails, it is only logged, and the next start tries again.
2. When the new model is installed, `adopt_replacement` makes it the default model if the old one
   was.
3. After the new model has transcribed a recording and found speech in it, the worker calls
   `delete_replaced`: the old model's files are deleted and the UI gets `model://replaced`.

`list_models` leaves out a replaced model that isn't on the computer. A job queued with a model that
has been deleted since runs with its replacement (`models::current_id`).

### Reference performance

`Perf` values come from the catalog. CPU speeds were measured on an 8-vCPU AMD EPYC cloud
server using 7 threads. GPU speeds were measured on an RTX 3070 Laptop GPU (8 GB, Vulkan). Both
include the VAD, on 1–5 minute LibriVox clips. Memory is the peak RSS of `wwta transcribe` on the
CPU.

| Model id | Kind | CPU speed (× real time) | GPU speed | Memory |
|---|---|---|---|---|
| `shenava-koochik` | NeMo CTC | 30 | – | 0.62 GB |
| `tinyasr-fa` | TinyASR | 20 (Ryzen 7 5800H) | – | 0.4 GB |
| `x-asr-zh-en` | Transducer | 26 | – | 1.3 GB |
| `fastconformer-ar` | Transducer | 23 | – | 1.0 GB |
| `parakeet-ja` | NeMo CTC | 13 | – | 1.0 GB |
| `parakeet-tdt-0.6b-v2` | Transducer | 10 | – | 2.6 GB |
| `parakeet-tdt-0.6b-ultra` | Transducer | 10 | – | 2.6 GB |
| `cohere-transcribe` | Cohere | 4.0 | – | 3.5 GB |
| `qwen3-asr-0.6b` | Qwen3 | 2.9 | – | 2.0 GB |
| `fireredasr2-aed` | FireRed | 2.0 | – | 1.9 GB |
| `kotoba-whisper-v2` | Whisper GGML | 0.6 | 9.0 | 0.8 GB |
| `whisper-large-v3-turbo` | Whisper GGML | 0.5 | 8.0 | 1.2 GB |
| `whisper-large-v3` | Whisper GGML | 0.4 | 5.0 | 1.7 GB |
| `taraneh-wlarge` | Whisper HF | 0.4 | 6.0 | 2.4 GB |

### Accuracy scores

`LangScore.error_rate` is a word error rate in percent (a character error rate for Chinese and
Japanese). Each language uses one public benchmark: the Open ASR Leaderboard for English, German
and Dutch, WenetSpeech test_meeting for Chinese, the Open Universal Arabic ASR Leaderboard for
Arabic, asr-ja-bench for Japanese and FLEURS for Persian. **Scores are only compared within one
language.** A model that handles a language but has no score for it (it is in
`other_languages`) is ranked after the scored models.

`models::ranked_for(language)` returns the models that handle a language, sorted by error rate.
Models without a score come last, in catalog order.

### Which language a model decodes in

`ModelSpec::decode_language(requested)` returns:

- `auto`, when the request is `auto` and the model is a multilingual Whisper model (it detects
  the language itself);
- the requested language, when the model supports it;
- otherwise the model's main language.

## Installing a model

### Commands and events

| Command ([`commands.rs`](../../src-tauri/src/commands.rs)) | What it does |
|---|---|
| `list_models` | `ModelInfo` for every model in `all_models()`, with live status overrides |
| `install_model` | Download (and convert, for Taraneh) in a background task |
| `import_model_files` | Install from files the user downloaded themselves |
| `cancel_model_install` | Set the job's cancel flag |
| `delete_model` | Unload the engine if no job uses it, then delete `models/<id>/` |

Both install paths go through `spawn_model_job`. It allows one job per model, keeps the
in-memory status (`Downloading`, `Converting` or `Error`) in `AppState.model_status`, and emits
`model://progress` events (`ModelProgress { stage, file, doneBytes, totalBytes, message }`). The
stages are `downloading`, `verifying`, `converting`, `done`, `error` and `cancelled`.

### On-disk layout

Each model gets its own folder, `models/<id>/`. A model counts as installed when
`installed.json` (`InstalledManifest`) exists **and** every file it lists exists
(`models::read_manifest`). The manifest records:

- the main file,
- the extra files,
- the format (`onnx`, `ggml`, `ggml-q8_0` or `ggml-f16`),
- the install time,
- `manual: true` for files the user imported.

### Download, resume and verification

```mermaid
sequenceDiagram
    participant UI
    participant Cmd as install_model
    participant DL as models::download_file
    participant HF as Hugging Face (pinned commit)
    UI->>Cmd: install_model(id)
    loop each FileSpec
        DL->>DL: dest exists with expected size? skip
        DL->>DL: have = size of dest.part
        DL->>HF: GET url (Range: bytes=have- if partial)
        HF-->>DL: 206 Partial Content or 200 OK
        DL->>DL: append (206) or rewrite (200) dest.part
        DL-->>UI: model://progress downloading (at most every 200 ms)
        alt error or short body
            DL->>DL: retry up to 8 times, waiting 4, 8, 16, then 30 s
        end
        opt FileSpec has sha256
            DL-->>UI: model://progress verifying
            DL->>DL: sha256 of dest.part
            DL->>DL: mismatch: delete dest.part, fail
        end
        DL->>DL: rename dest.part to dest
    end
    Cmd->>Cmd: write installed.json (or convert first for WhisperHf)
    Cmd-->>UI: model://progress done
```

What the diagram shows, step by step (`models::download_file`):

1. If the final file already exists with the expected size, it is skipped. Repeating an install
   only fetches what is missing.
2. Bytes go to `<name>.part`, next to the final file. Names can include a folder, such as
   `tokenizer/vocab.json`.
3. **Resume.** If a `.part` file exists and is shorter than expected, the request asks for the
   rest with `Range: bytes=<have>-`. A `206 Partial Content` reply is appended to the file. Any
   other success status rewrites the file from the start.
4. **Retries.** A network error, or a body that ends early ("connection closed early"), is
   retried up to 8 times. The wait between tries is `min(2 << attempt, 30)` seconds: 4, 8, 16,
   then 30. Each retry continues from what was already saved. The UI shows "Connection problem,
   retrying (n/8)…".
5. **Verification.** If the `FileSpec` has a `sha256`, the `.part` file is hashed (in 4 MB
   reads, and cancellable). On a mismatch the `.part` is deleted and the install fails with
   "checksum mismatch … please retry". Files without a hash are only checked by size, through
   the byte count. In the catalog these are Taraneh's `config.json`, `vocab.json` and
   `model.safetensors.index.json` and Shenava's `tokens.txt`.
6. The `.part` file is renamed to its final name, and the manifest is written last.

The HTTP client (`models::http_client`) uses a 30 s connect timeout and a 60 s read timeout.
Its user agent names only the app and its version.

### Manual import (offline install)

Every model card lists its exact file URLs (`ModelInfo.manualFiles`) and instructions
(`manual_instructions`). `models::import_files` installs from files the user picked:

- **Sherpa and speaker models.** Files are matched by name. Browser copy suffixes such as
  `encoder.int8 (1).onnx` are ignored, and the file of the expected size wins. A model with a
  single `.onnx` accepts one under any name. Files with a hash must have the right size and
  hash. Then the files are copied in, through a `.part` file.
- **Ready-made Whisper GGML.** The file must start with the GGML magic number, have exactly
  the catalog size, and match the SHA-256. A file of a different size is rejected, because it
  would get this model's settings and speed estimates.
- **Taraneh (`WhisperHf`).** Either a ready-made `ggml-*.bin`, which is copied as
  `ggml-model-custom.bin`, or `config.json` + `vocab.json` + the safetensors shards. Shards
  named in `model.safetensors.index.json` must all be present. Shards with a catalog hash are
  verified, and then the checkpoint is converted.

### The GGML converter (Taraneh)

Taraneh is published as PyTorch safetensors, which whisper.cpp can't load.
[`ggml.rs`](../../crates/wwta-core/src/ggml.rs) is a Rust port of whisper.cpp's
`convert-h5-to-ggml.py` followed by its `quantize` tool. The code says its output is
byte-compatible with theirs, so no Python is needed. GGML is whisper.cpp's model file format.

```mermaid
flowchart TD
    A["config.json, vocab.json,<br/>model-0000X-of-00002.safetensors"] --> B["mmap shards,<br/>map tensor name to shard"]
    B --> C["header: magic 'ggml', hyperparameters, ftype"]
    C --> D["mel filterbank (Slaney, n_fft 400)"]
    D --> E["vocab: byte-decoded BPE tokens, by id"]
    E --> F{"each tensor"}
    F -->|"1-D, conv biases,<br/>positional embeddings"| G["F32 (rounded through F16)"]
    F -->|"2-D, Q8_0 output"| H["Q8_0 blocks of 32"]
    F -->|"2-D, F16 output"| I["F16"]
    G --> J["ggml-model-*.bin.part"]
    H --> J
    I --> J
    J --> K["rename, write installed.json,<br/>delete the other format"]
```

Walk-through:

1. The hyperparameters come from `config.json`. The vocabulary is decoded from GPT-2's
   byte-to-unicode mapping back to raw bytes.
2. The mel filterbank (the table that turns a spectrum into Whisper's input features) is
   computed in Rust (`ggml::mel_filters`). The code describes it as identical to librosa's,
   which is what OpenAI ships.
3. Each tensor is written in the order the Python converter uses. With **Q8_0** (the default,
   `settings.whisper_quant = "q8_0"`), 2-D weight matrices are stored as blocks of 32 values:
   one F16 scale followed by 32 signed bytes. With **F16** they are stored as half floats.
   Small tensors stay F32, rounded through F16 the way the Python pipeline rounds them.
4. The file is written as `.bin.part` and renamed when complete. Cancelling deletes it.
5. After a successful conversion, the other format's file is deleted. The downloaded source
   folder (`models/taraneh-wlarge/source/`) is also deleted, unless "keep source weights" is
   on.

The same converter is available from the command line as `wwta convert`.

## Hardware detection

### The CPU benchmark

`hardware::cpu_benchmark` multiplies 96×96 float matrices on every worker thread and reports
GFLOP/s. It uses AVX2/FMA when the CPU has them, like onnxruntime does. `sysinfo::hardware`
calls it the first time something needs estimates:

- It runs **three 170 ms rounds** with the automatic thread count and keeps the best one, so a
  moment of other load doesn't count.
- The score is cached in `hardware.json` under a key of **app version | CPU name | threads**.
  The benchmark therefore runs again after an update or on a different CPU.
- If a transcription was running before or after the benchmark, the score is used for this
  session only and not cached (`score_reliable()` is then false).
- `hardware_if_ready()` never starts the benchmark. The worker uses it during a job, so the
  benchmark never competes with transcription.

The reference CPU scored `REFERENCE_CPU_SCORE = 150` GFLOP/s.
`Hardware::cpu_factor()` = score ÷ 150, clamped to 0.05–8. Without a score it falls back to
threads ÷ 16.

### The GPU probe

Listing GPUs means starting ggml's Vulkan backend. That loads the graphics drivers, often
hundreds of MB, keeps them for the life of the process, and wakes the discrete GPU on hybrid
laptops. To avoid that in the app process, `sysinfo::gpu_devices_cached` runs the app's own
executable again with `--wwta-probe-gpus`:

1. The child (`gpu_probe_main`, called first in `run`) prints `whisper::gpu_devices()` as one
   JSON line and exits.
2. The parent reads the line. It kills the child after 30 s, in case a broken driver hangs.
3. The result is cached for the rest of the launch.

`whisper::gpu_devices()` lists the GPU Whisper will use first, with a description such as
`vulkan · discrete · used for Whisper`. The app picks the discrete GPU with the most memory. The
Models page's "This computer" panel shows this list (`get_system_info`).

### GPU speed class

`hardware::gpu_factor` turns a GPU name into a rough speed relative to the RTX 3070 Laptop GPU:

- **Apple M-series**: a base value by tier (plain, Pro, Max, Ultra) times a generation factor.
- **NVIDIA RTX**: generation (20xx to 50xx) × tier (xx50 to xx90) × form factor (desktop × 1.25
  compared to laptop).
- **GTX**: 0.25–0.35.
- **AMD RX**: by generation and model number.
- **Intel Arc discrete**: 0.6.
- **Integrated GPUs**: 0.08–0.3, depending on how recent they are.
- **Unknown discrete GPUs**: guessed from memory, between 0.25 and 1.0.

These factors are coarse on purpose. Once a model has run, the measured speed replaces the
estimate.

## Estimating speed

`hardware::estimate(spec, hw, setup, installed_bytes, measured)` returns an `Estimate`:

- `speed`: × real time,
- `device`: `gpu` or `cpu`,
- `measured`: true when the speed was measured on this computer,
- `fit`,
- `note`: a reason shown on the card.

```mermaid
flowchart TD
    S["ModelSpec + Hardware + Setup"] --> W{"Whisper model and<br/>no whisper runtime?"}
    W -->|"yes"| U["fit = unavailable"]
    W -->|"no"| G{"GPU setting on, model has gpu_speed,<br/>and a GPU exists?"}
    G -->|"no"| C["cpu: cpu_speed × cpu_factor<br/>(× threads ÷ bench threads if fewer)"]
    G -->|"yes"| V{"vram_suffices?"}
    V -->|"no"| C
    V -->|"yes"| GP["gpu: gpu_speed × gpu_factor"]
    C --> M{"measured speed for speed_key?"}
    GP --> M
    M -->|"yes"| MS["use the measured speed"]
    M -->|"no"| ES["keep the estimate"]
    MS --> F["fit"]
    ES --> F
    F --> F1["tooBig: CPU, not measured, RAM below mem + 1 GB"]
    F --> F2["fast: 3× or more"]
    F --> F3["good: 1× or more"]
    F --> F4["slow: below 1×"]
```

Details:

- **GPU memory.** `vram_suffices(need, vram)` requires `vram ≥ need + max(need / 4, 300 MB)`.
  An unknown VRAM size counts as enough. `need` is 1.5 times the installed model file. Before
  install it is 1.5 times the catalog file for ready-made GGML models, and `perf.mem_bytes`
  otherwise. The whisper.cpp loader uses the same rule, so a model the estimate puts on the CPU
  really runs there. The note then says "Needs about N GB of GPU memory; runs on the CPU
  instead".
- **Threads.** If the user set fewer threads than the benchmark used, the CPU estimate shrinks
  in proportion. More threads are not assumed to be faster.
- **RAM.** A model that would run on the CPU, has not been measured, and needs more than
  `mem_bytes + 1 GB` of total RAM is marked `tooBig` with "Needs about N GB of memory". A model
  that has already run here evidently fits.
- `get_hardware_report` returns a `HardwareReport` with the hardware, one estimate per catalog
  model, and a sentence naming the reference machine.

### From estimate to measurement

After a transcription of **at least 60 s of audio**, the worker calls `sysinfo::record_speed`
with audio seconds ÷ processing seconds. Shorter clips are skipped because fixed costs dominate
them.

- Speeds are stored in `speeds.json` in the data folder, under the key
  `<model id>|<speed key>`.
- `Setup::speed_key` is `gpu` or `cpu`, with `cpu-<n>t` when the thread count is set by hand.
  It gets a `-nodtw` suffix for a Whisper model whose word alignment was turned off, because
  that runs at a different speed. A speed measured with 2 threads says little about 15, so they
  are kept apart.
- The stored value is a moving average where recent runs weigh more: `old × 0.6 + new × 0.4`.

Once a measured value exists, `estimate` uses it as is and sets `measured: true`. The card then
says "measured on this computer".

## The recommendation rule

Two constants control the rule. Each is defined in both languages and must be kept in sync:

| Constant | Value | Rust | TypeScript |
|---|---|---|---|
| `ESTIMATE_MARGIN` | 1.3 | [`hardware.rs`](../../crates/wwta-core/src/hardware.rs) | [`modelRanking.ts`](../../src/lib/modelRanking.ts) |
| `ACCURACY_TIE` | 0.5 points | [`models.rs`](../../crates/wwta-core/src/models.rs) | [`modelRanking.ts`](../../src/lib/modelRanking.ts) |

A model **keeps up with real time** when it can run here (fit is not `unavailable` or
`tooBig`) and its speed is at least 1.0 when measured, or at least **1.3** when only estimated.
The comments explain that estimates can be off by a third.

```mermaid
flowchart TD
    A["Models that handle the language"] --> B["keepUp = scored models that keep up with real time"]
    B --> C{"keepUp empty?"}
    C -->|"no"| D["best = lowest error rate in keepUp"]
    D --> E["near = keepUp models within 0.5 points of best"]
    E --> F["recommend the fastest in near<br/>(ties go to the more accurate)"]
    C -->|"yes"| G{"any model keeps up?<br/>(unscored too)"}
    G -->|"yes"| H["recommend the first one,<br/>in accuracy order"]
    G -->|"no"| I["recommend the fastest usable model"]
```

In words: **the most accurate model that transcribes faster than real time on this computer.
Models within half a point of that accuracy count as equally accurate, and the fastest of them
wins.** If no model with a published score keeps up, the first model that keeps up wins. If none
keeps up, the fastest usable model wins. A fraction of a point is not worth a model that runs
twice as slow.

### UI ranking (`rankModels`)

`rankModels(models, lang, estimates)` in [`modelRanking.ts`](../../src/lib/modelRanking.ts)
returns `RankedModel` rows for the Models page:

1. Keep the models that support the language.
2. Sort: models that can run here first, then by error rate. Models without a score go after
   the scored ones.
3. If estimates are loaded, mark the recommended model (rule above) and move it to the top.
4. Each row also gets `realtime` (true, false, or null while unknown).

Without a hardware report (still loading, or the analysis failed), models are ranked by
accuracy alone and none is marked recommended. [`ModelsView.tsx`](../../src/views/ModelsView.tsx)
shows how many models keep up here. Models for other languages are listed in a collapsed
section.

### Backend default (`resolve_default`)

`models::resolve_default(preferred, language, installed, speed)` mirrors the UI rule, but
**only for installed models**:

1. Candidates: installed models that handle the language, in `ranked_for` order.
2. If the user's chosen default (`settings.default_model_id`) is among them, use it. A default
   is ignored for a language it doesn't handle, so the app never transcribes with a model for
   another language.
3. Otherwise apply the recommendation rule. `speed` returns `None` for a model whose fit is
   `tooBig` or `unavailable`.
4. Without any estimates, use the most accurate installed model.
5. Return `None` when no installed model handles the language. The job then fails with a clear
   message.

`resolveDefaultModel` in the UI does the same for display. That is how the "Default" badge and
the model a job runs always agree.

### What the card shows

`estimateText` in [`ModelCard.tsx`](../../src/components/ModelCard.tsx) turns an estimate into
words, for example "Fast on the GPU: about 8 min per hour of audio (7.5× real time)".

- An unmeasured estimate between 1.0 and 1.3 is shown as "About real time, may be slower".
- `formatPerHour` and `formatSpeed` in [`modelRanking.ts`](../../src/lib/modelRanking.ts) do
  the number formatting.
- The recommended card gets the "Recommended for this computer" badge and the only filled
  Install button on the page.

## Where to look in the code

| File | What's there |
|---|---|
| [`crates/wwta-core/src/models.rs`](../../crates/wwta-core/src/models.rs) | Catalog, `ranked_for`, `resolve_default`, `ACCURACY_TIE`, manifests, `download_file`, `install`, `import_files`, `convert_whisper` |
| [`crates/wwta-core/src/hardware.rs`](../../crates/wwta-core/src/hardware.rs) | CPU benchmark, CPU name, `gpu_factor`, `vram_suffices`, `Setup::speed_key`, `estimate`, `ESTIMATE_MARGIN` |
| [`crates/wwta-core/src/ggml.rs`](../../crates/wwta-core/src/ggml.rs) | safetensors → whisper.cpp GGML converter, Q8_0 quantization, mel filters |
| [`crates/wwta-core/src/asr/whisper.rs`](../../crates/wwta-core/src/asr/whisper.rs) | `gpu_devices`, `best_gpu`, `runtime_available` |
| [`src-tauri/src/sysinfo.rs`](../../src-tauri/src/sysinfo.rs) | GPU probe child process, `hardware.json` cache, `speeds.json` (`record_speed`, `measured_speed`), total RAM, `release_free_memory` |
| [`src-tauri/src/commands.rs`](../../src-tauri/src/commands.rs) | `get_system_info`, `get_hardware_report`, `list_models`, `install_model`, `import_model_files`, `cancel_model_install`, `delete_model` |
| [`src-tauri/src/worker.rs`](../../src-tauri/src/worker.rs) | `default_model_for`, recording measured speeds after a job |
| [`src/lib/modelRanking.ts`](../../src/lib/modelRanking.ts) | `rankModels`, `resolveDefaultModel`, the two constants, formatting |
| [`src/lib/modelRanking.test.ts`](../../src/lib/modelRanking.test.ts) | Examples of the ranking rule as tests |
| [`src/components/ModelCard.tsx`](../../src/components/ModelCard.tsx) | Model card, estimate text, install progress, manual import |
| [`src/views/ModelsView.tsx`](../../src/views/ModelsView.tsx) | Models page, language picker, "This computer" panel |
| [`src/store/hardware.ts`](../../src/store/hardware.ts) | Loads the hardware report, and reloads it if a load was requested while one was running |

## See also

- [Transcription pipeline](Transcription-pipeline-reference.md): what happens once a model is chosen
- [Speakers](Speakers-reference.md): the speaker embedding model and how it is used
- [Getting started](Getting-started.md): picking and downloading a model, from the user's side
- [Settings and privacy](Privacy.md): the GPU, threads, word timing and Whisper quantization settings
