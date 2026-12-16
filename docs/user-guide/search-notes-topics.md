# Search, notes and topics

[Wiki home](../README.md) › User guide

Once you have a few transcripts, the hard part is finding the moment you remember: "what was
that about?". This page covers the tools for that: searching every recording at once,
browsing topics, finding related moments, and keeping your own notes on any part of a
recording. Search, related moments and notes work offline; topics and meaning-based search
need the optional AI features.

## Overview

| Tool | Where | Works offline? | Good for |
|---|---|---|---|
| **Search everything** | <kbd>Ctrl</kbd>+<kbd>K</kbd> anywhere | Yes (meaning-based results need AI) | Finding words in any transcript, note, task or title |
| **Find in transcript** | <kbd>Ctrl</kbd>+<kbd>F</kbd> in a recording | Yes | Finding words in the recording you have open |
| **Library filter** | Top of the Library | Yes | Narrowing the list of recordings |
| **Topics** | **Library → Topics** | Needs an AI analysis first | Seeing every moment a subject comes up |
| **Find related moments** | Sentence menu | Yes (better with AI) | "Where else did we talk about this?" |
| **Notes** | In a recording, and **Library → Notes** | Yes | Your own comments, tied to moments |

On a Mac, use <kbd>⌘</kbd> wherever this page says <kbd>Ctrl</kbd>.

## Searching the whole library

![Search palette showing recordings, tasks and matching moments](../images/search.png)

### How do I search?

1. Press <kbd>Ctrl</kbd>+<kbd>K</kbd>, or click **Search everything** at the top of the sidebar.
2. Type a word or a few words. The box says
   *Search transcripts, notes, tasks and recordings…*.
3. Use <kbd>↑</kbd> and <kbd>↓</kbd> to move through the results and <kbd>Enter</kbd> to open
   one. <kbd>Esc</kbd> closes the search.

Choosing a moment opens that recording and plays from that sentence. Choosing a recording opens
it; choosing a task opens it on the [Tasks](tasks.md) page.

### What the results show

Results are grouped:

- **Recordings** whose title matches (before you type, **Jump to** lists your recent ones).
- **Tasks** whose title, details or assignee match.
- **Moments**: matching sentences and notes, grouped by recording, with the matching words
  highlighted.

Most moments are plain text matches. Others carry a small label:

| Label | Meaning |
|---|---|
| **Note** | The words are in one of your notes. |
| **Topic** | The sentence belongs to a topic whose name matches (after an AI analysis). |
| **Similar** | A meaning-based match: the sentence talks about the same thing in different words. Needs semantic search (below). |

### How matching works

- Every word you type must appear in the same sentence, in any order. Parts of words count:
  `transcri` finds "transcript" and "transcription".
- Case doesn't matter.
- Arabic and Persian spelling variants are treated as the same: Arabic and Persian forms of
  *ye* and *kaf*, diacritics (short-vowel marks), the stretching character *tatweel* and the
  zero-width non-joiner (ZWNJ, the "half-space"). Persian and Arabic digits match Western
  digits.

### Meaning-based ("semantic") search

Plain search only finds the words you type. **Semantic search** also finds sentences that mean
the same thing in other words. It uses *embeddings*: a numeric summary of what each passage is
about, made by an AI model through OpenRouter.

1. Add an OpenRouter key in **Settings** (see [AI features](ai-features.md)).
2. Open a recording and choose **⋯ → Enable semantic search**. This takes a few seconds per
   recording. The menu item then reads **Semantic search enabled**.
3. From now on, searches of three or more characters also return **Similar** results from
   that recording.

When semantic search is set up, the text you type in the search box is sent to OpenRouter to
be turned into an embedding. Plain text search never leaves your computer.

## Filtering the Library

At the top of the **Library**, the **Filter by title, tag…** box narrows the list as you type.
It looks at each recording's title, its AI summary line, its topics and its file name. Next to
it you can **sort** (**Newest first**, **Oldest first**, **Title**, **Longest first**) and
switch between **Grid** and **List** layout. The layout is remembered.

## Topics

![Topics page: topic list on the left, every moment for the selected topic on the right](../images/topics.png)

A *topic* (also called a tag) is a subject the AI found while analyzing a recording, together
with the sentences that discuss it. Topics only appear after a recording has been analyzed
with **Analyze with AI** (see [AI features](ai-features.md)).

### Browsing topics across the library

1. Open **Library** and click the **Topics** tab.
2. Topics are listed with how many moments (and, if they span several, how many recordings)
   they cover. Switch between **List** and **Cloud** layout, or type in **Filter topics…**.
3. Click a topic. The right side shows **every moment** where it comes up, grouped by
   recording.
4. Click a moment to open the recording and play from there.

### Following a topic inside one recording

1. Open a recording that has been analyzed, and go to the **Summary** tab of the side panel.
2. Under **Topics**, click a topic chip.
3. The transcript highlights that topic's sentences, and a **Topic** bar appears above it
   showing how many moments there are.
