//! Self-update from GitHub releases (see crates/wwta-update for the release format).
//!
//! The UI and the executable update separately. A UI-only release is a few hundred KB,
//! written to `<local data>/updates/frontend/` and served instead of the compiled-in assets
//! (`OverlayAssets`), and can be applied by reloading the window. A native release is a
//! binary delta against the installed executable:
//!
//! * Windows / macOS: the executable is replaced in place (the old one is kept until the new
//!   one has started once), so it needs a user-writable install (the default NSIS install).
//! * Linux: the new executable goes to `updates/native/` and the installed one (AppImage,
//!   deb, rpm) hands over to it at launch, before anything else runs.
//!
//! Only CI builds of the `stable` and `nightly` channels update themselves.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{AppHandle, Assets, Emitter, Manager, Runtime};
use wwta_update::client::{self, Local};
use wwta_update::files::{table_id, FileEntry};
use wwta_update::overlay::{Lookup, Overlay};
use wwta_update::state::{FrontendOverlay, NativeOverlay, NativeSwap, Running, State, MAX_BOOTS};

use crate::state::AppState;

pub const STATUS_EVENT: &str = "update://status";

const NATIVE_ID: Option<&str> = option_env!("WWTA_NATIVE_ID");
const REPO: &str = match option_env!("WWTA_UPDATE_REPO") {
    Some(r) => r,
    None => "deep-in-apeirophobia/what-was-that-about",
};
const PUBLIC_KEY: Option<&str> = option_env!("WWTA_UPDATE_PUBKEY");
/// Table of the frontend compiled into this executable (written by build.rs).
const EMBEDDED_FILES: &str = include_str!(concat!(env!("OUT_DIR"), "/frontend-files.json"));

const FIRST_CHECK: Duration = Duration::from_secs(20);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Debug, Clone, Copy)]
struct BuildInfo {
    channel: &'static str,
    /// Manifests must be signed with this key; builds without one never update.
    public_key: &'static str,
    build: u64,
    native_id: &'static str,
    platform: &'static str,
}

fn build_info() -> Option<BuildInfo> {
    let channel = crate::telemetry::CHANNEL;
    if channel != "stable" && channel != "nightly" {
        return None;
    }
    Some(BuildInfo {
        channel,
        public_key: PUBLIC_KEY.filter(|k| !k.trim().is_empty())?,
        build: crate::telemetry::native_build()?,
        native_id: NATIVE_ID.filter(|s| !s.trim().is_empty())?,
        platform: wwta_update::manifest::current_platform()?,
    })
}

fn embedded_files() -> Vec<FileEntry> {
    serde_json::from_str(EMBEDDED_FILES).unwrap_or_default()
}

/// Large downloads belong in the local (non-roaming) profile on Windows.
fn updates_dir(identifier: &str) -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join(identifier).join("updates"))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

// ------------------------------------------------------------------ launch

/// What `early` decided, handed to the app.
#[derive(Default)]
pub struct Early {
    dir: Option<PathBuf>,
    overlay: Option<Arc<Overlay>>,
    /// Shared lock held while this copy of the app runs (see `claim_instance`).
    instance: Option<std::fs::File>,
}

