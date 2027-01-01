# Sign-in window

[Wiki home](Home.md) › Developer reference. For the user's side, read [Importing recordings](Importing-recordings.md#from-a-site-that-needs-a-login).

Many recordings sit behind a login: a university portal, Moodle, Adobe Connect, BigBlueButton. The sign-in window is a small browser inside the app. The user signs in there as usual and opens the page with the lecture. The app lists the recordings it finds on that page, and **Import** downloads one with that window's cookies.

The window shows web pages the app doesn't control, in the same process as an app that can read and delete the user's library. Most of this page is about keeping those apart.

## Window structure

```mermaid
flowchart TB
    subgraph win["Window 'browser'"]
        ui["Web view 'browser-ui'<br/>browser.html (app page)<br/>address bar, found list"]
        site["Web view 'browser-site'<br/>the site, untrusted<br/>own cookie profile"]
    end
    rust["browser.rs"]
    imp["remote_import::import_url"]
    ui -- "browser_* commands" --> rust
    rust -- "browser://state event<br/>(to browser-ui only)" --> ui
    rust -- "every second: evaluate __wwtaFinder(seq, page)" --> site
    site -. "return value, checked by page_media" .-> rust
    rust -- "cookies_for_url(link)" --> site
    rust --> imp
```

One window, label `browser`, with two child web views (Tauri's `unstable` feature, which the app turns on for `Window::add_child`):

| Web view | Loads | Trusted | Can call |
|---|---|---|---|
| `browser-ui` | `browser.html` (from `src/browser/`) | Yes, app code | App commands (like any app page), `core:event` listen/unlisten through [`capabilities/browser.json`](../../src-tauri/capabilities/browser.json) |
| `browser-site` | `browser-start.html` first, then whatever the user opens | No | Nothing |

The toolbar page measures its own height and sends it with `browser_set_bar`. Rust places the toolbar above the site:

- **Windows and macOS.** `layout` sets both web views' bounds, again on every `Resized` and `ScaleFactorChanged` event.
- **Linux.** Tauri packs child web views into the window's vertical `GtkBox` and ignores their bounds. WebKitGTK also reports a view's current height as its natural height, so in that box the toolbar could grow but never shrink. `linux_toolbar_height` moves the toolbar into a `GtkScrolledWindow` without scroll bars and sets that window's content height. The site view fills the rest.

The site view's cookies and storage live in their own profile, apart from the main window:

| System | Where |
|---|---|
| Windows | `%LOCALAPPDATA%\com.whatwasthatabout.desktop\browser-profile` (its own WebView2 user data folder) |
| Linux | `~/.local/share/com.whatwasthatabout.desktop/browser-profile` (its own WebKit context; cookies in `browser-profile/cookies`) |
| macOS 14+ | A separate `WKWebsiteDataStore` (`data_store_identifier`) |
| macOS 11 to 13 | The default data store, shared with the main window. The main window keeps only display preferences there (font size, library layout), and **Clear sign-ins** resets them too. |

Cookies with an expiry date survive a restart. Session cookies (no expiry) end when the app quits, as in any browser, so sites that use only those ask for the login again.

## The channel for results

The site view has no channel to the app. A script, [`browser_finder.js`](../../src-tauri/src/browser_finder.js), runs in every page and frame of the site view before the page's own scripts (`initialization_script_for_all_frames`). It keeps a list of what it finds. Once a second, `spawn_poll` in [`browser.rs`](../../src-tauri/src/browser.rs) evaluates `window.__wwtaFinder(<last seq>, <last page id>)` in the site view with `eval_with_callback` and reads the return value, a JSON string:

```json
{ "page": "k3j2…", "seq": 7, "title": "Week 3", "items": [{ "u": "https://…/a.mp4", "k": "element", "n": "Lecture 1", "t": "video/mp4" }] }
```

`items` is `null` when nothing changed since that `seq` on that page. A new `page` id means a new document, and a page the app hasn't read yet always sends its whole list. (The app clears its list when a load starts, while the old document can still answer one poll; the page id keeps that answer from hiding the new page's items.) Only one poll is out at a time; one that gets no answer is given up after 10 seconds.

The script serializes its answer with the `JSON.stringify` it captured before any page script ran, and returns nothing if the string is longer than 512 KB. Page scripts can patch the built-ins the script reads, but not a string's length, so a hostile page can't push more than that into the app.

The page can't start a message. It can only change what the call returns, and it can do that anyway, since the script runs in the page's own JavaScript world. So nothing in the answer is trusted. [`page_media::parse_report`](../../crates/wwta-core/src/page_media.rs) checks it:

- An answer over 512 KB is ignored. At most 200 items, links up to 4,096 characters.
- Links must parse as `http` or `https` with a host.
- An item may not be closer to this computer than the page it was found on (`page_media::item_allowed_from`). A page on the internet can't list `127.0.0.1`, `localhost` or a local-network address such as `192.168.1.1`; a page on the local network can list local-network files. Without this, one click would make the app send a request, with that host's cookies, to a router or a local service. The app's HTTP client applies the same rule to redirects.
- The kind of each item comes from the link alone (`classify_found`). The page's own label counts in two cases only. `player` marks a player that can't be downloaded. `element` or `media`, together with a Content-Type, picks a file type for a media link without an extension.
- Names lose control characters and bidi overrides, and are cut to 120 characters.

