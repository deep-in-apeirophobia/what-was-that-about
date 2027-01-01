# Adobe Connect recordings

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How audio decoding works](How-audio-decoding-works.md).

Adobe Connect is a web meeting platform. It stores its recordings as a bundle of Flash video
(FLV) streams, one per participant stream, plus XML that says when each stream began. Neither
Symphonia nor a web view can play these, so the app has its own small FLV demuxer and codec
glue. It decodes every voice stream and mixes them onto one timeline, so transcript timestamps
follow the meeting clock. This page explains the archive format, the link download, FLV
parsing, codec decoding, the mix, and how screen shares are placed for slide detection.

## The big picture

```mermaid
flowchart TD
    L["Recording link"] -->|"import_link"| DL["adobe_connect::download<br/>source.zip"]
    Z["Source ZIP"] -->|"import_files"| DZ["decode_zip"]
    F["Extracted folder"] -->|"import_files"| DD["decode_dir"]
    FLV["Single .flv / .f4a"] -->|"import_files"| DF["flv::decode_file"]
    DL --> DZ
    DZ --> X["mainstream.xml:<br/>stream_starts"]
    DD --> X
    DZ --> T["each voice stream:<br/>FLV tags or MP3"]
    DD --> T
    T --> C["codec decode to 16 kHz mono<br/>(Speex, Nellymoser, AAC, MP3, PCM)"]
    C --> M["mix: place by start time,<br/>sum, limit peak"]
    X --> M
    M --> P["pcm16k.wav<br/>(also used for playback)"]
    DF --> P
    P --> TR["normal transcription pipeline"]
```

Walk-through:

- There are three ways in: a link, a ZIP, or an extracted folder. A single FLV file also works.
  All of them end in `audio::decode_to_16k_mono`
  ([`audio.rs`](../../crates/wwta-core/src/audio.rs)), which sends ZIPs, folders and FLVs here
  instead of to Symphonia.
- `mainstream.xml` gives each stream's start time on the meeting clock.
- Each voice stream is decoded to 16 kHz mono on its own. Then the streams are mixed onto one
  timeline.
- The mixed audio is written to the recording's `pcm16k.wav` cache. From there the normal
  [transcription pipeline](Transcription-pipeline-reference.md) runs. The player also plays this decoded
  mix, because a web view can't play FLV.

A newer Connect server can also export an MP4. That imports like any other video and does not
use this code.

## The source archive

Connect's downloadable "source" archive is at
`<recording-url>/output/<name>.zip?download=zip`. Code in
[`adobe_connect.rs`](../../crates/wwta-core/src/adobe_connect.rs) expects:

| Entry | What it is | Used for |
|---|---|---|
| `cameraVoip_*.flv` | Voice (Speex or Nellymoser), sometimes with webcam video | Audio |
| `*.mp3` | Phone bridge audio | Audio |
| `screenshare_*.flv` | Screen sharing video | Ignored for audio. [Slide detection](Slides-and-exports-reference.md) uses it |
| `mainstream.xml` | Meeting events, including when each stream was added | Start times |
| Other files | Other XML metadata | Ignored |

**Detecting a Connect input:**

- `is_connect_zip` accepts a ZIP that contains `mainstream.xml` or a `cameraVoip*.flv` (at any
  depth). Any other ZIP is rejected with "ZIP files are only supported for Adobe Connect
  recordings".
- `is_connect_dir` accepts a folder with `mainstream.xml` or a `cameraVoip*.flv` at its top
  level.

**Voice candidates** (`is_voice_candidate`) are all `.flv` files whose names don't start with
`screenshare`, plus all `.mp3` files.

### Stream start times

`stream_starts(xml)` reads `mainstream.xml` with `quick-xml`. It looks for `<Message time="…">`
elements whose `<Method>` is `playEvent` and that contain a `<String>streamAdded</String>`. The
stream name, for example `/cameraVoip_1_11`, comes from `<streamName>`. The leading slash is
removed, so the name matches the file's stem. The result maps each stem to its **earliest**
`streamAdded` time in milliseconds. If the XML can't be parsed, the starts found so far are
kept, and a warning is logged.

## Importing from a link

```mermaid
sequenceDiagram
    participant UI
    participant Cmd as import_link
    participant AC as adobe_connect::download
    participant S as Connect server
    participant W as prepare_and_queue
    UI->>Cmd: import_link(url)
    Cmd->>Cmd: parse_link: origin, id, session
    Cmd-->>UI: Recording (status transcribing)
    loop candidate URLs: id.zip, then download.zip
        AC->>S: GET /id/output/name?download=zip and session<br/>Cookie BREEZESESSION
        alt HTML page or HTTP error
            S-->>AC: login page or error
            AC->>AC: remember the error, try the next URL
        else archive
            S-->>AC: ZIP bytes into source.zip.part
            AC-->>UI: transcription://progress (decoding, MB so far)
            AC->>AC: is_connect_zip? then rename to source.zip
        end
    end
    AC->>W: decode the archive, then queue transcription
```

