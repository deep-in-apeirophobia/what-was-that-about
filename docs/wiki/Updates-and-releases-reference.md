# Updates and releases

[Wiki home](Home.md) › Developer reference. For a shorter, plain-language version, read [How updates work](How-updates-work.md).

The app updates itself from GitHub releases. This page explains how a release is built and
published by CI, and how an installed app finds, downloads, checks and installs it. The design
goal is small, safe updates: the web UI and the native executable update separately, the
executable usually arrives as a binary delta of a few MB, every manifest is signed, and an update
that fails to start is rolled back automatically.

## The big picture

A release has two **components** per platform:

| Component | What it is | How it ships |
|---|---|---|
| `frontend` | The built web UI (`dist/`, about 700 KB per the README) | A pack (tar + zstd) of only the files that changed, or a full pack |
| `native` | The app executable (everything Rust, about 110 MB per the README) | A zstd binary delta from a recent executable, or the full compressed file |

The native component is only republished when the Rust side changes. A release that only changed
the UI points at the executable of an older release, so installed apps download just the UI.

Two crates do the work:

- [`crates/wwta-update`](../../crates/wwta-update/src/lib.rs): the release format (`manifest`),
  file tables (`files`), zstd packs and deltas (`codec`), Ed25519 signatures (`sign`), the
  installed state (`state`), the downloaded-UI layer (`overlay`), the app-side client (`client`,
  feature `client`) and the CI-side publisher (`publish` and the `wwta-release` binary, feature
  `publish`).
- [`src-tauri/src/updater.rs`](../../src-tauri/src/updater.rs): everything the desktop app does
  with it: the early-startup hand-off and rollback, serving the downloaded UI, background checks,
  staging, and the Tauri commands.

```mermaid
flowchart LR
    subgraph CI["GitHub Actions (ci.yml)"]
        META["meta: channel, build, tag, native_id"] --> APP["app: build per platform"]
        APP --> PUB["publish: wwta-release"]
    end
    PUB -->|"installers, packs, deltas"| REL["release vX.Y.Z-build.N"]
    PUB -->|"channel.json, history.json"| CH["release channel-stable / channel-nightly"]
    CH -->|"1. fetch + verify signature"| UPD["updater.rs in the app"]
    REL -->|"2. download blobs by SHA-256"| UPD
    UPD -->|"3. stage"| DIR["updates/ folder"]
    DIR -->|"4. reload or restart"| RUN["running app"]
```

CI builds every platform, then `wwta-release` turns the builds into update files and a signed
manifest. The files go into the build's own release. The manifest (`channel.json`) goes into a
fixed "pointer" release per channel. The app reads the pointer, verifies it, downloads what it
needs from the build release, stages it in its `updates` folder, and switches over on reload or
restart.

## Which builds update themselves

Update support is compiled in. `build_info()` in `updater.rs` returns nothing (so the app never
checks) unless all of these were set at build time:

| Compile-time variable | Set by | Meaning |
|---|---|---|
| `WWTA_CHANNEL` | CI `meta` job | Must be `stable` or `nightly`. Local builds are `dev` or `local`; PR builds are `ci`. |
| `WWTA_BUILD` | CI | The workflow run number; it only grows, so it orders builds |
| `WWTA_NATIVE_ID` | CI | Fingerprint of the native sources (see below) |
| `WWTA_UPDATE_PUBKEY` | Repo variable | Ed25519 public key; manifests must be signed with its private half |
| `WWTA_UPDATE_REPO` | CI | `owner/name` to read releases from (defaults to the upstream repo) |

The platform must also be one of `windows-x64`, `linux-x64`, `macos-arm64` or `macos-x64`
(`manifest::current_platform`). [`build.rs`](../../src-tauri/build.rs) forwards these variables
(also from a local `.env`, see `.env.example`) and writes `frontend-files.json`: the table of
every file in `dist/` with its SHA-256, which the updater compiles in to know which UI files the
executable already contains.