The app reads the address bar from the web view (`Webview::url`), never from the page.

This was chosen over two other one-way channels. A page script could navigate to a made-up URL scheme that `on_navigation` catches and cancels, but WebView2 reports only top-level navigations there, and a top-level navigation interrupts page loads. A custom protocol endpoint guarded by a secret puts the secret in the page's JavaScript world, where the page can read it, and every web view in the app could reach the endpoint. Polling adds no endpoint at all.

### What the script finds

| Found | Kind | Import |
|---|---|---|
| `<video>`, `<audio>` and `<source>` sources | `media` | Yes |
| Links to files with an extension in `remote::MEDIA_EXTS` | `media` | Yes |
| `fetch` and XHR responses with an `audio/*` or `video/*` type, as players make them | `media` | Yes |
| `/playback/presentation/…` and `/playback/video/…` links, and Moodle's `mod/bigbluebuttonbn/bbb_view.php?…href=<playback link>` | `bbb` | Once `remote::classify` knows BigBlueButton links |
| Adobe Connect recording links: one path segment, `p` plus 6 to 40 letters and digits with at least one digit | `connect` | Yes |
| `.m3u8` and `.mpd` links, and responses of those types | `stream` | Not supported yet |
| Media elements playing from `blob:` or MediaSource | `player` | Can't be downloaded |
| A file the user tries to download in the window | `media` | Yes. The window has no downloads; `on_download` cancels them and lists the file instead. |

The current page's own address counts too, so a BigBlueButton or Connect player page lists itself. Frames post their lists to the top frame with `postMessage`, and the top frame merges them; those lists are as untrusted as the rest. A `MutationObserver`, the media `loadstart` event and a `PerformanceObserver` for resources trigger a new scan, 600 ms after the last change.

The list belongs to the current page. A new page load clears it.

## Importing

**Import** in the toolbar calls `browser_import(key)`. The key must name an item in the current list, so even the toolbar can't import an arbitrary link through this command. Then:

1. `cookies_for` reads the site view's cookies for that exact link with `Webview::cookies_for_url`, including HttpOnly ones. It runs on a blocking thread, because on Windows reading cookies from the main thread deadlocks (wry issue 583). BigBlueButton and Connect recordings often live on another host than the portal. Asking per link sends each host only its own cookies.
2. `page_media::cookie_header` builds the `Cookie` header and skips any name or value a header can't carry.
3. A media link without a known file type gets a one-byte request (`Range: bytes=0-0`) with the cookie. The `Content-Type` of the answer picks the extension.
4. `remote_import::import_url` downloads in the background, then decodes and queues, like a pasted link. The download keeps the cookie only on its own host; `reqwest` drops it on a redirect to another host.
5. `events::recording_updated` tells the main window about the new recording.

Agents connected over [MCP](MCP-reference.md) can't open the sign-in window or import through
it: browsing and signing in are the user's to do. They can import a link that needs no sign-in
with `import_url`.

## Threat model

The site may be hostile: a compromised portal, a malicious link a student followed, an ad in a frame. Its goals would be to read the library, change or delete it, run app commands, read files, or start downloads in the user's name.

| Threat | What stops it |
|---|---|
| Call app commands through `__TAURI_INTERNALS__`, which Tauri injects into every web view | Tauri refuses app commands from remote origins unless a capability lists remote URLs; none does. `guard_commands` in [`lib.rs`](../../src-tauri/src/lib.rs) refuses every command from `browser-site` whatever its origin, including while it shows the local start page. Each `browser_*` command also checks that the toolbar called it. |
| Call plugin commands (events, dialogs, the log) | The ACL. No capability names `browser-site`, the main capability is for window `main`, and the toolbar's is for web view `browser-ui`. |
| Listen to app events (transcripts stream through `transcription://progress`) | Listening is a plugin command, refused by the ACL. Tauri evaluates event payloads only in web views that registered a listener. The toolbar's state goes out with `emit_to` to `browser-ui` only. |
| Load an app page in the site view, where Tauri would treat it as local | `on_navigation` allows only `http`/`https` on hosts other than `localhost` and `*.localhost`, plus `about:blank`, `about:srcdoc`, `data:` and `blob:` for frames, plus the start page. `on_new_window` opens allowed links in the same view and refuses the rest. On Windows, WebView2 doesn't report sub-frame navigations, so a site could frame `http://tauri.localhost/`. The app's pages don't render inside a frame (`window.top !== window.self` in `main.tsx`), and commands from that frame are still refused by `guard_commands`. |
| Read library files through the `asset:` protocol | Tauri derives that protocol's `Access-Control-Allow-Origin` from a web view's first URL. The site view starts on the app's `browser-start.html`, so the header names the app's origin and a site's fetch fails. |
| Frame a generated doc (`wwta-doc://`), which receives transcript data | The protocol answers 403 to every web view except `main`. |
| Make the app import something on its own | Imports start only from the toolbar's buttons. The page can put a link in the list. The user sees its name, kind and host, and the import sends that host only its own cookies. |
| Flood the app with data, or spoof names | The size cap inside the page, one poll at a time, and the checks in `parse_report`. |
| Aim an import at this computer or the local network | `item_allowed_from` for listed items, and the HTTP client's redirect policy (`models::redirect_policy`) for redirects. Both compare by address only, with no DNS lookup, so a public name that resolves to a private address isn't caught. |
| Leak the user's browsing to crash reports | The Sentry plugin records each web view's navigations with the full URL. `before_breadcrumb` drops every breadcrumb of the sign-in window's window and web views. |
| Spoof the address bar | The app shows `Webview::url`, which comes from the engine. |
| Read the site's cookies back from the app | The cookies go only into the download request. They aren't stored, logged or sent to the toolbar. |