/// Runs first thing in `main`: hands over to a downloaded executable (Linux), rolls back
/// updates that keep failing to start, and opens the downloaded UI. May replace the process.
pub fn early(identifier: &str) -> Early {
    // Sentry's crash reporter re-runs this executable and everything before `sentry::init`;
    // it must not count launches or roll anything back.
    if std::env::var_os("_SENTRY_CRASH_REPORTER_SERVER").is_some() {
        return Early::default();
    }
    let (Some(info), Some(dir)) = (build_info(), updates_dir(identifier)) else {
        return Early::default();
    };
    // Held while deciding (an exec or a rollback releases it); another copy may be saving.
    let state_guard = state_lock(&dir);
    // Launches count towards rolling back an unverified update only when no other copy is
    // running: several clicks during a slow first start aren't failures. Every running copy
    // holds `instances.lock` shared; a lone copy also cleans up downloads below.
    let instance = lock_file(&dir, "instances.lock");
    let alone = instance.as_ref().is_some_and(|f| f.try_lock().is_ok());
    let mut st = State::load(&dir);
    let exe = tauri::utils::platform::current_exe().ok();

    #[cfg(target_os = "linux")]
    if let Some(exe) = &exe {
        linux_handover(&dir, &mut st, info, exe, alone);
    }
    #[cfg(not(target_os = "linux"))]
    if let Some(exe) = &exe {
        check_swap(&dir, &mut st, info, exe, alone);
    }

    let embedded = embedded_files();
    let mut overlay = None;
    if let Some(f) = st.frontend.clone() {
        if f.native_id != info.native_id || f.build <= info.build {
            st.frontend = None;
        } else if alone && !f.verified && f.boots >= MAX_BOOTS {
            st.mark_bad(f.build);
            st.frontend = None;
        } else {
            match Overlay::load(&dir.join("frontend").join(&f.dir), &embedded) {
                Ok(o) => {
                    if let Some(f) = st.frontend.as_mut().filter(|f| alone && !f.verified) {
                        f.boots += 1;
                    }
                    overlay = Some(Arc::new(o));
                }
                Err(e) => {
                    eprintln!("ignoring the downloaded UI: {e:#}");
                    st.frontend = None;
                }
            }
        }
    }
    let _ = st.save(&dir);
    drop(state_guard);
    if alone {
        collect_garbage(&dir, &st);
    }
    let instance = instance.filter(|f| {
        let _ = f.unlock();
        f.lock_shared().is_ok()
    });
    Early {
        dir: Some(dir),
        overlay,
        instance,
    }
}

/// Serializes reading and saving `state.json` across running copies of the app. Held briefly
/// (never across a download).
fn state_lock(dir: &Path) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(dir);
    let f = lock_file(dir, "state.lock")?;
    f.lock().ok()?;
    Some(f)
}

fn lock_file(dir: &Path, name: &str) -> Option<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(name))
        .ok()
}

/// Start the downloaded executable instead of this one, if it is newer.
#[cfg(target_os = "linux")]
fn linux_handover(dir: &Path, st: &mut State, info: BuildInfo, exe: &Path, alone: bool) {
    use std::os::unix::process::CommandExt;

    // An overlay handing over started with a library path pointing into the AppImage;
    // don't pass it on to programs this process starts.
    if let Some(orig) = std::env::var_os("WWTA_ORIG_LD_LIBRARY_PATH") {
        if orig.is_empty() {
            std::env::remove_var("LD_LIBRARY_PATH");
        } else {
            std::env::set_var("LD_LIBRARY_PATH", orig);
        }
        std::env::remove_var("WWTA_ORIG_LD_LIBRARY_PATH");
    }
    let Some(n) = st.native.clone() else {
        return;
    };
    if same_file(exe, &n.path) {
        return;
    }
    let failed = alone && !n.verified && n.boots >= MAX_BOOTS;
    // An older build of the same channel: a newer version was installed over it. (An older
    // build of another channel is the user switching channels.)
    let superseded = (n.channel.is_empty() || n.channel == info.channel) && n.build <= info.build;
    if superseded || failed || !n.path.is_file() {
        if failed {
            st.mark_bad(n.build);
        }
        st.native = None;
        let _ = st.save(dir);
        return;
    }
    if let Some(n) = st.native.as_mut().filter(|n| alone && !n.verified) {
        n.boots += 1;
    }
    let _ = st.save(dir);
    let mut cmd = std::process::Command::new(&n.path);
    cmd.args(std::env::args_os().skip(1));
    // Inside an AppImage the executable finds its bundled libraries relative to itself.
    if let Some(appdir) = std::env::var_os("APPDIR") {
        let orig = std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
        let mut paths = vec![PathBuf::from(appdir).join("usr/lib")];
        paths.extend(std::env::split_paths(&orig));
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("LD_LIBRARY_PATH", joined);
            cmd.env("WWTA_ORIG_LD_LIBRARY_PATH", orig);
        }
    }
    let e = cmd.exec();
    eprintln!("couldn't start the updated executable: {e}");
}