Steps (`import_link` in [`commands.rs`](../../src-tauri/src/commands.rs) and `download` in
[`adobe_connect.rs`](../../crates/wwta-core/src/adobe_connect.rs)):

1. **Parse the link.** `parse_link` accepts only `http` and `https`. It takes the first path
   segment as the recording id, and the optional `session` query parameter. The session is
   present when the user copied the link from a logged-in browser.
2. **Create the recording right away.** Its title is the recording id and its source is
   `library/<id>/source.zip`. The import command returns at once, and the download runs in the
   background.
3. **Try two URLs.** These are `<origin>/<id>/output/<id>.zip?download=zip` and
   `<origin>/<id>/output/download.zip?download=zip`, each with `&session=…` when known. The code
   says Connect accepts any file name under `/output/`. With a session, the request also sends
   the cookie `BREEZESESSION=<session>`.
4. **Reject login pages.** A non-success status, or a `text/html` response (usually a login
   page), is an error for that URL, and the next URL is tried.
5. **Check the result.** The body goes to `source.zip.part`. It is renamed only if
   `is_connect_zip` accepts it. Otherwise it is deleted.
6. **Report progress.** The UI gets `transcription://progress` events in the `decoding` stage,
   with "Downloading from Adobe Connect… N MB", at most every 250 ms.
7. **Explain failures.** When every URL fails, the error message tells the user to open the
   recording in a browser and copy the link with `?session=…`, or to download the ZIP
   themselves.

On success, `prepare_and_queue` decodes the archive and queues the transcription, as for any
other import.

**Imported ZIPs and folders** follow the normal `import_files` path. Because they are
"containers" (`is_container`: a `.zip`, `.flv` or `.f4a` file, or a Connect folder), the
recording's `audio_path` points at the decoded `pcm16k.wav`. The original archive is **not**
copied into the library, even when "copy into library" is on. The recording keeps its original
path as `source_path`, and the decoder reads from there.

## FLV parsing

[`flv.rs`](../../crates/wwta-core/src/flv.rs) is a minimal FLV demuxer. `read_audio_tags`
reads from any `Read`, including a ZIP entry that is never unpacked to disk:

1. It checks the `FLV` signature and skips the rest of the header and `PreviousTagSize0`.
2. For each tag, it reads the 11-byte tag header. The timestamp is 24 bits plus an 8-bit
   extension byte.
3. **Non-audio tags** (video, script data) are skipped by streaming them into a sink. They are
   never held in memory, which matters because webcam and screen-share FLVs can be hundreds of
   MB.
4. For **audio tags** (type 8), the first payload byte gives the codec (`SoundFormat`), the
   nominal rate (5.5, 11, 22 or 44 kHz), the bit depth and the channel count. For AAC, the next
   byte says whether the tag is the `AudioSpecificConfig` header or a frame.
5. A truncated final tag ends the stream without an error. Partial recordings still decode.

## Codec decoding

`decode_tags_to_16k` picks the codec of the **first non-header audio tag** and decodes all
tags of that codec. It places each decoded piece on a 16 kHz timeline (`Timeline`) at its tag
timestamp, measured from the first tag. **Gaps of more than 120 ms**, such as a muted microphone
or dropped packets, are filled with silence, so later speech is not shifted earlier. Smaller
jitter is ignored.

```mermaid
flowchart TD
    A["first audio tag's SoundFormat"] --> S{"codec"}
    S -->|"Speex (11)"| SP["oxideav-speex, wideband 16 kHz,<br/>one packet per tag"]
    S -->|"Nellymoser (4, 5, 6)"| NM["nellymoser-rs per contiguous run,<br/>drop the first 256 samples, resample"]
    S -->|"AAC (10)"| AAC["Symphonia AAC decoder<br/>configured from AudioSpecificConfig"]
    S -->|"MP3 (2, 14)"| MP3["concatenate frames,<br/>decode as one MP3 with Symphonia"]
    S -->|"PCM (0, 3)"| PCM["8 or 16 bit, downmix, resample"]
    S -->|"other"| ERR["error: unsupported FLV audio codec"]
    SP --> TL["Timeline: place at tag time,<br/>silence for gaps over 120 ms"]
    NM --> TL
    AAC --> TL
    MP3 --> TL
    PCM --> TL
```

Notes per codec:

