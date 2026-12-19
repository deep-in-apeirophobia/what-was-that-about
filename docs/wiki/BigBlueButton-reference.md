# BigBlueButton recordings

[Wiki home](Home.md) › Developer reference. For the user's side, read [Importing recordings](Importing-recordings.md#bigbluebutton-recordings).

BigBlueButton (BBB) is a web meeting platform, often used through Moodle. It publishes a
recording in its "presentation" format as a folder of plain files on the BBB server. The app
downloads the meeting audio from that folder and transcribes it like any other file. The slides
come from BBB's own list of which slide image was shown when, so no slide detection is needed
for them. This page explains the links the app accepts, the files it reads, the download, and how
the slides reach the slide store.

## The big picture

```mermaid
flowchart TD
    L["Link: playback page, file URL<br/>or Moodle play link"] -->|"remote::classify"| K["LinkKind::Bbb"]
    K -->|"import_url → import_bbb"| P["bbb::parse_link<br/>record id + folder URL"]
    P --> F["bbb::find<br/>metadata.xml, first audio file that exists"]
    F -->|"refused or nothing found"| E["error in the dialog,<br/>no recording created"]
    F --> R["new recording<br/>(title = meeting name)"]
    R --> A["bbb::download_audio<br/>library/&lt;id&gt;/source.&lt;ext&gt;"]
    A --> S["bbb::download_slides<br/>shapes.svg + slide images"]
    S --> DB["Db::replace_imported_slides<br/>(origin imported)"]
    DB --> D["bbb::download_deskshare<br/>library/&lt;id&gt;/deskshare.&lt;ext&gt;"]
    D --> Q["prepare_and_queue<br/>decode, then transcribe"]
```

The code is in [`crates/wwta-core/src/bbb.rs`](../../crates/wwta-core/src/bbb.rs) (links,
parsing, downloads) and `import_bbb` in
[`src-tauri/src/remote_import.rs`](../../src-tauri/src/remote_import.rs) (the recording row, the
order of the steps, the slide store).

## Links

`bbb::parse_link` finds the **record id**: 40 hex digits, a dash and a 13-digit millisecond
timestamp, such as `183f0bf3a0982a127bdb8161e0c44eb696b3e75c-1700000000000`. It is lowercased.
The id must stand alone: a longer run of hex digits or digits around it doesn't match.

| Link | Example | Where the id is |
|---|---|---|
| Playback page, 2.3 player | `https://bbb.example.org/playback/presentation/2.3/<id>` | the path |
| Playback page, 2.0 player | `https://bbb.example.org/playback/presentation/2.0/playback.html?meetingId=<id>` | the query (only trusted when the path contains `playback`) |
| A file of the recording | `https://bbb.example.org/presentation/<id>/video/webcams.webm` | the path |
| Moodle play link | `https://moodle.example.edu/mod/bigbluebuttonbn/bbb_view.php?action=play&…&href=<playback URL, URL-encoded>` | the link in `href` |

The recording's folder is `<origin><prefix>/presentation/<id>/`. `<prefix>` is whatever comes
before `/playback/` or `/presentation/` in the path, so a server mounted under a path
(`https://host/bbb/playback/…`) keeps it. Query and fragment are dropped.

A Moodle play link without an `href`, or with one that isn't a BBB recording, is an error
("this Moodle link doesn't contain the address of the BigBlueButton recording…"), not an Adobe
Connect link. Newer Moodle versions build play links without `href` and redirect to the
playback page after a login; the app doesn't follow that redirect.

`remote::classify` checks for BBB **before** the media-file check, so a link to
`…/presentation/<id>/video/webcams.webm` imports the whole recording with its slides, not only
the file. A caller that wants the bare file passes `mediaExt` to `import_url`.

## The files

All paths are relative to the recording's folder.

| File | Used for |
|---|---|
| `metadata.xml` | The meeting name (`<meta><meetingName>`, else `<meeting name="…">`) and the length (`<playback><duration>`, in milliseconds) |
| `video/webcams.webm`, `video/webcams.mp4` | The meeting audio, with the webcam video |
| `audio/audio.webm`, `audio/audio.ogg`, `audio/audio.opus` | The audio of older recordings that have no `video/` folder |
| `shapes.svg` | The slides: one `<image in="…" out="…" xlink:href="presentation/<presentation id>/slide-N.png">` per time a slide was on screen, in seconds |
| `deskshare.xml` | Screen-share intervals: `<event start_timestamp="…" stop_timestamp="…">` |
| `deskshare/deskshare.webm`, `deskshare/deskshare.mp4` | The screen-share video |

