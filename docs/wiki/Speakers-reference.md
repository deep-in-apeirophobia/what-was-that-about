# Speakers

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How speaker detection works](How-speaker-detection-works.md).

Speaker detection, also called diarization, answers "who spoke when". The app does it locally
after transcription. A small voice embedding model turns stretches of speech into vectors, the
vectors are clustered into speakers, and the result is mapped onto the transcript by time. The
vectors are stored, so changing the number of speakers, merging, splitting, renaming and
recognizing saved voices all happen without running the model again. This page explains the
whole path, from the model to the speaker chips in the transcript.

![Recording view with the transcript, player and side panel](images/recording-light.png)

## The big picture

```mermaid
flowchart TD
    A["Transcribed recording<br/>(segments + pcm16k.wav)"] --> B["pause_regions:<br/>Silero VAD, 0.2 s pauses, regions up to 10 s"]
    B --> C["plan_windows:<br/>cut segments at pauses,<br/>skip pieces under 1 s or already embedded"]
    C --> D["embed_windows:<br/>CAM++ embeddings, one extractor per thread"]
    D --> E["speaker_windows table"]
    E --> F["recluster:<br/>average-linkage clustering + clean-up"]
    F --> G["carry_over:<br/>keep earlier ids and names"]
    G --> H["name_from_profiles:<br/>match saved voices"]
    H --> I["assign:<br/>speaker per segment + speaker turns"]
    I --> J["segments.speaker, speakers table,<br/>library://recording-updated"]
```

Walk-through:

1. Speech is cut at short pauses, because that is where the speaker usually changes.
2. Each transcript segment is cut at those pauses into "pieces". Every piece of at least 1 s
   becomes a window to embed. Pieces of 6 s or more also get overlapping 3 s sub-windows, so a
   change of speaker without a pause can still be found.
3. The embedding model turns each window into a vector, a "voice print".
4. Only the whole-piece vectors are clustered into speakers. Sub-windows are labeled with the
   nearest speaker afterwards.
5. Speaker ids from earlier runs are carried over, so names survive. Unnamed speakers can be
   named automatically from saved voices.
6. Every segment gets the speaker with the most time in it. The finer "turns" mark changes
   inside a segment.

All clustering code is plain Rust math in [`speakers.rs`](../../crates/wwta-core/src/speakers.rs)
and is tested without native engines. Only the embedding step
([`asr/speaker.rs`](../../crates/wwta-core/src/asr/speaker.rs)) needs sherpa-onnx.

## The speaker model

The model is listed in `models::speaker_catalog()` in
[`models.rs`](../../crates/wwta-core/src/models.rs), separate from the speech recognizers:

| Field | Value |
|---|---|
| id | `speakers-campplus-voxceleb` (`DEFAULT_SPEAKER_MODEL`) |
| Name | CAM++ speaker embeddings (3D-Speaker, trained on VoxCeleb) |
| Kind | `ModelKind::SpeakerEmbedding`, `EngineKind::Speakers` |
| File | `3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx`, about 30 MB, SHA-256 checked |
| License | Apache-2.0 |
| Runs on | CPU, through sherpa-onnx's `SpeakerEmbeddingExtractor` |

It installs like any other model (see [Models and hardware](Models-and-hardware-reference.md)) and
appears in its own "Speaker detection" section on the Models page. `settings.speaker_model_id`
picks the model. `worker::speaker_model` falls back to any installed speaker model.

Cosine distances depend on the model, so thresholds are kept per model
(`models::speaker_thresholds`). The code says the current values were tuned on Persian
conversations:

| Threshold | Value | Used for |
|---|---|---|
| `cluster` | 0.55 | Average-linkage cosine distance at which clusters stop merging (automatic count) |
| `profile` | 0.75 | Cosine similarity a speaker needs with a saved voice to be named after it |

## When detection runs