- **Speex.** The code assumes Flash always encodes Speex as wideband, 16 kHz, mono, so no
  resampling is needed. Packets that fail to decode are skipped. Decoding uses
  [oxideav-speex](https://github.com/OxideAV/oxideav-speex) (MIT).
- **Nellymoser.** This codec overlaps blocks, so one decoder runs over each *contiguous run* of
  tags. A new run starts when a tag arrives more than 200 ms after the audio decoded so far
  ends, or when its timestamp goes backwards. Each new decoder first produces one empty
  256-sample frame, which is dropped. The rate is 16 kHz or 8 kHz for the fixed-rate variants,
  and the tag's rate otherwise. Decoding uses Ruffle's
  [nellymoser-rs](https://github.com/ruffle-rs/nellymoser) (MIT).
- **AAC.** The sample rate is read from the `AudioSpecificConfig` frequency index, and the
  config is passed to Symphonia's AAC decoder as extra data. Bad frames are skipped.
- **MP3.** MP3 tags carry whole frames, so all of them are joined and decoded as one stream
  placed at time 0.
- **PCM.** 8-bit unsigned or 16-bit little-endian samples, downmixed to mono and resampled.

All codecs end at 16 kHz mono through the same Kaiser-windowed sinc resampler the rest of the app
uses. AAC and PCM tags that follow each other share one resampler (`Timeline::push`): rounding
every tag up to a whole sample would make 44.1 kHz audio drift by 14 s in 3 hours. A stream with no audio tags returns `None`. A standalone
FLV without audio is reported as "this FLV file has no audio".

MP3 files from phone bridges are not FLV. They are decoded with
`audio::decode_bytes_to_16k_mono`, which runs Symphonia on the bytes in memory.

## Mixing the streams

`decode_zip` and `decode_dir` decode each voice candidate into a `Track { name, pcm, start_ms }`.
`start_ms` is looked up by the file's stem in `stream_starts`. A stream that fails to decode is
logged and skipped, so one broken stream doesn't lose the meeting. Progress is reported per
stream: by stream size in a ZIP, and by stream count in a folder.

`mix(tracks)` then:

1. **Drops silent tracks.** A track counts as silent when no sample exceeds 1e-4 in absolute
   value (a muted microphone). Silent tracks also don't decide where the timeline starts. If no
   track is left, the import fails with "this Adobe Connect recording has no voice audio".
2. **Sorts** the tracks by start time. Tracks without a known start are ordered by the numbers
   in their names (`natural_key`), so `cameraVoip_2_10` comes after `cameraVoip_2_9`.
3. **Sets time zero** to the earliest known start among the audible tracks.
4. **Places** each track at `(start_ms − zero)` converted to samples. A track without a start is
   placed right after the end of everything placed so far.
5. **Sums** overlapping tracks sample by sample.
6. **Limits the peak.** If the loudest sample is above 0.99, the whole mix is scaled so the
   peak becomes 0.98. This prevents clipping when people talk over each other.

As a result, a transcript timestamp is the time since the first audible voice stream started.
That puts speech at the same moment as in the meeting.

## Screen shares and slides

Screen shares are ignored for audio, but slide detection uses them.
`adobe_connect::screen_shares(path, scratch)` returns each `screenshare_*.flv` with an `offset`
in seconds on the recording's timeline. Streams inside a ZIP are first extracted to a scratch
folder, because ffmpeg needs a file.

The offset must line up with the audio mix, so `audio_origin` repeats `mix`'s choice of time
zero. It tries voice streams in start order, decoding each until one is audible (usually just
the first). It falls back to the earliest voice start when none decodes. A share's offset is
its start minus that origin. The offset is negative when sharing began before anyone's audio,
and 0 when the share's start is unknown. See [Slides and exports](Slides-and-exports-reference.md) for
the rest of the slide pipeline.

## The command-line tool

`wwta decode meeting.zip meeting.wav` in [`crates/wwta-cli`](../../crates/wwta-cli) runs the
same decoder headlessly. It is useful for testing a problem archive without the app.

## Where to look in the code

| File | What's there |
|---|---|
| [`crates/wwta-core/src/adobe_connect.rs`](../../crates/wwta-core/src/adobe_connect.rs) | Archive detection, `stream_starts`, `decode_zip`, `decode_dir`, `mix`, `screen_shares`, `parse_link`, `zip_urls`, `download` |
| [`crates/wwta-core/src/flv.rs`](../../crates/wwta-core/src/flv.rs) | FLV demuxer (`read_audio_tags`), `Timeline`, Speex, Nellymoser, AAC, MP3 and PCM decoding |
| [`crates/wwta-core/src/audio.rs`](../../crates/wwta-core/src/audio.rs) | `decode_to_16k_mono` dispatch, `decode_bytes_to_16k_mono`, the resampler |
| [`src-tauri/src/commands.rs`](../../src-tauri/src/commands.rs) | `import_link`, `import_files`, `is_container`, `prepare_and_queue` |
| [`src-tauri/src/worker.rs`](../../src-tauri/src/worker.rs) | `prepare_audio`: decodes from `source_path` when the audio path is the not-yet-written cache |
| [`crates/wwta-core/src/slides/mod.rs`](../../crates/wwta-core/src/slides/mod.rs) | Uses `screen_shares` for slide detection |
| [`crates/wwta-cli`](../../crates/wwta-cli) | `wwta decode` |

## See also

- [Importing](Importing-recordings.md): the three ways to bring in a Connect meeting, from the user's side
- [Transcription pipeline](Transcription-pipeline-reference.md): what happens after the mix is cached
- [Slides and exports](Slides-and-exports-reference.md): how screen-share streams become slides
- [Architecture](Architecture-reference.md): where imports and the worker fit in the app
