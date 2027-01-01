# How the AI features work

## In short

There are two kinds of AI work in the app.

**Fill in a form.** For the analysis, the app sends the transcript and asks for one structured answer with a summary, chapters and topics. Fixing a transcript and naming speakers work the same way.

**Look things up.** For Ask and Docs, the model gets a question and a set of tools, such as search and read. It uses them until it can answer, like a person with access to your library. This setup is called an *agent*.

Both go to the model you chose, through [OpenRouter](https://openrouter.ai), or to a coding agent on your computer if you chose **Local agent** (next section).

## OpenRouter or a local agent

```mermaid
flowchart LR
    app["App"] -->|"HTTPS"| or["OpenRouter"] --> m["The model you chose"]
    app -->|"Agent Client Protocol,<br/>over the agent's input and output"| ag["Coding agent on this computer<br/>(Claude Code, Codex, …)"]
    ag -->|"your account"| p["The agent's provider"]
    ag -.->|"asks for a tool"| relay["Tool relay<br/>(the app, started by the agent)"]
    relay -.->|"local connection"| app
```

With a local agent the app starts the agent as a separate program and talks to it with the [Agent Client Protocol](https://agentclientprotocol.com) (ACP), the protocol code editors use to drive coding agents. The prompts and the way replies are read are the same as with OpenRouter.

- **Fill in a form** becomes one agent session with no tools: the app sends the prompt and collects the reply.
- **Look things up** works differently. The agent runs its own loop, so the app hands it the same tools (search, read and so on) as a small private tool server that only that one session can reach. When the agent calls a tool, the app runs it exactly as it would for OpenRouter, with the same speaker limit and the same citations.

The agent is told to use only the app's tools. It also has its own built-in tools for files, commands and the web; the app refuses every request to use them. It can only refuse what the agent asks for: an agent that acts without asking (Codex reads files in its read-only mode) isn't stopped, and the empty folder it starts in doesn't lock it in. See [Privacy](Privacy.md#what-a-local-agent-gets). Agents manage their own context while they work, so dropping and folding tool results (see "Staying inside the model's memory" below) happens only with OpenRouter. A long chat is still summarized before it is sent, and a long transcript is still condensed for Analyze, against the context size the agent reports (128,000 tokens until it reports one). [Using a local agent](Using-a-local-agent.md) covers setting one up; the [local agents reference](Local-agents-reference.md) has the details.

## Asking a question

```mermaid
sequenceDiagram
    participant Y as You
    participant A as App
    participant M as AI model
    Y->>A: "What did we decide about the budget?"
    A->>M: the question and the list of tools
    M-->>A: run search("budget")
    A->>A: search the library on this computer
    A->>M: the matching sentences
    M-->>A: run read_transcript_section(27, 34)
    A->>M: those sentences
    M-->>A: "Ten percent goes to design [34]"
    A-->>Y: the answer, with [34] as a link to 3:29
```

With OpenRouter the model never touches your files. It asks the app to run a tool, and the app decides what to return. A local agent gets the same tools, but it is a program on your computer with its own tools too (see above). While it works, the chat shows what it is reading.

| Tool | Returns |
|---|---|
| `list_recordings` | The library, 100 recordings per page (only on the Ask page) |
| `search` | Matching lines from transcripts and notes |
| `get_overview` | The summary, chapters, topics and action items |
| `read_transcript`, `read_transcript_section` | Sentences with their numbers and times |
| `get_notes` | Your notes |
| `read_doc` | A doc made earlier |

After 24 rounds of tool calls the app asks for an answer with what the model has.

### Citations

Every line the model sees starts with its sentence number, such as `[34]`. The model is told to put that number after each claim. The app turns it into a button with the time. In the whole library, numbers alone aren't enough, so recordings get short names: `[R3#34]` is sentence 34 of recording R3. The app replaces R3 with the recording's real id before saving the answer, so links keep working.

### Limiting a question to some speakers

If you choose one person, the tools return only that person's sentences. The tools never send the others. Summaries and docs are left out as well, since they mix everyone's words.

The limit doesn't reach back into the conversation. Earlier questions and answers are still sent, and they may quote other people. Start a new conversation if that matters.

## Staying inside the model's memory

A model can only take in so much text at once, its *context window*. Long meetings and long chats can go over that. The app uses at most 256,000 tokens, or less for smaller models, and makes room when it runs out.

```mermaid
flowchart TD
    full{"Too much text?"} -->|"no"| send["Send"]
    full -->|"yes"| a["Drop the results of older tool calls"]
    a --> b["Fold older rounds into a short note"]
    b --> c["Summarize the older conversation"]
    c --> d["Last resort: cut the newest results"]
    d --> send
```

Summaries of a chat are saved with it, so the next question doesn't pay for them again. A line in the chat shows where the summary begins. You still see all messages. Only the model gets the short version.

The app starts with an estimate of how many tokens a text takes and corrects it with the real count in each reply. If a model still says the text is too long, the app shrinks its limit and tries again.

## Analyzing a recording

The app sends the numbered transcript once and asks for a JSON object with a title, summary, key points, chapters, topics, action items and suggested questions. If the reply isn't valid JSON, it asks the model to repair it, once. Sentence numbers that don't exist are removed.

The request includes the day you added the recording. That's how "next Monday" becomes a date.

If the transcript is too long for the model, the app condenses it first:

```mermaid
flowchart TD
    t["Long transcript"] --> s1["Minutes 0 to 10"]
    t --> s2["Minutes 10 to 20"]
    t --> s3["..."]
    s1 --> n1["Notes with sentence numbers"]
    s2 --> n2["Notes with sentence numbers"]
    s3 --> n3["Notes with sentence numbers"]
    n1 --> an["Analysis"]
    n2 --> an
    n3 --> an
```

The notes keep the sentence numbers, so chapters and topics still point at the right places. If the notes are too long as well, groups of six are condensed again. Notes are saved with a fingerprint of the text they came from. If you edit one sentence and analyze again, only its ten minutes are redone.

## Fixing the transcript

The transcript goes out in batches of up to 80 sentences, four at a time, with three sentences on either side for context. The model returns only the sentences it changed. Each batch is saved as it arrives, so if you stop halfway you keep what's done. The speech model's own text is stored next to the correction, which is how undo works. If you edited a sentence in the meantime, your edit stays.

## Images and voice messages

With a local agent, an image goes to the agent if it says it accepts images; otherwise it is replaced by a line saying an image was attached, and nothing is sent to OpenRouter. If another model already described the image earlier in the conversation, the agent gets that saved description. Voice messages go as sound only to agents that accept audio, and are otherwise transcribed here as below.

```mermaid
flowchart TD
    f["Attached file"] --> q{"Can the model<br/>take this kind?"}
    q -->|"yes"| d["Send the file"]
    q -->|"no, an image"| i["A small OpenAI model describes it"]
    q -->|"no, a voice message"| v["Your speech model transcribes it,<br/>on this computer"]
    i --> t["Send the text"]
    v --> t
```

The text is saved with the message, so this happens once. Voice messages over five minutes are transcribed here even if the model accepts audio, as long as a speech model is installed.

## Testing without a key

Set `WWTA_OPENROUTER_BASE` to the address of a server that speaks OpenRouter's protocol. The agent's tests do this with a small scripted server, so `cargo test -p wwta-core` covers the loop without a network connection. Local agents have a scripted fake agent for the same purpose (`wwta fake-acp-agent`, and `WWTA_ACP_AGENT` in debug builds); see the [local agents reference](Local-agents-reference.md#testing).

## Where it is in the code

| File | What it does |
|---|---|
| [`agent/mod.rs`](../../crates/wwta-core/src/agent/mod.rs) | The loop, making room, the instructions given to the model |
| [`agent/tools.rs`](../../crates/wwta-core/src/agent/tools.rs) | The tools |
| [`llm.rs`](../../crates/wwta-core/src/llm.rs) | Talking to OpenRouter, prompts, reading the replies |
| [`context.rs`](../../crates/wwta-core/src/context.rs) | Estimating tokens, splitting long transcripts |
| [`acp/`](../../crates/wwta-core/src/acp) | The local agent client, the tool bridge and the agent's turn loop |
| [`ai.rs`](../../src-tauri/src/ai.rs) | Ties it to the library and the interface |

## Every detail

The developer reference goes deeper: [AI and agent](AI-and-agent-reference.md).