The other files of the format (`panzooms.xml`, `cursor.xml`, `slides_new.xml` with the chat,
the annotations inside `shapes.svg`) are not used.

## Finding the recording

`bbb::find` runs **before** a recording is created, so the import dialog shows its errors and
nothing is left behind in the library:

1. **`metadata.xml`.** A missing file (404 or another error status) is fine: the title falls back
   to the record id and the length comes from the decoded audio.
2. **The audio.** The candidates are tried in the order of `AUDIO_FILES`: `video/webcams.webm`,
   `video/webcams.mp4`, `audio/audio.webm`, `audio/audio.ogg`, `audio/audio.opus`. The first one
   that exists wins.

Each candidate is checked with a `HEAD` request. Some servers reject `HEAD`; when it answers
401, 403, 405 or 501, or fails, the app asks for the first byte instead (`GET` with
`Range: bytes=0-0`). A success status counts as found; 404 and other errors count as missing.

**Protected recordings.** BBB can be set to only serve recordings to a signed-in session
("protected recordings"). Such a server answers with 401 or 403, or with a login page (a
`text/html` answer). Either one, for `metadata.xml` or for every audio candidate, stops the
import with: "the BigBlueButton server didn't share this recording (it answered with …). It
protects its recordings and only shares them with someone who is signed in". The `Auth` cookies passed to `import_url` (`options.cookie`) go with **every** request:
metadata, probes, audio, slides and screen share.

When no candidate exists and none was refused, the error says which files were looked for, and
that only recordings in BBB's "presentation" format can be imported.

## The download

`import_bbb` creates the recording with:

- **Title:** the caller's `title`, else the meeting name, else the record id.
- **Source:** `library/<id>/source.<ext>`, with the extension of the audio file found (`webm`,
  `mp4`, `ogg` or `opus`). The recording plays from this file.

The background part (`start_download`) then:

1. **Downloads the audio** with `remote::download_media`, showing "Downloading from
   BigBlueButton… N MB". A login page or 401/403 at this point gets the same
   message.
2. **Imports the slides** (below), showing "Downloading slides…".
3. **Downloads the screen share** (below), showing "Downloading the screen share… N MB".
4. Hands over to `prepare_and_queue`, which decodes the audio and queues the transcription.

Steps 2 and 3 are extras: if they fail, the warning goes to the log and the audio is still
imported.