Speaker detection uses the same single-threaded queue as transcription
([`worker.rs`](../../src-tauri/src/worker.rs)), so the two never compete for the CPU.

- **After a transcription.** `run_job` calls `detect_speakers` when the "detect speakers"
  setting is on (the default), the transcript is not empty and a speaker model is installed.
  It reuses the samples the job already has in memory, and runs before the automatic AI
  analysis so the analysis can name the speakers.
- **On request.** The `detect_speakers` command queues a `JobKind::Speakers` job. The
  recording must be transcribed first.
- **Automatically for older recordings.** `useAutoDetectSpeakers` in
  [`SpeakersBar.tsx`](../../src/components/recording/SpeakersBar.tsx) starts a detection when a
  transcribed recording without speakers is opened, the setting is on and the model is
  installed. It tries once per session per recording, and never for a recording whose speakers
  the user removed.

Progress goes to the UI as `speakers://progress` events (`SpeakerProgress`) with a
`SpeakerStage`: `queued`, `decoding`, `loadingModel`, `embedding`, `clustering`, `done`,
`error` or `cancelled`. Detection never changes the recording's status. `cancel_speakers`
cancels a queued or running detection.

```mermaid
sequenceDiagram
    participant UI as SpeakersBar
    participant Cmd as commands.rs
    participant W as transcriber thread
    participant Emb as SpeakerEmbedder
    participant DB as SQLite
    UI->>Cmd: detect_speakers(id)
    Cmd->>W: enqueue Job (kind: Speakers)
    Cmd-->>UI: speakers://progress queued
    W->>W: prepare_audio (reads pcm16k.wav)
    W-->>UI: loadingModel
    W->>DB: segments, existing windows (same model only)
    W->>W: pause_regions + plan_windows
    W->>Emb: embed_windows (parallel)
    Emb-->>UI: embedding, fraction done
    W-->>UI: clustering
    W->>DB: replace_speaker_windows
    W->>DB: recluster (labels, names, segment speakers)
    W-->>UI: library://recording-updated
    W-->>UI: speakers://progress done
```

The diagram shows a detection the user starts. Windows already embedded with **the same
model** are loaded and reused. Embeddings from another model can't be clustered with new ones,
so they are dropped.

## Step 1: where the windows go

### Pauses

`asr::speaker::pause_regions` runs the Silero VAD with tighter settings than transcription
uses: it splits at pauses of `PAUSE_SECS = 0.2` s and caps regions at `MAX_REGION_SECS = 10` s.
For long audio, the samples are cut into chunks (at least 120 s each) that run on several
threads. A cut only adds one more boundary between pieces.

### Pieces and windows

`speakers::plan_windows(segs, regions, existing)`:

1. `segment_pieces_by_pauses` cuts each transcript segment by the speech regions. The first and
   last piece are stretched to the segment's own edges, so nothing at the ends is lost. This
   gives a speaker change that the sentence splitter merged into one segment its own piece.
2. Pieces shorter than `MIN_EMBED_SECS = 1.0` s are skipped. They don't carry enough voice for
   a reliable embedding, and their segments later take a neighbour's speaker.
3. A piece that existing whole windows already cover for 80% or more of its length is skipped.
   After a re-transcription, only new speech is embedded.
4. Each remaining piece becomes a **whole** window (`Window { whole: true }`).
5. Pieces of `SPLIT_SEGMENT_SECS = 6` s or longer also get **sub-windows** of
   `SUB_WINDOW_SECS = 3` s, about `SUB_HOP_SECS = 1.5` s apart. The hop is adjusted so the last
   sub-window ends exactly at the piece's end.

### Embeddings

`SpeakerEmbedder::embed_windows` runs one `SpeakerEmbeddingExtractor` per thread, and the
threads pull windows from a shared counter. The code comments say short inputs parallelize much
better across windows than inside one model call. Each vector is L2-normalized (scaled to length
1), so a dot product between two vectors is their cosine similarity. Windows too short for the
extractor produce no vector and are left out.

