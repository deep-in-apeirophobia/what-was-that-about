//! Importing recordings from links (`import_url`). Pasted links, the Moodle connector and the
//! sign-in window all end up here; `wwta_core::remote` decides what kind of link it is.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;

use serde::Deserialize;
use tauri::{AppHandle, Manager};
use wwta_core::remote::{self, Auth, LinkKind};
use wwta_core::types::*;

use crate::commands::{allow_asset, prepare_and_queue};
use crate::events;
use crate::state::AppState;
use crate::worker;

type CmdResult<T> = Result<T, String>;

/// Options for `import_url`. All optional; `null`/absent is fine.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportUrlOptions {
    /// Title for the new recording (otherwise taken from the link).
    pub title: Option<String>,
    /// `Cookie` header for the download, e.g. from the sign-in window.
    pub cookie: Option<String>,
    /// Treat the link as a direct media file with this extension (`"mp4"`), whatever the URL
    /// looks like. For links such as Moodle's `pluginfile.php?...&token=` that hide it.
    pub media_ext: Option<String>,
}

/// Import a recording from a link. Returns at once with the new recording (status
/// `transcribing` while it downloads); the download, decode and queueing run in the background
/// and report through the usual progress events.
#[tauri::command]
pub async fn import_url(
    app: AppHandle,
    url: String,
    options: Option<ImportUrlOptions>,
) -> CmdResult<Recording> {
    let opts = options.unwrap_or_default();
    let url = url.trim().to_string();
    let kind = match &opts.media_ext {
        Some(ext) => LinkKind::Media {
            ext: ext.trim_start_matches('.').to_ascii_lowercase(),
        },
        None => remote::classify(&url).map_err(|e| format!("{e:#}"))?,
    };
    let auth = Auth {
        cookie: opts.cookie.clone().filter(|c| !c.trim().is_empty()),
    };
    match kind {
        LinkKind::Media { ext } => import_media(app, url, auth, ext, opts.title),
        LinkKind::AdobeConnect => import_connect(app, url, auth, opts.title),
        LinkKind::Bbb => import_bbb(app, url, auth, opts.title).await,
    }
}

/// A background download. It must leave the file at the recording's `source_path`.
pub type DownloadFuture = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

/// Insert a recording that is downloading, then run `download` in the background. On success
/// the recording is decoded and queued like a dropped file; on failure it goes to `error` with the message.
///
/// `source` is the telemetry tag (`"media_link"`, `"adobe_connect_link"`, …).
pub fn start_download(
    app: &AppHandle,
    rec: Recording,
    source: &'static str,
    download: impl FnOnce(Progress) -> DownloadFuture,
) -> CmdResult<Recording> {
    let state = app.state::<AppState>();
    state
        .db
        .lock()
        .unwrap()
        .insert_recording(&rec)
        .map_err(|e| format!("{e:#}"))?;
    allow_asset(app, &rec.audio_path);
    allow_asset(app, &rec.source_path);
    let fut = download(Progress::new(app.clone(), rec.id.clone()));
    let (app2, id) = (app.clone(), rec.id.clone());
    tauri::async_runtime::spawn(async move {
        match fut.await {
            Ok(()) => prepare_and_queue(&app2, id, source),
            Err(e) => fail(&app2, &id, source, &format!("{e:#}")),
        }
    });
    Ok(rec)
}

fn track_failure(app: &AppHandle, source: &str, msg: &str) {
    app.state::<AppState>().analytics.capture(
        "recording import failed",
        serde_json::json!({
            "source": source,
            "error_kind": crate::telemetry::error_kind(msg),
            "login_page": msg.contains("login"),
        }),
    );
}

fn fail(app: &AppHandle, id: &str, source: &str, msg: &str) {
    track_failure(app, source, msg);
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let _ = db.set_status(id, RecordingStatus::Error, Some(msg));
    events::recording_updated(app, &db, id);
    worker::progress(
        app,
        id,
        TranscriptionStage::Error,
        0.0,
        Some(msg.to_string()),
        vec![],
    );
}

/// Throttled "Downloading… N MB" progress for one recording.
pub struct Progress {
    app: AppHandle,
    id: String,
    last: std::time::Instant,
}

impl Progress {
    fn new(app: AppHandle, id: String) -> Self {
        Self {
            app,
            id,
            last: std::time::Instant::now() - std::time::Duration::from_secs(1),
        }
    }

    /// Show `label` with no byte count yet.
    pub fn start(&mut self, label: &str) {
        worker::progress(
            &self.app,
            &self.id,
            TranscriptionStage::Decoding,
            0.0,
            Some(label.to_string()),
            vec![],
        );
    }

    /// `label` plus the megabytes so far; at most every 250 ms.
    pub fn bytes(&mut self, label: &str, done: u64, total: u64) {
        if self.last.elapsed() < std::time::Duration::from_millis(250) {
            return;
        }
        self.last = std::time::Instant::now();
        let p = if total > 0 {
            done as f32 / total as f32
        } else {
            0.0
        };
        let msg = format!("{label} {:.1} MB", done as f64 / 1e6);
        worker::progress(
            &self.app,
            &self.id,
            TranscriptionStage::Decoding,
            p,
            Some(msg),
            vec![],
        );
    }
}

