//! Slide commands: find the slides shown in a recording's video, edit the list, export it.
//! Detection runs ffmpeg (found on the system or picked in Settings) in the background and
//! reports progress on `slides://progress`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use wwta_core::slides::detect::DetectParams;
use wwta_core::slides::export::SlideExportOptions;
use wwta_core::slides::ffmpeg::{self, Ffmpeg};
use wwta_core::slides::{self, Appearance, Crop, Slide, SlideScan};
use wwta_core::types::{now_iso, Recording};

use crate::events;
use crate::state::{store_settings, AppState};

type CmdResult<T> = Result<T, String>;

fn anyhow_err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    /// The ffmpeg that will be used, if any.
    pub ffmpeg: Option<Ffmpeg>,
    /// Path set in Settings ("" = automatic).
    pub custom_path: String,
}

fn locate(state: &AppState) -> Option<Ffmpeg> {
    let custom = state.settings().ffmpeg_path;
    ffmpeg::locate(Some(Path::new(&custom)))
}

#[tauri::command]
pub async fn slides_tool_status(app: AppHandle) -> CmdResult<ToolStatus> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        ToolStatus {
            ffmpeg: locate(&state),
            custom_path: state.settings().ffmpeg_path,
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Use this ffmpeg (None = find it automatically). Fails if the file isn't ffmpeg.
#[tauri::command]
pub async fn set_ffmpeg_path(app: AppHandle, path: Option<String>) -> CmdResult<ToolStatus> {
    let path = path.unwrap_or_default();
    let p2 = path.clone();
    let checked = tauri::async_runtime::spawn_blocking(move || {
        (!p2.is_empty()).then(|| ffmpeg::check(Path::new(&p2)))
    })
    .await
    .map_err(|e| e.to_string())?;
    if let Some(None) = checked {
        return Err("That file isn't a working ffmpeg (running it with -version failed).".into());
    }
    let state = app.state::<AppState>();
    {
        // held while writing the file, so concurrent changes can't interleave
        let mut current = state.settings.write().unwrap();
        let mut s = current.clone();
        s.ffmpeg_path = path;
        store_settings(&state.paths.settings, &s).map_err(anyhow_err)?;
        *current = s;
    }
    slides_tool_status(app.clone()).await
}

/// Audio the app decoded itself (an Adobe Connect mix, a format the player can't read).
fn is_decoded_audio(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("pcm16k"))
}