## Step 2: clustering

`speakers::label_windows` clusters only the **whole** windows. Each is weighted by its length
in seconds, so long stretches of speech count more.

```mermaid
flowchart TD
    A["Whole-window vectors, weighted by seconds"] --> B{"More than 6000?"}
    B -->|"yes"| B2["cluster the 6000 longest,<br/>label the rest by nearest centroid later"]
    B -->|"no"| C["average_linkage: full dendrogram<br/>(nearest-neighbor chain)"]
    B2 --> C
    C --> D{"Speaker count given?"}
    D -->|"no"| E["cut where merge distance exceeds 0.55"]
    E --> F["fold_small: speakers under<br/>max(8 s, 2 percent of speech) join the nearest"]
    D -->|"yes, k"| G["cut_to_count: cut finer until k clusters<br/>have real speech, fold small,<br/>merge closest until k remain"]
    F --> H["2 k-means passes"]
    G --> H
    H --> I["smooth (automatic count only)"]
    I --> J["sub-windows: nearest centroid"]
```

Steps:

1. **Average-linkage agglomerative clustering on cosine distance.** Every window starts as its
   own cluster, and the two closest clusters merge again and again. "Average linkage" means the
   distance between two clusters is the weighted average distance between their members.
   `average_linkage` builds the full merge tree (dendrogram) in O(n²) with the
   nearest-neighbor-chain method. It stores the distances as a condensed triangle of n²/2
   floats, which is why at most `MAX_CLUSTER_ITEMS = 6000` windows are clustered directly.
2. **Choosing the number of speakers.**
   - *Automatic*: stop merging when the next merge is farther than the `cluster` threshold
     (0.55). Then `fold_small` folds any "speaker" with less than `max(8 s, 2% of all speech)`
     into the nearest real one. That removes coughs, music and short crosstalk.
   - *Given count* (`set_speaker_count`, from 1 to 50; the UI offers 1–8): `cut_to_count` cuts
     the tree finer until `k` clusters each have real speech, folds the small ones into them,
     and then merges the closest centroids until exactly `k` remain.
3. **Two k-means passes.** Each window moves to its nearest centroid. This fixes windows that
   average linkage attached through a chain. With a given count, a pass that would remove a
   cluster is skipped.
4. **Smoothing** (automatic count only). A segment shorter than 2 s between two segments of the
   same other speaker, with gaps under 2 s, takes their speaker. The exception is when its own
   voice is closer to its own label by at least 0.08.
5. **Sub-windows** get the nearest speaker centroid. They are never clustered.

Labels are numbered by first appearance. `carry_over` then maps the new labels to earlier
speaker ids by how much time they share, so "Speaker 3" stays 3 and keeps its name. New labels
with no match get the lowest free ids. Ids reserved by manual overrides, and named speakers
that currently have no segments, are not reused.

## Step 3: from windows to the transcript

`speakers::assign(segs, windows, overrides)` works segment by segment:

1. **Pieces.** Each whole window that overlaps the segment gives one piece labeled with its
   speaker. If the window has at least 4 sub-windows, a run of at least 2 consecutive
   sub-windows of another voice (`MIN_CHANGE_WINDOWS`) splits it. The boundary is placed
   between the middles of the sub-windows on each side. Shorter runs are treated as noise.
2. Pieces are stretched to cover the whole segment, and gaps between them are split in the
   middle.
3. **Manual overrides win.** An override (a segment the user reassigned) replaces whatever the
   windows said for its time span.
4. The segment's speaker is the one with **the most time** in it.
5. **Filling gaps.** Segments with no speaker yet (too short to embed) take the speaker around
   them: the same one when both sides agree, else the nearer one. They stay unlabeled when the
   nearest labeled segment is more than 8 s away (`FILL_GAP_SECS`).
6. **Turns.** The pieces become `SpeakerTurn { start, end, speaker }` entries. Turns of the
   same speaker less than 1.5 s apart are merged. The UI uses turns for speaker changes inside a
   segment.

