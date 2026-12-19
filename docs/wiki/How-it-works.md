# How it works

This page gives you the whole app in one read. Each section links to a page with the details.

## In short

You give the app a recording. It turns the sound into a list of sentences, each with a start and end time, and saves that list in a small database on your computer. Almost everything else in the app is a way of using that list. The player highlights the sentence at the current time. Search looks through the text. Notes point at a time. An AI answer cites sentence numbers, and the app turns those back into times you can click.

If you remember one thing, make it the timed sentence. The code calls it a *segment*.

## The life of a recording

```mermaid
flowchart TD
    file["Your file"] --> decode["1. Decode<br/>any format to plain sound"]
    decode --> vad["2. Find the speech<br/>skip silence"]
    vad --> asr["3. Recognize<br/>sound to words with times"]
    asr --> split["4. Split into sentences"]
    split --> db[("Library<br/>on your disk")]
    db --> spk["5. Detect speakers<br/>optional, on your computer"]
    spk --> db
    db --> use["Read, play, search,<br/>take notes, export"]
    db -.-> ai["6. AI features<br/>optional, over the network"]
    ai -.-> db
```

1. **Decode.** An MP3, a video and an Adobe Connect archive all become the same thing, a long list of loudness values, 16,000 per second. [Audio decoding](How-audio-decoding-works.md)
2. **Find the speech.** A tiny model marks where people talk, so the big model doesn't waste time on silence.
3. **Recognize.** The speech model you installed listens to short windows of about 10 to 20 seconds and writes down the words. [Transcription](How-transcription-works.md)
4. **Split.** Long stretches are cut at sentence ends and pauses, which makes them easy to read and click.
5. **Detect speakers.** Another small model turns each voice into a list of numbers. Similar numbers mean the same person. [Speaker detection](How-speaker-detection-works.md)
6. **AI features.** If you added a key, a language model can summarize the text, correct it or answer questions about it. [AI features](How-the-AI-features-work.md)

Steps 1 to 5 never use the network.

## The parts

The app has two halves. The interface is a web page, written in TypeScript with React. The engine is a program written in Rust. [Tauri](https://tauri.app) puts them in one window and carries messages between them.

```mermaid
flowchart TB
    subgraph app["The desktop app"]
        ui["Interface<br/>src/"]
        shell["App shell<br/>src-tauri/"]
        core["Core library<br/>crates/wwta-core"]
        upd["Updater<br/>crates/wwta-update"]
        ui <-->|"commands and events"| shell
        shell --> core
        shell --> upd
    end
    cli["Command-line tool<br/>crates/wwta-cli"] --> core
    core --> sherpa["sherpa-onnx<br/>CPU models"]
    core --> whisper["whisper.cpp<br/>Whisper models, GPU or CPU"]
    core --> sqlite[("SQLite")]
    core -.-> openrouter["OpenRouter"]
    core -.-> localagent["Or a local coding agent<br/>(Claude Code, Codex, …)"]
```

| Part | Job | Read more |
|---|---|---|
| `crates/wwta-core` | All the real work: decoding, recognition, speakers, search, AI requests, exports, the database. It knows nothing about windows or buttons, so it can be tested alone. | Most pages here |
| `src-tauri` | Connects the core to the interface. Runs the job queue, plays the role of a server for the web page, handles updates. | [The app shell](How-the-app-shell-works.md) |
| `src` | Everything you see. | [The app shell](How-the-app-shell-works.md#the-interface) |
| `crates/wwta-update` | Building and applying small, signed updates. | [Updates](How-updates-work.md) |
| `crates/wwta-cli` | The same engine without a window. The build server uses it to check that transcription works on every platform. | [Building and releasing](Building-and-releasing.md#the-command-line-tool) |

## Ideas that shape the code

**Time is the anchor.** Notes, speakers and slides are stored with times, not sentence numbers. A new transcript renumbers all the sentences, but 12:34 is still 12:34. That's why notes survive a re-transcription. Summaries and chapters do use sentence numbers, so they are deleted with the old transcript.

**Expensive results are kept.** The decoded sound, the voice numbers and the notes made from long transcripts are all saved. Changing the number of speakers from three to four takes an instant because nobody has to listen again.

**One heavy job at a time.** Speech recognition uses all of the CPU or GPU. Running two at once would make both slower, so recordings wait in a queue.

**The model looks things up.** The AI doesn't get your library pasted into a prompt. It gets a few tools, such as search and read, and fetches what it needs.

**Don't trust generated pages.** The interactive docs are code written by an AI. They run in a locked frame that can't reach the network or the rest of the app.

## Words used in these pages

| Word | Meaning |
|---|---|
| Segment | One sentence or so of transcript, with a start and end time |
| PCM | Plain sound: a list of loudness values |
| Sample | One of those values. The app uses 16,000 per second |
| VAD | Voice activity detection, which finds the parts where someone talks |
| Embedding | A list of numbers that describes a voice or the meaning of a text. Similar things get similar numbers |
| Token | The unit language models count in. An English word is a bit more than one |
| Context window | How many tokens a language model can take in at once |
| Real time | 10× real time means an hour of audio takes six minutes |

## Every detail

The developer reference goes deeper: [Architecture](Architecture-reference.md).
