fn main() {
    // Delay-load the Vulkan loader on Windows so the app starts on machines without GPU
    // drivers; CPU models keep working and Whisper explains that Vulkan is missing.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:vulkan-1.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }
    // whisper.cpp's Metal backend guards newer APIs with @available, which becomes a call into
    // compiler-rt (___isPlatformVersionAtLeast) when the deployment target (11.0, set by
    // `tauri build`) is older than the SDK. rustc links with -nodefaultlibs, so add it here.
    if target_os == "macos" {
        match clang_rt_osx() {
            Some(lib) => println!("cargo:rustc-link-arg-bins={}", lib.display()),
            None => println!("cargo:warning=libclang_rt.osx.a not found; linking may fail"),
        }
    }
    forward_dotenv();
    forward_app_version();
    embed_frontend_table();
    tauri_build::build()
}

/// The self-updater needs to know which frontend files are compiled in (the same `dist/`
/// that `generate_context!` embeds) to download only what changed.
fn embed_frontend_table() {
    let dist = std::path::Path::new("../dist");
    println!("cargo:rerun-if-changed=../dist");
    let files = wwta_update::files::scan_dir(dist).expect("reading ../dist");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(
        out.join("frontend-files.json"),
        serde_json::to_vec(&files).unwrap(),
    )
    .unwrap();
}

/// The app's version lives in package.json (Tauri and CI's release tags read it there), not
/// in Cargo.toml, so analytics reads it from there too.
fn forward_app_version() {
    println!("cargo:rerun-if-changed=../package.json");
    let text = std::fs::read_to_string("../package.json").expect("reading ../package.json");
    let pkg: serde_json::Value = serde_json::from_str(&text).expect("parsing ../package.json");
    let version = pkg["version"]
        .as_str()
        .expect("package.json has no version");
    println!("cargo:rustc-env=WWTA_APP_VERSION={version}");
}

/// Telemetry keys are read with `option_env!` at compile time. Let a repo-root `.env`
/// (gitignored, see `.env.example`) provide them for local builds; real environment
/// variables (CI) take precedence.
fn forward_dotenv() {
    const KEYS: &[&str] = &[
        "POSTHOG_KEY",
        "POSTHOG_HOST",
        "SENTRY_DSN",
        "WWTA_CHANNEL",
        "WWTA_BUILD",
        "WWTA_NATIVE_ID",
        "WWTA_UPDATE_REPO",
        "WWTA_UPDATE_PUBKEY",
    ];
    for k in KEYS {
        println!("cargo:rerun-if-env-changed={k}");
    }
    let path = std::path::Path::new("../.env");
    println!("cargo:rerun-if-changed=../.env");
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim().trim_matches('"'));
        if KEYS.contains(&k) && std::env::var_os(k).is_none() && !v.is_empty() {
            println!("cargo:rustc-env={k}={v}");
        }
    }
}

fn clang_rt_osx() -> Option<std::path::PathBuf> {
    let out = std::process::Command::new("cc")
        .arg("-print-resource-dir")
        .output()
        .ok()?;
    let dir = String::from_utf8(out.stdout).ok()?;
    let lib = std::path::Path::new(dir.trim()).join("lib/darwin/libclang_rt.osx.a");
    lib.exists().then_some(lib)
}
