# AI and the agent

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How the AI features work](How-the-AI-features-work.md).

The chat-model AI features (Analyze, Fix transcript, speaker naming, Ask, Docs, summaries)
run on one of two backends, chosen by the `aiProvider` setting:

- **OpenRouter** (`"openrouter"`, the default): [OpenRouter](https://openrouter.ai), a
  service that routes requests to many hosted language models behind one OpenAI-style API.
- **Local agent** (`"agent"`): a coding agent on the user's computer (Claude Code, Codex,
  Gemini CLI, Antigravity or a custom one) driven over the Agent Client Protocol. Its
  client, tool bridge and turn loop are described in [Local agents](Local-agents-reference.md).

Both sit behind `llm::Backend`; the prompts, parsers, tools, citations and storage below are
shared. Semantic search (embeddings) always uses OpenRouter, since ACP has no embeddings.

This page explains the OpenRouter client, how each feature builds its requests, how the app
keeps requests inside a model's context window, and how the tool-using agent behind Ask and
Docs works. If you change a prompt, a token budget or a tool, start here.

The AI code is split in two layers:

- **`wwta-core`** (no Tauri): the HTTP client, prompts, parsing, token estimates and the
  agent loop. It can be tested without the app.
- **`src-tauri`**: wires those pieces to the database, settings, UI events, cancellation
  and telemetry. Almost all of it is in [ai.rs](../../src-tauri/src/ai.rs).

## The big picture

```mermaid
flowchart LR
    UI["React UI<br/>(api.ts invoke)"] -->|"analyze / ask / generate_doc / fix_transcript"| CMD["commands.rs"]
    CMD --> AI["src-tauri ai.rs"]
    AI --> RUN["agent::run_with<br/>(Ask, Docs)"]
    AI --> BACKEND["llm::Backend"]
    RUN --> AGENT["agent::Agent<br/>(OpenRouter)"]
    RUN --> TURN["acp::turn::run_turn<br/>(local agent)"]
    AGENT --> TOOLS["agent::tools::ToolBox"]
    TURN --> TOOLS
    TOOLS --> DB[("SQLite library")]
    AGENT --> LLM["llm::Client"]
    BACKEND --> LLM
    BACKEND --> ACP["acp::AgentClient"]
    TURN --> ACP
    LLM -->|"HTTPS"| OR["OpenRouter API"]
    ACP -->|"ACP over stdio"| LOCAL["Agent process"]
    AI -->|"llm://stream events"| UI
    AI --> DB
```

The UI calls a Tauri command. [commands.rs](../../src-tauri/src/commands.rs) hands it to a
function in `ai.rs`, which reads what it needs from the database, builds the prompt (or
starts the agent) and talks to the backend through `llm::Backend` (OpenRouter through
`llm::Client`, a local agent through `acp::AgentClient`). While a request runs,
`ai.rs` sends progress and streamed answer text to the UI as `llm://stream` events. Results
are saved to the database before the command returns.

## The OpenRouter client

[llm.rs](../../crates/wwta-core/src/llm.rs) holds `Client`, a thin wrapper around `reqwest`.

| Method | Endpoint | Used by |
|---|---|---|
| `complete` | `POST /chat/completions`, not streamed, `temperature` 0.2, optional JSON mode | Analyze, Fix, condensing, summaries, image descriptions |
| `chat` | `POST /chat/completions` with `stream: true`, optional `tools`, `temperature` 0.3 | the agent (Ask, Docs) |
| `embed` | `POST /embeddings`, 64 inputs per request | semantic search |
| `key_info` | `GET /key` | "Test key" in Settings (`test_api_key`) |
| `list_models()` | `GET /models` (no key needed) | model picker, capability checks |

Details worth knowing:

- **Base URL.** `https://openrouter.ai/api/v1`, overridable with the `WWTA_OPENROUTER_BASE`
  environment variable. The agent's tests use this to point the client at a fake local
  server.