**Decoding.** The audio is usually Opus in WebM (`webcams.webm`, next to a VP8 or VP9 webcam
track) or Opus in Ogg (`audio.ogg`, `audio.opus`). It decodes natively: Symphonia demuxes the
file, `wwta_core::opus` decodes the Opus packets with `oxideav-opus`, and the video track is
skipped. A recording whose audio starts after the webcam video, or that has holes where
everyone was muted, keeps those stretches as silence, so the transcript stays in step with
playback ([How audio decoding works](How-audio-decoding-works.md#opus)). MP4 (AAC) and Ogg
Vorbis audio decode natively too.

## Slides

`bbb::download_slides` reads `shapes.svg` and fills the [slide store](Slides-and-exports-reference.md#storage)
directly:

1. **`parse_shapes`** collects every `<image>` with `in`, `out` and `xlink:href` (or `href`).
   Images whose path contains `deskshare` are left out: during a screen share, BBB shows a
   placeholder image there, and the share itself is in the deskshare video. Images with
   `out <= in` are left out too.
2. **`group_slides`** makes one slide per image path, with one appearance per showing. Showings of
   the same image that follow on directly (the next `in` within 0.05 s of the last `out`) join into
   one appearance. Appearances shorter than 1 second (`MIN_SHOWN`: the presenter paging past a
   slide) are dropped, and a slide left with no appearance is dropped. Slides are ordered by first
   appearance.
3. **Each image** is downloaded with the same cookies. The store keeps JPEGs (the slides PDF
   embeds them as they are), so `to_jpeg` keeps a JPEG as it is and turns a PNG into one: the
   image is flattened onto white, scaled down to 1920 px wide (`IMAGE_MAX_WIDTH`) when wider, and
   encoded at quality 90 with `jpeg-encoder`. An image that fails to download or decode is skipped
   with a warning.
4. The slides are saved as `library/<id>/slides/<slide id>.jpg` with origin **`imported`** and an
   empty hash, and written with `Db::replace_imported_slides`.

`replace_imported_slides` replaces only the recording's `imported` slides, then applies the
store's usual rules (`end_at_next_start`, `renumber`). A slide scan
(`replace_detected_slides`) only replaces `detected` slides, so imported slides survive any
number of rescans, and slides found in the screen share are added between them. No `slide_scans`
row is written for an import. The Slides tab marks imported slides "Imported".

### Screen shares

`bbb::download_deskshare` reads `deskshare.xml`. When it lists at least one share, the first of
`deskshare/deskshare.webm` and `deskshare/deskshare.mp4` that exists is downloaded to
`library/<id>/deskshare.<ext>`.

The slide scan then reads that file instead of the webcam video: `video_file` in
[`src-tauri/src/slides.rs`](../../src-tauri/src/slides.rs) prefers `bbb::deskshare_file(dir)`
when it exists, and the scan's source kind is `bbb-deskshare`. The offset is 0: the BBB player
plays the screen-share video and the webcam video at the same time position.

## Telemetry

The import reports the usual `recording imported` and `recording import failed` events with
`source: "bbb_link"` (see [Telemetry](Telemetry-reference.md)). Errors that happen before the
recording exists (a refused or missing recording) are reported too. Neither event carries the
link, the server's name or the meeting name. Because the audio is usually decoded by the web view,
the app remembers each recording's source tag (`AppState::decode_sources`) until
`submit_decoded_audio` reports the import.

## Testing without a server

The unit tests in `bbb.rs` cover link parsing (including Moodle links), `metadata.xml`,
`shapes.svg` and `deskshare.xml` parsing, the merging of repeat showings, PNG to JPEG, and, against
a small HTTP server inside the test, the order of the audio candidates, the `HEAD` fallback, that
the cookie goes with every request, the "protected" errors, and the slide and screen-share
downloads.

For an end-to-end run, build a synthetic recording (for example with `ffmpeg` and ImageMagick:
two slide PNGs, a `shapes.svg`, a `metadata.xml`, `video/webcams.webm` with an Opus tone and a
`deskshare/deskshare.webm`), serve the folder over HTTP with `python3 -m http.server`, and import
`http://127.0.0.1:<port>/playback/presentation/2.3/<id>`. The import never requests the
playback page itself, only files under `/presentation/<id>/`, so a static file server is enough.

## Where to look in the code

| File | What's there |
|---|---|
| [`crates/wwta-core/src/bbb.rs`](../../crates/wwta-core/src/bbb.rs) | `parse_link`, `parse_metadata`, `parse_shapes`, `group_slides`, `parse_deskshare`, `find`, `download_audio`, `download_slides`, `to_jpeg`, `download_deskshare`, `deskshare_file` |
| [`crates/wwta-core/src/remote.rs`](../../crates/wwta-core/src/remote.rs) | `LinkKind::Bbb`, `classify`, `Auth`, `download_media` |
| [`crates/wwta-core/src/slides/store.rs`](../../crates/wwta-core/src/slides/store.rs) | `replace_imported_slides` |
| [`src-tauri/src/remote_import.rs`](../../src-tauri/src/remote_import.rs) | `import_url`, `import_bbb` |
| [`src-tauri/src/slides.rs`](../../src-tauri/src/slides.rs) | `video_file`: the screen share as the scan's video |
| [`src/components/ImportLinkDialog.tsx`](../../src/components/ImportLinkDialog.tsx) | The **Import from link…** dialog |
| [`src/lib/links.ts`](../../src/lib/links.ts) | The dialog's guess at the kind of link (the engine decides) |

## See also

- [Importing recordings](Importing-recordings.md): BBB links from the user's side
- [Slides and exports](Slides-and-exports-reference.md): the slide store and the scan
- [Adobe Connect](Adobe-Connect-reference.md): the other meeting platform the app imports from
- [Architecture](Architecture-reference.md): where imports and the worker fit in the app
