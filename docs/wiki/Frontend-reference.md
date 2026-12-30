# Frontend

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How the app shell works](How-the-app-shell-works.md).

The user interface is a React 19 + TypeScript single-page app in [`src/`](../../src), built with
Vite and styled with Tailwind CSS. It runs inside the desktop app's web view and talks to the Rust
side only through one file, [`src/lib/api.ts`](../../src/lib/api.ts). The same UI also runs in a
plain browser against an in-memory mock backend, which makes most UI work fast to try out. This
page explains how the UI is organized: views, state stores, the API layer, events, the player and
the transcript.

Read [Architecture](Architecture-reference.md) first for the overall picture of commands and events.

## Stack

| Piece | Used for | Where |
|---|---|---|
| React 19 | Components, rendered once in `StrictMode` | [`src/main.tsx`](../../src/main.tsx) |
| TypeScript (strict) | All UI code | [`tsconfig.json`](../../tsconfig.json) |
| Vite | Dev server (port 1420) and production build into `dist/` | [`vite.config.ts`](../../vite.config.ts) |
| Tailwind CSS v4 | Styling, with theme colors as CSS variables (`--canvas`, `--fg`, `--accent`…) and a `.dark` class for the dark theme | [`src/styles.css`](../../src/styles.css) |
| zustand | Small global state stores | [`src/store/`](../../src/store) |
| wavesurfer.js | The waveform under the player | [`Waveform.tsx`](../../src/components/recording/Waveform.tsx) |
| react-markdown + remark-gfm | Notes, AI answers, summaries | [`components/ui/Markdown.tsx`](../../src/components/ui/Markdown.tsx) |
| lucide-react | Icons | everywhere |
| `@tauri-apps/api`, plugin-dialog, plugin-opener | IPC, file pickers, opening links | [`lib/api.ts`](../../src/lib/api.ts), [`lib/platform.ts`](../../src/lib/platform.ts) |
| Vitest + jsdom + Testing Library | Unit and component tests | `src/**/*.test.ts(x)` |

Fonts are bundled through npm: Inter for Latin text and Vazirmatn for Persian and Arabic text.

## How the UI is put together

```mermaid
flowchart TD
  Main["main.tsx"] --> App["App.tsx"]
  App --> Hooks["useAppEffects.ts<br/>(events, initial load, shortcuts, theme, drag and drop)"]
  App --> Sidebar["Sidebar"]
  App --> View["CurrentView<br/>(picked from useApp.route)"]
  App --> Overlays["SearchPalette, Onboarding, dialogs, Toasts"]
  View --> Lib["LibraryView"]
  View --> Rec["RecordingView"]
  View --> Others["Topics, Notes, Tasks, Ask, Models, Settings views"]
  Rec --> Header["RecordingHeader"]
  Rec --> Tr["Transcript"]
  Rec --> Panel["SidePanel<br/>(Ask AI, Notes, Summary, Docs, Slides)"]
  Rec --> Player["PlayerBar<br/>(media element + Waveform)"]
  Hooks --> Stores["zustand stores"]
  Rec --> Stores
  Stores --> Api["lib/api.ts"]
  Api --> Backend["Tauri commands<br/>or lib/mock.ts"]
```

Walk-through:

- [`App.tsx`](../../src/App.tsx) mounts the app-wide hooks, the sidebar, the current view and the
  overlays (search palette, the **Import from link…** dialog, shortcut help, onboarding, the drop
  overlay and toasts).
- There is **no URL router**. The current page is a `Route` value in the `useApp` store
  ([`store/app.ts`](../../src/store/app.ts)): `library`, `recording` (with an id), `topics`,
  `notes`, `tasks`, `ask`, `models` or `settings`. `CurrentView` switches on it.
  `RecordingView` is keyed by the recording id, so opening another recording mounts a fresh view.
- Views and components read stores with narrow selectors and call store actions. Store actions
  call `api.*`.
- The backend's answers come back either as the command's return value or as events, which the
  hooks in [`useAppEffects.ts`](../../src/hooks/useAppEffects.ts) feed into the stores.

### Views

