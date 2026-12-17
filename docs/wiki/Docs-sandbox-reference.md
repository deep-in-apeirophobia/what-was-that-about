# Docs sandbox

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How interactive docs work](How-interactive-docs-work.md).

"Docs" are interactive HTML pages (mind maps, quizzes, timelines…) that the AI writes about a
recording. They are untrusted code: a language model wrote the HTML and JavaScript, and its
input included transcript text that anyone could have spoken. This page explains how a doc
is drafted and stored, how the app serves it from its own `wwta-doc://` origin with a strict
Content-Security-Policy, and how the small `window.WWTA` bridge lets it read the transcript
and control the player without touching anything else.

For how the agent writes a doc (tools, design guides, the draft file), see
[AI and the agent](AI-and-agent-reference.md#docs). This page starts where that one ends: a finished
HTML string.

## The big picture

```mermaid
flowchart LR
    subgraph Write["Writing (once per doc)"]
        A["Docs tab<br/>generate_doc"] --> B["Doc agent<br/>(write_draft, edit_draft)"]
        B --> C["check_html +<br/>finish_doc"]
        C --> D[("docs table<br/>title, prompt, html")]
    end
    subgraph View["Viewing (every open)"]
        E["DocViewer<br/>iframe sandbox=allow-scripts"] -->|"GET wwta-doc://localhost/doc-id"| F["docproto::handle"]
        F --> D
        F -->|"inject CSP meta + WWTA bridge + data"| E
        E <-->|"postMessage<br/>seek / play / pause / time"| G["Player store"]
    end
```

Walk-through:

1. The user picks a template or types a request in the Docs tab
   ([DocsTab.tsx](../../src/components/recording/DocsTab.tsx)). The doc agent builds the HTML
   in memory and checks it before saving.
2. The HTML is saved to the `docs` table as written, without any data in it.
3. When the doc is opened, [DocViewer.tsx](../../src/components/recording/DocViewer.tsx)
   points an iframe at `wwta-doc://localhost/<doc id>`.
4. The custom protocol handler in [docproto.rs](../../src-tauri/src/docproto.rs) loads the
   doc and the recording's current transcript, analysis and notes, injects a
   Content-Security-Policy and the `WWTA` bridge into the page, and returns it with strict
   headers.
5. Inside the frame, the doc renders itself from `WWTA.segments` and friends. Clicking a time
   posts a message to the app, which validates it and seeks the player.

## Drafting and storage

### Rules given to the model

The always-included guide [base.md](../../crates/wwta-core/src/agent/skills/base.md) tells the
model what works inside the sandbox:

- One self-contained file that starts with `<!doctype html>` and ends with `</html>`.
- Inline CSS and JavaScript only. No CDNs, web fonts, image URLs, `fetch`/XHR, iframes or
  forms; clipboard, storage, downloads and pop-ups are blocked too.
- Don't paste the transcript into the HTML; read it from `WWTA.segments` at runtime. Embed
  only what the model writes itself and the segment ids it refers to.
- Anything that refers to a moment in the audio calls `WWTA.seek(seconds)`.
- `dir="rtl"` for Persian docs, `dir="auto"` on transcript text, and under about 60 KB.

### Checks before saving

[draft.rs](../../crates/wwta-core/src/agent/draft.rs) checks the HTML before it is saved
(`check_html`). Errors block saving; warnings are shown to the model once, on its first
`finish_doc` call.

| Check | Level |
|---|---|
| Empty, no `<!doctype`/`<html`, doesn't end with `</html>` | error |
| Larger than 200 KB (`HARD_MAX_BYTES`) | error |
| Larger than 60 KB (`SOFT_MAX_BYTES`) | warning |
| Never uses `WWTA.` (nothing links to the audio) | warning |
| Contains `<script src`, `<link `, `<iframe`, `<form`, `@import`, `url(http`, `fetch(`, `XMLHttpRequest`, `localStorage`, `sessionStorage`, `navigator.clipboard` or `window.open(` | warning (these are blocked at runtime anyway) |
| Unbalanced `{}` or `[]` inside a `<script>` | warning |
| A markdown fence (```) left in the file | warning |

These checks are there to help the model produce a working doc. They are not the security
boundary: the sandbox below is. A doc that passes or fails the checks is equally contained.

### The `docs` table

| Column | Meaning |
|---|---|
| `id` | UUID; also the path of the doc's `wwta-doc://` URL |
| `recording_id` | The recording it is about (deleted with it) |
| `title` | The HTML's `<title>` (first 100 characters), or the first 60 characters of the prompt |
| `prompt` | What the user asked for |
| `html` | The page exactly as the model wrote it, with no data and no bridge |
| `model` | The OpenRouter model that wrote (or last revised) it |
| `created_at`, `updated_at` | ISO timestamps; `updated_at` also busts the iframe's cache |
| `speakers` | JSON list of speaker ids the doc was limited to (`[]` = everyone) |

Because the HTML holds no transcript, a doc always shows the current text: edits and AI fixes
appear the next time it is opened. Re-transcribing a recording keeps its docs
(`replace_segments` deletes the analysis but not docs), but segment ids are renumbered, so
segment ids a doc embedded may point at different sentences afterwards.

The speaker limit applies to what the model could read while writing. At view time, the
bridge gives the doc the whole transcript.

### Revising and deleting

The viewer's header has a **Revise** box. `revise_doc` loads the stored HTML as the agent's
draft and asks for the change; the model reads and edits only the lines it needs, then calls
`finish_doc`. The saved doc keeps its id, gets a new `updated_at`, and the viewer re-creates
the iframe (`key={doc.updatedAt}`). `delete_doc` removes the row.

## Serving: the `wwta-doc://` protocol

`lib.rs` registers the scheme with `register_uri_scheme_protocol("wwta-doc", …)`, which calls
`docproto::handle` for every request. The frontend builds the URL with Tauri's
`convertFileSrc(doc.id, "wwta-doc")` plus `?v=<updatedAt>`. Depending on the platform, Tauri
serves custom schemes as `wwta-doc://localhost/…` or `http://wwta-doc.localhost/…`; the app's
own CSP allows both in `frame-src`.

### Why not `srcdoc`?

An iframe loaded with `srcdoc` inherits the CSP of the page that contains it. The app's CSP
(in [tauri.conf.json](../../src-tauri/tauri.conf.json)) has `script-src 'self'`, which blocks
inline scripts, so a doc would not run. Serving docs by URL from their own scheme gives them
their own, much stricter policy, and the app's `frame-src wwta-doc: http://wwta-doc.localhost`
keeps the frame from navigating anywhere else.

### What the handler does

```mermaid
sequenceDiagram
    participant F as iframe
    participant H as docproto::handle
    participant DB as SQLite

    F->>H: GET wwta-doc://localhost/doc-id?v=updatedAt
    H->>DB: doc(id)
    alt not found
        H-->>F: 404 "Document not found."
    else found
        H->>DB: recording, segments, analysis, notes
        H->>H: script_safe_json(data)
        H->>H: inject(html, data)
        H-->>F: 200 text/html + CSP, Permissions-Policy, nosniff, no-store
    end
```

1. Look up the doc by the URL path. Missing: 404.
2. Load the recording's title and duration, all segments (`id`, `start`, `end`, `text`), the
   analysis in the shape docs expect (`Analysis::for_docs`), and the notes (`start`, `end`,
   `body`, `color`).
3. Serialize that data with `script_safe_json`, which escapes `<`, U+2028 and U+2029. That
   way transcript text such as `</script>` can't end the bridge script early and inject code.
4. `inject` puts a prelude right after the opening `<head …>` tag: `<meta charset>`, the CSP as
   a `<meta http-equiv>`, and the bridge `<script>`. If the doc has no `<head>`, the handler
   wraps it in a fresh `<html><head>…</head><body>…</body></html>`.
5. Respond with these headers:

| Header | Value | Why |
|---|---|---|
| `Content-Security-Policy` | `DOC_CSP` (below) | The real policy; the `<meta>` copy repeats it |
| `Permissions-Policy` | `microphone=(), camera=(), geolocation=(), display-capture=()` | The app itself has microphone access for voice messages; docs never get it |
| `X-Content-Type-Options` | `nosniff` | Always treated as HTML |
| `Cache-Control` | `no-store` | Always the current transcript and HTML |

It also records a "doc viewed" analytics event with the doc's size in characters (no
content).

### The Content-Security-Policy

```
default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline';
img-src data: blob:; font-src data:; media-src data: blob:;
form-action 'none'; base-uri 'none'
```

In plain words: inline scripts and styles may run; images, fonts and media may only come from
`data:` or `blob:` URLs inside the page; everything else (network requests, external
scripts, stylesheets, frames, form submissions, `<base>` tricks) is refused. `default-src
'none'` covers `connect-src`, so `fetch`, XHR and WebSockets fail.

## The iframe

`DocFrame` in [DocViewer.tsx](../../src/components/recording/DocViewer.tsx) renders:

```tsx
<iframe
  sandbox="allow-scripts"
  allow="microphone 'none'; camera 'none'; geolocation 'none'; display-capture 'none'"
  referrerPolicy="no-referrer"
  src={`wwta-doc://…/<id>?v=<updatedAt>`}
/>
```

`sandbox="allow-scripts"` without `allow-same-origin` puts the doc in an **opaque origin**: it
can run JavaScript, but it can't read the app's DOM, cookies or storage, can't call Tauri's
IPC, can't open pop-ups or submit forms, and can't navigate the top window. Together with the
CSP, the only way out is `postMessage` to the parent window.

The frame's `color-scheme` is set from the app's theme, so a doc that uses
`prefers-color-scheme` (as the skeleton in `base.md` does) follows the app's light or dark
mode rather than the OS setting.

## The `window.WWTA` bridge

The bridge is the only API a doc has. The script injected by `docproto.rs` defines:

| Member | What it is |
|---|---|
| `WWTA.recording` | `{ id, title, durationSec }` |
| `WWTA.segments` | `[{ id, start, end, text }]`, the whole transcript, times in seconds |
| `WWTA.notes` | `[{ start, end, body, color }]`, the user's notes (markdown) |
| `WWTA.analysis` | `null`, or the AI analysis: title, summary, key points, chapters, tags, `actionItems` (strings), `actionItemDetails` (objects), questions |
| `WWTA.seek(seconds)` | Jump the player there and play |
| `WWTA.play()`, `WWTA.pause()` | Control playback |
| `WWTA.onTime(cb)` | Called with `(seconds, isPlaying)` as the audio plays |

`actionItems` stays a list of plain strings because docs written before action items had
fields expect that; the fields come in `actionItemDetails` (see `Analysis::for_docs` in
[types.rs](../../crates/wwta-core/src/types.rs)).

### Messages

```mermaid
sequenceDiagram
    participant D as Doc (opaque origin)
    participant P as DocFrame (app)
    participant S as Player store

    P->>D: load
    P->>D: wwta:time {time, playing}
    D->>P: wwta:seek {time: 83.2}
    P->>P: ev.source is the iframe?<br/>parseBridgeMessage valid?
    P->>S: seek(83.2)
    S-->>P: time / playing changed
    P->>D: wwta:time {time, playing}
    D->>P: wwta:escape (Escape key)
    P->>P: close the viewer
```

From the doc to the app:

| Message | Sent by | App does |
|---|---|---|
| `{type: "wwta:seek", time}` | `WWTA.seek` (only finite numbers ≥ 0) | `player.seek(time)` |
| `{type: "wwta:play"}` | `WWTA.play` | `player.play()` |
| `{type: "wwta:pause"}` | `WWTA.pause` | `player.pause()` |
| `{type: "wwta:escape"}` | the bridge, when Escape is pressed inside the frame | closes the viewer (focus inside the frame would otherwise swallow the key) |

From the app to the doc: `{type: "wwta:time", time, playing}`, sent when the frame loads and
whenever playback starts or stops or the time moves by 0.25 seconds or more.

Both sides check where a message came from:

- The bridge ignores any message whose `source` isn't `window.parent`, and listener errors
  are caught so one broken callback doesn't stop the others.
- The app ignores any message whose `source` isn't this iframe's `contentWindow`, then runs
  `parseBridgeMessage` ([docBridge.ts](../../src/lib/docBridge.ts)). It returns `null` for
  anything that is not exactly one of the four commands. Seek times must be finite, not
  negative, and at most the recording's duration plus one second (24 hours when the duration
  is unknown); they are then clamped to the duration.

The app posts with target origin `"*"` because an opaque origin can't be named; the payload
(the playback time) is not sensitive.

## In the browser (mock backend)

When the UI runs in a plain browser with the mock backend (`isTauri()` is false), there is no
custom protocol. `DocFrame` then uses `srcdoc` built by `buildDocSrcdoc` in
[docBridge.ts](../../src/lib/docBridge.ts): the same idea (CSP `<meta>` plus bridge script at
the top of `<head>`, data escaped with `serializeForScript`), implemented in TypeScript. Small
differences from the desktop version:

- `injectPrelude` handles malformed documents carefully: if content comes before `<head>`, the
  prelude goes before it so the CSP still covers everything.
- `serializeForScript` also escapes `>` and `&`.
- The TypeScript bridge freezes `window.WWTA`, and `onTime` returns an unsubscribe function.
- Its data has no `notes`, and its CSP constant has no `form-action`/`base-uri` directives.

The desktop path (`docproto.rs`) is the one users run.

## Where to look in the code

| File | What's there |
|---|---|
| [src-tauri/src/docproto.rs](../../src-tauri/src/docproto.rs) | `wwta-doc://` handler, `DOC_CSP`, the injected bridge script, `script_safe_json`, `inject`, response headers |
| [src-tauri/src/lib.rs](../../src-tauri/src/lib.rs) | Registers the `wwta-doc` scheme |
| [src-tauri/tauri.conf.json](../../src-tauri/tauri.conf.json) | The app's own CSP, including `frame-src wwta-doc:` |
| [src/components/recording/DocViewer.tsx](../../src/components/recording/DocViewer.tsx) | `DocFrame` (sandboxed iframe, message handling, time updates) and `DocViewer` (revise, delete) |
| [src/components/recording/DocsTab.tsx](../../src/components/recording/DocsTab.tsx) | Templates, generating docs, the list of docs |
| [src/lib/docBridge.ts](../../src/lib/docBridge.ts) | `parseBridgeMessage`, and the srcdoc prelude used in the browser |
| [crates/wwta-core/src/agent/draft.rs](../../crates/wwta-core/src/agent/draft.rs) | The draft file and `check_html` |
| [crates/wwta-core/src/agent/skills/base.md](../../crates/wwta-core/src/agent/skills/base.md) | The rules and skeleton every doc starts from |
| [src-tauri/src/ai.rs](../../src-tauri/src/ai.rs) | `generate_doc`, `revise_doc`, `write_doc` |
| [crates/wwta-core/src/db.rs](../../crates/wwta-core/src/db.rs) | `docs` table, `save_doc`, `docs`, `doc`, `delete_doc` |

## See also

- [AI and the agent](AI-and-agent-reference.md)
- [AI features (user guide)](AI-features.md)
- [Frontend](Frontend-reference.md)
- [Architecture](Architecture-reference.md)
