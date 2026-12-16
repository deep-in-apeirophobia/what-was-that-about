# AI features

[Wiki home](../README.md) › User guide

What Was That About transcribes on your own computer and needs no internet for that. On top of
the transcript it offers **optional** AI features: a summary with chapters and topics, a list of
things to do, corrections of recognition errors, a chat that answers questions with clickable
citations, small interactive "docs", and meaning-based search. These use
[OpenRouter](https://openrouter.ai), an online service that gives access to many AI models
with one key. This page shows how to set it up, how each feature works, what it costs, and
exactly what leaves your computer.

If you never add a key, none of this is used and nothing is sent.

## At a glance

| Feature | Where you find it | What it gives you |
|---|---|---|
| **Analyze** | **Analyze with AI** button on a recording, or its **Summary** tab | Title, summary, key points, action items, chapters, topics, suggested questions |
| **Fix transcript** | The arrow next to the Analyze button | Corrects misheard words, spelling and punctuation; the original stays and can be restored |
| **Tasks** | **Action items** on the Summary tab, and the **Tasks** page | Assignments, readings and follow-ups with deadlines (see [Tasks](tasks.md)) |
| **Ask** | **Ask AI** tab on a recording, or **Ask** in the sidebar for your whole library | A chat that looks things up in your transcripts and cites the exact moments |
| **Docs** | **Docs** tab on a recording | Interactive pages: mind map, timeline, flashcards, quiz, minutes, glossary, or your own idea |
| **Semantic search** | **Enable semantic search** in a recording's **⋯** menu | Search and "related sections" that match meaning, not just the same words |

## Set up OpenRouter

You need an OpenRouter account and an API key (a long password that lets the app use your
account).

1. Open **Settings** (bottom of the sidebar) and find the **AI features** section.
2. Click **Get a key**. This opens [openrouter.ai/keys](https://openrouter.ai/keys) in your
   browser. Create a key there and copy it.
3. Paste it into **OpenRouter API key** (it starts with `sk-or-v1-…`) and press **Save** or
   <kbd>Enter</kbd>. The key is stored on this computer only.
4. Optional: click **Test** next to the field to check that the key works.
5. Pick a **Language model**. Three cheap, recommended models are shown as quick picks:
   `deepseek/deepseek-v4-flash` (the default), `openai/gpt-6-luna` and
   `anthropic/claude-haiku-5.5`. You can also search the full OpenRouter list or type any model
   id, such as `vendor/model-name`.

If you click **Add API key** on any AI panel, the app opens Settings with the key field ready,
and brings you back where you were once you save it.

![Settings page with the AI features section](../images/settings.png)

### Choosing a model

- **Ask** and **Docs** need a model that supports *tool calling* (the model can ask the app to
  look things up). The model list in Settings only shows models that do.
- Under the selected model, Settings says how it handles attachments in Ask: whether it looks
  at images itself, listens to voice messages itself, or gets a text version instead (see
  [Attachments](#attach-images-and-voice-messages)).
- In the list, an image icon means "accepts images" and a sound icon means "accepts audio".
  Prices are shown per million tokens, for input and output.

### Reasoning effort

Some models can "think" before answering. **Reasoning effort** (Default, Low, Medium, High)
sets how long. Higher is slower and costs more. **Default** leaves it to the model.

You can change both the model and the effort from **Settings** or from the arrow next to the
**Analyze** button. Either way, the choice applies to **every** AI feature, not just one run.

### Other AI settings

| Setting | What it does | Default |
|---|---|---|
| **AI output language** | **Auto** answers in the language of the recording; or choose **English** or **فارسی** (Persian) | Auto |
| **Analyze automatically** | Runs the analysis as soon as a transcription finishes (needs a key) | Off |
| **Add action items to Tasks** | Puts the to-dos an analysis finds straight on your Tasks page | Off |
| **Embedding model** (under **Advanced**) | The model used for semantic search. Changing it means re-indexing | `baai/bge-m3` |

## Analyze a recording

Analyze reads the transcript and produces:

- a **title** (used as the recording's name, unless you renamed it yourself),
- a **summary** and **key points**,
- **action items** (things someone has to do, see [Tasks](tasks.md)),
- **chapters**, each with a start time and a short summary,
- **topics** (tags), each linked to the sentences that discuss it,
- **suggested questions** for the Ask tab.

If speakers were detected but not named, the analysis may also name them from what is said
(for example, when someone introduces themselves).

### How to run it

1. Open a recording whose transcript is ready.
2. Click **Analyze with AI** in the header (or in the empty **Summary** tab).
3. Wait a moment. The button shows "Analyzing…", or "Fixing transcript 3/12" while it first
   corrects the transcript (see below).
4. The results appear on the **Summary** tab of the side panel.

The button's name tells you what it will do:

| Button says | Meaning |
|---|---|
| **Fix transcript & analyze** | First analysis, and the transcript has no AI fixes yet: it corrects the transcript first, then analyzes |
| **Analyze with AI** | The transcript already has AI fixes: it only analyzes |
| **Re-analyze** | An analysis exists; run it again (for example after editing the transcript or changing model) |

Once a recording has a summary, **Re-analyze** moves from the header to the top of the
**Summary** tab.

Turning on **Settings → Analyze automatically** analyzes each new transcription for you. That
automatic run analyzes only; it does not run the transcript fix first.

![Summary tab with summary, action items, chapters and topics](../images/overview.png)

### The Summary tab

- **Summary**: the title and a short summary.
- **Action items**: see [Tasks](tasks.md). Each has a time you can click to hear where it was
  said, and an **Add** button to put it on your task list.
- **Key points**: a bullet list.
- **Chapters**: click a chapter to jump there and start playing. The current chapter is
  highlighted while you listen.
- **Topics**: chips with how many sentences mention each topic. Click one to highlight where
  it comes up in the transcript; click again to clear.
- At the bottom: which model made the analysis and when.

### Long recordings

The app sizes every request to what the chosen model can read at once (its *context window*,
capped at about 256,000 tokens; a *token* is a short piece of a word). If a transcript is too
long for that, it is first condensed section by section into notes that keep the sentence
numbers, so links back into the recording still work. These notes are saved per recording and
only redone for sections you edited.

## Fix the transcript

Speech recognition makes mistakes: misheard words, missing half-spaces in Persian, spelling,
punctuation. **Fix transcript** asks the model to correct those while keeping the way people
actually spoke.

### How to run it

- The first time you analyze, the main button does it for you (**Fix transcript & analyze**).
- To run only the fix, open the arrow next to the Analyze button and choose **Fix transcript
  only** (or **Fix transcript**, or **Fix transcript again** if it was fixed before).
- To analyze without fixing, choose **Analyze without fixing** from the same menu.

While it runs, the transcript toolbar shows "Fixing 3/12". The **×** next to it stops the fix
and keeps the corrections made so far. The fix works in batches, and each batch is saved as it
finishes.

### See and undo the corrections

The original recognized text is never thrown away.

- The transcript header shows how many sentences were fixed ("· 5 fixed").
- **Highlight AI fixes** (the highlighter button in the transcript toolbar) marks every changed
  word. Hover a marked word to see what speech recognition heard ("Speech recognition heard…",
  "Added by the AI fix" or "Removed by the AI fix").
- To undo one sentence, open its menu (right-click, the **⋯** button, or
  <kbd>Shift</kbd>+<kbd>F10</kbd>) and choose **Undo the AI fix**.
- To undo all of them, open the recording's **⋯** menu (top right) and choose **Restore
  original transcript…**. This also undoes edits you made to a fixed sentence afterwards.

Search, AI answers and exports use the corrected text. JSON exports also include the
recognized text.

## Ask questions

Ask is a chat about your recordings. The model does not get every transcript pasted in.
Instead it *looks things up*: it can list your recordings, search transcripts and notes, read a
recording's overview, its whole transcript or a range of sentences, your notes, and earlier
docs. While it works, the chat shows what it is reading.

There are two places to ask:

| Where | Scope | Placeholder |
|---|---|---|
| **Ask AI** tab in a recording's side panel | That one recording | "Ask about this recording…" |
| **Ask** in the sidebar (page title **Ask your library**) | All transcribed recordings | "Ask across all your recordings…" |

![Ask tab with an answer and clickable citations](../images/ask.png)

### How to ask

1. Type your question and press <kbd>Enter</kbd> (or click **Send**). Use
   <kbd>Shift</kbd>+<kbd>Enter</kbd> for a new line.
2. Or click one of the **suggested questions**. In a recording, these come from its analysis.
   Once a conversation has started they fold away under **Suggested questions**.
3. Click **Stop generating** to stop an answer early.

### Citations

Answers point to the sentences they are based on. In a recording's Ask tab a citation shows
the time it points to (for example `1:25`); click it to hear that moment. In **Ask your
library**, a citation also shows the recording's title, and clicking it opens that recording at
that moment.

![Ask your library: an answer whose citations name the recording and the moment](../images/asklib.png)

### Conversations

You can keep as many separate conversations as you like, for each recording and for the
library. The bar above the chat lets you:

- **Switch conversation**: pick an earlier one from the list.
- **New conversation** (the **+** button).
- **Conversation actions** (**⋯**): **Rename…** or **Delete conversation**.

When a conversation gets long, older messages are summarized for the model and the summary is
sent instead. A divider marks the spot ("Messages above are summarized for the AI"); click
**Show summary** to read what the model sees.

### Limit answers to some speakers

If a recording has detected speakers, a picker above the input lets you answer **only from what
some speakers said** (it reads **All speakers** by default). In **Ask your library**, the same
picker lists your **saved voices** (people you named and chose to remember; see
[Settings and privacy](settings-and-privacy.md#speakers)).

### Attach images and voice messages

You can add up to 8 attachments to a message:

- **Images**: click **Attach images or audio**, drag files onto the chat, or paste. Large
  images, or formats some models don't accept, are shrunk or converted before sending.
- **Voice messages**: click **Record a voice message** (the mic). While recording, a bar shows
  the time and level; click **✓ Attach recording** or **× Discard recording**. A voice message
  can be up to 20 minutes long. You can also attach an audio file.

What happens next depends on the model:

- If the model accepts images or audio, it gets the files themselves.
- Otherwise, a voice message is **transcribed on your computer** with your installed speech
  model, and an image is **described** by the newest OpenAI Luna model on OpenRouter
  (`openai/gpt-6-luna` if the model list can't be loaded). The chat model then gets that text.

## Create interactive docs

A *doc* is a small, self-contained web page the model writes from the transcript: something you
can click through, not just read. Docs are shown inside the app and can control the player
(for example, clicking a mind-map node plays the moment it is about).

![Docs tab showing a generated interactive doc](../images/docs.png)

### How to create one

1. Open a recording and go to the **Docs** tab.
2. Under **Create an interactive doc**, pick a format:

   | Format | What you get |
   |---|---|
   | **Mind map** | Main topics and how they connect; clicking a node plays where it is discussed |
   | **Timeline** | Chapters and key moments; the current item is highlighted while audio plays |
   | **Flashcards** | Flip cards (question / answer), each with a button to play its source |
   | **Quiz** | About 8 multiple-choice questions with instant feedback, a score and "hear the answer" |
   | **Meeting minutes** | Participants, decisions, open questions, action items with owners and deadlines |
   | **Glossary** | A searchable list of names, terms and jargon with short definitions |

3. Optionally add extra instructions in the text box, or skip the formats and describe your own
   doc (for example "a table of every number mentioned, with what it refers to").
4. If the recording has speakers, you can limit the doc to some of them with the speaker picker.
5. Click **Generate** (or **Generate mind map**, etc.), or press
   <kbd>Ctrl</kbd>/<kbd>⌘</kbd>+<kbd>Enter</kbd>.

A "Generating…" card shows what the model is doing, with a **Stop** button. When it is done, the
doc opens.

The model works like this: it loads a design guide for the kind of doc, saves a skeleton file,
reads the transcript in parts and adds to the file after each part, then checks it.

### View, revise and delete

Your docs are listed under **Your docs** on the Docs tab. Click one to open it full screen.

- A small play/pause control and the current time sit in the doc's header.
- Type a change into **Ask for a change…** (for example "add a dark theme") and click
  **Revise**. The model edits the doc in place.
- **Delete doc** (the bin icon) removes it after you confirm.
- **Close** or <kbd>Esc</kbd> closes the viewer.

### Docs are sandboxed

Docs are written by an AI, so the app treats them as untrusted. Each doc runs in a sandbox on
its own origin with a security policy (a *Content-Security-Policy*) that blocks all network
access. A doc can only read the transcript through a small bridge and ask the player to seek,
play or pause. Creating a doc uses OpenRouter; a saved doc works offline.

## Semantic search

Normal search matches words. **Semantic search** matches meaning, so "budget" can find a
sentence about "how much money we have". It works with *embeddings*: number lists that capture
what a piece of text means, made by an embedding model on OpenRouter (default `baai/bge-m3`).

To turn it on for a recording, do one of these:

- Open the recording's **⋯** menu and choose **Enable semantic search**.
- In a sentence's **Find related moments** panel, click **Enable** on the "Enable semantic
  search" offer.

It takes a few seconds. Afterwards, the menu item reads **Semantic search enabled**. Meaning-based
matches show up in **Search everything** (<kbd>Ctrl</kbd>/<kbd>⌘</kbd>+<kbd>K</kbd>) marked
**Similar**, and in related moments. If you change the embedding model in Settings, you need to
enable semantic search again on each recording.

Without a key, related moments still work offline by matching shared words. See
[Search, notes and topics](search-notes-topics.md).

## What it costs

You pay OpenRouter directly, per token. The app has no fees of its own.

- A one-hour recording is roughly 40,000 tokens of transcript.
- With the cheap default models, analyzing a recording costs about a cent or less.
- The model picker shows each model's price per million tokens (input / output).
- Higher reasoning effort, the transcript fix (which sends the transcript in batches), long
  Ask conversations and docs (which read the transcript in parts) all use more tokens.

## What is sent, and when

Only what a feature needs is sent to OpenRouter, and only when you use that feature:

| Sent | When |
|---|---|
| Transcript text | Analyze, Fix, Ask, Docs, semantic search indexing |
| Your notes | When Ask or Docs looks them up |
| Your chat messages | Ask |
| Images you attach | Ask (or, for models that can't see images, to the image-describing model) |
| Voice messages you attach | Ask, **only** if the chosen model accepts audio; otherwise they are transcribed on your computer |
| Your search text | Search, only for recordings with semantic search enabled (to embed the query) |

**Never sent:** your recordings' audio. Audio is always transcribed on your computer.

Separately, if you leave anonymous usage statistics on, the app records counts such as AI
request latency, token counts and cost, never the content. See
[Settings and privacy](settings-and-privacy.md#privacy).

## Troubleshooting

- **The Analyze button is greyed out.** Add an API key first, and wait until the transcript
  is ready. Hover the button for the reason.
- **"AI analysis failed" or "Couldn't generate the doc".** Check the key with **Test**
  in Settings, check your OpenRouter credit, and try another model.
- **Ask or Docs fails right away with a custom model.** The model probably doesn't support
  tool calling. Pick one from the list in Settings.
- **"Fixing" stopped early.** Batches that failed are skipped; the corrections that worked are
  kept. Run **Fix transcript again** from the Analyze menu.
- **"The transcript changed while indexing."** You edited or fixed the transcript while
  semantic search was being set up. Enable it again.

## See also

- [Tasks](tasks.md): the task list fed by Analyze
- [Search, notes and topics](search-notes-topics.md): library search, topics and related sections
- [Settings and privacy](settings-and-privacy.md): every setting and what is sent where
- [AI and the agent](../technical/ai-and-agent.md): how these features work inside
