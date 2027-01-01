# Data and search

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How search works](How-search-works.md).

Everything the app knows about your library lives in one SQLite database: recordings,
transcripts, AI analyses, notes, tasks, chat threads, docs, embeddings and speaker data.
This page describes the schema, how notes and tasks are stored so they survive
re-transcription, how search works (including the text normalization that makes Persian and
Arabic search forgiving), and how optional embeddings power semantic search and "related
sections". Read it before adding a table, changing what an edit invalidates, or touching
search ranking.

## The database

- **File:** `library.sqlite` in the app's data directory (opened in
  [lib.rs](../../src-tauri/src/lib.rs) with `Db::open(&paths.data.join("library.sqlite"))`).
  See [Settings and privacy](Privacy.md) for where that directory
  is on each OS.
- **Code:** [db.rs](../../crates/wwta-core/src/db.rs) in `wwta-core`. `Db` wraps one
  `rusqlite::Connection`. In the app it sits behind a mutex in `AppState.db`, so every command
  locks it for the duration of its queries.
- **Settings on open:** `journal_mode = WAL` (write-ahead log: readers don't block the
  writer), `foreign_keys = ON` (so `ON DELETE CASCADE` works), `synchronous = NORMAL`.
- **No server, no ORM.** Queries are hand-written SQL with `params!`.

### Schema and migrations

The whole schema is one `SCHEMA` string of `CREATE TABLE IF NOT EXISTS` statements, run on
every start. There is no schema version number. Columns added after the first release are
migrated in `Db::init`: for each one, it checks `pragma_table_info(...)` and runs
`ALTER TABLE ... ADD COLUMN` if the column is missing. The migrated columns are
`recordings.title_custom`, `recordings.language`, `segments.original_text`,
`segments.speaker`, `speakers.ai_named`, `speakers.name_reason`, `docs.speakers`,
`chat_messages.thread_id` and `chat_messages.context_note`.

One data migration also runs at start: `adopt_threadless_messages` moves chat messages from
builds before threads into one thread per recording (and one for the library), titled after
the first question.

To add a column, add it to `SCHEMA` (for new libraries) **and** add a `pragma_table_info`
check with an `ALTER TABLE` (for existing ones). Tests such as
`migrates_libraries_without_speakers` build an old-style database and open it.

### Recordings, transcripts and what is made from them

```mermaid
erDiagram
    recordings ||--o{ segments : "transcript"
    recordings ||--o| analyses : "AI analysis"
    recordings ||--o{ analysis_tags : "topics"
    recordings ||--o{ notes : "user notes"
    recordings |o--o{ tasks : "SET NULL on delete"
    recordings ||--o{ embeddings : "semantic index"
    recordings ||--o{ transcript_digests : "condensed notes"
    recordings ||--o{ docs : "generated docs"

    recordings {
        TEXT id PK
        TEXT title
        TEXT audio_path
        REAL duration_sec
        TEXT status
        TEXT model_id
        TEXT language
        TEXT tags_json "top topics"
        TEXT blurb "first summary paragraph"
        INTEGER title_custom
    }
    segments {
        TEXT recording_id PK
        INTEGER idx PK "segment id"
        REAL start
        TEXT text
        TEXT norm "normalized for search"
        TEXT words "JSON word timings"
        TEXT original_text "before AI fix"
        INTEGER speaker
    }
    analyses {
        TEXT recording_id PK
        TEXT json
        TEXT created_at
    }
    analysis_tags {
        TEXT recording_id FK
        TEXT tag
        TEXT norm
        TEXT segments "JSON ids"
    }
    notes {
        TEXT id PK
        TEXT recording_id FK
        REAL start
        TEXT body "markdown"
        TEXT norm
        TEXT color
    }
    tasks {
        TEXT id PK
        TEXT recording_id FK "nullable"
        TEXT recording_title "copy"
        REAL start
        TEXT title
        TEXT category
        TEXT priority
        TEXT due
        INTEGER done
    }
    embeddings {
        TEXT recording_id PK
        INTEGER chunk PK
        INTEGER start_seg
        INTEGER end_seg
        TEXT model
        BLOB vector "f32 little-endian"
    }
    transcript_digests {
        TEXT recording_id PK
        INTEGER level PK
        INTEGER start_seg PK
        INTEGER end_seg PK
        TEXT fingerprint
        TEXT text
    }
    docs {
        TEXT id PK
        TEXT recording_id FK
        TEXT title
        TEXT prompt
        TEXT html
        TEXT speakers "JSON ids"
    }
```