**The native id.** The CI `meta` job hashes the git index entries (`git ls-files -s`) of
`Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.cargo`, `crates`, `src-tauri`, `assets`, the
native setup action and `ci.yml`, plus the channel, version, repository and the compiled-in keys.
The first 16 hex characters are the `native_id`. Two builds with the same id have
interchangeable executables, so only the UI needs to ship.

## The release format

[`manifest.rs`](../../crates/wwta-update/src/manifest.rs) defines what a channel publishes.

```mermaid
classDiagram
    class Envelope {
        manifest: String
        signature: Option~String~
    }
    class Manifest {
        schema: u32
        channel: String
        build: u64
        version: String
        tag: String
        notes_url: String
        platforms: map
    }
    class Platform {
        installer_url: Option~String~
    }
    class Native {
        build: u64
        native_id: String
        sha256: String
        frontend_id: String
        full: Blob
        deltas: Vec~Delta~
    }
    class Frontend {
        id: String
        build: u64
        files: Vec~FileEntry~
        full: Blob
        deltas: Vec~Delta~
    }
    class Blob {
        url: String
        sha256: String
        size: u64
    }
    Envelope --> Manifest : signed JSON string
    Manifest --> Platform : per platform
    Platform --> Native
    Platform --> Frontend
    Native --> Blob
    Frontend --> Blob
```

- `channel.json` is an `Envelope`: the manifest as a JSON *string* plus an Ed25519 signature over
  exactly those bytes. Signing the string (not re-serialized JSON) means there is no ambiguity
  about what was signed.
- A **frontend id** is the SHA-256 of its file table (`files::table_id`: every path and file hash,
  sorted). Byte-identical UIs share an id.
- `Native.frontend_id` is the UI compiled into that executable.
- Native `deltas` are keyed by the SHA-256 of the executable they apply to. Frontend `deltas` are
  keyed by the frontend id they start from.
- Every `Blob` is pinned by SHA-256 and size. Because the manifest is signed, the signature covers
  every file it points to.
- `history.json`, stored next to `channel.json`, lists recent frontends and executables for the
  publisher. The app never reads it.

## On the app: check, download, verify, stage

### When checks run

`spawn_checks` waits 20 seconds after launch (`FIRST_CHECK`) and then checks every 6 hours
(`CHECK_EVERY`) while **Settings → Updates → Update automatically** (`Settings.auto_update`) is
on. `save_settings` also triggers `check_soon` when the user turns automatic updates on or
switches channel (`Settings.update_channel`, empty meaning "the channel this build came from").
The Settings page can check by hand through the `check_for_updates` command.

### The check, step by step

```mermaid
sequenceDiagram
    participant App as Updater check
    participant GH as GitHub releases
    participant Disk as updates/ folder
    App->>App: take busy lock and update.lock (one copy at a time)
    App->>GH: GET channel-NAME/channel.json (max 4 MiB)
    App->>App: verify Ed25519 signature, schema, channel
    App->>App: plan(): what changed? skip bad builds
    alt nothing to do
        App-->>App: state upToDate
    else cannot replace the executable
        App-->>App: state manual (installer or release page link)
    else download
        App->>GH: download frontend pack (delta or full)
        App->>Disk: assemble overlay dir, check every file hash
        App->>GH: download native delta (or full file)
        App->>App: apply zstd patch, check SHA-256
        App->>Disk: write new executable, record it in state.json
        App-->>App: state ready (reload or restart)
    end
```

1. **Lock.** `check` holds an in-process lock and an `update.lock` file, so only one running copy
   of the app updates at a time. If an executable is already staged and waiting for a restart, it
   does nothing more.
2. **Fetch and verify.** `client::fetch_manifest` downloads `channel.json` from
   `https://github.com/<repo>/releases/download/channel-<channel>/channel.json` (the
   `WWTA_UPDATE_MANIFEST_URL` environment variable overrides this for testing). It reads at most
   4 MiB, refuses a manifest without a signature, verifies the signature with the compiled-in
   public key (`sign::verify`), refuses a newer `schema` than it knows, and checks that the
   manifest is for the channel it asked for.
