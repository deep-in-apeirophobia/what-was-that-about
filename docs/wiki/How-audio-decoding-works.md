# How audio decoding works

## In short

Speech models are picky. They want one channel of sound at 16,000 samples per second and nothing else. Your files come as MP3, AAC, stereo, 48,000 samples per second, or inside a video. Decoding unpacks all of that into the one format the models accept.

It happens once per recording. The result is saved, so transcribing again with another model starts right away.

```mermaid
flowchart TD
    file["File"] --> kind{"What is it?"}
    kind -->|"audio or video"| sym["Symphonia unpacks the file"]
    kind -->|"FLV"| flv["FLV reader"]
    kind -->|"Adobe Connect ZIP or folder"| con["Connect reader"]
    sym -->|"Opus"| opus["Opus decoder"]
    sym -->|"MP3, AAC, Vorbis, FLAC…"| dec["Symphonia decoder"]
    sym -->|"can't read it"| web["The web view decodes it"]
    opus --> mono["Mix channels to mono"]
    dec --> mono
    mono --> rs["Resample to 16 kHz"]
    rs --> pcm["pcm16k.wav"]
    flv --> pcm
    con --> pcm
    web --> pcm
    pcm --> peaks["peaks.u8<br/>the waveform"]
    pcm --> asr["Transcription"]
```

## Step by step

1. **Unpack.** [Symphonia](https://github.com/pdeljanov/Symphonia), a decoder written in Rust, reads the file packet by packet and decodes it. Opus packets go to a separate decoder (see [Opus](#opus) below). A damaged packet is skipped. If the file breaks off in the middle, the app keeps what came before.
2. **Mix.** The channels are averaged into one.
3. **Resample.** Going from 48,000 to 16,000 samples per second isn't just keeping every third value, because high tones would turn into false low ones. A windowed sinc filter removes them first.
4. **Save.** The sound is written as a 16-bit WAV file. An hour takes about 115 MB.
5. **Draw.** For the waveform, the app stores the loudest value of every 20 milliseconds, which is 50 bytes per second of audio.

Two files can decode at the same time, so importing ten at once doesn't freeze the computer.

## Opus

Opus is the sound inside BigBlueButton recordings, most `.webm` files, many `.ogg` files and every `.opus` file. Symphonia unpacks these files but has no Opus decoder, so the app hands the packets to [oxideav-opus](https://crates.io/crates/oxideav-opus), a decoder written in Rust.

- **One packet at a time.** Each packet becomes 20 milliseconds or so of sound, which is mixed to mono and resampled right away. Memory stays flat however long the lecture is: an hour of Opus takes about the same memory as an hour of MP3.
- **Only the sound.** A webcam or screen video track in the same file is skipped.
- **The start.** Every Opus stream begins with a few milliseconds the encoder needs to warm up (the *pre-skip*). They are dropped, so the transcript lines up with what you hear.
- **Timestamps.** Every packet says when it plays. If the sound starts after the video, or the stream has a hole (a muted microphone, lost packets), the app puts silence there. Speech after a hole stays at its time instead of moving forward.
- **Damaged packets** become silence of the same length.

## When the decoder can't read a file

The recording gets the status `needsDecode`. The interface then tries the web view's own audio decoder, which supports whatever the operating system does, and sends the samples back to the engine. From there everything is the same. This is for rare formats such as WMA, AMR or 3GP. The web view loads the whole file at once, so a very long recording in one of these formats may fail. Convert it to MP3 or M4A first.

## Adobe Connect

A Connect archive has one Flash video file per microphone, and a diary of the meeting called `mainstream.xml`.

```mermaid
flowchart LR
    zip["Archive"] --> xml["mainstream.xml<br/>when each stream began"]
    zip --> a["cameraVoip_1.flv"]
    zip --> b["cameraVoip_2.flv"]
    a --> mix["Place each voice at its<br/>start time and add them up"]
    b --> mix
    xml --> mix
    mix --> out["One recording"]
```

The app decodes each voice stream, which may be Speex, Nellymoser, AAC or MP3. It reads from the diary when each stream began, places it there and adds them all together. Microphones that were silent the whole time are left out. If a stream has no known start, it goes after the previous one.

Inside a stream, each packet carries its own time. The app uses it, so a gap from a muted microphone stays a gap and doesn't push later speech forward.

## Where it is in the code

| File | What it does |
|---|---|
| [`audio.rs`](../../crates/wwta-core/src/audio.rs) | Decoding, resampling, the waveform, WAV files |
| [`opus.rs`](../../crates/wwta-core/src/opus.rs) | Opus: pre-skip, timestamps, gaps |
| [`flv.rs`](../../crates/wwta-core/src/flv.rs) | Flash video streams |
| [`adobe_connect.rs`](../../crates/wwta-core/src/adobe_connect.rs) | Connect archives and links |
| [`src/lib/audio.ts`](../../src/lib/audio.ts) | Decoding in the web view |

## Every detail

The developer reference goes deeper: [Transcription pipeline](Transcription-pipeline-reference.md) and [Adobe Connect](Adobe-Connect-reference.md).