| View | File | What it shows |
|---|---|---|
| Library | [`views/LibraryView.tsx`](../../src/views/LibraryView.tsx) | All recordings as a grid or list, with status and tags |
| Recording | [`views/RecordingView.tsx`](../../src/views/RecordingView.tsx) | Header, transcript, side panel and player for one recording |
| Topics | [`views/TopicsView.tsx`](../../src/views/TopicsView.tsx) | Tag browser across recordings |
| Notes | [`views/NotesView.tsx`](../../src/views/NotesView.tsx) | Every note in the library |
| Tasks | [`views/TasksView.tsx`](../../src/views/TasksView.tsx) | The library-wide task list |
| Ask | [`views/AskLibraryView.tsx`](../../src/views/AskLibraryView.tsx) | Chat about the whole library |
| Models | [`views/ModelsView.tsx`](../../src/views/ModelsView.tsx) | Speech models, hardware, data folder |
| Settings | [`views/SettingsView.tsx`](../../src/views/SettingsView.tsx) | All settings |

Components are grouped by area: [`components/recording/`](../../src/components/recording) for
everything on the recording page, [`components/notes/`](../../src/components/notes),
[`components/tasks/`](../../src/components/tasks), and shared building blocks in
[`components/ui/`](../../src/components/ui) (buttons, dialogs, menus, popovers, markdown).

The side panel ([`SidePanel.tsx`](../../src/components/recording/SidePanel.tsx)) has the tabs
**Ask AI**, **Notes**, **Summary**, **Docs** and **Slides** (Slides only when the recording may
have video). "Find related" temporarily replaces the tabs with a Related view.

## State: the zustand stores

Each store is a hook made with `create()`. Components subscribe with a selector, for example
`useRecording((s) => s.detail?.notes.length ?? 0)`, and re-render only when that value changes.
Code outside React uses `useX.getState()` and `useX.setState()`.

| Store | File | Holds |
|---|---|---|
| `useApp` | [`store/app.ts`](../../src/store/app.ts) | The route, sidebar and panel visibility, open dialogs, drag state, resolved theme, a pending seek to apply when a recording opens |
| `useLibrary` | [`store/library.ts`](../../src/store/library.ts) | The recording list, last transcription progress per recording, running fixes, analyses and speaker detections; import actions |
| `useRecording` | [`store/recording.ts`](../../src/store/recording.ts) | The open recording's `RecordingDetail` (segments, notes, analysis, docs, threads, speakers), its waveform, the panel tab, find bar, font size, speaker filter, note drafts and editors |
| `usePlayer` | [`store/player.ts`](../../src/store/player.ts) | The one media element and its time, duration, playing state, rate, volume |
| `useSegmentTimes` | [`store/segmentTimes.ts`](../../src/store/segmentTimes.ts) | Sentence start times of other recordings, loaded on demand, so citations to them can show a time |
| `useChats` | [`store/chat.ts`](../../src/store/chat.ts) | Ask conversations per scope (a recording id, or `null` for the library), drafts, attachments, the pending question |
| `useStreams` | [`store/streams.ts`](../../src/store/streams.ts) | Text and status of running AI requests, keyed by request id |
| `useModels` | [`store/models.ts`](../../src/store/models.ts) | Speech and speaker models and install progress |
| `useHardware` | [`store/hardware.ts`](../../src/store/hardware.ts) | The hardware report with per-model speed estimates |
| `useLlmModels` | [`store/llmModels.ts`](../../src/store/llmModels.ts) | OpenRouter's model list |
| `useSettings` | [`store/settings.ts`](../../src/store/settings.ts) | `Settings` and `SystemInfo`; `patch()` saves |
| `useSlides` | [`store/slides.ts`](../../src/store/slides.ts) | Slides per recording, scan progress, the ffmpeg status |
| `useTasks` | [`store/tasks.ts`](../../src/store/tasks.ts) | The task list |
| `useUpdates` | [`store/updates.ts`](../../src/store/updates.ts) | Update status |
| `useMcp` | [`store/mcp.ts`](../../src/store/mcp.ts) | The MCP server's status (listening, port in use, requests in the last minute, the executable stdio clients start) |
| `useToday` | [`store/today.ts`](../../src/store/today.ts) | Today's date, rolling over at midnight and on wake |
| `useToasts` | [`store/toasts.ts`](../../src/store/toasts.ts) | Toast notifications |

Patterns that recur in the stores:

- **`attempt(title, fn)`** in [`store/toasts.ts`](../../src/store/toasts.ts) runs an API call and,
  if it throws, logs the error, shows an error toast with a readable message, and returns
  `undefined`. Most store actions use it, so callers only check for `undefined`.