3. **Plan.** `client::plan` compares the manifest with what is running (`Local`):
   - On the same channel, a build that isn't newer means "up to date". When the user switched
     channel, the other channel's newest build is installed even if its number is lower.
   - The native component is needed when `native_id` differs.
   - The frontend is needed when its id differs from the UI that will be served afterwards (the
     new executable's compiled-in UI if the executable changes, otherwise the current one).
   - If either needed component comes from a build listed in `bad_builds` (it failed to start
     before), nothing is offered.
4. **Can we replace the executable?** `can_replace_executable` allows it on Linux. On macOS it
   returns a "manual" result (the app links to the new disk image). On Windows it requires the
   per-user NSIS install and a writable install folder; an MSI install gets a link to the release
   page instead.
5. **Download.** `client::download` stores each blob as `downloads/<sha256>`. It resumes a partial
   `.part` file with an HTTP `Range` request, never accepts more bytes than the signed size,
   retries up to five times with growing pauses, and finally checks the SHA-256. A mismatch
   deletes the file.
6. **Stage the UI** (`client::stage_frontend`). If a delta from the UI in use exists, it downloads
   that pack; otherwise the full pack. `assemble` then builds the overlay folder file by file.
   Each file comes from the pack, or from content this machine already has with the same hash (the
   running overlay or the compiled-in assets). Files identical to the compiled-in ones are not
   written at all when the same executable will serve them. Every file is checked against its
   hash, paths are checked to stay inside the folder (`files::safe_rel_path`), and the folder is
   written as `<name>.partial` and renamed when complete. A failed delta falls back to the full
   pack.
7. **Stage the executable** (`client::stage_native`). It hashes the running executable and looks
   for a delta from that exact hash. If one exists, it downloads the patch and applies it
   (`codec::apply_patch`, the same format as `zstd --patch-from`). If the result's SHA-256 does not
   match the manifest, or there is no delta, it downloads the full compressed executable,
   decompresses it and checks its hash. The new file is written, synced to disk, made executable
   (Unix) and renamed into place.
8. **Record.** Only after everything is downloaded does `check_inner` write the result into
   `state.json` (see below). If the user switched channel during the download (`wanted()`), it
   stops with "the update channel changed during the download" and checks again once.
9. **Report.** The status (`UpdateStatus`) is sent to the UI on the `update://status` event. Its
   `state` is one of `idle`, `checking`, `downloading`, `ready`, `upToDate`, `manual`, `offline`
   or `error`. Being offline is normal for this app and is not shown as an error. A failed check
   never hides an update that is already downloaded. A successful download also records an
   `update downloaded` analytics event (builds, which components, bytes, channel).

### Applying the update

The `apply_update` command calls `Updater::apply`:

- **UI-only update:** the staged overlay becomes the active one and the command returns `true`.
  [`src/store/updates.ts`](../../src/store/updates.ts) then calls `window.location.reload()`, and
  the reloaded page is served from the new files. No restart is needed.
- **New executable:** the app releases its instance lock and restarts. The new executable takes
  over during early startup (next section).

## Platform differences

| Platform | Where the new executable goes | How it takes over |
|---|---|---|
| Linux (AppImage, deb, rpm) | `updates/native/<build>/<exe name>` | The installed executable starts, sees the newer one in `state.json`, and replaces its own process with it (`exec`) before anything else runs |
| Windows (per-user NSIS install) | Written as `<exe>.new`, then swapped in place | The running file is renamed to `<exe>.old` (Windows allows renaming a running executable, not overwriting it) and `<exe>.new` takes its name. The old file stays until the new one has opened a window. |
| Windows (MSI) | Not updated in place | Status `manual` with a link to the release page |
| macOS | Not updated in place yet | UI updates install themselves; app-core updates link to the new disk image |

On Linux inside an AppImage, the hand-off adds the AppImage's `usr/lib` to `LD_LIBRARY_PATH` so
the downloaded executable finds the bundled libraries, and restores the original value before
the app starts other programs. Per the README, deltas apply to executables the updater installed
itself and to the published executable; an AppImage or `.rpm` install gets one full download at
its first app-core update. The publisher stamps the published executable with the installer type
that can update in place (`NSS` on Windows, `DEB` on Linux; `publish::set_bundle_type`) so it is
byte-identical to an installed one and deltas apply.

## Early startup: hand-off and rollback

`updater::early` is the first thing `run()` in [`lib.rs`](../../src-tauri/src/lib.rs) does
(after the GPU probe check), before crash reporting and before Tauri is built, because it may
replace the process. It does nothing inside Sentry's crash-reporter process.

```mermaid
flowchart TD
    START["run() starts"] --> EARLY["updater::early"]
    EARLY --> LOCK["lock state.lock, try instances.lock (alone?)"]
    LOCK --> OS{"Linux?"}
    OS -->|"yes"| HAND["linux_handover: newer exe staged?"]
    HAND -->|"yes, not failed"| EXEC["count a boot, exec the new exe"]
    HAND -->|"no / failed 3 times"| UI
    OS -->|"no"| SWAP["check_swap after an in-place swap"]
    SWAP -->|"verified"| DEL["delete exe.old"]
    SWAP -->|"failed 3 times"| BACK["put exe.old back, mark build bad, relaunch"]
    SWAP --> UI
    DEL --> UI["frontend overlay: load and check hashes"]
    UI --> GC["if alone: remove old overlays, week-old downloads, unused exes"]
    GC --> WRAP["wrap_assets: serve overlay over compiled-in UI"]
```

### Counting boots

Every installed component starts **unverified** in `state.json`. Each launch that uses it adds
one to its `boots`. When the UI has rendered, it calls the `mark_update_healthy` command
(from `useInitialLoad` in [`useAppEffects.ts`](../../src/hooks/useAppEffects.ts)), and
`State::mark_verified` marks the components *this process is running* as verified. A component
that is still unverified after `MAX_BOOTS` (3) launches is rolled back and its build is added to
`bad_builds`, so it is never offered again.

```mermaid
stateDiagram-v2
    [*] --> Staged: download finished, written to state.json
    Staged --> Unverified: next launch uses it (boots + 1)
    Unverified --> Unverified: launch without the UI coming up
    Unverified --> Verified: UI rendered, mark_update_healthy
    Unverified --> RolledBack: 3 launches without the UI
    RolledBack --> [*]: build added to bad_builds
    Verified --> [*]: backup deleted at next launch
```

Launches only count when no other copy of the app is running (the `instances.lock` file is held
shared by every running copy; a new copy that can lock it exclusively is alone). Clicking the
icon several times during a slow first start therefore doesn't count as failures.

What rolling back means for each component:

- **UI overlay:** forget it; the compiled-in UI is served again.
- **Linux executable:** don't hand over; the installed executable keeps running. A staged
  executable that is older than or equal to the running build on the same channel is dropped
  (a newer version was installed over it).
- **Windows swap:** rename the new executable to `<exe>.bad`, rename `<exe>.old` back, mark the
  build bad, start the restored executable and exit. If the second rename fails, the new one is put
  back so the install never ends up without an executable. As the README notes, an executable
  that crashes before any of the app's code runs can't roll itself back.

A UI overlay is only used with the executable it was made for: it is dropped if its `native_id`
differs from the running executable's, or if its build is not newer than the executable's own.

### Serving the downloaded UI

Tauri normally serves the UI from assets compiled into the executable. `wrap_assets` replaces
them with `OverlayAssets`: when an overlay is active, each request is answered from the overlay
folder, or from the compiled-in asset when the overlay's manifest says the file is identical
(`Lookup::Embedded`). `Overlay::load` checks every file on disk against its hash before use.

Tauri adds hashes of inline scripts and styles to the page's Content-Security-Policy (CSP) at
compile time, and only for the compiled-in HTML. Downloaded HTML therefore must not contain inline
`<script>` or `<style>`; the publisher refuses such a build (`check_html` in
[`publish.rs`](../../crates/wwta-update/src/publish.rs)).

## The updates folder

`updates_dir` is `<local data dir>/com.whatwasthatabout.desktop/updates` (the non-roaming profile
on Windows; `~/.local/share/com.whatwasthatabout.desktop/updates` on Linux).

| Path | What it is |
|---|---|
| `state.json` | `State`: the frontend overlay, the Linux native overlay, the Windows swap record, and `bad_builds`. Saved via a temp file, synced, then renamed. |
| `state.lock` | Held briefly while reading or saving `state.json` |
| `instances.lock` | Held shared by every running copy; used to tell whether this copy is alone |
| `update.lock` | Only one copy checks and downloads at a time |
| `frontend/<id prefix>/` | A UI overlay: changed files plus `manifest.json` (id, build, full file table) |
| `native/<build>/<exe>` | A downloaded executable (Linux) |
| `downloads/` | Blobs being downloaded (`<sha256>.part`); cleared after staging; leftovers older than a week are removed |

## Publishing a release (CI)

Releases are made by [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml). Pushes to
`main` publish to the `stable` channel; pushes to `dev` publish to `nightly` (marked
pre-release). Pull requests build with channel `ci` and publish nothing.

```mermaid
flowchart TD
    M["meta: channel, build = run number, tag, native_id, require signing key"] --> A["app (4 platforms): pnpm tauri build"]
    M --> F["frontend, core, cli jobs"]
    A --> U["upload installers + update-input (dist, executable, installer name)"]
    U --> P["publish job"]
    F --> P
    P --> P1["download channel.json + history.json from channel-NAME"]
    P1 --> P2["wwta-release needed-blobs, curl old executables"]
    P2 --> P3["wwta-release publish (packs, deltas, signed manifest)"]
    P3 --> P4["wwta-release verify"]
    P4 --> P5["create release vVERSION-build.N with all assets"]
    P5 --> P6["upload history.json, then channel.json to channel-NAME"]
```

1. **meta** decides the channel, build number (`github.run_number`), version (from
   `package.json`), tag (`v<version>-build.<n>` for stable, `v<version>-<channel>.<n>`
   otherwise) and native id. For stable and nightly it fails early if the
   `WWTA_UPDATE_SIGNING_KEY` secret or the `WWTA_UPDATE_PUBKEY` variable is missing, because apps
   built without the public key would never update.
2. **app** builds each platform with the update variables compiled in, uploads the installers,
   and uploads an `update-input` artifact: `dist/`, the executable exactly as installed, and the
   name of the installer offered to installs that can't update in place (`*-setup.exe`,
   `*.AppImage` or `*.dmg`).
