# How updates work

## In short

Most changes to the app are to the interface, which is small. So the app treats the interface and the engine as two separate parts and downloads only what changed. An interface update is usually a couple of hundred KB. An engine update is a few MB, because the app downloads the difference between the old and the new file instead of the whole 110 MB.

```mermaid
flowchart TD
    t["20 s after launch,<br/>then every 6 hours"] --> m["Get channel.json"]
    m --> sig{"Signature valid?"}
    sig -->|"no"| stop["Refuse it"]
    sig -->|"yes"| cmp{"What changed?"}
    cmp -->|"nothing"| done["Up to date"]
    cmp -->|"interface"| f["Download the changed files"]
    cmp -->|"engine"| n["Download the difference"]
    f --> h["Check the SHA-256"]
    n --> h
    h --> rl["Ready: reload the window"]
    h --> rs["Ready: restart the app"]
```

## Channels

A push to `main` publishes a stable release, and a push to `dev` a nightly one. Each channel has a special release on GitHub, `channel-stable` and `channel-nightly`, that holds one small file called `channel.json`. It names the newest build and where its pieces are. **Don't delete those two releases.** Every installed app reads them.

## The two parts

**The interface** is a set of files. `channel.json` lists each one with its hash. The app downloads a pack with the files it doesn't have and puts them in its updates folder. From then on, a small layer in front of the built-in files serves the new version of each file, and the built-in one if it hasn't changed.

**The engine** is one executable. The release contains deltas from recent versions, made with [zstd](https://facebook.github.io/zstd/). A delta plus the old file gives the new file, byte for byte. If no delta fits, the app downloads the whole file, about 25 MB compressed.

The build server decides whether the engine changed by making a fingerprint of everything that goes into it. If the fingerprint is the same as last time, the new release points at the old executable.

## Installing the engine

| System | What happens |
|---|---|
| Windows | The running `.exe` is renamed and the new one takes its place. The old one is kept until the new one has worked. Needs the `.exe` installer. |
| Linux | The new executable goes into the updates folder. The installed one hands over to it at launch, so it also works for AppImage, deb and rpm, where the installed file can't be changed. |
| macOS | The app links to the new disk image. Interface updates install themselves. |

## If an update is broken

```mermaid
flowchart TD
    i["New version installed"] --> l["Launch, and count it"]
    l --> w{"Did the window<br/>appear?"}
    w -->|"yes"| v["Keep it"]
    w -->|"no"| c{"Third failure?"}
    c -->|"no"| l
    c -->|"yes"| r["Go back to the old version,<br/>never offer this build again"]
```

A new version counts as working only once its interface has appeared on screen. Until then every launch is counted, and after three that didn't make it the app goes back. Starting the app several times at once counts as one, so impatient clicking doesn't cause a rollback.

One case isn't covered. If the new executable can't start at all on Windows, for example because a system file is missing, no code runs that could undo it. Reinstalling fixes that, and your library isn't affected.

## Why it's safe

`channel.json` is signed with a private key that only the build server has. The public key is inside the app. The app refuses a file without a valid signature. Because that file contains the SHA-256 of every download, the signature covers the downloads too. Someone who could change the files on GitHub still couldn't get the app to run them.

Builds you make yourself have no public key and never update.

## Where it is in the code

| File | What it does |
|---|---|
| [`manifest.rs`](../../crates/wwta-update/src/manifest.rs) | What `channel.json` contains |
| [`client.rs`](../../crates/wwta-update/src/client.rs) | Checking, downloading, applying |
| [`overlay.rs`](../../crates/wwta-update/src/overlay.rs) | Serving the new interface over the old one |
| [`state.rs`](../../crates/wwta-update/src/state.rs) | Counting launches and rolling back |
| [`codec.rs`](../../crates/wwta-update/src/codec.rs), [`sign.rs`](../../crates/wwta-update/src/sign.rs) | Deltas and signatures |
| [`publish.rs`](../../crates/wwta-update/src/publish.rs) | Making a release |
| [`updater.rs`](../../src-tauri/src/updater.rs) | The part inside the app |

## Every detail

The developer reference goes deeper: [Updates and releases](Updates-and-releases-reference.md).