How to read it: every table hangs off `recordings`. All of them except `tasks` are deleted
with their recording (`ON DELETE CASCADE`). Some columns are left out of the diagram for
space (`end` times, `source_path`, `playback_wav_path`, timestamps, task
`details`/`owner`/`due_text`…);
the full definitions are in `SCHEMA`.

| Table | Holds |
|---|---|
| `recordings` | One row per imported file: title (`title_custom` = 1 once the user renamed it, so the AI title no longer replaces it), paths, duration, status (`new`, `needsDecode`, `queued`, `transcribing`, `ready`, `error`), speech model and language. `tags_json` and `blurb` are copied from the analysis for the library list. |
| `segments` | The transcript. `idx` is the segment id the whole app uses (citations `[12]`, chapters, tags). `norm` is the search copy of `text` (see below). `words` holds word timings as JSON. `original_text` is the recognizer's text when an AI fix changed it. |
| `analyses` | The AI analysis as one JSON document (`Analysis` in [types.rs](../../crates/wwta-core/src/types.rs)): title, summary, key points, chapters, tags, action items, questions. |
| `analysis_tags` | One row per topic tag, with a normalized name, so topics can be listed and searched across the library without parsing every analysis. |
| `notes` | User notes, anchored by time (see [Notes](#notes-anchored-by-time)). |
| `tasks` | The library-wide task list (see [Tasks](#tasks)). |
| `embeddings` | Semantic-search vectors per chunk of segments (see [Embeddings](#embeddings-and-semantic-search)). |
| `transcript_digests` | Cached condensed notes of long transcripts for Analyze, per section and level, keyed by a fingerprint of their input (see [AI and the agent](AI-and-agent-reference.md#long-transcripts-in-analyze-condensing)). |
| `docs` | Generated HTML docs (see [Docs sandbox](Docs-sandbox-reference.md)). |
| `moodle_items` | Which Moodle item a recording was imported from: site address and item id → recording id, plus the course id. Rows go when the recording is deleted (see [Moodle](Moodle-reference.md#what-is-already-imported)). |

### Chat, speakers and slides

```mermaid
erDiagram
    recordings |o--o{ chat_threads : "null = library chat"
    chat_threads ||--o{ chat_messages : "messages"
    chat_messages |o--o{ chat_attachments : "null while pending"
    recordings ||--o{ speakers : "speakers"
    speaker_profiles |o--o{ speakers : "known voice"
    recordings ||--o{ speaker_windows : "voice embeddings"
    recordings ||--o{ speaker_overrides : "manual fixes"
    recordings ||--o{ slides : "slides"
    slides ||--o{ slide_appearances : "shown at"
    recordings ||--o| slide_scans : "last scan"

    chat_threads {
        TEXT id PK
        TEXT recording_id FK "nullable"
        TEXT title
        TEXT summary "of folded messages"
        INTEGER compacted_count
    }
    chat_messages {
        TEXT id PK
        TEXT thread_id FK
        TEXT role
        TEXT content
        TEXT model
    }
    chat_attachments {
        TEXT id PK
        TEXT message_id FK "nullable"
        TEXT kind "image or audio"
        TEXT path
        TEXT text "description or transcript"
        TEXT text_model
    }
```

- **Chat.** A thread with `recording_id` NULL belongs to Ask your library. `summary` and
  `compacted_count` hold the running summary that replaces the first `compacted_count`
  messages when the thread is sent to the model. An attachment row is created as soon as the
  file is attached, with `message_id` NULL; sending the question sets it. Pending rows (and
  their files) are cleared at startup. See [AI and the agent](AI-and-agent-reference.md).
- **Speakers.** `speaker_windows` stores voice embeddings for short windows of audio,
  `speaker_overrides` stores the user's manual corrections as time ranges, `speakers` the
  speakers of one recording and `speaker_profiles` voices recognized across recordings.
  `segments.speaker` is derived from these. See [Speakers](Speakers-reference.md).
- **Slides.** `slides`, `slide_appearances` and `slide_scans` are described in
  [Slides and exports](Slides-and-exports-reference.md).

## What an edit invalidates

Several tables are derived from the transcript. Each write path in `db.rs` removes exactly the
derived data that no longer fits:

| Action | Function | Changes | Drops |
|---|---|---|---|
| Transcribe again | `replace_segments` | all segments (renumbered), `norm`, model, language | **all** embeddings, digests, the analysis, its tags, `tags_json` and `blurb` |
| Edit a sentence | `update_segment_text` | `text`, `norm`; `words` cleared; `original_text` cleared if the edit restores it | embedding chunks and digests that cover that segment |
| AI fix | `apply_fixes` | `text`, `norm`; old text kept in `original_text`; skipped if the user edited the segment meanwhile | digests covering each changed segment; **all** embeddings of the recording |
| Restore recognized text | `revert_fixes` | `text`, `norm` back to `original_text` | same as AI fix |
| Analyze | `save_analysis` | `analyses`, `analysis_tags`, `tags_json` (6 tags with the most segments), `blurb` (first paragraph of the summary, up to 240 characters) | the previous analysis |

Things that are **kept** on re-transcription: notes, tasks, docs and chat history. Notes and
speakers are anchored by time, so they carry over to the new segments
(`replace_segments` ends with `speakers::refresh`). The analysis is dropped because its
chapters and tags point at segment ids, which change.

An AI fix drops the whole semantic index, not just the changed chunks, because a fix usually
touches much of a transcript; the UI then offers to build the index again.

## Notes: anchored by time

A note has `start` and `end` in **seconds**, not segment ids. That is why notes survive
re-transcription, sentence splitting and edits: the audio doesn't move, even when the
segments do.

On write (`add_note`, `update_note`; `clean_note` in `db.rs`):

- Times must be finite and not negative; if `end < start` they are swapped. A note can be a
  single point in time (`start == end`).
- `color` must be one of `NOTE_COLORS` (`yellow`, `green`, `blue`, `purple`, `red`), else it is
  stored as NULL.
- The body is markdown. A normalized copy goes into `norm` for search.
- The commands refuse an empty body.

Mapping a note back onto the transcript happens when it is needed:

- **Frontend** ([notes.ts](../../src/lib/notes.ts)): `noteCoversSegment` says a sentence
  belongs to a note when their ranges overlap by more than 0.15 seconds
  (`MIN_NOTE_OVERLAP`), when the sentence's midpoint is inside the note, or when the note lies
  inside the sentence. `layoutNotes` uses it to decide which sentences a note marks and where
  its card goes (after its last sentence, or after the sentence before it when the note sits
  in a silent gap). `spanOfSegments` turns a selection of sentences back into a time range.
- **Search** (`search::note_hits`): a note hit points at the first segment that ends after
  the note's start.
- **AI** (`get_notes` tool): lists each note with the segments it overlaps, as citations.

```mermaid
flowchart LR
    N["Note<br/>start 125.0 s, end 140.5 s"] --> O{"overlap above 0.15 s<br/>or midpoint inside?"}
    S1["Segment 41<br/>118.2–124.9 s"] --> O
    S2["Segment 42<br/>124.9–131.0 s"] --> O
    S3["Segment 43<br/>131.0–141.2 s"] --> O
    O -->|"41: no"| X["not marked"]
    O -->|"42, 43: yes"| Y["marked; card after 43"]
```

The diagram shows the frontend rule for one note: segment 41 ends before the note starts, so
it isn't marked; 42 and 43 overlap the note, so both are marked and the note's card goes after
43. After a re-transcription the same note simply lands on whichever new segments cover
125–140.5 seconds.

## Tasks

Tasks are not tied to a recording's lifetime:

- `tasks.recording_id` uses `ON DELETE SET NULL`, and `recording_title` keeps a copy of the
  title. Queries read `COALESCE(r.title, t.recording_title)`, so a task shows the current title
  while the recording exists and the old one after it is deleted.
- `start` is the moment the task was said, used to jump back to it.
- `add_action_items` copies a recording's AI action items into the table and skips items it
  already has: `tasks::item_key` compares wording with case and spacing ignored, against
  `COALESCE(source_text, title)`. `source_text` keeps the model's original wording, so an item
  the user later edited is still recognized as already added.
- `clean_task` validates every write: a non-empty title, a known category (`assignment`,
  `reading`, `project`, `exam`, `follow-up`, `task`) and priority (`high`, `medium`, `low`), and
  a real `YYYY-MM-DD` date or none. Changing a deadline drops the words it was said in
  (`due_text`).

How action items are extracted is covered in [AI and the agent](AI-and-agent-reference.md#analyze); the
Tasks page is described in the [user guide](Notes-and-tasks.md).

## Search

There is no full-text-search engine (such as SQLite's FTS extension). Search is substring
matching with `LIKE` on pre-normalized text, merged with tag, note and (optionally) semantic
results. For a personal library of transcripts this is fast enough and needs no index to keep
in sync.

### Text normalization

`normalize_for_search` in [text.rs](../../crates/wwta-core/src/text.rs) is applied both to the
stored text (`segments.norm`, `notes.norm`, `analysis_tags.norm`) and to every query term.
Two spellings that normalize to the same string match each other.

| Input | Becomes | Why |
|---|---|---|
| Arabic yeh `ي`, alef maksura `ى`, yeh with hamza `ئ` | Persian yeh `ی` | Arabic and Persian keyboards produce different code points for the same letter |
| Arabic kaf `ك` | Persian keheh `ک` | same |
| teh marbuta `ة` | heh `ه` | |
| alef forms `أ` `إ` `ٱ` `آ` | plain alef `ا` | hamza and madda are often left out when typing |
| waw with hamza `ؤ` | waw `و` | |
| Arabic diacritics (harakat, U+064B–U+065F), superscript alef (U+0670) | removed | vowel marks are rarely typed and vary between sources |
| tatweel `ـ` (U+0640) | removed | decorative stretching |
| ZWNJ (U+200C), ZWJ (U+200D), LRM/RLM (U+200E/U+200F) | removed | invisible joiners and direction marks |
| Persian digits `۰–۹`, Arabic-Indic digits `٠–٩` | ASCII `0–9` | |
| anything else | lowercased | Latin case-insensitivity |

So `كتاب‌هاي` (Arabic kaf and yeh, with a half-space) normalizes to `کتابهای`, and `مَدرِسه`
to `مدرسه` (both are cases in the module's tests). Note that ZWNJ is dropped, not turned into a
space: a query typed with a half-space (`کتاب‌ها`) matches stored text written with a half-space
or with no space at all, but not text written with a full space (`کتاب ها`).

For highlights, `normalize_with_map` normalizes one character at a time and remembers where
each normalized character came from. `find_highlights` matches terms in the normalized text and
maps the ranges back to **UTF-16 offsets** in the original, because that is how JavaScript
indexes strings. `SearchHit.highlights` carries these ranges to the UI.

The frontend has a lighter, length-preserving version, `normalizeForMatch` in
[src/lib/text.ts](../../src/lib/text.ts) (letter variants, digits, lowercase; it does not
remove characters, so indices stay valid). It is used for in-transcript find and the
library, topic and task filters.

### The search pipeline

```mermaid
flowchart TD
    Q["Query"] --> T["search_terms<br/>split on spaces, trim punctuation"]
    T --> L["lexical<br/>every term LIKE in segments.norm"]
    T --> N["note_hits<br/>every term LIKE in notes.norm"]
    Q --> G["tag_hits<br/>tag name contains query"]
    Q --> E{"3+ characters?"}
    E -->|yes| S["semantic_search<br/>embed query, cosine ≥ 0.45"]
    L --> M["merge_hits<br/>sort by score, drop duplicates"]
    N --> M
    G --> M
    S --> M
    M --> R["SearchHit list<br/>(default 50)"]
```

The `search` command ([commands.rs](../../src-tauri/src/commands.rs)) runs these lists and
merges them. It can be limited to one recording (`recording_id`) and returns up to `limit`
hits (default 50, at most 500).

1. **Terms.** `search_terms` splits the query on whitespace and trims ASCII punctuation and
   `،؛؟«»` from each word.
2. **Lexical** (`search::lexical`). Recording by recording, newest first: `norm LIKE '%term%'`
   for **every** term (AND). It stops at four times `limit` matches, so a common word doesn't read
   the whole library. Recordings imported in the same second take turns. `LIKE` wildcards in the query are
   escaped. Because it is substring matching, `کتاب` also finds `کتابخانه`. Each row is scored:

   | Condition | Score |
   |---|---|
   | contains every term | 0.60 |
   | + the normalized query appears as one phrase | +0.25 |
   | + the phrase is a whole word of the segment | +0.15 |

3. **Notes** (`search::note_hits`). The same AND-of-`LIKE` over `notes.norm`; score 0.95, so
   the user's own notes rank near the top. Notes never merge with a transcript hit on the same
   segment.
4. **Tags** (`search::tag_hits`). Topic tags whose normalized name contains the query (at
   least 2 characters); one hit per recording at the tag's first segment, shown as
   `#tag — text`, score 0.7.
5. **Semantic** (`ai::semantic_search`), only for queries of 3+ characters and only for
   recordings that have embeddings. Scores are cosine similarities (0 to 1).
6. **Merge** (`search::merge_hits`). All hits sorted by score; duplicates (same recording,
   segment and note id) dropped, keeping the best; cut to the limit.

Each `SearchHit` has a `kind` (`lexical`, `semantic`, `tag`, `note`), which the search
palette ([SearchPalette.tsx](../../src/components/SearchPalette.tsx)) shows as a badge.

The AI's `search` tool uses the same functions with its own mix: 12 lexical hits for the whole
query, plus up to 5 per word of 3+ characters (scored ×0.8), tags, notes and semantic hits,
cut to 20 (see [AI and the agent](AI-and-agent-reference.md#agent-tools)).

### Topics

`list_tags` groups `analysis_tags` rows across the library by normalized name, counting the
recordings and segments for each, most widespread first. `segments_for_tag` returns every
segment tagged with a topic (score 1.0). These back the Topics view.

## Embeddings and semantic search

Embeddings are vectors (lists of numbers) from a model that places texts with similar meaning
near each other. They are optional, need an OpenRouter key, and are built per recording when
the user clicks **Enable semantic search** (`index_embeddings` command).

**Building the index** (`index_embeddings_inner` in [ai.rs](../../src-tauri/src/ai.rs)):

1. `search::chunk_segments` groups consecutive segments into chunks: a chunk closes when it
   reaches about 450 characters or 6 segments.
2. The chunk texts are sent to the embedding model (`Settings.embedding_model`, default
   `baai/bge-m3`), 64 per request.
3. If the transcript changed while the requests ran, the result is discarded with an error.
4. `replace_embeddings` stores one row per chunk: `start_seg`, `end_seg`, the model id, and the
   vector as little-endian `f32` bytes in a BLOB.

Rows are always read for one model (`WHERE model = ?`), so after switching the embedding model
in Settings, old vectors are simply not used.

**Searching:** the query is embedded with the same model, compared with every stored chunk by
cosine similarity (`search::cosine`), and chunks scoring at least 0.45 become hits that start at
the chunk's first segment. Vectors are compared in memory; there is no vector index. If there
is no key, no index, or no network, semantic search returns nothing instead of an error.

### Related sections

The Related tab shows other places in the library that talk about the same thing as the
current sentence (`related_segments` command):

```mermaid
flowchart TD
    A["Sentence N of recording R"] --> B{"R has an embedding chunk<br/>covering N?"}
    B -->|yes| C["semantic_hits with that chunk's vector<br/>min score 0.5, skip chunks within 6 segments of N"]
    C --> D{"any hits?"}
    D -->|yes| OUT["Related list"]
    D -->|no| F
    B -->|no| F["lexical_related<br/>TF-IDF over the whole library"]
    F --> OUT
```

1. **With embeddings:** the chunk that contains the sentence is used as the query vector. Chunks
   of the same recording within 6 segments of it are skipped (they are just the surrounding
   text). Minimum similarity is 0.5.
2. **Without (or when nothing scores high enough):** `lexical_related` works offline. It takes
   the words of the sentence and its two neighbours, drops short words (under 3 characters)
   and stopwords (a list of common Persian words and a few English ones), and scores every
   other segment in the library by TF-IDF overlap. TF-IDF weights a shared word by how rare it
   is across all segments, so shared rare words count more than shared common ones. Segments
   within 2 of the sentence in the same recording are skipped.

The Related tab ([RelatedTab.tsx](../../src/components/recording/RelatedTab.tsx)) explains
that without embeddings, matching uses shared words, and offers to enable semantic search.

## Where to look in the code

| File | What's there |
|---|---|
| [crates/wwta-core/src/db.rs](../../crates/wwta-core/src/db.rs) | `SCHEMA`, migrations in `Db::init`, every query: segments, fixes, analysis, threads, attachments, digests, docs, notes, tasks, embeddings, speakers |
| [crates/wwta-core/src/search.rs](../../crates/wwta-core/src/search.rs) | `lexical`, `note_hits`, `tag_hits`, `list_tags`, `segments_for_tag`, `chunk_segments`, `semantic_hits`, `cosine`, `lexical_related`, `merge_hits` |
| [crates/wwta-core/src/text.rs](../../crates/wwta-core/src/text.rs) | `normalize_for_search`, `normalize_with_map`, `find_highlights`, `search_terms` |
| [crates/wwta-core/src/types.rs](../../crates/wwta-core/src/types.rs) | `Segment`, `Note`, `NOTE_COLORS`, `Task`, `Analysis`, `SearchHit`, `HitKind`, `ChatThread`, `ChatMessage`, `ChatAttachment`, `Doc` |
| [crates/wwta-core/src/tasks.rs](../../crates/wwta-core/src/tasks.rs) | Task categories, priorities, date cleaning, `item_key` |
| [src-tauri/src/commands.rs](../../src-tauri/src/commands.rs) | `search`, `related_segments`, `list_tags`, `segments_for_tag`, note and task commands |
| [src-tauri/src/ai.rs](../../src-tauri/src/ai.rs) | `index_embeddings`, `semantic_search` |
| [src/lib/notes.ts](../../src/lib/notes.ts) | Placing time-anchored notes on the transcript |
| [src/lib/text.ts](../../src/lib/text.ts) | `normalizeForMatch`, `findMatches` for in-app filters and find |

## See also

- [Architecture](Architecture-reference.md)
- [AI and the agent](AI-and-agent-reference.md)
- [Search, notes and topics (user guide)](Search-and-topics.md)
- [Speakers](Speakers-reference.md)
