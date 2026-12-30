# Transcription pipeline

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How transcription works](How-transcription-works.md).

This page follows a recording from the moment it is imported to the moment its transcript is
saved. It covers decoding, resampling, voice activity detection, chunking, the two speech
engines (sherpa-onnx and whisper.cpp), word timings, text clean-up and the background queue
that runs it all. Read it before you change anything in
[`crates/wwta-core/src/asr/`](../../crates/wwta-core/src/asr/) or
[`src-tauri/src/worker.rs`](../../src-tauri/src/worker.rs). Small changes there can shift
timestamps, and timestamps are what notes, speakers and search hits are anchored to.

## The big picture

All speech recognition runs locally. Every input, whatever its format, is first turned into
**16 kHz mono 32-bit float PCM** (`audio::TARGET_RATE = 16_000`). Everything after that step
works on that one buffer and measures time in samples at that rate.

```mermaid
flowchart TD
    A["Imported file, folder or link"] --> B["decode_to_16k_mono (Symphonia, FLV, Adobe Connect)"]
    B -->|"Unsupported format"| W["UI decodes with Web Audio<br/>submit_decoded_audio"]
    B --> C["pcm16k.wav + peaks.u8 cache"]
    W --> C
    C --> D["Silero VAD: speech regions"]
    D --> E{"Engine kind"}
    E -->|"Onnx"| F["sherpa-onnx<br/>windows of 10 to 20 s, batches of 4"]
    E -->|"Whisper"| G["whisper.cpp<br/>VAD-aligned chunks up to 20 s"]
    F --> H["Words from SentencePiece pieces"]
    G --> I["Words from byte-level BPE tokens<br/>(DTW times when enabled)"]
    H --> J["Post-processing: Persian digits,<br/>drop empty, sort, split sentences"]
    I --> J
    J --> K["db.replace_segments"]
    K --> L["Speaker detection (optional)"]
    L --> M["Auto analysis (optional)"]
```

Walk-through:

1. The import command stores a recording row and starts decoding in the background.
2. The decoder produces 16 kHz mono samples. They are cached as `pcm16k.wav` next to a small
   waveform file (`peaks.u8`). Later jobs (re-transcription, speaker detection, slides) read
   the cache and never decode again.
