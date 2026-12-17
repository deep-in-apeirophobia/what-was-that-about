# How interactive docs work

## In short

A doc is a small web page with its own code, written by an AI model. The app has to solve two problems: getting a good page out of a long recording, and running code it has no reason to trust. It solves the first by letting the model write step by step, and the second by running the page in a locked frame.

## Writing a doc

Long recordings don't fit in one prompt, and models write poor pages when they have to do everything in one go. So the model works like a person writing a report. It makes an outline, reads a part, writes that part, and goes on.

```mermaid
flowchart TD
    g["Load the guide for this kind of doc"] --> o["Read the overview"]
    o --> w["write_draft<br/>a working page without content"]
    w --> r["Read the next part of the transcript"]
    r --> e["edit_draft<br/>add what was found"]
    e --> m{"Anything unread?"}
    m -->|"yes"| r
    m -->|"no"| f["finish_doc"]
    f --> c{"Checks pass?"}
    c -->|"no"| x["Fix it"]
    x --> f
    c -->|"yes"| s[("Saved")]
```

- **Guides.** Each kind of doc has a short design guide written for the model, in [`agent/skills`](../../crates/wwta-core/src/agent/skills). To add a kind, add a file there and list it in `skills.rs`. To offer it as a button too, add it to `TEMPLATES` in `DocsTab.tsx`.
- **The draft is the memory.** Parts of the transcript that were read a while ago are removed from the model's context. Whatever it wanted to keep is in the draft by then.
- **Coverage.** After each read, the app tells the model which parts are still unread.
- **Checks.** The page must be complete and under 200 KB. The app also warns about things that won't work in the frame, such as loading a script from the web, and about unbalanced brackets in the code.
- **Reminders.** If the model stops too early, the app sends it back to work, at most twice.

When you ask for a change, the model opens the existing page as its draft and edits it.

## Running a doc safely

```mermaid
flowchart TD
    subgraph frame["Locked frame"]
        doc["AI-written page"] <--> bridge["window.WWTA"]
    end
    bridge <-->|"jump, play, pause<br/>and the current time"| player["The app's player"]
    doc -.-x|"blocked"| net["Internet"]
    doc -.-x|"blocked"| rest["Library, settings, files"]
```

Assume the page is hostile. Maybe someone in the recording said something that tricked the model. Three layers limit what the page can do:

1. **Its own origin.** The page is loaded from `wwta-doc://`, not from the app's address, in a frame with `sandbox="allow-scripts"`. The browser then treats it as a stranger. It can't read the app's page, storage or commands.
2. **No network.** A Content Security Policy forbids every connection. Images and fonts must be part of the page. Even if the page reads the transcript, it has nowhere to send it.
3. **A narrow bridge.** The page can ask for four things: jump to a time, play, pause, and close the doc with <kbd>Esc</kbd>. The app checks who sent the message, its type and its values, and ignores everything else.

The page also can't use the microphone, although the app itself can.

## What a page can use

```js
WWTA.recording   // id, title, length
WWTA.segments    // every sentence with its times
WWTA.analysis    // the summary, chapters, topics and action items, or null
WWTA.notes       // your notes
WWTA.seek(92.5)  // jump there and play
WWTA.onTime((seconds, playing) => { })
```

The transcript is added when you open the page and isn't stored inside it. A doc therefore shows your latest corrections. Sentences that contain text such as `</script>` are escaped, so they can't break out into the page.

## Where it is in the code

| File | What it does |
|---|---|
| [`agent/draft.rs`](../../crates/wwta-core/src/agent/draft.rs) | The draft, its edits and checks |
| [`agent/skills/`](../../crates/wwta-core/src/agent/skills) | The design guides |
| [`docproto.rs`](../../src-tauri/src/docproto.rs) | Serving pages with the policy and the bridge |
| [`docBridge.ts`](../../src/lib/docBridge.ts) | Checking messages from a page |
| [`DocViewer.tsx`](../../src/components/recording/DocViewer.tsx) | The frame |

## Every detail

The developer reference goes deeper: [Docs sandbox](Docs-sandbox-reference.md).