What this doesn't cover:

- The site view is a browser. A site can do there what it could do in any browser, such as track the user or show a fake login page.
- The page controls its own list. It can hide recordings, rename them or add links. The last case is no worse than a link the user would click.
- A WebKitGTK web process can crash (seen in testing when GStreamer plugins were missing). The view then stays blank until the user reloads or reopens the window.

## Commands and events

| Command | Called by | What it does |
|---|---|---|
| `browser_open` | Main window | Opens the window, or brings it to the front |
| `browser_state` | Toolbar | The current address, title, loading flag and items |
| `browser_navigate(address)` | Toolbar | Opens what was typed; adds `https://` when there is no scheme (`page_media::address_to_url`) |
| `browser_go(action)` | Toolbar | `back`, `forward` or `reload` |
| `browser_set_bar(height)` | Toolbar | The toolbar's height, clamped to between 48 px and 60% of the window |
| `browser_clear` | Toolbar | Deletes the site view's cookies, storage and cache, then shows the start page |
| `browser_import(key)` | Toolbar | Imports one found item, as above. Returns the new `Recording`. |

| Event | Payload | To |
|---|---|---|
| `browser://state` | `BrowserView`: `url`, `title`, `loading`, `items[]` with `key`, `url`, `kind`, `name`, `host`, `ext`, `importable`, `import` (`starting`, `started` with `recordingId`, or `failed` with `message`) | `browser-ui` only |

## Telemetry

Counts only, never links or hosts:

- `sign-in window opened`, no properties.
- `sign-in window closed`, with `found_<kind>` for each kind (distinct items seen while the window was open) and `imported_<kind>` for `media`, `bbb` and `connect`.

The download itself sends `recording imported` or `recording import failed` with source `media_link` or `adobe_connect_link`, as for a pasted link.

## Platform status

| | Linux (WebKitGTK) | Windows (WebView2) | macOS (WKWebView) |
|---|---|---|---|
| Tested | Yes, in headless sway with a local test portal | No | No |
| Layout | GtkScrolledWindow fix above | Bounds set on resize | Bounds set on resize |
| Separate profile | Data folder | Data folder (separate WebView2 environment) | macOS 14+ only |
| Script in frames | Yes | Yes (always, in WebView2) | Yes |
| Sub-frame navigations filtered | Yes | No; see the threat table | Yes |

## Testing it

The end-to-end check used a Python portal on `127.0.0.1`. Its login form set an HttpOnly session cookie, and `/course` held a `<video>`, an `.mp3` link, BigBlueButton and Moodle links, an HLS link, a player that loads audio with `fetch`, and a frame from `127.0.0.2`. Media answered 403 without the cookie. The debug build's `WWTA_E2E_EVAL_FIFO` hook drove the toolbar (`@browser-ui`) and the page (`@browser-site`); see [Development](Development-reference.md#debug-only-hooks-for-end-to-end-runs). Checks worth repeating after a change:

- From the page: `__TAURI_INTERNALS__.invoke("get_settings")`, `invoke("import_url", …)`, `invoke("plugin:event|listen", …)` and `fetch("asset://localhost/…")` must all fail. So must a frame pointing at `tauri://localhost/`.
- On the start page, after **Clear sign-ins**, `invoke("get_settings")` must answer `not allowed`.
- An import must reach the server with the cookie, and a link on another host must get none.

## Where it is in the code

| File | What's there |
|---|---|
| [`src-tauri/src/browser.rs`](../../src-tauri/src/browser.rs) | The window, layout, polling, commands, cookie reading |
| [`src-tauri/src/browser_finder.js`](../../src-tauri/src/browser_finder.js) | The script in the site's pages |
| [`crates/wwta-core/src/page_media.rs`](../../crates/wwta-core/src/page_media.rs) | Classifying and checking found items, navigation rules, Cookie headers. Tested. |
| [`src-tauri/src/lib.rs`](../../src-tauri/src/lib.rs) | `guard_commands`, the `wwta-doc` check |
| [`src/browser/`](../../src/browser) | The toolbar page, and `start.css` for the start page |
| [`browser-start.html`](../../browser-start.html) | The site view's start page: no scripts, and no inline styles (updates can't serve them) |
| [`src-tauri/capabilities/browser.json`](../../src-tauri/capabilities/browser.json) | The toolbar's permissions |
