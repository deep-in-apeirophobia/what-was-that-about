# Building and releasing

## Build it

You need Rust, Node 22 with pnpm, CMake and a C/C++ toolchain. `rust-toolchain.toml` selects the right Rust version.

| System | Also needed |
|---|---|
| Windows | Visual Studio 2022 Build Tools (C++), the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home) with `VULKAN_SDK` set, and LLVM/Clang. Clone into a short path such as `C:\src\wwta`, because the whisper.cpp build goes over Windows' 260-character limit otherwise. |
| Linux | `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libsoup-3.0-dev libssl-dev clang libclang-dev`, plus the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home), or `libvulkan-dev` and `glslc` from a recent distribution. Ubuntu 22.04's are too old |
| macOS | The Xcode command line tools |
| NixOS | Nothing. `nix develop` gives you a shell with everything. Run the app from inside it too. |

```sh
pnpm install
pnpm tauri dev      # run the app
pnpm tauri build    # make installers, in target/release/bundle
pnpm dev            # only the interface, in a browser, with demo data
```

The first build takes several minutes. It downloads the sherpa-onnx libraries and compiles whisper.cpp.

If you're changing the interface, start with `pnpm dev`. It needs no Rust. See [working without Rust](How-the-app-shell-works.md#working-on-the-interface-without-rust).

## Test it

```sh
cargo test -p wwta-core                    # the core, no speech engines needed
cargo test -p wwta-update --all-features   # updates, deltas, signatures
pnpm test                                  # the interface
pnpm typecheck
```

The core's tests don't need the speech engines, because those are optional features. That's why they run quickly and on any computer.

## The command-line tool

`wwta` is the engine without a window. It's handy for trying a model or checking a problem file.

```sh
cargo run --release -p wwta-cli -- info
cargo run --release -p wwta-cli -- bench
cargo run --release -p wwta-cli -- install tinyasr-fa --models-dir ./models
cargo run --release -p wwta-cli -- transcribe talk.mp3 \
    --model tinyasr-fa --model-file ./models/tinyasr-fa/fa.tzf.gz
```

| Command | Does |
|---|---|
| `info` | Shows the models and the graphics cards it can use |
| `bench` | Runs the CPU test and estimates each model's speed |
| `install` | Downloads a model |
| `transcribe` | Prints a transcript. Options: `--language`, `--cpu`, `--json`, `--no-dtw` |
| `speakers` | Detects speakers |
| `decode` | Turns any supported file into a WAV |
| `convert` | Converts a Whisper model to the whisper.cpp format |

## What the build server does

```mermaid
flowchart TD
    push["Push or pull request"] --> meta["Version, channel,<br/>engine fingerprint"]
    push --> fe["Interface:<br/>types, tests, build"]
    push --> co["Core:<br/>format, lints, tests"]
    push --> cli["Command-line tool on 4 platforms,<br/>transcribes a real clip"]
    meta --> app["App and installers<br/>on 4 platforms<br/>(3 for pull requests)"]
    fe --> pub{"main or dev?"}
    co --> pub
    cli --> pub
    app --> pub
    pub -->|"yes"| rel["Make deltas, sign,<br/>create the release"]
    rel --> chan["Point the channel at it"]
    pub -->|"no"| art["Installers as artifacts"]
```

The platforms are Windows x64, Linux x64, and macOS on Apple Silicon and Intel. The channel is updated last, so no app ever sees a release whose files aren't uploaded yet.

Every push to `main` is a stable release. There is no separate release step.

## Setting up releases in a fork

1. Make a key pair:

   ```sh
   cargo run -p wwta-update --features publish --bin wwta-release -- keygen
   ```

2. Store the private key as the repository secret `WWTA_UPDATE_SIGNING_KEY` and the public key as the repository variable `WWTA_UPDATE_PUBKEY`. Keep a copy of the private key somewhere safe. Installed apps accept only updates signed with it.
3. Push to `main` or `dev`.

Build numbers are the workflow's run numbers and must keep growing, so don't rename `ci.yml`.

Telemetry is optional. `.env.example` lists the variables. Without them the build contains none.

## Details that may surprise you

- **Linux C++ flags.** `.cargo/config.toml` sets `-D_GLIBCXX_USE_CXX11_ABI=0`. The sherpa-onnx libraries were built with the old C++ string format, and whisper.cpp is linked into the same program, so it has to match.
- **Windows runtime.** Everything links the C runtime statically, for the same reason. Vulkan is loaded only when needed, so the app starts on computers without a graphics driver.
- **Portable whisper.cpp.** The build server sets `GGML_NATIVE=OFF`. Without it, the result would only run on processors like the server's.

## Editing this wiki

The pages are in [`docs/wiki`](https://github.com/deep-in-apeirophobia/what-was-that-about/tree/main/docs/wiki) in the main repository, so a pull request can change the code and its documentation together. A workflow copies them to the GitHub wiki after a push to `main`. Edits made on the wiki itself are overwritten.

Link to other pages by file name, such as `How-search-works.md`, and to code with a relative path, such as `../../crates/wwta-core/src/search.rs`. Both work when you read the pages in the repository, and the workflow rewrites them for the wiki. New pages also need a line in `_Sidebar.md`.

## Every detail

The developer reference goes deeper: [Development](Development-reference.md) and [Updates and releases](Updates-and-releases-reference.md).