- **Errors.** `check` turns HTTP 401, 402 and 429 into readable messages ("rejected the API
  key", "insufficient credits", "rate limit reached").
- **Reasoning effort.** `with_effort` sets OpenRouter's `reasoning.effort`; "default" leaves
  it to the model. The setting (`llm_effort`) applies to every feature.
- **Usage and cost.** Every request asks for `usage: {include: true}`. The `Usage` struct
  (prompt tokens, completion tokens, cost in USD) is summed per user action and sent to
  analytics as counts only (`track_ai` in `ai.rs`; see [Telemetry](Telemetry-reference.md)).
- **Streaming.** `chat` reads Server-Sent Events (SSE: a stream of `data: {...}` lines).
  `ReplyBuilder` stitches the pieces together: answer text, tool calls (which arrive in
  fragments keyed by `index`) and `reasoning_details`. Some models (the code names Gemini 3)
  need their reasoning blocks sent back unchanged with tool results, so the agent keeps
  them on the assistant message.
- **Multimodal messages.** A message's `Content` is either plain text or a list of `Part`s:
  text, an image (`image_url` with a base64 data URL) or audio (`input_audio`, base64 WAV).

### Model list and capabilities

`list_models()` keeps only models that output text and records, for each one, its context
length, prices per million tokens, input modalities (image, audio), and whether it supports
`tools` and `reasoning`. The list is cached for the session in `AppState.llm_models`.

- The `list_llm_models` command returns only models with tool support, because Ask and Docs
  need tool calling.
- `caps()` in `ai.rs` looks up the chosen model and returns its context length and whether
  it accepts images or audio. When the model isn't in the list (offline, unknown id),
  context falls back to `DEFAULT_CONTEXT_TOKENS` (128,000) in
  [context.rs](../../crates/wwta-core/src/context.rs).
- `latest_luna()` picks the newest `openai/gpt-<version>-luna` model from the list to
  describe images for chat models that can't see them; `LUNA_FALLBACK`
  (`openai/gpt-6-luna`) is used when the list can't be loaded.

Defaults (from `Settings::default` in [types.rs](../../crates/wwta-core/src/types.rs)):
chat model `deepseek/deepseek-v4-flash`, effort `default`, embedding model `baai/bge-m3`,
answer language `auto`.

## Jobs, streaming and cancellation

Every user-visible request that streams or can be stopped is an `LlmJob` in `ai.rs`:

1. The UI makes a `requestId` (`newRequestId()`), calls `useStreams.start(requestId)` and
   passes the id to the command.
2. `LlmJob::start` registers an `AtomicBool` cancel flag in `AppState.llm_jobs` under that id.
3. The job emits `LlmStreamEvent`s on `llm://stream`: `status` ("Searching for “budget”…"),
   `delta` (answer text), `reset` (throw away text streamed so far) and finally `done` with an
   optional `error`.
4. [streams.ts](../../src/store/streams.ts) accumulates them per request id. A status shows
   until answer text starts.
5. **Stop** calls `cancel_llm(requestId)`, which sets the flag. `until_stopped` races the
   work against the flag, so Stop works even while waiting on a slow HTTP request. The
   transcript fix uses the id `fix:<recording id>` (`fix_job_id`).

The `reset` event exists because models often write a sentence ("Let me search for…")
before calling a tool. That text is not the answer, so the agent tells the host to discard
it (`Host::on_reset`) and the UI clears it.

## Fitting work into the context window

A model's context window is the most text (in tokens) it can read in one request. The app
never asks OpenRouter to count tokens; it estimates them and corrects itself.

- **`estimate_tokens`** ([context.rs](../../crates/wwta-core/src/context.rs)) errs high:
  one token per 3 ASCII characters, one per Chinese/Japanese character, and two per three
  other characters (Persian and Arabic script cost more than Latin text). A test checks that
  a one-hour Persian transcript lands near 40k tokens.
- **`input_budget(context, answer_tokens)`** is what is left for the prompt: the context
  length minus the reply budget, times 85% as a safety margin.

Reply budgets in `ai.rs`: chat answers 4,000 tokens (`ANSWER_TOKENS`), analysis 16,000,
speaker naming 2,000, docs 32,000.

### Long transcripts in Analyze: condensing

Analyze and speaker naming need the whole recording in one request. `fit_transcript` sends
every line (`[12] (03:21) text`) when it fits. Otherwise `condensed_transcript` builds
notes that stand in for the transcript:

```mermaid
flowchart TD
    A["Transcript lines<br/>[id] (time) text"] --> B{"Fits the budget?"}
    B -->|yes| Z["Send every line"]
    B -->|no| C["Split into 10-minute sections<br/>(context::sections)"]
    C --> D["Condense each section (level 0)<br/>4 requests in parallel"]
    D --> E[("transcript_digests<br/>cache by fingerprint")]
    E --> F{"Notes fit?"}
    F -->|yes| Y["Send the notes<br/>with section headings"]
    F -->|"no, below level 3"| G["Group up to 6 sections<br/>condense again (level + 1)"]
    G --> E
    F -->|"no, level 3 or one section"| X["clip_middle:<br/>keep start and end"]
```

Walk-through:

1. `context::sections` cuts the transcript into windows of `SECTION_SECS` (600 seconds) by
   segment start time. Sections are time-based, not token-based, so editing one sentence
   never moves the boundaries of the others. A section denser than its token limit is split
   evenly.
2. Each section is condensed by `llm::condense_messages` ("aim for about one fifth"), and
   every note line must end with the segment ids it came from (`[12]` or `[12-15]`), so
   citations and chapters still point at real segments.
3. Results are stored in the `transcript_digests` table, keyed by recording, level and
   segment range, with a SHA-256 `fingerprint` of the input. A cached digest is reused only
   when the fingerprint matches, so an edited section is redone and the rest are not.
   Editing or AI-fixing a segment also deletes the digests that cover it.
4. If the notes are still too long, groups of up to `SECTIONS_PER_GROUP` (6) section notes are
   condensed again, up to level 3. As a last resort `clip_middle` keeps the start and end.

Ask and Docs don't condense: the agent reads long transcripts in parts instead (see below).

## Analyze

`analyze` → `analyze_inner` in `ai.rs`:

1. Loads the recording, segments and speakers. Speakers that are unnamed (or were named by
   the AI earlier) can be named by this request.
2. Works out how much room is left for the transcript after the rest of the prompt, then
   calls `fit_transcript`.
3. Builds the prompt with `llm::analysis_messages`. It includes the answer language
   (`ai_language`), the transcript language, the speakers to name, and the day the recording
   was added (`tasks::reference_day`) so relative deadlines ("by Friday") can be dated.
4. `complete_json` asks for a JSON object. If the provider rejects `response_format`, it
   retries without it; if the JSON is invalid, it asks the model once to repair it.
5. `llm::parse_analysis` validates the answer: segment ids are clamped to the transcript,
   chapter times are filled in from segments. Action items are cleaned by
   [tasks.rs](../../crates/wwta-core/src/tasks.rs) (known categories and priorities, real
   dates, at most 40 items, ranked high priority first).
6. Saves it (`db.save_analysis`), sets the AI title unless the user renamed the recording,
   stores AI speaker names, and, when **Settings → Add action items to Tasks**
   (`auto_add_tasks`) is on, adds the action items to the task list and emits
   `tasks://changed`.

The frontend's `analyzeRecording` ([actions.ts](../../src/components/recording/actions.ts))
runs Fix transcript first when asked to (`fixFirst`); stopping the fix stops the whole run.

## Fix transcript

`fix_transcript` corrects speech-recognition errors without rewriting the text.

- `llm::fix_batches` splits the transcript into batches of at most 5,000 characters or 80
  segments. Each request also shows 3 read-only segments on either side for context, and the
  AI summary (when there is one) helps with names and terms.
- The system prompt (`fix_system`) applies script-specific rules only to their language:
  Persian half-spaces and letter forms only for Persian, spacing rules only for Chinese and
  Japanese.
- Four batches run at once (`FIX_CONCURRENCY`). The model returns only changed segments.
- `llm::parse_fixes` drops ids outside the batch, whitespace-only changes and implausible
  rewrites (`plausible_fix`: the new text must be roughly between half and double the length).
- `db.apply_fixes` saves each batch as it finishes. It keeps the recognized text in
  `segments.original_text`, skips a segment the user edited meanwhile, and drops the
  recording's embeddings (see [Data and search](Data-and-search-reference.md)).
- Progress and the changed segments go to the UI on `transcript://fix-progress`, so a
  stopped or failed run keeps what was done.

On the frontend, [fixes.ts](../../src/lib/fixes.ts) diffs `originalText` against `text`
word by word (`diffFix`) to highlight corrections and to keep word timings on the right
words (`segmentWordRanges`). `revert_transcript_fixes` puts the recognized text back for one
segment or all of them.

## The agent (Ask and Docs)

Instead of pasting whole transcripts into the prompt, Ask and Docs give the model a few
tools and let it look things up. The loop is in
[agent/mod.rs](../../crates/wwta-core/src/agent/mod.rs); the tools are in
[agent/tools.rs](../../crates/wwta-core/src/agent/tools.rs).

The agent is generic over a `Host` trait. The host supplies the tool definitions, runs tool
calls, and receives streamed text. In the app the host is `ToolHost` in `ai.rs`; in tests it
is a `TestHost` over an in-memory database.

### The tool loop

```mermaid
sequenceDiagram
    participant UI as React UI
    participant AI as ai.rs (ToolHost)
    participant AG as agent::Agent
    participant OR as OpenRouter
    participant TB as ToolBox + SQLite

    UI->>AI: ask(question, requestId)
    AI->>AG: run(host) with system prompt, history, question
    loop until the model answers (max 24 rounds, 60 for docs)
        AG->>AG: prune / compact if over budget
        AG->>OR: chat(messages, tools), streamed
        OR-->>AG: text deltas + tool calls
        AG-->>UI: delta events (llm://stream)
        alt reply has tool calls
            AG->>AI: on_reset() (drop the preface text)
            AI-->>UI: reset event
            loop each tool call
                AG->>AI: run_tool(call)
                AI-->>UI: status "Reading segments 120–180…"
                AI->>TB: ToolBox::run(db, call)
                TB-->>AG: plain-text result
            end
        else no tool calls
            AG-->>AI: final answer text
        end
    end
    AI->>AI: rewrite citations, save thread + messages
    AI-->>UI: AskResult, done event
```

Walk-through of `Agent::run`:

1. If the earlier conversation already takes more than a quarter of the budget, compact it
   first, so most of the budget is left for this turn's tool output.
2. Each round, send the whole context with the tool definitions and stream the reply.
   Answer text goes to the UI as it arrives.
3. If the reply has tool calls, discard the streamed preface, run each call, and append the
   results as `tool` messages. One result is capped at 200,000 bytes (`MAX_TOOL_CHARS`).
4. If the reply has no tool calls, it is the answer. For docs, the host may push back with a
   follow-up instead (see [Docs](#docs) below).
5. After `max_rounds` tool rounds (24 by default, `DOC_ROUNDS` = 60 for docs), the agent
   adds "You have used all your tool calls. Answer now…" and sends one last request with
   `tool_choice: "none"`.
6. If OpenRouter reports a context-length error, the agent shrinks its budget to the limit
   stated in the error (or two thirds of the current size), compacts, and retries once.

### Agent tools

All arguments are required, results are plain text, and arguments are parsed leniently
(`"R3"`, `"3"` and `"[R3]"` all work, and common aliases like `start`/`end` for
`from`/`to` are accepted). A problem the model can fix (bad id, missing argument) comes back
as `Error: …` text, not as a failure.

| Tool | Offered in | Arguments | What it returns |
|---|---|---|---|
| `list_recordings` | Library chat | `page` | Recordings newest first, 100 per page: alias (`R3`), title, date, length, segment count, topics, blurb |
| `search` | All | `query` | Up to 20 matching lines, best first, from transcripts and the user's notes (see below) |
| `get_overview` | All | `recording` (library only) | AI summary, key points, chapters with segment ranges, topics, action items, note count, generated docs with aliases (`D2`) |
| `read_transcript` | All | `recording` (library only) | The transcript from the start, one part at a time |
| `read_transcript_section` | All | `recording` (library only), `from`, `to` | Segments `from` to `to`, cut into parts the same way |
| `get_notes` | All | `recording` (library only) | The user's notes with the segments each covers |
| `read_doc` | All | `doc` | The HTML of an earlier generated doc (cut at 80,000 bytes) |
| `load_skill` | Docs | `name` | The body of a design guide (mind map, quiz…) |
| `write_draft` | Docs | `html` | Saves the whole doc file; replaces it if called again |
| `read_draft` | Docs | `from`, `to` | Up to 200 numbered lines (and at most 20,000 bytes) of the draft |
| `edit_draft` | Docs | `old`, `new` | Replaces one unique span of the draft |
| `finish_doc` | Docs | none | Checks the draft and ends the run |

How the main tools work:

- **Scopes.** `Scope::Library` (Ask your library) gives recordings short aliases `R1`, `R2`…
  assigned on first sight; tools take a `recording` argument. `Scope::Recording` (one
  recording's chat, or a doc run) needs no recording argument.
- **Reading in parts.** A transcript read returns at most `WINDOW_CHARS` (24,000 bytes,
  about 10–15 minutes of Persian speech) and ends with "Stopped at segment N… Continue with
  read_transcript_section from N." For docs, `fit_window` shrinks the window for small
  context windows (down to 4,000 bytes) so two reads fit in about a quarter of the budget.
- **Search.** `search` merges several lists with `search::merge_hits`: semantic hits (when
  the recording has embeddings), a lexical search for the whole query, a lexical search for
  each word of 3+ characters (scored 0.8×), tag hits and note hits. See
  [Data and search](Data-and-search-reference.md) for how each list is made.
- **Speaker scope.** Ask and Docs can be limited to some speakers (`SpeakerFilter`). It is a
  hard filter: other speakers' segments never reach the model, and the AI summary, docs, and
  the topics and blurbs in `list_recordings` (made from everyone's words) are left out. Library chats can be limited to voice profiles,
  which `speaker_filter` in `ai.rs` turns into allowed speakers per recording.
- **Status labels.** `ToolBox::label` turns each call into a line for the UI, such as
  "Reading segments 120–180 of “Lecture 3”". That is what the chat shows while the model
  works.

### Citations

Answers cite segments in square brackets. In a recording chat that is `[12]` or `[12-15]`.
In a library chat the model sees and writes aliases like `[R3#14]`. Aliases only mean
something within one run, so:

1. While streaming, `CitationRewriter` (in `llm.rs`) rewrites `[R3#14]` to
   `[rec:<uuid>#14]`. It holds back an unfinished `[…` (up to 200 bytes) so a citation split
   across two deltas is still rewritten.
2. The stored answer uses `rec:<uuid>` ids. When an old answer goes back to the model in a
   later turn, `ToolBox::aliasify` turns those ids back into aliases.
3. On screen, [citations.ts](../../src/lib/citations.ts) (`linkifyCitations`) turns each
   bracket into a `#cite/<recording>/<start>/<end>` link, which the markdown renderer
   ([Markdown.tsx](../../src/components/ui/Markdown.tsx)) shows as a clickable chip that
   plays that moment. Code spans are left alone.

### Keeping the context small: pruning and compaction

The agent keeps its own estimate of the context size. It starts at 0.4 tokens per character
(`DEFAULT_RATIO`) and recalibrates from the `prompt_tokens` OpenRouter reports, once a
request is at least 20,000 characters long. The budget is `agent_budget()` in `ai.rs`: what
the model's context leaves after the reply, between 8,000 (`MIN_BUDGET`) and 256,000
(`CONTEXT_BUDGET`) tokens.

When the estimate goes over the budget, `compact()` brings it under half the budget, in this
order:

1. **Drop old tool output.** Results larger than 400 bytes, except those of the newest
   round, become "[The output of read_transcript_section(…) was removed to save space. Call
   the tool again if you still need it.]"
2. **Stub big draft arguments.** `write_draft`/`edit_draft` arguments over 1,000 bytes are
   replaced; the draft itself holds what they wrote.
3. **Fold old rounds.** If still too big, whole tool rounds except the newest two are removed
   and replaced by one note ("N earlier tool rounds were removed…").
4. **Summarize the conversation.** If earlier messages take more than a quarter of the
   budget, all but the last 4 are folded into a summary (`SUMMARY_PROMPT`, at most about 600
   words, keeping citations exactly as written).
5. **Cut the newest tool output.** As a last resort the largest tool results are halved
   until the context fits. The host hears about it (`on_cut`) so a doc run can correct its
   record of what was read.

Doc runs also prune before every request (`keep_rounds = DOC_KEEP_ROUNDS`, 2): read results
older than the two newest rounds are removed even when the context is not full. That is why
the doc prompt tells the model to put what it found into the draft before reading on.

### Ask threads and history compaction

Ask conversations are stored as threads (`chat_threads`, `chat_messages`). Before the agent
runs, `compact_history` in `ai.rs` decides how much of the earlier conversation is sent
word for word:

- The verbatim history may use 30% of the agent budget, at most 24,000 tokens
  (`HISTORY_SHARE`, `HISTORY_MAX_TOKENS`).
- `context::messages_to_fold` picks the oldest messages to fold. It folds down to about half
  the history budget (so it doesn't happen every turn), always keeps the last question and
  answer, and never leaves an answer without its question.
- `llm::summary_messages` merges them into the thread's running summary (about 400 words).
  The summary and `compacted_count` are stored on the thread, so later questions don't redo
  it. The UI shows a divider where the summary begins.
- If the agent itself summarized more history during the run, that summary is saved back to
  the thread too.

### Attachments: images and voice messages

[attachments.rs](../../src-tauri/src/attachments.rs) validates and stores files that the user
attaches to a question; they live in the app data dir's attachments folder and are
registered in `chat_attachments`.

- **Images:** PNG, JPEG, GIF or WebP (checked by magic bytes), at most 20 MB. Other formats
  (BMP, AVIF, HEIC, TIFF, ICO) and images over 3.5 MB are converted or shrunk by the webview
  first (`AttachmentUpload::Convert`).
- **Voice:** decoded and stored as 16 kHz mono WAV, between 0.3 seconds and 20 minutes.
  Files the native decoder can't read are decoded by the webview instead. Recording from
  the microphone sends raw samples through `add_chat_attachment` with
  `x-kind`/`x-sample-rate` headers.
- At most 8 attachments per message (`MAX_ATTACHMENTS`).
- Pending attachments that never got sent are swept at startup (`sweep`); deleting a thread
  deletes its files.

When a question is sent, each attachment goes to the model either as a file or as text
(`send_file_now`, `attachment_parts`):

| Attachment | Model accepts it | Sent as |
|---|---|---|
| Image | image input | the image (data URL) |
| Image | no image input | a description written by the latest Luna model (`describe_image_messages`) |
| Voice ≤ 5 min (any length when no speech model is installed) | audio input | the WAV |
| Voice > 5 min, speech model installed | audio input | a local transcript |
| Voice | no audio input | a local transcript (`worker::transcribe_clip`) |

The text stand-in is stored in `chat_attachments.text` with the model that wrote it, so it
is made once. For earlier messages, only the most recent 6 images and 2 voice clips are
re-sent as files (`history_file_plan`); older ones go as their text.

## Docs

A doc is a self-contained HTML/JS page the agent writes about one recording. How it is
displayed and sandboxed is covered in [Docs sandbox](Docs-sandbox-reference.md). This section covers
how it is written.

`generate_doc` and `revise_doc` call `write_doc`, which runs the agent with:

- the doc system prompt (`agent::doc_system`), which lists the steps, the loadable guides and
  the always-included base rules;
- `ToolBox::new(scope, docs = true)`, which adds the draft tools;
- 32,000 reply tokens, up to 60 rounds, and pruning to the two newest rounds.

### Skills (design guides)

[skills.rs](../../crates/wwta-core/src/agent/skills.rs) loads Markdown files compiled into
the binary from [agent/skills/](../../crates/wwta-core/src/agent/skills). Each has front
matter with a `name` and a one-line `description`.

| Skill | Description (from its front matter) |
|---|---|
| `base` | Rules and building blocks every doc follows (always in the prompt) |
| `mindmap` | Mind map of the main topics, their subtopics and how they connect |
| `timeline` | Timeline of chapters and key moments that follows the audio as it plays |
| `flashcards` | Flip cards with a question on the front and the answer on the back |
| `quiz` | Multiple-choice quiz with instant feedback, score and links to the answers |
| `minutes` | Meeting minutes: participants, decisions, open questions and action items |
| `glossary` | Searchable glossary of names, terms and jargon with short definitions |
| `report` | Anything else: tables, summaries, study guides, comparisons, lists, dashboards |

The model sees the names and descriptions up front and loads one body with `load_skill`.
When the user picks a template in the UI, `doc_request` includes that guide in the request
right away. `skills::get` is forgiving about names ("mind-map", "meeting-minutes").

`base.md` sets the hard rules (one file, no external resources, don't paste the transcript,
use `WWTA.seek` for anything that refers to a moment, right-to-left for Persian, under about
60 KB), documents the `window.WWTA` bridge and provides a skeleton page with light/dark
colors.

### The draft file

[draft.rs](../../crates/wwta-core/src/agent/draft.rs) keeps the doc in memory while the
model builds it:

```mermaid
stateDiagram-v2
    [*] --> Empty
    Empty --> Drafting: write_draft (skeleton, empty data list)
    Drafting --> Drafting: read transcript part, then edit_draft (add items before the end marker)
    Drafting --> Drafting: finish_doc reports errors or first-time warnings
    Drafting --> Finished: finish_doc passes the check
    Finished --> Drafting: another edit
    Finished --> [*]: run ends, doc saved
```

1. The model writes a working skeleton with an empty data list that ends in a marker comment
   (for example `// end: items`).
2. It reads the transcript part by part. After each part it adds items with `edit_draft`,
   using the marker as `old`. If it reads on without editing, the next read result reminds
   it ("nothing was added to the draft since the last part you read").
3. Every write, edit and read result ends with a coverage line, for example "Transcript read
   so far: 0–180 (45% of 0–400). Unread: 181–400."
4. `finish_doc` runs `check_html`. Errors (no doctype, no `</html>`, over 200 KB) always
   block. Warnings (over 60 KB, never uses `WWTA.`, external resources such as `fetch(`,
   `<script src`, `localStorage`, unbalanced braces in a script, a markdown fence) block only
   the first attempt.

`edit_draft` is forgiving, because small models copy text imperfectly. It accepts line
numbers copied from `read_draft`, and if the exact text isn't found it tries looser matches
(ignoring trailing spaces, then all surrounding spaces, then normalizing quotes, dashes,
Arabic/Persian letter variants, digits and ZWNJ). `old` must still match exactly one place;
otherwise the error lists the closest lines or the line numbers of every match.

If a model answers without finishing, `ToolBox::follow_up` reminds it, at most twice
(`MAX_NUDGES`). At the end, `doc_result` picks the finished draft, or a valid HTML document
from the answer text (for models that ignore the tools), and never saves a truncated file.

A revision (`revise_doc`) loads the saved HTML as the draft and sends `doc_revision`: read
the parts you need with `read_draft`, change them with `edit_draft`, call `finish_doc`. The
model never gets the whole file pasted in. Docs that were limited to some speakers keep that
scope (`docs.speakers`).

## Semantic search and embeddings

Embeddings are lists of numbers that place texts with similar meaning close together. They
are optional and built per recording when the user clicks **Enable semantic search**
(`index_embeddings`):

1. `search::chunk_segments` groups consecutive segments into chunks of about 450 characters
   (at most 6 segments).
2. `Client::embed` sends them to the embedding model (default `baai/bge-m3`), 64 per request.
3. If the transcript changed while the request ran, the result is thrown away with an error.
   Otherwise the vectors are stored in the `embeddings` table.

At query time, `semantic_search` embeds the query and ranks stored chunks by cosine
similarity (minimum 0.45). It returns nothing, silently, when there is no key, no index or
no network. See [Data and search](Data-and-search-reference.md) for storage and the related-sections
feature.

## What is sent, and what is tracked

Only what a feature needs is sent to OpenRouter, and only when the user starts it: transcript
text, notes and chat, the search text (where semantic search is on), plus attached images and
audio (audio only when the chat model accepts it). The app never sends a recording's
audio on its own. With a local agent the same content goes to the agent, which sends it to
its own provider; only semantic search still reaches OpenRouter. See
[Privacy](Privacy.md#what-a-local-agent-gets).

Analytics (`track_ai`) record the kind of request, model, latency, token counts, cost, and
counts such as tool calls, compactions and draft edits. For a local agent, `model` is
`agent:<preset>` or `agent:<preset>/<model id>` and `provider` is `"agent"`. Prompts, answers, transcripts and doc
HTML are never included. Failures are reported to Sentry, except cancellation, auth, credits,
rate limits, network errors and a local agent that is missing, needs sign-in, stopped or timed
out (`agent_missing`, `agent_auth`, `agent_crashed`, `agent_timeout`).

## Where to look in the code

| File | What's there |
|---|---|
| [crates/wwta-core/src/llm.rs](../../crates/wwta-core/src/llm.rs) | OpenRouter client (complete, streamed chat, embeddings, model list), prompts for analysis, condensing, fixing, summaries and image descriptions, `CitationRewriter`, `Backend` |
| [crates/wwta-core/src/acp/](../../crates/wwta-core/src/acp) | The local agent backend: see [Local agents](Local-agents-reference.md) |
| [crates/wwta-core/src/context.rs](../../crates/wwta-core/src/context.rs) | Token estimates, input budgets, 10-minute sections, grouping, which messages to fold, `clip_middle` |
| [crates/wwta-core/src/agent/mod.rs](../../crates/wwta-core/src/agent/mod.rs) | `Agent` loop, `Context`, pruning and compaction, `Host` trait, Ask and Docs system prompts |
| [crates/wwta-core/src/agent/tools.rs](../../crates/wwta-core/src/agent/tools.rs) | `ToolBox`: tool definitions, dispatch, aliases, paging, speaker filter, coverage, follow-ups |
| [crates/wwta-core/src/agent/draft.rs](../../crates/wwta-core/src/agent/draft.rs) | In-memory doc file, `read_draft`/`edit_draft` matching, `check_html` |
| [crates/wwta-core/src/agent/skills.rs](../../crates/wwta-core/src/agent/skills.rs), [agent/skills/](../../crates/wwta-core/src/agent/skills) | Doc design guides |
| [crates/wwta-core/src/tasks.rs](../../crates/wwta-core/src/tasks.rs) | Cleaning action items into tasks (categories, priorities, dates) |
| [src-tauri/src/ai.rs](../../src-tauri/src/ai.rs) | `LlmJob`, Analyze, Fix, condensing with cache, attachments for prompts, history compaction, `ToolHost`, Ask, Docs, embeddings, `track_ai` |
| [src-tauri/src/attachments.rs](../../src-tauri/src/attachments.rs) | Validating and storing images and voice clips |
| [src-tauri/src/commands.rs](../../src-tauri/src/commands.rs) | `analyze`, `fix_transcript`, `ask`, `generate_doc`, `revise_doc`, `cancel_llm`, `list_llm_models`, `test_api_key`, chat thread and attachment commands |
| [src/store/chat.ts](../../src/store/chat.ts), [src/store/streams.ts](../../src/store/streams.ts) | Chat threads, drafts and attachments in the UI; streamed text per request |
| [src/lib/citations.ts](../../src/lib/citations.ts) | Turning `[12]` and `[rec:…#12]` into clickable links |
| [src/lib/fixes.ts](../../src/lib/fixes.ts) | Word diff between recognized and fixed text |

## See also

- [AI features (user guide)](AI-features.md)
- [Local agents](Local-agents-reference.md)
- [Docs sandbox](Docs-sandbox-reference.md)
- [Data and search](Data-and-search-reference.md)
- [Architecture](Architecture-reference.md)