/// A fresh recording row for a download into the recording's own folder.
pub fn new_download_recording(
    state: &AppState,
    title: String,
    source_path: impl FnOnce(&std::path::Path) -> std::path::PathBuf,
    plays_from_source: bool,
) -> CmdResult<Recording> {
    let id = uuid::Uuid::new_v4().to_string();
    let dir = state.paths.recording_dir(&id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let source = source_path(&dir).to_string_lossy().into_owned();
    let pcm = state.paths.pcm_path(&id).to_string_lossy().into_owned();
    let now = now_iso();
    Ok(Recording {
        id,
        title,
        audio_path: if plays_from_source {
            source.clone()
        } else {
            pcm
        },
        source_path: source,
        playback_wav_path: None,
        duration_sec: None,
        created_at: now.clone(),
        updated_at: now,
        status: RecordingStatus::Transcribing,
        model_id: None,
        language: None,
        error: None,
        segment_count: 0,
        has_analysis: false,
        tags: vec![],
        blurb: None,
    })
}

fn import_media(
    app: AppHandle,
    url: String,
    auth: Auth,
    ext: String,
    title: Option<String>,
) -> CmdResult<Recording> {
    let state = app.state::<AppState>();
    let title = title.unwrap_or_else(|| remote::title_from_url(&url));
    let ext2 = ext.clone();
    // FLV streams can't play in a web view; play the decoded WAV, as for dropped FLV files.
    let plays_source = !matches!(ext.as_str(), "flv" | "f4a");
    let rec = new_download_recording(
        &state,
        title,
        |dir| dir.join(format!("source.{ext2}")),
        plays_source,
    )?;
    let dir = state.paths.recording_dir(&rec.id);
    start_download(&app, rec, "media_link", move |mut progress| {
        Box::pin(async move {
            let label = "Downloading…";
            progress.start(label);
            let got = remote::download_media(
                &url,
                &auth,
                &dir,
                "source",
                Some(&ext),
                &AtomicBool::new(false),
                &mut |done, total| progress.bytes(label, done, total),
            )
            .await?;
            debug_assert_eq!(got.ext, ext);
            Ok(())
        })
    })
}

fn import_connect(
    app: AppHandle,
    url: String,
    auth: Auth,
    title: Option<String>,
) -> CmdResult<Recording> {
    use wwta_core::adobe_connect;
    let mut link = adobe_connect::parse_link(&url).map_err(|e| format!("{e:#}"))?;
    if link.session.is_none() {
        link.session = auth.cookie_value("BREEZESESSION");
    }
    let state = app.state::<AppState>();
    let rec = new_download_recording(
        &state,
        title.unwrap_or_else(|| link.id.clone()),
        |dir| dir.join("source.zip"),
        false,
    )?;
    let zip = std::path::PathBuf::from(&rec.source_path);
    start_download(&app, rec, "adobe_connect_link", move |mut progress| {
        Box::pin(async move {
            let label = "Downloading from Adobe Connect…";
            progress.start(label);
            adobe_connect::download(&link, &zip, &AtomicBool::new(false), &mut |done, total| {
                progress.bytes(label, done, total)
            })
            .await?;
            Ok(())
        })
    })
}

/// A BigBlueButton recording. The server is asked first (metadata, which audio file exists),
/// so a protected or missing recording fails here, in the dialog, before a recording exists.
/// Then the audio downloads, the slides of `shapes.svg` go straight into the slide store, and
/// a screen share is kept next to the audio for the slide scan.
async fn import_bbb(
    app: AppHandle,
    url: String,
    auth: Auth,
    title: Option<String>,
) -> CmdResult<Recording> {
    use wwta_core::bbb;
    const SOURCE: &str = "bbb_link";
    let found = async {
        let loc = bbb::parse_link(&url)?
            .ok_or_else(|| anyhow::anyhow!("not a BigBlueButton recording link"))?;
        bbb::find(&loc, &auth).await
    }
    .await
    .map_err(|e| {
        let msg = format!("{e:#}");
        track_failure(&app, SOURCE, &msg);
        msg
    })?;
    let state = app.state::<AppState>();
    let title = title
        .filter(|t| !t.trim().is_empty())
        .or_else(|| found.metadata.name.clone())
        .unwrap_or_else(|| found.location.id.clone());
    let ext = found.audio_ext.clone();
    let rec = new_download_recording(&state, title, |dir| dir.join(format!("source.{ext}")), true)?;
    let dir = state.paths.recording_dir(&rec.id);
    let id = rec.id.clone();
    let app2 = app.clone();
    start_download(&app, rec, SOURCE, move |mut progress| {
        Box::pin(async move {
            let cancel = AtomicBool::new(false);
            let label = "Downloading from BigBlueButton…";
            progress.start(label);
            bbb::download_audio(
                &found,
                &auth,
                &dir,
                "source",
                &cancel,
                &mut |done, total| progress.bytes(label, done, total),
            )
            .await?;
            // slides and the screen share are extras: a failure leaves the audio imported
            progress.start("Downloading slides…");
            match bbb::download_slides(&found.location, &auth, &id, &dir, &cancel, &mut |_, _| {})
                .await
            {
                Ok(slides) if !slides.is_empty() => {
                    let state = app2.state::<AppState>();
                    let saved = state
                        .db
                        .lock()
                        .unwrap()
                        .replace_imported_slides(&id, &slides);
                    if let Err(e) = saved {
                        log::warn!("BBB slides not saved: {e:#}");
                    }
                }
                Ok(_) => {}
                Err(e) => log::warn!("BBB slides not imported: {e:#}"),
            }
            let label = "Downloading the screen share…";
            let share = bbb::download_deskshare(
                &found.location,
                &auth,
                &dir,
                &cancel,
                &mut |done, total| progress.bytes(label, done, total),
            )
            .await;
            if let Err(e) = share {
                log::warn!("BBB screen share not downloaded: {e:#}");
            }
            Ok(())
        })
    })
}