- **Optimistic settings.** `useSettings.patch` applies the change at once, saves it in order
  (calls are queued), and puts the old values back if the save fails.
- **Small UI preferences** (sidebar collapsed, font size, playback rate, video window position…)
  are kept in `localStorage` under `wwta.*` keys. Everything else lives in the backend.
- **Releasing memory.** When the recording page closes, `useRecording.release()` drops the
  transcript, waveform and notes (a long lecture is tens of MB in the web view), unless a note
  save or doc request is still running.

## The API layer and the browser mock

[`src/lib/api.ts`](../../src/lib/api.ts) is the only file that calls Tauri. It exports:

- `api`: one typed function per backend command (for example
  `api.transcribe(id, modelId)` → `invoke("transcribe", { id, modelId })`).
- `EVENTS` and `onX(cb)` helpers: one per backend event, returning an unlisten function.
- `isTauri()`: true when `window.__TAURI_INTERNALS__` exists.

Both `invoke` and `listen` inside `api.ts` check `isTauri()`. Outside Tauri they lazily import
[`src/lib/mock.ts`](../../src/lib/mock.ts) and call its `handlers[cmd]` or `subscribe(event, cb)`
instead.

```mermaid
sequenceDiagram
  participant C as Component or store
  participant A as lib/api.ts
  participant T as Tauri IPC
  participant M as lib/mock.ts

  C->>A: api.getRecording(id)
  alt running in the desktop app
    A->>T: invoke get_recording
    T-->>A: RecordingDetail
  else plain browser (pnpm dev)
    A->>M: load mock.ts once, call its get_recording handler
    M-->>A: RecordingDetail from memory
  end
  A-->>C: RecordingDetail
```