/// After an in-place replacement: drop the backup once the new executable has worked, or put
/// it back if the new one keeps failing.
#[cfg(not(target_os = "linux"))]
fn check_swap(dir: &Path, st: &mut State, info: BuildInfo, exe: &Path, alone: bool) {
    let _ = std::fs::remove_file(sibling(exe, "bad"));
    let Some(s) = st.swap.clone() else {
        return;
    };
    // Only the sole running copy cleans up: another may still run the previous executable
    // (the backup), and must not erase the record of the new one.
    if !alone {
        return;
    }
    if s.build != info.build || !same_file(exe, &s.exe) {
        // Reinstalled over the swapped executable: its backup is stale.
        if same_file(exe, &s.exe) {
            let _ = std::fs::remove_file(&s.backup);
        }
        st.swap = None;
        return;
    }
    if s.verified {
        let _ = std::fs::remove_file(&s.backup);
        st.swap = None;
        return;
    }
    if s.boots < MAX_BOOTS {
        if let Some(s) = st.swap.as_mut() {
            s.boots += 1;
        }
        return;
    }
    let bad = sibling(exe, "bad");
    if s.backup.is_file() && std::fs::rename(exe, &bad).is_ok() {
        if std::fs::rename(&s.backup, exe).is_ok() {
            st.mark_bad(s.build);
            st.swap = None;
            st.frontend = None;
            let _ = st.save(dir);
            let _ = std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .spawn();
            std::process::exit(0);
        }
        // Never leave the install without an executable.
        let _ = std::fs::rename(&bad, exe);
    }
}

/// `what-was-that-about.exe` -> `what-was-that-about.exe.<ext>`
fn sibling(exe: &Path, ext: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(ext);
    exe.with_file_name(name)
}