4. Use **Previous moment** and **Next moment** to jump between them; each jump plays the
   sentence. **Clear topic** ends it.

## Related moments

**Find related moments** answers "where else does this come up?", in this recording and in
all your other recordings.

1. Open the sentence menu (right-click a sentence, or hover it and click **⋯**).
2. Choose **Find related moments**.
3. The side panel switches to **Related moments**: the sentence you started from under
   **Related to**, then **Similar moments**. Each result shows its recording ("This recording"
   or the other recording's title) and time.
4. Click a result to play it (opening the other recording if needed). Click **Back to …** to
   return to the tab you were on.

How it finds them:

- **Without semantic search** (offline): it looks for sentences that share the same
  distinctive words as the chosen sentence and its neighbours. Common words are ignored.
- **With semantic search enabled** on the recording: it finds passages with a similar meaning,
  even when the wording differs. If that finds nothing, it falls back to shared words.

The panel offers **Enable semantic search** with an **Enable** button when it would help.

## Notes

![Notes page listing notes from several recordings](../images/notes.png)

Notes are your own comments on a stretch of a recording: a question to follow up, a summary
in your words, a link to a related moment. They are written in
[Markdown](https://commonmark.org/help/) (simple formatting such as `**bold**`, lists and links).

A note is attached to a **time range** in the recording, not to the text. So it stays in the
right place if you edit the transcript or re-transcribe the recording.

### How do I add a note?

Pick whichever is handiest:

- **On a selection:** select text in the transcript with the mouse, or with
  <kbd>Shift</kbd>+<kbd>↓</kbd> on a focused sentence. A bar appears at the bottom saying
  **Selected *N* sentences**; click **Add note** (or press <kbd>N</kbd>). The note covers those
  sentences.
- **On one sentence:** hover it and click the **Add note** button that appears where its time
  was, or choose **Add note** from its menu.
- **On what's playing:** press <kbd>N</kbd>. Without a selection, the note goes on the sentence
  that has focus or is currently playing.
- **From the Notes tab:** in the side panel, click **Add note at *time*** to add one at the
  current playback position. (This also works before a recording is transcribed.)

Then, in the note box:

1. Write the note. The box says *Write a note… Markdown and links work*.
2. Optionally pick a colour: **Yellow**, **Green**, **Blue**, **Purple**, **Red**, or **No
   color**.
3. Press <kbd>Ctrl</kbd>+<kbd>Enter</kbd> to save, or <kbd>Esc</kbd> to cancel.

### Linking to other moments

1. In any recording, open a sentence's menu and choose **Copy link to this moment**. The app
   says **Link copied — paste it into a note**.
2. Paste it into a note in any recording. It appears as a small chip showing the time (and the
   recording's title, when it points to another recording).
3. Clicking the chip jumps to that moment.

Ordinary web links (`https://…`) in notes open in your browser.

### Where notes appear

| Place | What you see |
|---|---|
| **Transcript** | The note right below the sentences it covers. Long notes are shortened; click **Show more**. |
| **Waveform** | A small coloured pin at the note's time. Click it to jump to the note. |
| **Notes tab** (side panel) | All notes on this recording, in order. The ones at the current playback position are marked. |
| **Library → Notes** | Notes from every recording, grouped by recording, with **Filter notes…**. Click a note's time to open the recording there. |
| **Search** (<kbd>Ctrl</kbd>+<kbd>K</kbd>) | Matching notes, labelled **Note**. |
| **Exports** | Optionally included; see [Exporting](exporting.md). |
| **Ask** | The AI can read your notes when answering; see [AI features](ai-features.md). |

### Editing and deleting notes

Use the **Edit note** and **Delete note** buttons on a note. A deleted note can be brought back
with **Undo** in the message that appears.

## Tips

- **Search for a rare word**, not a common one. Two or three distinctive words work better than
  a long phrase, since every word must appear in the same sentence.
- **Use colours** for note types, for example red for "check this", green for "important".
- **Collect references:** put several "Copy link to this moment" links into one note to build
  a list of the places a subject comes up.
- **Analyze once, browse forever:** after an AI analysis, topics stay available offline.

## Troubleshooting

| Problem | What to do |
|---|---|
| "No matches for …" | Check the spelling, try fewer words or part of a word. Every word must be in the same sentence. Enabling semantic search also finds related wording. |
| **Topics** says "No topics yet" | Topics come from an AI analysis. Open a transcribed recording and click **Analyze with AI**. |
| **Enable semantic search** is greyed out | It needs an OpenRouter key and a finished transcript. |
| No **Similar** results | Semantic search is only enabled per recording, and only for queries of three or more characters. |

## See also

- [Transcripts and the player](transcripts-and-player.md)
- [AI features](ai-features.md)
- [Tasks](tasks.md)
- [Exporting](exporting.md)