/// The file to read video from: a BigBlueButton recording's screen share (its webcam video has
/// no slides), else the copy in the library if there is one, else the original.
fn video_file(state: &AppState, rec: &Recording) -> PathBuf {
    if let Some(share) = wwta_core::bbb::deskshare_file(&state.paths.recording_dir(&rec.id)) {
        return share;
    }
    let audio = PathBuf::from(&rec.audio_path);
    if !is_decoded_audio(&audio) && audio.is_file() {
        audio
    } else {
        PathBuf::from(&rec.source_path)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlidesInfo {
    pub scan: Option<SlideScan>,
    pub slides: Vec<Slide>,
    pub running: bool,
    /// The video file can't be found (moved or deleted); see `relink_source`.
    pub source_missing: bool,
}

#[tauri::command(async)]
pub fn get_slides(state: State<'_, AppState>, id: String) -> CmdResult<SlidesInfo> {
    let db = state.db.lock().unwrap();
    let rec = db.recording(&id).map_err(anyhow_err)?;
    let file = video_file(&state, &rec);
    Ok(SlidesInfo {
        scan: db.slide_scan(&id).map_err(anyhow_err)?,
        slides: db.slides(&id).map_err(anyhow_err)?,
        running: state.slide_jobs.lock().unwrap().contains_key(&id),
        source_missing: !file.exists(),
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewFrame {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub duration: Option<f64>,
}

fn require_ffmpeg(state: &AppState) -> CmdResult<Ffmpeg> {
    locate(state).ok_or_else(|| {
        "ffmpeg wasn't found. Install it or choose the ffmpeg program in the Slides tab.".into()
    })
}

/// A folder of extracted Connect screen shares, removed when dropped. Each preview, scan and
/// capture gets its own, so one finishing never deletes another's files.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        if self.0.exists() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// Sources of a recording's video on its timeline. Connect screen shares are extracted to
/// the returned scratch folder; keep it alive while the sources are in use.
fn sources(
    app: &AppHandle,
    rec: &Recording,
) -> anyhow::Result<(Vec<slides::VideoSource>, &'static str, Scratch)> {
    let state = app.state::<AppState>();
    let scratch = Scratch(
        state
            .paths
            .recording_dir(&rec.id)
            .join("slides")
            .join(format!("streams-{}", uuid::Uuid::new_v4().simple())),
    );
    let (v, kind) = slides::video_sources(&video_file(&state, rec), &scratch.0)?;
    // a BBB screen share runs on the recording's clock from 0, like the audio
    let kind = match wwta_core::bbb::deskshare_file(&state.paths.recording_dir(&rec.id)) {
        Some(_) => "bbb-deskshare",
        None => kind,
    };
    Ok((v, kind, scratch))
}

/// A full-size frame (uncropped) for choosing the slide area; `time` is clamped to the video.
#[tauri::command]
pub async fn slide_preview_frame(app: AppHandle, id: String, time: f64) -> CmdResult<PreviewFrame> {
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<PreviewFrame> {
        let state = app.state::<AppState>();
        let ff = require_ffmpeg(&state)?;
        let rec = state
            .db
            .lock()
            .unwrap()
            .recording(&id)
            .map_err(anyhow_err)?;
        let (srcs, _, _scratch) = sources(&app, &rec).map_err(anyhow_err)?;
        // the share that is on screen at `time`, or the first one
        let src = srcs
            .iter()
            .rev()
            .find(|s| s.offset <= time)
            .unwrap_or(&srcs[0]);
        let info = ff.probe(&src.file).map_err(anyhow_err)?;
        let local = (time - src.offset).max(0.0);
        let local = match info.duration {
            Some(d) if d > 1.0 => local.min(d - 0.5),
            _ => local,
        };
        let dir = state.paths.recording_dir(&id).join("slides");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // a new name each time so the web view doesn't show a cached picture
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with("preview-") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let out = dir.join(format!("preview-{}.jpg", uuid::Uuid::new_v4().simple()));
        ff.grab(&src.file, local, None, 1280, &out)
            .map_err(anyhow_err)?;
        let (width, height) = std::fs::read(&out)
            .ok()
            .and_then(|b| slides::jpeg_size(&b))
            .unwrap_or((0, 0));
        Ok(PreviewFrame {
            path: out.to_string_lossy().into_owned(),
            width,
            height,
            duration: rec.duration_sec,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideProgress {
    pub recording_id: String,
    /// "running" | "done" | "error" | "cancelled"
    pub stage: String,
    pub fraction: f32,
    pub message: Option<String>,
    pub slide_count: Option<usize>,
}

fn emit(app: &AppHandle, p: SlideProgress) {
    let _ = app.emit(events::SLIDES_PROGRESS, p);
}

/// Find the slides in a recording's video in the background (replaces earlier results;
/// slides added by hand stay).
#[tauri::command]
pub fn scan_slides(app: AppHandle, id: String, crop: Option<Crop>) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let ff = require_ffmpeg(&state)?;
    let rec = state
        .db
        .lock()
        .unwrap()
        .recording(&id)
        .map_err(anyhow_err)?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut jobs = state.slide_jobs.lock().unwrap();
        if jobs.contains_key(&id) {
            return Err("Already looking for slides in this recording.".into());
        }
        jobs.insert(id.clone(), cancel.clone());
    }
    let crop = crop.map(|c| c.clamped()).filter(|c| !c.is_full());
    emit(
        &app,
        SlideProgress {
            recording_id: id.clone(),
            stage: "running".into(),
            fraction: 0.0,
            message: None,
            slide_count: None,
        },
    );
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let result = run_scan(&app, &ff, &rec, crop.as_ref(), &cancel);
        let state = app.state::<AppState>();
        state.slide_jobs.lock().unwrap().remove(&rec.id);
        let (stage, message, count) = match &result {
            Ok(n) => ("done", None, Some(*n)),
            Err(e) if cancel.load(Ordering::Relaxed) || format!("{e}") == "cancelled" => {
                ("cancelled", None, None)
            }
            Err(e) => ("error", Some(format!("{e:#}")), None),
        };
        state.analytics.capture(
            "slides scanned",
            serde_json::json!({
                "outcome": stage,
                "slides": count.unwrap_or(0),
                "cropped": crop.is_some(),
                "seconds": started.elapsed().as_secs(),
                "format": crate::telemetry::format_of(Path::new(&rec.source_path)),
            }),
        );
        if stage == "error" {
            log::warn!("slide scan failed: {}", message.clone().unwrap_or_default());
        }
        emit(
            &app,
            SlideProgress {
                recording_id: rec.id.clone(),
                stage: stage.into(),
                fraction: 1.0,
                message,
                slide_count: count,
            },
        );
    });
    Ok(())
}

fn run_scan(
    app: &AppHandle,
    ff: &Ffmpeg,
    rec: &Recording,
    crop: Option<&Crop>,
    cancel: &AtomicBool,
) -> anyhow::Result<usize> {
    let state = app.state::<AppState>();
    let (srcs, kind, scratch) = sources(app, rec)?;
    let total = rec
        .duration_sec
        .or_else(|| ff.probe(&srcs[0].file).ok()?.duration)
        .unwrap_or(1.0);
    let dir = state.paths.recording_dir(&rec.id);
    let mut last = std::time::Instant::now();
    let result = slides::extract(
        ff,
        &rec.id,
        &dir,
        &srcs,
        crop,
        &DetectParams::default(),
        total,
        cancel,
        &mut |f| {
            if last.elapsed().as_millis() >= 250 {
                last = std::time::Instant::now();
                emit(
                    app,
                    SlideProgress {
                        recording_id: rec.id.clone(),
                        stage: "running".into(),
                        fraction: f,
                        message: None,
                        slide_count: None,
                    },
                );
            }
        },
    );
    drop(scratch);
    let (found, frames) = result?;
    // a cancel that came after the last capture still keeps the slides there were
    if cancel.load(Ordering::Relaxed) {
        for s in &found {
            let _ = std::fs::remove_file(&s.image_path);
        }
        anyhow::bail!("cancelled");
    }
    let scan = SlideScan {
        recording_id: rec.id.clone(),
        crop: crop.copied(),
        source: kind.into(),
        frames,
        created_at: now_iso(),
    };
    let saved = {
        let mut db = state.db.lock().unwrap();
        if cancel.load(Ordering::Relaxed) {
            Err(anyhow::anyhow!("cancelled"))
        } else {
            db.replace_detected_slides(&scan, &found)
        }
    };
    let removed = match saved {
        Ok(r) => r,
        Err(e) => {
            // not saved (cancelled, or the recording was deleted meanwhile): its images go too
            for s in &found {
                let _ = std::fs::remove_file(&s.image_path);
            }
            return Err(e);
        }
    };
    for p in removed {
        let _ = std::fs::remove_file(p);
    }
    Ok(found.len())
}

#[tauri::command]
pub fn cancel_slide_scan(state: State<'_, AppState>, id: String) {
    if let Some(c) = state.slide_jobs.lock().unwrap().get(&id) {
        c.store(true, Ordering::Relaxed);
    }
}

/// Capture the frame at `time` as a slide (shown until the next slide starts).
#[tauri::command]
pub async fn add_slide_at(app: AppHandle, id: String, time: f64) -> CmdResult<Slide> {
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<Slide> {
        let state = app.state::<AppState>();
        let ff = require_ffmpeg(&state)?;
        let (rec, existing, scan) = {
            let db = state.db.lock().unwrap();
            (
                db.recording(&id).map_err(anyhow_err)?,
                db.slides(&id).map_err(anyhow_err)?,
                db.slide_scan(&id).map_err(anyhow_err)?,
            )
        };
        let (srcs, _, scratch) = sources(&app, &rec).map_err(anyhow_err)?;
        let src = srcs
            .iter()
            .rev()
            .find(|s| s.offset <= time)
            .unwrap_or(&srcs[0]);
        let slide_id = uuid::Uuid::new_v4().to_string();
        let dir = state.paths.recording_dir(&id);
        std::fs::create_dir_all(dir.join("slides")).map_err(|e| e.to_string())?;
        let path = slides::image_path(&dir, &slide_id);
        let crop = scan.and_then(|s| s.crop);
        let grabbed = ff.grab(
            &src.file,
            (time - src.offset).max(0.0),
            crop.as_ref(),
            slides::IMAGE_MAX_WIDTH,
            &path,
        );
        drop(scratch);
        grabbed.map_err(anyhow_err)?;
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let (width, height) = slides::jpeg_size(&bytes).unwrap_or((0, 0));
        // until the next slide comes up (the store ends it there), or the recording ends
        let end = rec.duration_sec.unwrap_or(time + 30.0);
        let slide = Slide {
            id: slide_id,
            recording_id: id.clone(),
            idx: 0,
            image_path: path.to_string_lossy().into_owned(),
            width,
            height,
            hash: String::new(),
            origin: "manual".into(),
            hidden: false,
            appearances: vec![Appearance {
                start: time.max(0.0),
                end: end.max(time + 1.0),
            }],
            created_at: now_iso(),
        };
        let saved = state
            .db
            .lock()
            .unwrap()
            .add_slide(&slide)
            .map_err(anyhow_err)?;
        state.analytics.capture(
            "slide added",
            serde_json::json!({ "slides": existing.len() + 1 }),
        );
        Ok(saved)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn set_slide_hidden(
    state: State<'_, AppState>,
    slide_id: String,
    hidden: bool,
) -> CmdResult<Slide> {
    state
        .db
        .lock()
        .unwrap()
        .set_slide_hidden(&slide_id, hidden)
        .map_err(anyhow_err)
}

#[tauri::command]
pub fn delete_slide(state: State<'_, AppState>, slide_id: String) -> CmdResult<()> {
    let path = state
        .db
        .lock()
        .unwrap()
        .delete_slide(&slide_id)
        .map_err(anyhow_err)?;
    if let Some(p) = path {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

/// Export the chosen slides (in the order given) to `path`.
#[tauri::command]
pub async fn export_slides(
    app: AppHandle,
    id: String,
    slide_ids: Vec<String>,
    options: SlideExportOptions,
    path: String,
) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let state = app.state::<AppState>();
        let (title, chosen, segs) = {
            let db = state.db.lock().unwrap();
            let rec = db.recording(&id).map_err(anyhow_err)?;
            let all = db.slides(&id).map_err(anyhow_err)?;
            let chosen: Vec<Slide> = slide_ids
                .iter()
                .filter_map(|sid| all.iter().find(|s| &s.id == sid).cloned())
                .collect();
            (rec.title, chosen, db.segments(&id).map_err(anyhow_err)?)
        };
        slides::export::export(&title, &chosen, &segs, &options, Path::new(&path))
            .map_err(anyhow_err)?;
        state.analytics.capture(
            "slides exported",
            serde_json::json!({
                "format": options.format,
                "layout": options.layout,
                "with_transcript": options.include_transcript,
                "slides": chosen.len(),
            }),
        );
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The original file moved: point the recording at its new location.
#[tauri::command]
pub fn relink_source(app: AppHandle, id: String, path: String) -> CmdResult<Recording> {
    if !Path::new(&path).exists() {
        return Err("That file doesn't exist.".into());
    }
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let rec = db.recording(&id).map_err(anyhow_err)?;
    // a library copy of the video that's gone too is replaced (playback uses it); a Connect
    // recording's decoded audio is its own file and stays
    let audio = Path::new(&rec.audio_path);
    let replace_audio = !is_decoded_audio(audio) && !audio.exists();
    db.relink_source(&id, &path, replace_audio)
        .map_err(anyhow_err)?;
    let _ = app.asset_protocol_scope().allow_file(&path);
    events::recording_updated(&app, &db, &id);
    db.recording(&id).map_err(anyhow_err)
}
