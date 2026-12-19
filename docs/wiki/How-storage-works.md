# How storage works

## In short

Everything is in one folder on your computer. Text and structure are in a single [SQLite](https://sqlite.org) database file. Large things, such as sound, pictures and models, are normal files next to it.

## The folder

[Privacy](Privacy.md#where-your-data-is) lists where it is on each system.

```
com.whatwasthatabout.desktop/
├── library.sqlite          transcripts, notes, chats, everything that is text
├── settings.json           your settings, including the OpenRouter key
├── moodle-sites.json       Moodle sites you connected, with their sign-in tokens
├── hardware.json           the CPU test result
├── library/
│   └── <recording id>/
│       ├── source.mp3      the copy of your file
│       ├── pcm16k.wav      the decoded sound
│       ├── peaks.u8        the waveform
│       └── slides/         pictures of slides
├── models/<model id>/      speech models, each with an installed.json
├── attachments/            images and voice messages from chats
└── vad/                    the built-in speech finder
```

`pcm16k.wav` and `peaks.u8` can be made again from the original. They are kept to save time.

## The database

```mermaid
flowchart LR
    rec[("recordings")]
    subgraph time["Tied to a time: survives a new transcript"]
        notes["notes"]
        tasks["tasks"]
        spk["speakers<br/>speaker_windows<br/>speaker_overrides"]
        slides["slides<br/>slide_appearances"]
    end
    subgraph num["Tied to sentence numbers: rebuilt or removed"]
        seg["segments"]
        ana["analyses<br/>analysis_tags"]
        emb["embeddings"]
        dig["transcript_digests"]
    end
    subgraph free["Stands on its own"]
        chat["chat_threads<br/>chat_messages<br/>chat_attachments"]
        docs["docs"]
    end
    prof["speaker_profiles"]
    rec --> time
    rec --> num
    rec --> free
    prof -->|"names"| spk
```

The picture groups the tables by what ties them to a recording, because that decides what happens when you transcribe again. In detail:

| Table | One row is | Points at the recording by |
|---|---|---|
| `recordings` | A file you imported | |
| `segments` | A sentence, with its times, words, speaker and a search version of the text | Its number |
| `analyses`, `analysis_tags` | A summary with chapters, and its topics | Sentence numbers |
| `notes` | A note | Time |
| `tasks` | A to-do item | Time |
| `chat_threads`, `chat_messages` | A conversation and its messages | |
| `docs` | A generated page, stored as HTML | |
| `speakers`, `speaker_windows`, `speaker_overrides` | A voice, the numbers behind it, and your corrections | Time |
| `speaker_profiles` | A person you asked the app to remember | |
| `slides`, `slide_appearances` | A picture, and when it was shown | Time |
| `embeddings` | The meaning of a few sentences, as numbers | Sentence numbers |
| `transcript_digests` | Notes the AI made of a long section, kept for reuse | Sentence numbers |

## What happens when you transcribe again

The last column decides. Rows tied to time stay valid and are kept. Rows tied to sentence numbers would point at the wrong sentences, so the app deletes them in the same step that stores the new transcript. Chats and docs are kept too, although their old citations may be a little off.

A smaller change does less. Editing one sentence removes only the index entry and digest that contain it.

Deleting a recording deletes everything that belongs to it, plus its folder. Tasks are the exception. They stay and remember the recording's title.

## Safety

- The database uses a write-ahead log, so a crash or power cut doesn't damage it.
- Files are written under a temporary name and then renamed. You never find half a file under the real name.
- At launch, recordings that were in the middle of a job go back to the state before it.
- When a new version needs a new column, the app adds it at launch. There is no separate migration step.

## Where it is in the code

| File | What it does |
|---|---|
| [`db.rs`](../../crates/wwta-core/src/db.rs) | The tables and every query |
| [`state.rs`](../../src-tauri/src/state.rs) | The folder layout, loading and saving settings |
| [`types.rs`](../../crates/wwta-core/src/types.rs) | The shapes of the data, also used by the interface |

## Every detail

The developer reference goes deeper: [Data and search](Data-and-search-reference.md) and [Architecture](Architecture-reference.md).