Speaker labels are tied to **time**, not to segment ids. Text edits, AI fixes and
re-transcription keep them: `db.replace_segments` calls `speakers::refresh`, which runs
`assign` again on the new segments.

## Storage

```mermaid
erDiagram
    recordings ||--o{ segments : has
    recordings ||--o{ speakers : has
    recordings ||--o{ speaker_windows : has
    recordings ||--o{ speaker_overrides : has
    speaker_profiles ||--o{ speakers : names
    segments {
        int idx
        real start "and end, seconds"
        int speaker
    }
    speakers {
        int id
        text name
        text profile_id
        int auto_named
        int ai_named
        text name_reason
        blob voice
    }
    speaker_windows {
        real start "and end, seconds"
        int whole
        text model
        blob vector
        int speaker
    }
    speaker_overrides {
        real start "and end, seconds"
        int speaker
    }
    speaker_profiles {
        text id
        text name
        text model
        blob vector
        real weight
    }
```

The tables live in [`db.rs`](../../crates/wwta-core/src/db.rs):

- **`speaker_windows`**: every embedded window of a recording, with the model that made it,
  its vector, and its current speaker label. These are what clustering runs on.
- **`speakers`**: one row per speaker of a recording. It holds the stable `id`, an optional
  `name`, a link to a saved voice (`profile_id`), flags for how it was named (`auto_named` from
  a saved voice, `ai_named` by the AI, with a `name_reason`), and its voice centroid.
- **`speaker_overrides`**: manual assignments, as a time span and a speaker.
- **`segments.speaker`**: the result of `assign`, stored for fast reads.
- **`speaker_profiles`**: voices the user chose to remember, shared by all recordings. Each
  profile belongs to one embedding model.

A speaker without a name is shown as "Speaker N", where N is `id + 1` (`speaker_label`).
`clear_speakers` deletes a recording's windows, overrides and speakers and clears
`segments.speaker`.

## Editing speakers

All edits go through `change_speakers` in [`commands.rs`](../../src-tauri/src/commands.rs).
It refuses to run while the recording is in the worker, then returns a `SpeakerUpdate`
(speakers, turns, and the speaker of each segment) for the open transcript. None of these edits
runs the embedding model.

| Command | UI ([`SpeakersBar.tsx`](../../src/components/recording/SpeakersBar.tsx)) | What happens |
|---|---|---|
| `set_speaker_count(id, count)` | "Number of speakers" menu: Find automatically, 1–8 | `recluster` with a fixed or automatic count. The choice is remembered per recording in `localStorage` |
| `merge_speakers(id, from, into)` | Chip menu → "Same person as" | Move windows, overrides and segments to the other id. The target takes the merged speaker's name if it had none |
| `split_speaker(id, speaker)` | Chip menu → "Split in two" | Cluster that speaker's whole windows into 2. The part with more speech keeps the id and name |
| `set_segment_speaker(id, segment, speaker?)` | Speaker menu on a transcript segment | Add an override for the segment's time span (`null` = a new speaker) |
| `rename_speaker(id, speaker, name, remember)` | Rename dialog, with "Remember this voice" | Name it. With `remember`, save or update a voice profile |
| `name_speakers(id)` | "Name speakers with AI" (needs an OpenRouter key) | The AI names unnamed speakers from what is said ("I'm Dr. Ahmadi") |
| `detect_speakers(id)` | "Detect again" (keeps names) | Embed new windows and recluster |
| `clear_speakers(id)` | "Remove speakers…" | Delete all speaker data of the recording |

Clicking a speaker chip filters the transcript to that speaker. More chips add to the filter.

## Remembering voices