3. **publish** runs after all jobs pass. It fetches the channel's current `channel.json` and
   `history.json`, downloads the executables that deltas will be built from
   (`wwta-release needed-blobs`), runs `wwta-release publish`, checks the result with
   `wwta-release verify`, and creates the release with every installer, CLI binary and update
   file.
4. **Last**, it uploads `history.json` and then `channel.json` to the `channel-<name>` pre-release.
   Doing this last means apps never see a manifest whose files aren't uploaded yet. Don't delete
   the `channel-*` releases.

### What `wwta-release publish` builds

[`publish.rs`](../../crates/wwta-update/src/publish.rs) processes each platform in parallel:

- **Frontend.** If the UI's id equals the previous manifest's, the entry is reused. Otherwise it
  writes a full pack `frontend-<id>.tar.zst` and, for each of up to 8 recent frontends in the
  history (`FRONTEND_DELTAS`), a delta pack `frontend-<old>-to-<new>.tar.zst` holding only files
  whose hash the old one lacked. A delta that isn't smaller than the full pack is skipped.
- **Native.** If the native id is unchanged, the entry is reused (pointing at the older release).
  Otherwise it stamps the bundle type, writes `native-<platform>-<build>.zst`, and builds deltas
  `native-<platform>-<old build>-to-<build>.patch.zst` from up to 2 recent executables
  (`NATIVE_DELTAS`). A missing or damaged base executable only costs that delta.
