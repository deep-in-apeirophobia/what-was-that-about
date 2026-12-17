# How speaker detection works

## In short

A small model listens to a piece of speech and describes the voice as a list of numbers. Pieces from the same person get similar lists. The app groups the pieces by similarity, and each group is a speaker. It knows that two groups are different people. It doesn't know who they are until you name them.

```mermaid
flowchart TD
    seg["Transcript sentences"] --> cut["Cut at pauses"]
    cut --> emb["Describe each voice<br/>CAM++ model"]
    emb --> store[("Saved")]
    store --> group["Group similar voices"]
    group --> tidy["Tidy up"]
    tidy --> label["Label each sentence"]
    prof["Saved voices"] --> name["Name known voices"]
    label --> name
    store -.->|"change the number of<br/>speakers, no listening"| group
```

## Step by step

1. **Cut.** A sentence can contain two people, so the app cuts at every pause of 0.2 seconds or more. Pieces shorter than one second are skipped, because they hold too little voice to judge.
2. **Describe.** [CAM++](https://modelscope.cn/models/iic/speech_campplus_sv_en_voxceleb_16k) turns each piece into numbers, an *embedding*. Pieces of six seconds or more are also described in overlapping three-second parts, to notice when the speaker changes without a pause.
3. **Group.** At first every piece is its own group. The app joins the two most similar groups, again and again, until the closest two are too different. The number of groups left is the number of speakers. If you set the number yourself, it stops there instead.
4. **Tidy up.** Groups with very little speech, under 8 seconds or 2% of the total, are usually coughs or music and join the nearest real speaker. A piece shorter than two seconds between two pieces of one other person joins them, unless its voice clearly differs.
5. **Label.** Each sentence gets the speaker who talks for most of it. Sentences that were too short take the speaker around them. Sentences you assigned by hand always win.

Very long recordings can have more pieces than fit in memory for step 3. The app then groups the 6,000 longest and assigns the rest to the nearest group.

## Why changing things is instant

The numbers from step 2 are saved, and everything after that is plain arithmetic. Choosing four speakers instead of three, merging, splitting and naming never run the model again. Because pieces are saved with times, labels also carry over to a new transcript, and only speech that wasn't described before is processed.

## Recognizing people

If you name someone with **Remember this voice** on, the app saves the average of that speaker's numbers as a voice print. It compares it with the unnamed speakers of every recording. A similarity of 0.75 or more on a scale up to 1 gives the speaker that name. A saved voice names at most one speaker per recording.

When the app groups again, it checks which new group shares the most time with each old one, so "Sara" stays Sara.

## Names from the AI

This is the only part that can use the network, and only if you ask for it or run an analysis. The model reads the transcript with labels like "Speaker 2" and looks for hints, such as someone being addressed by name. It returns a name and a reason. The app stores both and marks the name as AI-given. Names you typed, and names from saved voices, are left alone.

## Where it is in the code

| File | What it does |
|---|---|
| [`speakers.rs`](../../crates/wwta-core/src/speakers.rs) | Cutting, grouping, tidying, labels and saved voices, with all the limits as constants at the top |
| [`asr/speaker.rs`](../../crates/wwta-core/src/asr/speaker.rs) | Running the voice model |
| [`worker.rs`](../../src-tauri/src/worker.rs) | `detect_speakers`, which ties it together |

## Every detail

The developer reference goes deeper: [Speakers](Speakers-reference.md).