```mermaid
sequenceDiagram
    participant U as User
    participant R as speakers::rename
    participant DB as SQLite
    participant N as name_from_profiles
    U->>R: rename(speaker 2, Sara, remember = true)
    R->>DB: centroid of speaker 2's whole windows
    R->>DB: upsert_profile(Sara, model, voice, seconds)
    R->>DB: name_speaker(2, Sara, profile)
    loop every recording with speakers
        R->>N: name_from_profiles(recording)
        N->>DB: unnamed speakers' centroids vs saved voices
        N->>DB: name matches at similarity 0.75 or more (auto_named)
    end
```

When the user renames a speaker with **Remember this voice**:

1. The speaker's voice print is computed: the centroid of its whole windows, weighted by
   seconds (`speaker_centroids`).
2. It is saved as a `speaker_profiles` row under that name, or added to the existing profile
   with that name (`upsert_profile`).
3. `name_library_from_profile` runs `name_from_profiles` on **every** recording that has
   speakers.

`name_from_profiles` compares the voice prints of a recording's **unnamed** speakers with the
saved voices of the same embedding model. `match_profiles` pairs them greedily, best similarity
first, and only pairs at or above the `profile` threshold (0.75). Each saved voice names at most
one speaker per recording, and a voice already linked to a speaker there is not used again.
These names are marked `auto_named`. The rename dialog then says the speaker was named
automatically and that the user can clear a wrong name. `recluster` also runs this step, and it
lets a named speaker who had no segments get their id back when their voice reappears.

Profiles are listed, renamed and deleted with `list_speaker_profiles`,
`rename_speaker_profile` and `delete_speaker_profile`. Deleting a profile sets `profile_id` to
NULL on linked speakers (`ON DELETE SET NULL`).

## Where to look in the code

| File | What's there |
|---|---|
| [`crates/wwta-core/src/speakers.rs`](../../crates/wwta-core/src/speakers.rs) | Constants, `plan_windows`, `average_linkage`, `cluster`, `smooth`, `label_windows`, `split_windows`, `carry_over`, `assign`, `recluster`, `merge`, `split`, `rename`, profile matching |
| [`crates/wwta-core/src/asr/speaker.rs`](../../crates/wwta-core/src/asr/speaker.rs) | `pause_regions` (parallel VAD), `SpeakerEmbedder` and parallel `embed_windows` |
| [`crates/wwta-core/src/asr/vad.rs`](../../crates/wwta-core/src/asr/vad.rs) | `speech_regions_split`, used with 0.2 s pauses |
| [`crates/wwta-core/src/models.rs`](../../crates/wwta-core/src/models.rs) | `speaker_catalog`, `DEFAULT_SPEAKER_MODEL`, `speaker_thresholds` |
| [`crates/wwta-core/src/db.rs`](../../crates/wwta-core/src/db.rs) | `speakers`, `speaker_windows`, `speaker_overrides`, `speaker_profiles` tables and queries |
| [`crates/wwta-core/src/types.rs`](../../crates/wwta-core/src/types.rs) | `Speaker`, `SpeakerTurn`, `SpeakerProfile`, `SpeakerStage`, `SpeakerProgress` |
| [`src-tauri/src/worker.rs`](../../src-tauri/src/worker.rs) | `speaker_model`, `detect_speakers`, running it after transcription |
| [`src-tauri/src/commands.rs`](../../src-tauri/src/commands.rs) | Speaker commands and `SpeakerUpdate` |
| [`src-tauri/src/ai.rs`](../../src-tauri/src/ai.rs) | `name_speakers`: AI naming from the transcript |
| [`src/components/recording/SpeakersBar.tsx`](../../src/components/recording/SpeakersBar.tsx) | Speaker chips, count menu, rename dialog, automatic detection |

## See also

- [Transcription pipeline](Transcription-pipeline-reference.md): the queue and the VAD that speaker detection shares
- [Models and hardware](Models-and-hardware-reference.md): installing the speaker model
- [Data and search](Data-and-search-reference.md): the rest of the SQLite schema
- [Transcripts and player](Speakers.md): using speakers in the app