3. The Silero VAD (voice activity detector, a small neural network that says "speech" or "not
   speech" for each 32 ms frame) finds the stretches that contain speech.
4. The engine for the chosen model transcribes only those stretches.
5. Tokens become words with start and end times. The words go through a few text fixes, and
   long segments are split into sentences.
6. The segments replace the old transcript in SQLite. Then speaker detection and the optional
   AI analysis may run.

## Stage 1: decoding and resampling

The entry point is `audio::decode_to_16k_mono` in
[`audio.rs`](../../crates/wwta-core/src/audio.rs). It chooses a decoder by input type:

| Input | Decoder |
|---|---|
| A folder that looks like an extracted Adobe Connect recording | `adobe_connect::decode_dir` |
| `.zip` that looks like an Adobe Connect source archive | `adobe_connect::decode_zip` |
| `.flv` / `.f4a` | `flv::decode_file` (own FLV demuxer) |
| Anything else (mp3, m4a/aac, wav, flac, ogg, opus, webm, mp4, mkv…) | Symphonia; Opus packets go to `opus::OpusStream` |

Adobe Connect and FLV have [their own page](Adobe-Connect-reference.md). A `.zip` or folder that is not a
Connect recording is rejected.

### The Symphonia path

`symphonia_to_16k` probes the container and picks its default audio track. Then it decodes
packet by packet:

- Each decoded buffer is **downmixed to mono** by averaging the channels.
- The mono samples go through a streaming **resampler** (`audio::Resampler`). It is a
  Kaiser-windowed sinc filter with 16 zero crossings, 512 phases and β = 8.6. When it
  downsamples, it cuts off at 97% of the new Nyquist frequency, so the result has no aliasing.
- If the sample rate changes in the middle of a stream, the old resampler is flushed and a new
  one starts.
- Packets that fail to decode are skipped. A demux or decoder error after some audio was
  already decoded ends the stream instead of failing it.

### The Opus path

Symphonia 0.6 demuxes Opus (Ogg, Matroska/WebM and MP4) but has no Opus codec. When the
selected track's codec is `CODEC_ID_OPUS`, `audio::open` builds an
[`opus::OpusStream`](../../crates/wwta-core/src/opus.rs) instead of a Symphonia decoder, so
every caller of `decode_to_16k_mono` and `decode_bytes_to_16k_mono` gets it (file and link
imports, BigBlueButton, voice attachments, `wwta decode`). Each packet is decoded by
[`oxideav-opus`](https://crates.io/crates/oxideav-opus) at 48 kHz, mixed to mono and pushed
through the same streaming `Resampler`, so memory doesn't grow with the 48 kHz stream.

- **Header.** The codec-private `OpusHead` (Symphonia's `extra_data`) gives the channel count,
  the pre-skip, the output gain and the channel mapping. Family 0 (mono, stereo) uses
  `OpusDecoder` with a fixed channel count; other families (5.1 and up) use
  `MultistreamDecoder`. MP4 stores the header as a big-endian `dOps` box. Without a header,
  family 0 with the track's channel count is assumed.
- **Pre-skip.** The first `pre_skip` decoded samples are dropped. Where each packet lands depends
  on the container: Ogg timestamps are granule positions, which count the pre-skip; MP4 times
  start at the first decoded sample; Symphonia's Matroska reader has already subtracted
  `CodecDelay`, rounded down to whole milliseconds, and the remainder (0.5 ms for the usual
  312-sample pre-skip) is added back.
- **Timeline.** A packet whose timestamp is more than 5 ms after the end of the previous one
  opens a gap that is filled with silence, the way ffmpeg's `aresample=async` fills it (the
  decoder's packet-loss concealment is not used). A late first packet (audio that starts after
  the webcam video) is placed at its time too. A jump of more than an hour is treated as a
  broken timestamp and ignored, and so is a timestamp earlier than expected: the packet goes
  right after the previous one.
- **End.** Ogg's end trim (`trim_end`) and Matroska's shortened last `BlockDuration` drop the
  encoder's padding. Symphonia doesn't expose `DiscardPadding`, so a WebM can end up to 1 ms
  long.
- **Damaged packets** (decode errors, or a panic, which is caught) become silence of the length
  the packet's TOC byte gives, and the decoder is recreated.

The fixtures in [`crates/wwta-core/testdata/opus`](../../crates/wwta-core/testdata/opus) (made
by its `make.sh`) are compared with libopus's own decode through ffmpeg: 45 dB SNR or better, at
lag 0, length within 2 ms. `cargo test -p wwta-core opus -- --ignored` runs more cases (8 to
48 kHz sources, SILK, hybrid, CELT, 5 ms and 120 ms frames) against ffmpeg on PATH.

Errors come back as `DecodeError`:

- `Unsupported` means "the native decoder can't read this". The worker then sets the recording
  to `needsDecode` (see [the web view fallback](#fallback-decoding-in-the-web-view)).
- `Cancelled` means the job was cancelled.
- `Other` is any other error.

### The audio cache

`worker::prepare_audio` in [`worker.rs`](../../src-tauri/src/worker.rs) wraps the decoder. If
`library/<id>/pcm16k.wav` exists, it is read back and returned. Otherwise the file is decoded
and `store_pcm` writes:

- `pcm16k.wav`: 16-bit mono WAV at 16 kHz. It is written to `pcm16k.wav.part` first and then
  renamed, so a crash never leaves a half-written cache.
- `peaks.u8`: the waveform. It holds 50 peaks per second (`PEAKS_PER_SECOND`), normalized so the
  loudest is 1, and stored as one byte each.
- The recording's duration, in the database.

The app runs at most two of these import decodes at once (`decode_slots: Slots::new(2)` in
[`lib.rs`](../../src-tauri/src/lib.rs)).

### Fallback: decoding in the web view

Some formats cannot be read by Symphonia, but the web view's own media stack can play them
(WMA, AMR, 3GP and the like). For these files the recording gets
status `needsDecode`. The UI then decodes the file with Web
Audio and sends mono float32 PCM back through the `submit_decoded_audio` command. The samples
travel as a raw little-endian request body, with the headers `x-recording-id` and
`x-sample-rate` (see `submitDecodedAudio` in [`api.ts`](../../src/lib/api.ts)). The command
resamples the samples to 16 kHz, writes the same cache files and queues the transcription.

## Stage 2: finding speech (VAD)

[`asr/vad.rs`](../../crates/wwta-core/src/asr/vad.rs) runs Silero VAD through sherpa-onnx's
`VoiceActivityDetector`. The model (`silero_vad.onnx`, MIT) is built into the binary as
`asr::VAD_MODEL`. `ensure_vad_model` writes it into the data folder's `vad/` directory when the
copy there is missing or has the wrong size.

Settings used by `speech_regions`:

| Setting | Value | Meaning |
|---|---|---|
| `threshold` | 0.4 | Speech probability needed to count a frame as speech |
| `min_silence_duration` | 0.35 s | A pause must be this long to end a region |
| `min_speech_duration` | 0.2 s | Shorter bursts are ignored |
| `window_size` | 512 samples (32 ms) | Frame size |
| `max_speech_duration` | per engine | Longer regions are cut |

The caller passes the maximum region length (`worker::max_region_secs`): **25 s for Whisper
models and 20 s for sherpa-onnx models**.

After detection, every region is padded by 0.1 s on each side (`chunking::pad_regions`) so word
onsets and endings are not clipped. Neighbouring regions split the gap between them, so padded
regions never overlap.

If the VAD finds no speech, the transcript is empty and the UI says "No speech was detected in
this recording." Inputs shorter than 0.1 s are rejected before the VAD runs
(`audio::ensure_audible`).

TinyASR skips this stage and the next (`Engine::finds_speech`): it runs the Silero VAD and the
end-of-sentence detector that come with its model. [`asr/tiny.rs`](../../crates/wwta-core/src/asr/tiny.rs)
gives it blocks of up to 10 minutes, each ending in the quietest half second of its last 30 seconds,
because the library copies the audio it is given. It uses at most 4 threads; more were slower.

## Stage 3: chunking

The VAD output is a list of short regions. Engines work better with more context, so both
engines group regions into larger windows with `chunking::merge_regions`:

1. Any region longer than the window limit is cut into equal pieces that fit.
2. Neighbouring pieces are merged greedily while the combined span from the first start to the
   last end stays within the limit.
3. Each window is padded without overlapping its neighbours.

The silence between merged regions stays inside the window. Each window starts at a known
sample offset, so a time reported inside the window maps directly back to the original audio:
`offset + time_in_window`.

| Engine | Window limit | Padding |
|---|---|---|
| Whisper (all GGML models) | 20 s | 0.2 s |
| sherpa NeMo CTC (Parakeet Japanese) | 12 s | 0.25 s |
| sherpa transducer (Parakeet v2 / Ultra, X-ASR, FastConformer Arabic) | 20 s | 0.25 s |
| sherpa FireRedASR2 | 10 s | 0.25 s |
| sherpa Qwen3-ASR, Cohere Transcribe | 12 s | 0.25 s |

The models without word timings (FireRedASR2, Qwen3-ASR, Cohere) get shorter windows on
purpose. Sentence splitting needs word timings, so for these models each window becomes one
segment, and a short window keeps segments sentence-sized. The code also notes that FireRedASR
hallucinates (makes up text) on inputs over about 60 s.

### Why Whisper gets VAD-aligned chunks

whisper.cpp has its own VAD option, but it does not remap token timestamps back to the original
audio after it removes silence. The app therefore runs Silero itself and hands whisper.cpp one
chunk at a time. Each chunk is a continuous slice of the original audio, so every segment and
token timestamp is exact once the chunk's start offset is added.

The comments in [`whisper.rs`](../../crates/wwta-core/src/asr/whisper.rs) give two more reasons
for windows of about 20 s instead of Whisper's native 30 s:

- About 20 s is closer to the length of the clips used to fine-tune the models.
- Without timestamp tokens (see below), a model that stops early inside a window loses less
  text when the window is shorter.

> In numbers: VAD regions for Whisper are capped at 25 s, then split and merged into windows of
> at most 20 s (`merge_regions(regions, samples.len(), 20 * sr, sr / 5)`), plus 0.2 s of padding.

## Stage 4: the engines

`asr::load_engine` in [`asr/mod.rs`](../../crates/wwta-core/src/asr/mod.rs) returns a
`Box<dyn Engine>`. The `Engine` trait has three methods:

- `transcribe(samples, regions, opts, cancel, progress)` returns segments. It calls `progress`
  with the fraction done and the new segments, so the UI can show text while the job runs.
- `device()` returns a human-readable place where it runs, for example `CPU · 7 threads` or
  `vulkan · NVIDIA GeForce RTX 3070 Laptop GPU`.
- `detected_language()` returns the language Whisper detected, if it detected one.

```mermaid
classDiagram
    class Engine {
        <<trait>>
        +transcribe(samples, regions, opts, cancel, progress) Vec~Segment~
        +device() String
        +detected_language() Option~String~
    }
    class Sherpa {
        rec: OfflineRecognizer
        threads: i32
        window_secs: usize
    }
    class Whisper {
        ctx: WhisperContext
        gpu: bool
        dtw: bool
        detect: bool
        style_prompt: bool
    }
    Engine <|.. Sherpa
    Engine <|.. Whisper
```

The diagram shows the two implementations. `Sherpa` wraps one sherpa-onnx `OfflineRecognizer`
and always runs on the CPU. `Whisper` wraps a whisper.cpp context and runs on the GPU when it
can. The flags on `Whisper` are fixed when the model loads.

### sherpa-onnx (CPU models)

[`asr/sherpa.rs`](../../crates/wwta-core/src/asr/sherpa.rs) builds an `OfflineRecognizerConfig`
from the model's `ModelKind`: NeMo CTC, transducer, FireRedASR, Qwen3-ASR or Cohere Transcribe.
The recognizer runs on the CPU with greedy search and 80-dimensional features.

The number of threads comes from `asr::effective_threads`. It uses the "threads" setting when
that is above 0. Otherwise it uses all logical CPUs minus one, which leaves a core for the UI,
clamped to between 1 and 16.

Transcription steps:

1. Merge the regions into windows (see the table above).
2. Append 0.5 s of silence to each window. Without it, the limited-context conformer models
   drop the last syllables.
3. Decode windows **four at a time** with `decode_multiple_streams`.
4. Turn each result into one segment that spans the whole window. When the model returns one
   timestamp per token, `chunking::words_from_pieces` turns the tokens into words (see
   [Word timings](#word-timings)).

Cohere Transcribe is the only sherpa model that takes the language when it loads
(`asr::language_bound`). The decode language for the others is ignored.

### whisper.cpp (GPU models)

[`asr/whisper.rs`](../../crates/wwta-core/src/asr/whisper.rs) uses `whisper-rs`. The build
compiles in one GPU backend: Vulkan on Windows and Linux, Metal on macOS
(`whisper::GPU_BACKEND`).

**Picking the device.** `ggml_gpus()` lists ggml's GPU and integrated-GPU devices.
`best_gpu()` prefers the discrete GPU with the most memory, because laptops often list the
integrated GPU first. Without a discrete GPU it takes the first integrated one. If the GPU's
memory is too small for the model (`hardware::vram_suffices`, using about 1.5 times the model
file size), the model is loaded on the CPU instead, and `device()` says
`CPU (not enough GPU memory)`.

On Windows, `vulkan-1.dll` is delay-loaded. `runtime_available()` checks whether it can be
loaded. Without it, Whisper models refuse to load and show a message that points to the CPU
models.

**Decoding settings, per chunk:**

| Setting | Value |
|---|---|
| Sampling | Beam search (beam 5) on the GPU, greedy with `best_of: 2` on the CPU |
| Context | `no_context = true` (no text carried over between chunks) |
| Initial prompt | A short punctuated sentence in the decode language (`text::style_prompt`), only for ready-made GGML models |
| Timestamps | Timestamp tokens off when DTW is on, on otherwise. Token timestamps always on |
| Suppression | `suppress_blank`, `suppress_nst` |
| Cancellation | A C abort callback that reads the job's cancel flag |

The style prompt exists because stock Whisper copies the style of its prompt. Without one, it
often writes a whole recording in lowercase without punctuation. Taraneh is fine-tuned without
prompts, so it doesn't get one. If Whisper echoes the whole prompt back on near-silent audio,
that segment is dropped (`text::is_prompt_echo`).

**Language detection.** When the language is `auto` and the model is multilingual, the engine
detects the language **once**. It runs on the first chunk that is at least 5 s long (or the
longest chunk), using up to 30 s of audio. The whole recording is then decoded in that language.
If detection fails, it falls back to English. Whisper's normal per-window detection can switch
languages in the middle of a recording, which this avoids.

**Resuming a window that ended early.** With DTW on, the engine checks where the last aligned
word starts. If that point plus 0.6 s is well before the end of the window (more than 2 s
before it), and the VAD still hears more than 1 s of speech after it, the model probably
stopped early. The text after that point is dropped, and the rest of the window is queued
again. This happens at most 3 times per window.

**Taraneh's " 1" artifact.** Taraneh sometimes starts a segment with a stray one- or two-digit
token with no audio behind it. When the model has no style prompt (Taraneh), a leading digit
token that is glued to the next token, or shares its timestamp, is removed.

### Engine choice at a glance

```mermaid
flowchart LR
    S["ModelSpec.kind"] --> Q{"is_whisper?"}
    Q -->|"no"| SH["Sherpa::load<br/>CPU, effective_threads"]
    Q -->|"yes"| R{"Vulkan or Metal runtime?"}
    R -->|"no"| X["Error: needs a GPU driver"]
    R -->|"yes"| G{"GPU found and VRAM suffices?"}
    G -->|"yes"| GPU["whisper.cpp on the GPU<br/>beam search 5"]
    G -->|"no"| CPU["whisper.cpp on the CPU<br/>greedy best_of 2"]
    GPU --> D{"Precise word timings<br/>and alignment heads?"}
    CPU --> D
    D -->|"yes"| DTW["DTW on, flash attention off"]
    D -->|"no"| FA["DTW off, flash attention on"]
```

Sherpa models always load on the CPU. Whisper models first need the GPU runtime library (on
Windows the Vulkan loader is needed even to run on the CPU). After that the device depends on the
GPU and its memory. The "Precise word timings" setting decides whether DTW alignment runs.

## Word timings

Each `Segment` has a `start`, an `end`, `text` and a list of `Word { start, end, text }`. The
player uses the words for karaoke-style highlighting, and `split_segments` uses them to cut
sentences. Both engines share helpers in
[`chunking.rs`](../../crates/wwta-core/src/chunking.rs).

### sherpa-onnx: `words_from_pieces`

CTC and transducer models return SentencePiece tokens, where `▁` marks the start of a word, and
one **onset time** per token.

1. A token that starts with `▁` (or a space) starts a new word. In scripts written without
   spaces (Han, kana, Thai…), every character starts a new word (`text::starts_new_word`).
   Punctuation and combining marks stay attached to the previous word.
2. The word's start is the onset of its first token, plus the window offset.
3. The models only give onsets, so the end is **estimated from the word's length**: about
   `0.15 s + 0.07 s × characters`. It is capped by the next word's onset and is at least
   0.04 s after the start. Because of this, real pauses show up as gaps between words.

Models that don't return one timestamp per token (Qwen3-ASR, Cohere, FireRedASR2) produce
segments without words.

### Whisper: `words_from_byte_tokens` and DTW

Whisper uses byte-level BPE. One token can hold part of a multi-byte UTF-8 character, which is
common in Persian, Arabic, Chinese and Japanese.

1. Tokens are merged until their bytes decode as whole characters.
2. The characters are grouped into words: a leading space (or newline) starts a word, and so
   does every character of a script written without spaces.

The times come from one of two sources:

- **DTW on** (the "Precise word timings" setting is on and the model has `alignment_heads`).
  DTW (dynamic time warping) aligns the text to the audio using the cross-attention weights of
  a few decoder "alignment heads". These are `(layer, head)` pairs listed per model in
  [`models.rs`](../../crates/wwta-core/src/models.rs): turbo, large-v3 and Taraneh have them,
  Kotoba-Whisper does not. Each token gets one time, `t_dtw`. A word starts at its first
  token's time and ends at the next word's start, at most 1.5 s later and at least 0.04 s
  later. whisper.cpp can't combine DTW with flash attention, so flash attention is turned off.
  The settings page says this makes transcription slower.
- **DTW off**: the word uses whisper.cpp's own token times (`t0`, `t1`).

Finally, every word is clamped into its segment's `[start, end]`.

## Stage 5: text post-processing

`asr::transcribe` in [`asr/mod.rs`](../../crates/wwta-core/src/asr/mod.rs) applies these
steps to the engine's output. Steps 1 and 2 also run on every progress batch, so the live
preview matches the final result.

1. **Persian digits.** When the "Persian digits" setting is on and the decode language is
   `fa`, `text::itn_segment` turns spelled-out numbers into Persian digits ("بیست و پنج" →
   "۲۵"). ITN means inverse text normalization. Merged words keep the start of their first
   word and the end of their last, so timings stay aligned. A lone "یک" ("a/one") is left
   alone because it is usually an article.
2. **Empty segments** are dropped.
3. Segments are **sorted** by start time.
4. **Sentence splitting** (`text::split_segments(segs, 9.0)`):
   - Cut after words that end a sentence (`.`, `!`, `?`, `؟`, `…`, `۔`, `。`, `！`, `？`, `｡`).
   - Merge pieces shorter than 1.2 s, or with fewer than 3 words, into the piece before.
   - A piece still longer than 9 s is cut at the largest pause between words. Only cut points
     that leave at least a quarter of the words on each side are considered, and the cut
     repeats until every piece fits.
   - Segment ids are renumbered 0, 1, 2…

Text is joined with `text::join_words`, which adds no spaces next to characters of scripts
written without spaces. That is why Chinese and Japanese transcripts don't get stray spaces.

## The background queue

[`src-tauri/src/worker.rs`](../../src-tauri/src/worker.rs) runs one thread named
`transcriber`. It handles **one job at a time**, because speech recognition already uses the
whole CPU or GPU.

- `Worker::enqueue` adds a `Job { recording_id, model_id, language, kind }`. If the recording
  is already queued, nothing happens. `kind` is `Transcribe` or `Speakers`.
- `model_id` and `language` may be `None`. They are then resolved **when the job starts**, so
  changing the default model also applies to jobs that are already queued.
- `Worker::cancel` removes a queued job, or sets the running job's `AtomicBool` cancel flag.
  Every stage checks that flag.

```mermaid
sequenceDiagram
    participant UI as React UI
    participant Cmd as commands.rs
    participant W as transcriber thread
    participant Core as wwta-core
    participant DB as SQLite
    UI->>Cmd: transcribe(id, modelId?, language?)
    Cmd->>DB: status = queued
    Cmd->>W: enqueue Job
    Cmd-->>UI: transcription://progress (queued)
    W->>DB: status = transcribing
    W->>Core: prepare_audio (cache or decode)
    W-->>UI: progress (decoding)
    W->>Core: load_engine (unless cached)
    W-->>UI: progress (loadingModel)
    loop each window or batch
        Core-->>W: fraction + new segments
        W-->>UI: progress (transcribing, newSegments)
    end
    W->>W: record_speed if audio is 60 s or longer
    W->>DB: replace_segments (status = ready)
    W-->>UI: progress (saving, then done)
    W->>Core: detect_speakers (if enabled)
```

The diagram shows one job. Progress goes to the UI as `transcription://progress` events with a
`TranscriptionStage`: `queued`, `decoding`, `loadingModel`, `transcribing`, `saving`, `done`,
`error` or `cancelled`. During `transcribing`, each event carries the new segments with
temporary ids, so the transcript fills in while the job runs. On success the worker saves the
segments, runs speaker detection when the "detect speakers" setting is on and the speaker model
is installed, and then starts the automatic AI analysis if that is turned on. Speakers come
first so the analysis can name them.

### Recording status

```mermaid
stateDiagram-v2
    [*] --> new: import
    new --> needsDecode: native decoder can't read it
    needsDecode --> new: submit_decoded_audio
    new --> queued: transcribe
    queued --> transcribing: worker picks it up
    transcribing --> ready: segments saved
    transcribing --> error: failure
    transcribing --> new: cancelled, no transcript yet
    transcribing --> ready: cancelled, old transcript kept
    ready --> queued: re-transcribe
    error --> queued: retry
```

A cancelled job returns to `ready` when the recording already had a transcript, and to `new`
when it didn't.

### Engine cache and idle unload

Loading a large model takes seconds, so the worker keeps the last engine in
`AppState.engine` (`LoadedEngine`). The cache key is built by `engine_key` from:

- model id and file path,
- the GPU setting,
- the "Precise word timings" setting,
- the threads setting,
- the language, only for language-bound models (Cohere).

A job whose key differs from the cached one drops the old engine first, to free RAM or VRAM,
and then loads the new one.

`DEFAULTS_REV` is a counter that goes up whenever the default model or transcription language
changes. An engine loaded before the change is not reused for voice messages
(`transcribe_clip`) as if it were still the default.

An engine that has been idle for **60 s** (`UNLOAD_IDLE`) is unloaded. The thread waits with
`recv_timeout` until that deadline. After an engine or a job's buffers are freed,
`sysinfo::release_free_memory` calls `malloc_trim(0)` on Linux with glibc, so the process
returns memory to the system instead of staying at its peak size.

### Choosing the model for a job

A job without a model uses `worker::default_model_for`, which calls `models::resolve_default`.
That is the same rule the Models page uses to mark the recommended model (see
[Models and hardware](Models-and-hardware-reference.md#the-recommendation-rule)). Only installed models
that handle the language are considered. If none does, the job fails with a message that points
to Settings → Speech models. The app never falls back to a model for another language.

### Measured speed

After a successful job, if the audio is at least 60 s long, the worker stores the real-time
factor (audio seconds divided by processing seconds) with `sysinfo::record_speed`. From then
on, this measured speed replaces the estimate for that model on this computer. See
[Models and hardware](Models-and-hardware-reference.md#from-estimate-to-measurement).

### Voice messages

`worker::transcribe_clip` transcribes short voice messages for the Ask chat with the same
pipeline. When the worker is idle, it reuses the cached engine. While a recording is being
transcribed, it loads a separate small CPU model for the language when one is installed (a
sherpa model that needs under 2 GB), so the clip doesn't wait for the job to finish.

## Where to look in the code

| File | What's there |
|---|---|
| [`crates/wwta-core/src/audio.rs`](../../crates/wwta-core/src/audio.rs) | Symphonia decoding, `Resampler`, mono downmix, WAV cache I/O, waveform peaks |
| [`crates/wwta-core/src/asr/mod.rs`](../../crates/wwta-core/src/asr/mod.rs) | `Engine` trait, `load_engine`, `transcribe` (VAD → engine → post-processing), thread count |
| [`crates/wwta-core/src/asr/vad.rs`](../../crates/wwta-core/src/asr/vad.rs) | Silero VAD settings and region padding |
| [`crates/wwta-core/src/chunking.rs`](../../crates/wwta-core/src/chunking.rs) | `merge_regions`, `pad_regions`, `words_from_pieces`, `words_from_byte_tokens` |
| [`crates/wwta-core/src/asr/sherpa.rs`](../../crates/wwta-core/src/asr/sherpa.rs) | sherpa-onnx model configs, window sizes, batched decoding |
| [`crates/wwta-core/src/asr/whisper.rs`](../../crates/wwta-core/src/asr/whisper.rs) | GPU discovery, whisper.cpp parameters, DTW, language detection, early-stop resume |
| [`crates/wwta-core/src/text.rs`](../../crates/wwta-core/src/text.rs) | Word boundaries for scripts without spaces, style prompts, Persian ITN, `split_segments` |
| [`crates/wwta-core/src/types.rs`](../../crates/wwta-core/src/types.rs) | `Segment`, `Word`, `RecordingStatus`, `TranscriptionStage`, `Settings` |
| [`src-tauri/src/worker.rs`](../../src-tauri/src/worker.rs) | Queue, job runner, audio cache, engine cache and idle unload, speed recording, voice clips |
| [`src-tauri/src/commands.rs`](../../src-tauri/src/commands.rs) | `import_files`, `transcribe`, `cancel_transcription`, `submit_decoded_audio` |
| [`src/lib/api.ts`](../../src/lib/api.ts) | Frontend wrappers, including the raw-PCM `submitDecodedAudio` |

## See also

- [Models and hardware](Models-and-hardware-reference.md): the catalog, downloads, the recommendation rule and speed estimates
- [Speakers](Speakers-reference.md): what runs after transcription when speaker detection is on
- [Adobe Connect](Adobe-Connect-reference.md): how Connect archives and FLV streams are decoded
- [Architecture](Architecture-reference.md): where the worker sits among the app's processes and state