fn collect_garbage(dir: &Path, st: &State) {
    let keep_frontend = st.frontend.as_ref().map(|f| f.dir.as_str());
    if let Ok(entries) = std::fs::read_dir(dir.join("frontend")) {
        for e in entries.flatten() {
            if Some(e.file_name().to_string_lossy().as_ref()) != keep_frontend {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    // Partial downloads resume across launches, but not forever.
    if let Ok(entries) = std::fs::read_dir(dir.join("downloads")) {
        let week = std::time::Duration::from_secs(7 * 24 * 3600);
        for e in entries.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > week);
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let keep_native = st.native.as_ref().and_then(|n| n.path.parent());
    if let Ok(entries) = std::fs::read_dir(dir.join("native")) {
        for e in entries.flatten() {
            if keep_native.is_none_or(|k| !same_file(k, &e.path())) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

// ------------------------------------------------------------------ assets

pub type ActiveOverlay = Arc<RwLock<Option<Arc<Overlay>>>>;

/// Serves the downloaded UI where it differs from the compiled-in one.
pub struct OverlayAssets<R: Runtime> {
    pub embedded: Arc<dyn Assets<R>>,
    pub active: ActiveOverlay,
}

impl<R: Runtime> Assets<R> for OverlayAssets<R> {
    fn setup(&self, app: &tauri::App<R>) {
        self.embedded.setup(app)
    }

    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        let overlay = self.active.read().unwrap().clone();
        let Some(overlay) = overlay else {
            return self.embedded.get(key);
        };
        match overlay.get(key.as_ref().trim_start_matches('/'))? {
            Lookup::Disk(bytes) => Some(Cow::Owned(bytes)),
            Lookup::Embedded => self.embedded.get(key),
        }
    }

    fn iter(&self) -> Box<AssetsIter<'_>> {
        self.embedded.iter()
    }

    fn csp_hashes(&self, html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        // Hashes are computed at compile time for the compiled-in HTML only. Updated HTML has
        // no inline scripts or styles (the publisher refuses them), so it needs none.
        let from_disk = self.active.read().unwrap().as_ref().is_some_and(|o| {
            matches!(
                o.get(html_path.as_ref().trim_start_matches('/')),
                Some(Lookup::Disk(_))
            )
        });
        if from_disk {
            Box::new(std::iter::empty())
        } else {
            self.embedded.csp_hashes(html_path)
        }
    }
}

/// Stand-in while swapping the context's assets.
pub struct NoAssets;

impl<R: Runtime> Assets<R> for NoAssets {
    fn get(&self, _: &AssetKey) -> Option<Cow<'_, [u8]>> {
        None
    }
    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }
    fn csp_hashes(&self, _: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

/// Wrap the context's compiled-in assets so a downloaded UI can be layered over them.
pub fn wrap_assets<R: Runtime>(context: &mut tauri::Context<R>, early: Early) -> Updater {
    let embedded: Arc<dyn Assets<R>> = Arc::from(context.set_assets(Box::new(NoAssets)));
    let active: ActiveOverlay = Arc::new(RwLock::new(early.overlay));
    context.set_assets(Box::new(OverlayAssets {
        embedded: embedded.clone(),
        active: active.clone(),
    }));
    let reader = embedded.clone();
    Updater::new(
        early.dir,
        early.instance,
        active,
        Arc::new(move |path: &str| reader.get(&AssetKey::from(path)).map(|b| b.into_owned())),
    )
}

// ------------------------------------------------------------------ status and checks

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Available {
    pub build: u64,
    pub version: String,
    pub notes_url: String,
    pub download_bytes: u64,
    /// Applying needs a restart (new executable) rather than a reload.
    pub restart: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    /// False for builds that don't update themselves (local and PR builds).
    pub supported: bool,
    /// Channel this build came from.
    pub channel: Option<String>,
    /// Newest build in use (the UI may be newer than the executable).
    pub build: Option<u64>,
    pub native_build: Option<u64>,
    /// "idle" | "checking" | "downloading" | "ready" | "upToDate" | "manual" | "offline" | "error"
    pub state: String,
    pub available: Option<Available>,
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// "manual": where to download the installer.
    pub manual_url: Option<String>,
    pub error: Option<String>,
    /// Unix milliseconds.
    pub last_checked: Option<u64>,
    /// Builds that failed to start and were rolled back (never offered again).
    pub rolled_back: Vec<u64>,
}

type EmbeddedReader = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

pub struct Updater {
    dir: Option<PathBuf>,
    /// Released before a restart, so the new process sees itself as the only copy.
    instance: Mutex<Option<std::fs::File>>,
    info: Option<BuildInfo>,
    embedded: Vec<FileEntry>,
    embedded_id: String,
    read_embedded: EmbeddedReader,
    active: ActiveOverlay,
    /// Staged UI-only update, applied by `apply` without a restart.
    staged: Mutex<Option<Arc<Overlay>>>,
    status: Mutex<UpdateStatus>,
    busy: tokio::sync::Mutex<()>,
}

impl Updater {
    fn new(
        dir: Option<PathBuf>,
        instance: Option<std::fs::File>,
        active: ActiveOverlay,
        read_embedded: EmbeddedReader,
    ) -> Self {
        let info = build_info().filter(|_| dir.is_some());
        let embedded = embedded_files();
        let embedded_id = table_id(&embedded);
        let u = Self {
            dir,
            instance: Mutex::new(instance),
            info,
            embedded,
            embedded_id,
            read_embedded,
            active,
            staged: Mutex::default(),
            status: Mutex::default(),
            busy: tokio::sync::Mutex::new(()),
        };
        let build = u.effective_build();
        *u.status.lock().unwrap() = UpdateStatus {
            supported: info.is_some(),
            channel: info.map(|i| i.channel.to_string()),
            build,
            native_build: info.map(|i| i.build),
            state: "idle".into(),
            rolled_back: u
                .dir
                .as_deref()
                .map(|d| State::load(d).bad_builds)
                .unwrap_or_default(),
            ..Default::default()
        };
        u
    }

    fn effective_build(&self) -> Option<u64> {
        let native = self.info?.build;
        let overlay = self.active.read().unwrap().as_ref().map_or(0, |o| o.build);
        Some(native.max(overlay))
    }

    pub fn status(&self) -> UpdateStatus {
        self.status.lock().unwrap().clone()
    }

    fn set(&self, app: &AppHandle, f: impl FnOnce(&mut UpdateStatus)) {
        let s = {
            let mut s = self.status.lock().unwrap();
            f(&mut s);
            s.clone()
        };
        let _ = app.emit(STATUS_EVENT, s);
    }

    /// The UI has rendered: whatever update is in use works.
    pub fn mark_healthy(&self) {
        let Some(dir) = &self.dir else { return };
        let _lock = state_lock(dir);
        let mut st = State::load(dir);
        let exe = tauri::utils::platform::current_exe().ok();
        let running = Running {
            frontend_id: self.active.read().unwrap().as_ref().map(|o| o.id.clone()),
            native_build: self.info.map_or(0, |i| i.build),
            native_overlay: st
                .native
                .as_ref()
                .zip(exe.as_deref())
                .is_some_and(|(n, exe)| same_file(exe, &n.path)),
        };
        if st.mark_verified(&running) {
            let _ = st.save(dir);
        }
    }

    /// Check, then download and stage whatever the channel's newest build needs.
    pub async fn check(&self, app: &AppHandle) -> UpdateStatus {
        let Some(info) = self.info else {
            return self.status();
        };
        let Ok(_guard) = self.busy.try_lock() else {
            return self.status();
        };
        // One running copy updates at a time: two would swap the same executable.
        let _lock = self
            .dir
            .as_deref()
            .and_then(|d| lock_file(d, "update.lock"));
        if _lock.as_ref().is_some_and(|f| f.try_lock().is_err()) {
            return self.status();
        }
        // A staged executable takes over at the next launch; nothing more until then.
        if self.status().available.is_some_and(|a| a.restart) && self.status().state == "ready" {
            return self.status();
        }
        // A failed check mustn't hide an update that is already downloaded.
        let prior = self.status();
        let ready_before = (prior.state == "ready")
            .then_some(prior.available)
            .flatten();
        self.set(app, |s| {
            s.state = "checking".into();
            s.error = None;
        });
        let mut result = self.check_inner(app, info).await;
        if matches!(&result, Err(e) if e.to_string() == CHANNEL_CHANGED) {
            result = self.check_inner(app, info).await;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .ok();
        let rolled_back = self
            .dir
            .as_deref()
            .map(|d| State::load(d).bad_builds)
            .unwrap_or_default();
        self.set(app, |s| {
            s.last_checked = now;
            s.rolled_back = rolled_back;
            match result {
                Ok(Outcome::UpToDate) => {
                    s.state = "upToDate".into();
                    s.available = None;
                }
                Ok(Outcome::Ready(a)) => {
                    s.state = "ready".into();
                    s.available = Some(a);
                }
                Ok(Outcome::Manual(a, url)) => {
                    s.state = "manual".into();
                    s.available = Some(a);
                    s.manual_url = Some(url);
                }
                Err(e) if ready_before.is_some() => {
                    log::info!("update check failed, keeping the downloaded update: {e:#}");
                    s.state = "ready".into();
                    s.available = ready_before;
                    if !is_offline(&e) {
                        s.error = Some(format!("{e:#}"));
                    }
                }
                // No connection is normal for this app; not an error to show.
                Err(e) if is_offline(&e) => {
                    log::info!("update check skipped, offline: {e:#}");
                    s.state = "offline".into();
                }
                Err(e) => {
                    log::warn!("update check failed: {e:#}");
                    s.state = "error".into();
                    s.error = Some(format!("{e:#}"));
                }
            }
        });
        self.status()
    }

    async fn check_inner(&self, app: &AppHandle, info: BuildInfo) -> Result<Outcome> {
        let dir = self.dir.clone().context("no data directory")?;
        let state = app.state::<AppState>();
        let channel = selected_channel(app, info);
        // Switching channels mid-download must not install the channel the user left.
        let wanted = || selected_channel(app, info) == channel;
        let http = wwta_core::models::http_client()?;
        let url = std::env::var("WWTA_UPDATE_MANIFEST_URL")
            .unwrap_or_else(|_| wwta_update::manifest::channel_url(REPO, &channel));
        let manifest = client::fetch_manifest(&http, &url, info.public_key, &channel).await?;
        let mut st = {
            let _lock = state_lock(&dir);
            State::load(&dir)
        };
        let current = self.active.read().unwrap().clone();
        let local = Local {
            platform: info.platform.into(),
            channel: info.channel.into(),
            build: self.effective_build().unwrap_or(info.build),
            native_id: info.native_id.into(),
            frontend_id: current
                .as_ref()
                .map_or(self.embedded_id.clone(), |o| o.id.clone()),
            embedded_frontend_id: self.embedded_id.clone(),
        };
        let Some(plan) = client::plan(&manifest, &local, &st.bad_builds)? else {
            // A UI downloaded earlier but since withdrawn (the channel moved on to the UI in
            // use) must not install at the next launch.
            self.forget_staged_frontend(&dir, info, current.as_deref());
            return Ok(Outcome::UpToDate);
        };
        let exe = tauri::utils::platform::current_exe()?;
        // An executable downloaded earlier in this session takes over at the next launch;
        // staging another one now would replace it (and its backup) blind.
        let native_pending = st.swap.as_ref().is_some_and(|s| s.build != info.build)
            || st
                .native
                .as_ref()
                .is_some_and(|n| !same_file(&exe, &n.path));
        // The running executable is itself an unverified update: keep its fallback (the
        // backup on Windows) until its window has come up.
        let running_unverified = st.swap.as_ref().is_some_and(|s| !s.verified)
            || st.native.as_ref().is_some_and(|n| !n.verified);
        if plan.native.is_some() && running_unverified && !native_pending {
            return Ok(Outcome::UpToDate);
        }
        if native_pending {
            // Name the executable actually waiting, not the channel's newest build.
            let staged = st
                .swap
                .as_ref()
                .map(|s| s.build)
                .or(st.native.as_ref().map(|n| n.build))
                .unwrap_or(plan.build);
            return Ok(Outcome::Ready(Available {
                build: staged,
                version: plan.version.clone(),
                notes_url: plan.notes_url.clone(),
                download_bytes: 0,
                restart: true,
            }));
        }
        let exe_sha = if plan.native.is_some() {
            let exe = exe.clone();
            tokio::task::spawn_blocking(move || wwta_update::files::sha256_file(&exe))
                .await?
                .ok()
        } else {
            None
        };
        let mut available = Available {
            build: plan.build,
            version: plan.version.clone(),
            notes_url: plan.notes_url.clone(),
            download_bytes: plan.download_size(&local, exe_sha.as_deref()),
            restart: plan.native.is_some(),
        };
        if plan.native.is_some() {
            if let Err(e) = can_replace_executable(&exe) {
                log::info!("can't update the executable in place: {e:#}");
                // The published installer is the per-user NSIS one (the DMG on macOS); an MSI
                // install gets the release page, which lists every installer.
                let msi = cfg!(windows)
                    && tauri::utils::platform::bundle_type()
                        != Some(tauri::utils::config::BundleType::Nsis);
                let url = match &plan.installer_url {
                    Some(u) if !msi => u.clone(),
                    _ => plan.notes_url.clone(),
                };
                return Ok(Outcome::Manual(available, url));
            }
        }

        let total = available.download_bytes;
        self.set(app, |s| {
            s.state = "downloading".into();
            s.done_bytes = 0;
            s.total_bytes = total;
            s.available = Some(available.clone());
            s.manual_url = None;
        });
        let cache = dir.join("downloads");
        // Bytes of earlier blobs plus the current one (each blob reports from zero).
        let (mut base, mut last) = (0u64, 0u64);
        let mut last_emit = Instant::now();
        let mut progress = |done: u64| {
            if done < last {
                base += last;
            }
            last = done;
            if last_emit.elapsed() >= Duration::from_millis(250) {
                last_emit = Instant::now();
                self.set(app, |s| s.done_bytes = (base + done).min(s.total_bytes));
            }
        };

        // Download everything first, then commit the executable and then the UI together, so
        // a channel switch mid-download (checked by `wanted`) leaves nothing half installed.
        // A staged UI directory isn't used until state.json names it.
        let root = dir.join("frontend");
        let mut frontend_dir = None;
        if let Some(f) = &plan.frontend {
            // A new executable serves the overlay: keep every file on disk.
            let serving: &[FileEntry] = if plan.native.is_some() {
                &[]
            } else {
                &self.embedded
            };
            let read_embedded = self.read_embedded.clone();
            let embedded = self.embedded.clone();
            let current = current.clone();
            let local_file = move |sha: &str| -> Option<Vec<u8>> {
                if let Some(b) = current.as_ref().and_then(|o| o.read_by_hash(sha)) {
                    return Some(b);
                }
                embedded
                    .iter()
                    .find(|e| e.sha256 == sha)
                    .and_then(|e| read_embedded(&e.path))
            };
            let name = client::stage_frontend(
                &http,
                &cache,
                &root,
                f,
                &local.frontend_id,
                serving,
                &local_file,
                &mut progress,
            )
            .await?;
            frontend_dir = Some((f, name));
        }
        if let Some(n) = &plan.native {
            stage_native_for_platform(
                &http,
                &cache,
                &dir,
                &channel,
                &wanted,
                n,
                &exe,
                &mut st,
                &mut progress,
            )
            .await?;
        }
        let mut staged = None;
        if let Some((f, name)) = frontend_dir {
            if !wanted() {
                bail!(CHANNEL_CHANGED);
            }
            // Keep changes made meanwhile (verification, the executable just recorded).
            let _lock = state_lock(&dir);
            st = State::load(&dir);
            st.frontend = Some(FrontendOverlay {
                id: f.id.clone(),
                build: f.build,
                native_id: plan.native_id.clone(),
                dir: name.clone(),
                verified: false,
                boots: 0,
            });
            // Open it before recording it, so "Reload" and the next launch agree.
            if plan.native.is_none() {
                staged = Some(Arc::new(Overlay::load(&root.join(&name), &self.embedded)?));
            }
            st.save(&dir)?;
        }
        *self.staged.lock().unwrap() = staged;
        let _ = std::fs::remove_dir_all(&cache);
        available.download_bytes = total;
        state.analytics.capture(
            "update downloaded",
            serde_json::json!({
                "from_build": local.build,
                "to_build": plan.build,
                "native": plan.native.is_some(),
                "frontend": plan.frontend.is_some(),
                "bytes": total,
                "channel": channel,
            }),
        );
        Ok(Outcome::Ready(available))
    }

    /// The channel moved back to what is running: point the update state at the UI being
    /// served and drop a staged executable (Linux) that would otherwise take over.
    fn forget_staged_frontend(&self, dir: &Path, info: BuildInfo, current: Option<&Overlay>) {
        *self.staged.lock().unwrap() = None;
        let _lock = state_lock(dir);
        let mut st = State::load(dir);
        let exe = tauri::utils::platform::current_exe().ok();
        // Without a known executable path, leave the record alone (it may be the running one).
        let staged_native = exe.as_deref().is_some_and(|e| {
            st.native
                .as_ref()
                .is_some_and(|n| n.path.exists() && !same_file(e, &n.path))
        });
        let same_frontend =
            st.frontend.as_ref().map(|f| f.id.as_str()) == current.map(|o| o.id.as_str());
        if same_frontend && !staged_native {
            return;
        }
        if staged_native {
            st.native = None;
        }
        if same_frontend {
            let _ = st.save(dir);
            return;
        }
        st.frontend = current.map(|o| FrontendOverlay {
            id: o.id.clone(),
            build: o.build,
            native_id: info.native_id.to_string(),
            dir: o
                .dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            // The next launch verifies it as usual.
            verified: false,
            boots: 0,
        });
        let _ = st.save(dir);
    }

    /// Switch to the staged update: reload (UI only, returns true) or restart.
    pub fn apply(&self, app: &AppHandle) -> Result<bool> {
        let status = self.status();
        let Some(a) = status.available.filter(|_| status.state == "ready") else {
            bail!("no update is ready");
        };
        if a.restart {
            drop(self.instance.lock().unwrap().take());
            app.restart();
        }
        let staged = self
            .staged
            .lock()
            .unwrap()
            .take()
            .context("no update is ready")?;
        *self.active.write().unwrap() = Some(staged);
        let build = self.effective_build();
        if let Some(state) = app.try_state::<AppState>() {
            state.analytics.set_build(build);
        }
        self.set(app, |s| {
            s.state = "upToDate".into();
            s.available = None;
            s.build = build;
        });
        Ok(true)
    }
}

fn is_offline(e: &anyhow::Error) -> bool {
    e.chain()
        .filter_map(|c| c.downcast_ref::<reqwest::Error>())
        .any(|r| r.is_connect())
}

const CHANNEL_CHANGED: &str = "the update channel changed during the download";

fn selected_channel(app: &AppHandle, info: BuildInfo) -> String {
    match app.state::<AppState>().settings().update_channel.as_str() {
        c @ ("stable" | "nightly") => c.to_string(),
        _ => info.channel.to_string(),
    }
}

enum Outcome {
    UpToDate,
    Ready(Available),
    Manual(Available, String),
}

/// Whether this install can update its executable itself.
fn can_replace_executable(exe: &Path) -> Result<()> {
    if cfg!(target_os = "linux") {
        return Ok(());
    }
    // Replacing the executable inside a signed .app is untested (bundle seal, microphone
    // permission tied to the code signature); macOS gets the installer until it is.
    if cfg!(target_os = "macos") {
        bail!("macOS app updates are installed from the disk image");
    }
    // Only the per-user NSIS install is ours to change; Windows Installer tracks MSI files.
    if cfg!(windows)
        && tauri::utils::platform::bundle_type() != Some(tauri::utils::config::BundleType::Nsis)
    {
        bail!("not a per-user (NSIS) install");
    }
    let s = exe.to_string_lossy();
    if s.contains("/AppTranslocation/") || s.starts_with("/Volumes/") {
        bail!("running from a disk image or a quarantined location");
    }
    let dir = exe.parent().context("executable has no directory")?;
    let probe = dir.join(".wwta-update-probe");
    std::fs::write(&probe, b"").context("install directory is read-only")?;
    let _ = std::fs::remove_file(probe);
    Ok(())
}

/// Put the new executable where the next launch runs it, recording that in the state first
/// so a failure afterwards can still be rolled back.
#[allow(clippy::too_many_arguments)]
async fn stage_native_for_platform(
    http: &reqwest::Client,
    cache: &Path,
    dir: &Path,
    channel: &str,
    wanted: &(dyn Fn() -> bool + Sync),
    n: &wwta_update::manifest::Native,
    exe: &Path,
    st: &mut State,
    progress: &mut client::Progress<'_>,
) -> Result<()> {
    let file_name = exe.file_name().context("executable has no name")?;
    if cfg!(target_os = "linux") {
        let dest = dir.join("native").join(n.build.to_string()).join(file_name);
        // Delta base: the executable running now (installed or a previous download).
        client::stage_native(http, cache, n, exe, &dest, progress).await?;
        if !wanted() {
            bail!(CHANNEL_CHANGED);
        }
        let _lock = state_lock(dir);
        *st = State::load(dir);
        st.native = Some(NativeOverlay {
            build: n.build,
            channel: channel.to_string(),
            native_id: n.native_id.clone(),
            sha256: n.sha256.clone(),
            path: dest,
            verified: false,
            boots: 0,
        });
        // Without its own UI overlay the new executable serves its compiled-in UI.
        st.frontend = None;
        st.save(dir)?;
        return Ok(());
    }
    let staged = sibling(exe, "new");
    client::stage_native(http, cache, n, exe, &staged, progress).await?;
    if !wanted() {
        let _ = std::fs::remove_file(&staged);
        bail!(CHANNEL_CHANGED);
    }
    // Held through the swap, so no other copy saves state in between.
    let _lock = state_lock(dir);
    *st = State::load(dir);
    let before = st.clone();
    let backup = sibling(exe, "old");
    let _ = std::fs::remove_file(&backup);
    st.swap = Some(NativeSwap {
        build: n.build,
        native_id: n.native_id.clone(),
        exe: exe.to_path_buf(),
        backup: backup.clone(),
        verified: false,
        boots: 0,
    });
    st.frontend = None;
    st.save(dir)?;
    // Windows lets a running executable be renamed, not overwritten.
    let swapped = std::fs::rename(exe, &backup)
        .context("moving the old executable aside")
        .and_then(|()| {
            std::fs::rename(&staged, exe).map_err(|e| {
                // Never leave the install without an executable.
                if std::fs::rename(&backup, exe).is_err() {
                    let _ = std::fs::copy(&backup, exe);
                }
                anyhow::Error::from(e).context("installing the new executable")
            })
        });
    if swapped.is_err() {
        *st = before;
        let _ = st.save(dir);
    }
    swapped
}

/// Background checks while automatic updates are on.
pub fn spawn_checks(app: AppHandle) {
    if build_info().is_none() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            let auto = app.state::<AppState>().settings().auto_update;
            if auto {
                app.state::<Updater>().check(&app).await;
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

/// Check now without waiting for the result (e.g. after switching channels).
pub fn check_soon(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        app.state::<Updater>().check(&app).await;
    });
}