The mock is an in-memory backend of about 2,000 lines. At load it seeds a few recordings (a
fully analyzed meeting with a doc and a chat, a Persian literature lecture, a podcast, and a
recording that still needs decoding) plus some tasks, built from text banks in
[`mockData.ts`](../../src/lib/mockData.ts). It simulates model installs, transcription with live
segments, analysis, streaming chat, docs, notes, search, tags, related segments, AI fixes,
speakers and slide scans, and emits the same events as the backend through its own small event
bus. Some file types (`amr`, `wma`, `3gp`) are marked undecodable so the `needsDecode` path can be
tried. The Moodle connector's sites, courses and recordings come from
[`mockMoodle.ts`](../../src/lib/mockMoodle.ts); [Moodle](Moodle-reference.md#testing) lists the
addresses that pick each case. The MCP server is mocked by its status only: turning it on
reports `listening`, and port 8080 reports `portInUse`.

**Keep the mock in step.** A new command needs a handler with the same name in `mock.ts`, or
`pnpm dev` throws `mock: no handler for <cmd>`. A few calls differ between the two on purpose:
commands that send raw bytes (`submitDecodedAudio`, `addChatImage`, `addChatAudio`) pass a binary
body with headers to Tauri but plain arguments to the mock.

Types shared with the backend are written by hand in [`src/lib/types.ts`](../../src/lib/types.ts)
to match the `serde` structs in
[`crates/wwta-core/src/types.rs`](../../crates/wwta-core/src/types.rs) (camelCase field names).
There is no code generation, so change both sides together.

[`src/lib/platform.ts`](../../src/lib/platform.ts) wraps the other Tauri features the same way,
with browser fallbacks: file pickers, save dialogs, opening links, drag and drop, and the
`mediaUrl` / `playableUrl` helpers described below.

## Backend events

`useBackendEvents()` in [`hooks/useAppEffects.ts`](../../src/hooks/useAppEffects.ts) subscribes to
every backend event once, when `App` mounts, and routes it to the stores:

| Event | What the UI does |
|---|---|
| `library://recording-updated` | `useLibrary.upsert`, `useRecording.applyRecording` (reloads details when the status became `ready`, the analysis changed, or segments changed); clears cached sentence times; shows "Transcript ready" if the user is elsewhere |
| `library://recording-deleted` | Removes the recording; leaves its page if it was open |
| `transcription://progress` | Stores the progress; appends `newSegments` to the open transcript; reloads the hardware report when a job is done (its measured speed changed) |
| `transcript://fix-progress` | Updates fix progress; replaces the changed sentences |
| `speakers://progress` | Stores the progress; reloads the open recording when done |
| `model://progress` | `useModels.applyProgress` |
| `model://replaced` | `useModels.applyReplaced` |
| `llm://stream` | `useStreams.apply` (ignores requests this window didn't start) |
| `update://status` | `useUpdates.apply` |
| `slides://progress` | `useSlides.applyProgress` |
| `tasks://changed` | Reloads the task list |
| `library://recording-changed` | Reloads the open recording if it is the one an agent changed; the Notes page reloads its list |
| `mcp://status` | `useMcp.apply` |

Payloads are listed in [Architecture → Events](Architecture-reference.md#events).

The other hooks in that file:

| Hook | Does |
|---|---|
| `useInitialLoad` | Loads settings, system info, models, the hardware report, the library, tasks, update status and the MCP status; then calls `api.markUpdateHealthy()` (the UI rendered, so a just-installed update works) |
| `useHardwareProfile` | Sends the hardware profile with usage statistics, only with consent |
| `useTheme` | Applies `settings.theme`, following the OS when it is `system` |
| `useNarrowWindow` | Collapses the sidebar below 1280 px wide |
| `useFileDrop` | Whole-window drag and drop: imports files, or attaches them when dropped on an Ask chat |
| `useGlobalShortcuts` | <kbd>Ctrl/⌘ K</kbd> search, <kbd>Ctrl/⌘ B</kbd> sidebar, <kbd>?</kbd> shortcut help |

Player keys (<kbd>Space</kbd>, arrows, <kbd>Ctrl/⌘ F</kbd>) are handled in
`usePlayerShortcuts` inside [`RecordingView.tsx`](../../src/views/RecordingView.tsx). Keyboard
shortcuts never fire while the user types in a field (`isTypingTarget`) or while a dialog covers
the page. Escape always goes to the innermost open overlay through a small stack in
[`components/ui/escapeStack.ts`](../../src/components/ui/escapeStack.ts).

### Following a running job

Long jobs report through events, and the UI shows them wherever the recording appears:

1. The user presses Transcribe. `api.transcribe` returns as soon as the job is queued.
2. `transcription://progress` events arrive. `useLibrary.progress[id]` keeps the latest one
   (without its segments) for the library cards, the sidebar and the recording's status panel.
3. While the stage is `transcribing`, each event's `newSegments` is merged into
   `useRecording.detail.segments`, so the transcript grows on screen.
4. `library://recording-updated` with status `ready` makes `applyRecording` reload the full
   detail with `get_recording`, which replaces the preview segments with the saved ones.

## Playback and the media element

One media element drives everything that depends on time. `PlayerBar` owns it through the
`useMediaElement` hook in [`PlayerBar.tsx`](../../src/components/recording/PlayerBar.tsx): an
`<audio>` for sound files, or the `<video>` inside the floating
[`VideoWindow`](../../src/components/recording/VideoWindow.tsx) for videos. Because the video
window's element is the player's only element, picture and sound can't drift apart, and hiding
the window keeps the sound playing.

The element is registered in `usePlayer` (`attach`), and its events (`timeupdate`, `seeked`,
`play`, `pause`, `ratechange`, `volumechange`…) write back into the store. `timeupdate` fires only
about four times a second, too slow for the word-by-word highlight, so while playing a 50 ms timer
also copies `currentTime` into the store. It is a timer on purpose: a `requestAnimationFrame`
loop would make the web view repaint every frame for as long as audio plays.

Components subscribe to what they show, not to the raw time: the transcript selects the active
sentence index (`findActiveIndex(segments, s.time)`), a sentence selects the active word index,
the clock selects a formatted string. A time tick re-renders only what changed.

### Where the audio comes from

```mermaid
flowchart TD
  Start["recording.audioPath"] --> Linux{"Linux (WebKitGTK)?"}
  Linux -- "no" --> Asset["asset:// URL<br/>(convertFileSrc)"]
  Linux -- "yes" --> Server["api.mediaUrl(path)<br/>loopback HTTP URL"]
  Asset --> Play["audio or video element"]
  Server --> Play
  Play -- "error" --> Fallback["api.preparePlaybackWav(id)<br/>16 kHz WAV"]
  Fallback --> Play
  Start -. "status needsDecode" .-> Decode["Decode with Web Audio<br/>(lib/audio.ts), submitDecodedAudio"]
```

- **Normal case.** `mediaUrl(path)` in [`lib/platform.ts`](../../src/lib/platform.ts) turns the file
  path into an `asset://` URL with Tauri's `convertFileSrc`. The backend allows each recording's
  files in the asset scope.
- **Linux.** WebKitGTK can't play media (or show images) from `asset://`. `ASSET_NEEDS_BLOB` is
  true there, and `playableUrl()` asks the backend for a URL on its loopback media server
  (`api.mediaUrl`, implemented in
  [`media_server.rs`](../../src-tauri/src/media_server.rs)). The player then streams with range
  requests. Images use [`useAssetUrl`](../../src/hooks/useAssetUrl.ts), which fetches the asset
  and shows it as a `blob:` URL.
- **Fallback.** If the element reports an error, `tryFallback` calls `api.preparePlaybackWav(id)`.
  The backend returns the 16 kHz mono WAV it already made for transcription, which every web view
  can play, and playback resumes at the same time.
- **Formats the backend can't decode** (status `needsDecode`): the transcript area shows a decode
  panel. [`lib/audio.ts`](../../src/lib/audio.ts) fetches the file, decodes it with Web Audio,
  downmixes to mono, resamples to 16 kHz and sends the samples with `api.submitDecodedAudio`. See
  [Architecture → How a recording flows](Architecture-reference.md#how-a-recording-flows).

When the player unmounts, it removes the element's `src` and calls `load()`, so the web view frees
the decoder (and, for video, GPU memory) right away.

### The waveform

[`Waveform.tsx`](../../src/components/recording/Waveform.tsx) draws with wavesurfer.js but never
lets it fetch or decode the file. The peaks come from the backend (`api.getWaveform`, from the
recording's `peaks.u8`), and wavesurfer is bound to the shared media element, so clicking or
dragging on the wave seeks the real player. The Regions plugin draws chapter bands (with labels
that are real buttons) and note pins. A thin speaker strip shows who speaks when while speakers
are in focus.

wavesurfer normally moves its cursor on every animation frame while playing. The component
replaces that with an update driven by `usePlayer.time` that only redraws when the cursor crosses
a pixel, to keep the page from repainting constantly.

## The transcript

[`Transcript.tsx`](../../src/components/recording/Transcript.tsx) renders the sentences, chapter
headings, inline notes, the find bar, selection actions and the status panels (queued,
transcribing, error, needs decode). Each sentence is a
[`SegmentRow`](../../src/components/recording/SegmentRow.tsx). Text direction is set per element
with `dir="auto"` or `detectDirection()`, so Persian and Arabic transcripts lay out right to left.

### Virtualization with chunks

A long recording has thousands of sentences. Mounting all of them made opening the transcript
take seconds and kept hundreds of MB in the web view.
[`chunkWindow.ts`](../../src/components/recording/chunkWindow.ts) solves this:

1. Sentences are grouped into chunks of `CHUNK = 25`.
2. An `IntersectionObserver` with a 1600 px margin reports which chunks are near the visible part
   of the scroll container. Only those are mounted. The others render as empty boxes.
3. A `ResizeObserver` remembers each mounted chunk's height. An unmounted chunk's box uses its
   last measured height, or an estimate from the average measured row height (46 px per row
   at the default text size before anything was measured).
4. When a chunk above the view changes height, the scroll position is adjusted so the text on
   screen doesn't jump.
5. **Pinned chunks** stay mounted no matter where they are: the playing sentence, the keyboard
   focus, an open editor or menu, the current find match, a note being written or revealed, and
   the ends of a text selection.
6. While text is selected the window is **frozen** (no chunk unmounts), so the selection isn't
   cut. A change of text size, speaker filter or fix highlighting resets the remembered heights.

Newly visible chunks mount inside `startTransition`, so React renders them in small slices between
frames. For long jumps, `scrollBehaviorFor()` scrolls instantly instead of smoothly, because a
smooth scroll would mount every chunk on the way.

### Follow-along

The transcript scrolls to keep the playing sentence in view. If the user scrolls away while
audio plays, follow-along pauses and a "Back to the current sentence" button appears. It also
pauses while a note is being written.

## Generated docs in the UI

[`DocViewer.tsx`](../../src/components/recording/DocViewer.tsx) shows an AI-generated doc in an
`<iframe sandbox="allow-scripts">`. In the desktop app the frame's `src` is
`wwta-doc://localhost/<doc-id>` (built with `convertFileSrc(doc.id, "wwta-doc")`), served by the
backend with its own CSP and the `window.WWTA` bridge injected. In the browser mock the same
bridge is built client-side by [`lib/docBridge.ts`](../../src/lib/docBridge.ts) and loaded with
`srcdoc`. The viewer accepts only messages from its own frame (`wwta:seek`, `wwta:play`,
`wwta:pause`, `wwta:escape`), and posts `wwta:time` to the frame when the playback time moves by
0.25 s or more or play/pause changes. See [Docs sandbox](Docs-sandbox-reference.md).

## Tests

UI tests use Vitest with jsdom (configured in the `test` block of
[`vite.config.ts`](../../vite.config.ts); files match `src/**/*.test.{ts,tsx}`). Run them with
`pnpm test`.

- **Pure logic** in `src/lib/*.test.ts`: text matching, segments, selection, notes, speakers,
  tasks, citations, fixes, formatting, model ranking, attachments, Web Audio helpers, the doc
  bridge, the MCP client snippets (Windows and POSIX paths, spaces, shell quoting).
- **Stores** in `src/store/*.test.ts`: chat, streams, settings, slides, note editing. These mock
  `../lib/api` with `vi.mock`.
- **Components** in `src/components/**/*.test.tsx`: the export dialog, analyze button, slides
  tab, video window, sentence menu, keyboard handling, `chunkWindow`, and the MCP settings
  section.

## Where to look in the code

| File | What's there |
|---|---|
| [`src/App.tsx`](../../src/App.tsx) | Top-level layout and view switch |
| [`src/lib/api.ts`](../../src/lib/api.ts) | Every command wrapper and event name |
| [`src/lib/mock.ts`](../../src/lib/mock.ts) | In-memory backend for `pnpm dev` |
| [`src/lib/types.ts`](../../src/lib/types.ts) | Types shared with the backend |
| [`src/lib/platform.ts`](../../src/lib/platform.ts) | Pickers, drag and drop, `mediaUrl`, `playableUrl`, `ASSET_NEEDS_BLOB` |
| [`src/hooks/useAppEffects.ts`](../../src/hooks/useAppEffects.ts) | Event wiring, initial load, global shortcuts, theme |
| [`src/store/app.ts`](../../src/store/app.ts) | Routes and app-wide UI state |
| [`src/store/recording.ts`](../../src/store/recording.ts) | The open recording |
| [`src/store/player.ts`](../../src/store/player.ts) | Playback state |
| [`src/views/RecordingView.tsx`](../../src/views/RecordingView.tsx) | Recording page and player shortcuts |
| [`src/components/recording/PlayerBar.tsx`](../../src/components/recording/PlayerBar.tsx) | The media element, sources and fallback |
| [`src/components/recording/Waveform.tsx`](../../src/components/recording/Waveform.tsx) | wavesurfer.js integration |
| [`src/components/recording/VideoWindow.tsx`](../../src/components/recording/VideoWindow.tsx) | Floating video window |
| [`src/components/recording/Transcript.tsx`](../../src/components/recording/Transcript.tsx) | Transcript, find, follow-along |
| [`src/components/recording/chunkWindow.ts`](../../src/components/recording/chunkWindow.ts) | Transcript virtualization |
| [`src/components/recording/actions.ts`](../../src/components/recording/actions.ts) | Shared recording actions (analyze, fix, cancel, seek) |
| [`src/components/recording/DocViewer.tsx`](../../src/components/recording/DocViewer.tsx) | Sandboxed doc iframe |
| [`src/lib/audio.ts`](../../src/lib/audio.ts) | Web Audio decoding for `needsDecode` |
| [`src/components/settings/McpSection.tsx`](../../src/components/settings/McpSection.tsx) | Settings → Connect your agents (MCP) |
| [`src/lib/mcpSnippets.ts`](../../src/lib/mcpSnippets.ts) | The setup each MCP client needs, as pure functions |

## See also

- [Architecture](Architecture-reference.md): commands, events and the backend side
- [Development](Development-reference.md): running the UI with the mock backend
- [Docs sandbox](Docs-sandbox-reference.md): how generated docs are isolated
- [Data and search](Data-and-search-reference.md): what `get_recording` and `search` read