- **Safety checks.** It refuses to publish a build number not newer than the channel's current
  one (so a re-run of an old CI run can't move the channel back), verifies the previous
  manifest's signature before reusing its entries, and only accepts history hashes that look like
  SHA-256 and `https://` URLs.
- **Signing.** The manifest is signed with `WWTA_UPDATE_SIGNING_KEY` (base64 PKCS#8 Ed25519 key).
  `--unsigned` exists only for local experiments; apps refuse unsigned manifests.

Compression uses zstd level 19 by default (`--level`), with long-distance matching and a window
large enough to reference a whole executable (`codec::window_log`). Executable deltas are also made
at level 3, and the smaller one is published: level 19 wins when much changed, but can miss long
matches when little did.

### One-time setup

```sh
cargo run -p wwta-update --features publish --bin wwta-release -- keygen
```

Store the printed private key as the repository secret `WWTA_UPDATE_SIGNING_KEY` and the public
key as the repository variable `WWTA_UPDATE_PUBKEY`. Keep `ci.yml`'s name: build numbers are its
run numbers.

### Testing

```sh
cargo test -p wwta-update --all-features
```

The tests cover planning (`client.rs`), assembling an overlay from a pack plus local files,
signatures, packs and deltas (`codec.rs`), state verification (`state.rs`) and the publisher.

## Where to look in the code

| File | What's there |
|---|---|
| [`crates/wwta-update/src/manifest.rs`](../../crates/wwta-update/src/manifest.rs) | Release format, channel URL, platform names, version strings |
| [`crates/wwta-update/src/client.rs`](../../crates/wwta-update/src/client.rs) | Fetch and verify the manifest, plan, resumable download, stage UI and executable |
| [`crates/wwta-update/src/codec.rs`](../../crates/wwta-update/src/codec.rs) | zstd compression, binary patches, tar.zst packs |
| [`crates/wwta-update/src/files.rs`](../../crates/wwta-update/src/files.rs) | File tables, frontend ids, safe paths |
| [`crates/wwta-update/src/overlay.rs`](../../crates/wwta-update/src/overlay.rs) | A downloaded UI layered over the compiled-in one |
| [`crates/wwta-update/src/state.rs`](../../crates/wwta-update/src/state.rs) | `state.json`, boot counting, verification, bad builds |
| [`crates/wwta-update/src/sign.rs`](../../crates/wwta-update/src/sign.rs) | Ed25519 key generation, signing, verification |
| [`crates/wwta-update/src/publish.rs`](../../crates/wwta-update/src/publish.rs) | Building packs, deltas and the manifest in CI |
| [`crates/wwta-update/src/bin/wwta-release.rs`](../../crates/wwta-update/src/bin/wwta-release.rs) | `keygen`, `needed-blobs`, `publish`, `verify` |
| [`src-tauri/src/updater.rs`](../../src-tauri/src/updater.rs) | Early startup, rollback, `OverlayAssets`, checks, staging, apply |
| [`src-tauri/build.rs`](../../src-tauri/build.rs) | Embeds the frontend file table, forwards build variables |
| [`src-tauri/src/commands.rs`](../../src-tauri/src/commands.rs) | `get_update_status`, `check_for_updates`, `apply_update`, `mark_update_healthy` |
| [`src/store/updates.ts`](../../src/store/updates.ts) | Frontend update state, install (reload or restart) |
| [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) | Build matrix and the publish job |

## See also

- [Settings and privacy (user guide)](Privacy.md)
- [Architecture](Architecture-reference.md)
- [Development](Development-reference.md)
- [Telemetry](Telemetry-reference.md)
