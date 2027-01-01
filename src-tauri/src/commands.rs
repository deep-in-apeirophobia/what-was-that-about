//! Tauri commands. Names and argument shapes mirror `src/lib/api.ts`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use tauri::{AppHandle, Emitter, Manager, State};
use wwta_core::types::*;
use wwta_core::{audio, export, ggml, models, search, speakers};

use crate::events;
use crate::state::{store_settings, AppState};
use crate::worker::{self, Job, JobKind};

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn anyhow_err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

// ------------------------------------------------------------------ system & settings

/// Async (off the main thread): the first call waits for the GPU probe.
#[tauri::command]
pub async fn get_system_info(app: AppHandle) -> CmdResult<SystemInfo> {
    tauri::async_runtime::spawn_blocking(move || system_info(&app.state::<AppState>()))
        .await
        .map_err(err)
}

fn system_info(state: &AppState) -> SystemInfo {
    use wwta_core::asr::whisper;
    let gpu_available = whisper::GPU_BACKEND != "none" && whisper::runtime_available();
    SystemInfo {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        // package.json's version, the one release tags and analytics use (see build.rs).
        app_version: env!("WWTA_APP_VERSION").into(),
        cpu_cores: std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1),
        total_memory_bytes: crate::sysinfo::total_memory(),
        gpu_backend: whisper::GPU_BACKEND.into(),
        gpu_devices: if gpu_available {
            crate::sysinfo::gpu_devices_cached()
        } else {
            vec![]
        },
        gpu_available: gpu_available && !crate::sysinfo::gpu_devices_cached().is_empty(),
        data_dir: state.paths.data.to_string_lossy().into_owned(),
        engines: Engines {
            whisper: whisper::runtime_available(),
            onnx: true,
        },
    }
}

/// Hardware summary and how fast each model would transcribe here. The first call runs a
/// short CPU benchmark (cached per app version).
#[tauri::command]
pub async fn get_hardware_report(app: AppHandle) -> CmdResult<wwta_core::hardware::HardwareReport> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let hw = crate::sysinfo::hardware(&state.paths.data, || {
            state.worker.current.lock().unwrap().is_some()
        });
        crate::sysinfo::report(&state, &hw, &state.settings())
    })
    .await
    .map_err(err)
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings()
}

#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Settings,
) -> CmdResult<Settings> {
    let (old, settings) = state
        .update_settings(|s| crate::mcp::before_save(s, settings))
        .map_err(anyhow_err)?;
    // A new default model takes effect for the next transcription (queued ones included) and
    // voice message; free the old model's memory now if the engine is idle.
    if old.default_model_id != settings.default_model_id
        || old.transcription_language != settings.transcription_language
    {
        // an engine a running job holds now is stale for voice messages too
        worker::defaults_changed();
        if let Ok(mut cache) = state.engine.try_lock() {
            *cache = None;
        }
    }
    // Another provider, agent, model or effort: stop the agent; the next request starts the
    // one now configured.
    if crate::state::agent_changed(&old, &settings) {
        state.drop_agent();
    }
    state.analytics.set_enabled(settings.analytics_enabled);
    crate::telemetry::set_crash_reports(settings.crash_reports_enabled);
    // With automatic updates off, nothing downloads until the user checks.
    if settings.auto_update && (old.update_channel != settings.update_channel || !old.auto_update) {
        crate::updater::check_soon(app.clone());
    }
    crate::mcp::settings_changed(&app, &old, &settings);
    let (o, n) = (
        serde_json::to_value(&old).unwrap_or_default(),
        serde_json::to_value(&settings).unwrap_or_default(),
    );
    let changed: Vec<String> = n
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, v)| o.get(*k) != Some(*v))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    if !changed.is_empty() {
        state.analytics.capture(
            "settings changed",
            serde_json::json!({
                "changed": changed,
                "llm_model": settings.llm_model,
                "llm_effort": settings.llm_effort,
                "embedding_model": settings.embedding_model,
                "default_model": settings.default_model_id,
                "transcription_language": settings.transcription_language,
                "ai_language": settings.ai_language,
                "use_gpu": settings.use_gpu,
                "whisper_quant": settings.whisper_quant,
                "auto_analyze": settings.auto_analyze,
                "auto_add_tasks": settings.auto_add_tasks,
                "theme": settings.theme,
                "openrouter_key_set": !settings.openrouter_api_key.trim().is_empty(),
                "mcp_enabled": settings.mcp.enabled,
                "ai_provider": crate::ai::provider_id(&settings),
                "agent_preset": crate::ai::preset_id(&settings.agent.preset),
            }),
        );
    }
    Ok(settings)
}

#[tauri::command]
pub fn get_update_status(
    updater: State<'_, crate::updater::Updater>,
) -> crate::updater::UpdateStatus {
    updater.status()
}

#[tauri::command]
pub async fn check_for_updates(
    app: AppHandle,
    updater: State<'_, crate::updater::Updater>,
) -> CmdResult<crate::updater::UpdateStatus> {
    Ok(updater.check(&app).await)
}

/// Returns true when the window should reload (UI-only update); restarts otherwise.
#[tauri::command]
pub fn apply_update(
    app: AppHandle,
    updater: State<'_, crate::updater::Updater>,
) -> CmdResult<bool> {
    updater.apply(&app).map_err(anyhow_err)
}

/// Called once the UI has rendered, so a freshly installed update counts as working.
/// Async so waiting on the update state lock never blocks the main thread.
#[tauri::command]
pub async fn mark_update_healthy(updater: State<'_, crate::updater::Updater>) -> CmdResult<()> {
    updater.mark_healthy();
    Ok(())
}

/// Product events the UI may record (allow-listed; properties are reduced to scalars).
#[tauri::command]
pub fn track_ui(state: State<'_, AppState>, event: String, props: Option<serde_json::Value>) {
    const ALLOWED: &[&str] = &[
        "onboarding completed",
        "onboarding skipped",
        "doc template used",
        "search opened",
        "audio played",
    ];
    if !ALLOWED.contains(&event.as_str()) {
        return;
    }
    let mut clean = serde_json::Map::new();
    if let Some(serde_json::Value::Object(m)) = props {
        for (k, v) in m.into_iter().take(12) {
            let ok = match &v {
                serde_json::Value::String(s) => s.chars().count() <= 64,
                serde_json::Value::Bool(_) | serde_json::Value::Number(_) => true,
                _ => false,
            };
            if ok {
                clean.insert(k, v);
            }
        }
    }
    state
        .analytics
        .capture(&event, serde_json::Value::Object(clean));
}

/// Share this computer's hardware profile with usage statistics: what people run the app on
/// and which models are fast enough there. The UI calls it once the user has seen the
/// statistics switch (after the first-run screen) and when statistics are turned on. Sent
/// once per app version and computer; a no-op with statistics off.
#[tauri::command]
pub async fn send_hardware_profile(app: AppHandle) -> CmdResult<()> {
    // one at a time, so two calls can't both see no marker and send twice
    static SENDING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    tauri::async_runtime::spawn_blocking(move || {
        let _one = SENDING.lock().unwrap_or_else(|p| p.into_inner());
        let state = app.state::<AppState>();
        let s = state.settings();
        if !s.analytics_enabled || !state.analytics.active() {
            return;
        }
        let hw = crate::sysinfo::hardware(&state.paths.data, || {
            state.worker.current.lock().unwrap().is_some()
        });
        // a score measured during a transcription is skewed: send next launch instead
        if !crate::sysinfo::score_reliable() {
            return;
        }
        let key = crate::sysinfo::hardware_key(hw.cpu_name.as_deref(), hw.cpu_threads);
        let marker = state.paths.data.join("hardware-profile.json");
        let sent = std::fs::read(&marker)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .is_some_and(|v| v["key"].as_str() == Some(key.as_str()));
        let a = &state.analytics;
        a.set_base("cpu", serde_json::json!(hw.cpu_name));
        a.set_base("cpu_score", serde_json::json!(hw.cpu_score.round()));
        if let Some(vram) = hw.gpus.first().and_then(|g| g.memory_bytes) {
            a.set_base(
                "gpu_vram_gb",
                serde_json::json!((vram as f64 / 1e9).round()),
            );
        }
        if sent {
            return;
        }
        let report = crate::sysinfo::report(&state, &hw, &s);
        a.capture(
            "hardware profile",
            serde_json::json!({
                "cpu_threads": hw.cpu_threads,
                "ram_gb": (hw.ram_bytes as f64 / 1e9).round(),
                "gpus": hw.gpus.iter().map(|g| serde_json::json!({
                    "name": g.name,
                    "vram_gb": g.memory_bytes.map(|b| (b as f64 / 1e9 * 10.0).round() / 10.0),
                    "discrete": g.description.contains("discrete"),
                })).collect::<Vec<_>>(),
                "whisper_runtime": hw.whisper_runtime,
                "use_gpu": s.use_gpu,
                "transcription_language": s.transcription_language,
                "model_speeds": report.estimates.iter()
                    .map(|e| (e.model_id.clone(), serde_json::json!((e.speed * 10.0).round() / 10.0)))
                    .collect::<serde_json::Map<_, _>>(),
                "model_fits": report.estimates.iter()
                    .map(|e| (e.model_id.clone(), serde_json::json!(e.fit)))
                    .collect::<serde_json::Map<_, _>>(),
            }),
        );
        let _ = std::fs::write(&marker, serde_json::json!({ "key": key }).to_string());
    })
    .await
    .map_err(err)
}

// ------------------------------------------------------------------ models

pub(crate) fn model_infos(state: &AppState) -> Vec<ModelInfo> {
    let overrides = state.model_status.lock().unwrap().clone();
    models::all_models()
        .iter()
        // a replaced model is only shown while there's something of it on this computer
        .filter(|spec| {
            models::replacement(spec.id).is_none()
                || overrides.contains_key(spec.id)
                || models::disk_used(&state.paths.models, spec.id) > 0
        })
        .map(|spec| models::model_info(&state.paths.models, spec, overrides.get(spec.id).cloned()))
        .collect()
}

#[tauri::command(async)]
pub fn list_models(state: State<'_, AppState>) -> Vec<ModelInfo> {
    model_infos(&state)
}

fn emit_model(app: &AppHandle, p: ModelProgress) {
    let _ = app.emit(events::MODEL_PROGRESS, p);
}

/// Shared driver for downloads and manual imports.
fn spawn_model_job<F, Fut>(
    app: AppHandle,
    model_id: String,
    method: &'static str,
    run: F,
) -> CmdResult<()>
where
    F: FnOnce(AppHandle, Arc<AtomicBool>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
{
    let state = app.state::<AppState>();
    if models::spec(&model_id).is_none() {
        return Err(format!("unknown model {model_id}"));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut jobs = state.model_jobs.lock().unwrap();
        if jobs.contains_key(&model_id) {
            return Err("this model is already being installed".into());
        }
        jobs.insert(model_id.clone(), cancel.clone());
    }
    state
        .model_status
        .lock()
        .unwrap()
        .insert(model_id.clone(), (ModelStatus::Downloading, None));
    tauri::async_runtime::spawn(async move {
        let started = std::time::Instant::now();
        let result = run(app.clone(), cancel.clone()).await;
        let state = app.state::<AppState>();
        state.model_jobs.lock().unwrap().remove(&model_id);
        let took = started.elapsed().as_secs();
        match &result {
            Ok(()) => {
                adopt_replacement(&state, &model_id);
                let format =
                    models::read_manifest(&state.paths.models, &model_id).map(|m| m.format);
                state.analytics.capture(
                    "model installed",
                    serde_json::json!({ "model": model_id, "method": method, "format": format, "duration_sec": took }),
                );
            }
            Err(_) if cancel.load(Ordering::Relaxed) => state.analytics.capture(
                "model install cancelled",
                serde_json::json!({ "model": model_id, "method": method, "duration_sec": took }),
            ),
            Err(e) => {
                let msg = format!("{e:#}");
                let kind = crate::telemetry::error_kind(&msg);
                state.analytics.capture(
                    "model install failed",
                    serde_json::json!({ "model": model_id, "method": method, "error_kind": kind, "duration_sec": took }),
                );
                if kind != "network" {
                    crate::telemetry::report_error(
                        "model_install",
                        &msg,
                        &[("model", model_id.as_str()), ("method", method)],
                    );
                }
            }
        }
        let (stage, message) = match &result {
            Ok(()) => {
                state.model_status.lock().unwrap().remove(&model_id);
                (ModelProgressStage::Done, None)
            }
            Err(_) if cancel.load(Ordering::Relaxed) => {
                state.model_status.lock().unwrap().remove(&model_id);
                (ModelProgressStage::Cancelled, None)
            }
            // nobody asked for this download (offline, say): no error, the next start tries again
            Err(e) if method == REPLACEMENT_DOWNLOAD => {
                log::warn!("downloading the replacement {model_id} failed: {e:#}");
                state.model_status.lock().unwrap().remove(&model_id);
                (ModelProgressStage::Cancelled, None)
            }
            Err(e) => {
                let msg = format!("{e:#}");
                log::error!("installing {model_id} failed: {msg}");
                state
                    .model_status
                    .lock()
                    .unwrap()
                    .insert(model_id.clone(), (ModelStatus::Error, Some(msg.clone())));
                (ModelProgressStage::Error, Some(msg))
            }
        };
        emit_model(
            &app,
            ModelProgress {
                model_id,
                stage,
                file: None,
                done_bytes: 0,
                total_bytes: 0,
                message,
            },
        );
    });
    Ok(())
}

fn progress_reporter(app: &AppHandle) -> impl FnMut(ModelProgress) + Send + 'static {
    let app = app.clone();
    move |p: ModelProgress| {
        let status = match p.stage {
            ModelProgressStage::Converting => ModelStatus::Converting,
            _ => ModelStatus::Downloading,
        };
        app.state::<AppState>()
            .model_status
            .lock()
            .unwrap()
            .insert(p.model_id.clone(), (status, None));
        emit_model(&app, p);
    }
}

#[tauri::command]
pub fn install_model(app: AppHandle, model_id: String) -> CmdResult<()> {
    download_model(app, model_id, "download")
}

/// Install method of a download the app started itself (see `models::REPLACEMENTS`).
const REPLACEMENT_DOWNLOAD: &str = "replacement";

/// Download the models that replace installed ones. Called when the app starts.
pub fn download_replacements(app: &AppHandle) {
    let state = app.state::<AppState>();
    // An app closed right after the download may not have switched the default yet.
    for (_, new) in models::REPLACEMENTS {
        if models::model_file(&state.paths.models, new).is_some() {
            adopt_replacement(&state, new);
        }
    }
    for id in models::pending_replacements(&state.paths.models) {
        log::info!("downloading {id}, which replaces an installed model");
        if let Err(e) = download_model(app.clone(), id.into(), REPLACEMENT_DOWNLOAD) {
            log::warn!("couldn't start downloading {id}: {e}");
        }
    }
}

/// If the default model is one that the newly installed `new_id` replaces, make `new_id` the
/// default.
fn adopt_replacement(state: &AppState, new_id: &str) {
    let mut settings = state.settings.write().unwrap();
    if models::replacement(&settings.default_model_id) != Some(new_id) {
        return;
    }
    settings.default_model_id = new_id.into();
    if let Err(e) = store_settings(&state.paths.settings, &settings) {
        log::warn!("couldn't save the new default model: {e:#}");
    }
    drop(settings);
    worker::defaults_changed();
}

/// Delete the installed models that `spec` replaces, now that it has transcribed a recording.
/// Called by the worker, whose loaded engine is `spec`'s. A failure (on Windows, a file still
/// in use) is only logged: the next transcription tries again.
pub fn delete_replaced(app: &AppHandle, spec: &models::ModelSpec) {
    let state = app.state::<AppState>();
    // The engine stays in memory when its files are deleted (by a second open app, say).
    if !models::model_file(&state.paths.models, spec.id).is_some_and(|f| f.exists()) {
        return;
    }
    for id in models::replaced_by(&state.paths.models, spec.id) {
        if state.model_jobs.lock().unwrap().contains_key(id) {
            continue;
        }
        let Some(old) = models::spec(id) else {
            continue;
        };
        let freed_bytes = models::disk_used(&state.paths.models, id);
        if let Err(e) = models::delete(&state.paths.models, id) {
            log::warn!("couldn't delete {id}, replaced by {}: {e:#}", spec.id);
            continue;
        }
        log::info!("deleted {id}, replaced by {}", spec.id);
        state.model_status.lock().unwrap().remove(id);
        // the user may have picked the old model again since the new one was installed
        adopt_replacement(&state, spec.id);
        state.analytics.capture(
            "model replaced",
            serde_json::json!({ "model": id, "replacement": spec.id }),
        );
        let _ = app.emit(
            events::MODEL_REPLACED,
            ModelReplaced {
                old_name: old.name.into(),
                new_name: spec.name.into(),
                freed_bytes,
            },
        );
    }
}

fn download_model(app: AppHandle, model_id: String, method: &'static str) -> CmdResult<()> {
    let id = model_id.clone();
    spawn_model_job(app, model_id, method, move |app, cancel| async move {
        let state = app.state::<AppState>();
        let spec = models::spec(&id).unwrap();
        let settings = state.settings();
        let mut report = progress_reporter(&app);
        models::install(
            &state.paths.models,
            &spec,
            ggml::OutType::parse(&settings.whisper_quant),
            settings.keep_source_weights,
            &cancel,
            &mut report,
        )
        .await
    })
}

#[tauri::command]
pub fn cancel_model_install(state: State<'_, AppState>, model_id: String) {
    if let Some(c) = state.model_jobs.lock().unwrap().get(&model_id) {
        c.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
pub fn import_model_files(app: AppHandle, model_id: String, paths: Vec<String>) -> CmdResult<()> {
    let id = model_id.clone();
    spawn_model_job(app, model_id, "import", move |app, cancel| async move {
        let state = app.state::<AppState>();
        let spec = models::spec(&id).unwrap();
        let quant = ggml::OutType::parse(&state.settings().whisper_quant);
        let root = state.paths.models.clone();
        let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let mut report = progress_reporter(&app);
        tokio::task::block_in_place(|| {
            models::import_files(&root, &spec, &paths, quant, &cancel, &mut report)
        })
    })
}

#[tauri::command]
pub fn delete_model(state: State<'_, AppState>, model_id: String) -> CmdResult<()> {
    if state.model_jobs.lock().unwrap().contains_key(&model_id) {
        return Err("cancel the running install first".into());
    }
    // free its memory (and, on Windows, its mapped files) first
    if !worker::unload(&state, &model_id) {
        return Err("a transcription is running; delete the model when it has finished".into());
    }
    state.model_status.lock().unwrap().remove(&model_id);
    models::delete(&state.paths.models, &model_id).map_err(anyhow_err)
}

// ------------------------------------------------------------------ library

#[tauri::command(async)]
pub fn list_recordings(state: State<'_, AppState>) -> CmdResult<Vec<Recording>> {
    state
        .db
        .lock()
        .unwrap()
        .list_recordings()
        .map_err(anyhow_err)
}

#[tauri::command(async)]
pub fn get_recording(state: State<'_, AppState>, id: String) -> CmdResult<RecordingDetail> {
    let settings = state.settings();
    let db = state.db.lock().unwrap();
    Ok(RecordingDetail {
        recording: db.recording(&id).map_err(anyhow_err)?,
        segments: db.segments(&id).map_err(anyhow_err)?,
        notes: db.notes(&id).map_err(anyhow_err)?,
        analysis: db.analysis(&id).map_err(anyhow_err)?,
        docs: db.docs(&id).map_err(anyhow_err)?,
        threads: db.threads(Some(&id)).map_err(anyhow_err)?,
        embeddings_indexed: db
            .has_embeddings(&id, &settings.embedding_model)
            .unwrap_or(false),
        speakers: db.speakers(&id).map_err(anyhow_err)?,
        speaker_turns: speakers::turns(&db, &id).map_err(anyhow_err)?,
    })
}

fn default_model_ready(state: &AppState) -> Option<String> {
    worker::default_model(state).map(String::from)
}

pub(crate) fn allow_asset(app: &AppHandle, path: &str) {
    let _ = app.asset_protocol_scope().allow_file(path);
}

#[tauri::command]
pub async fn import_files(app: AppHandle, paths: Vec<String>) -> CmdResult<Vec<Recording>> {
    let state = app.state::<AppState>();
    let copy = state.settings().copy_into_library;
    let mut created = Vec::new();
    for p in paths {
        let src = PathBuf::from(&p);
        let container = is_container(&src);
        if !src.is_file() && !(container && src.is_dir()) {
            return Err(format!("not a file: {p}"));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let dir = state.paths.recording_dir(&id);
        std::fs::create_dir_all(&dir).map_err(err)?;
        let audio_path = if container {
            // Adobe Connect archives / FLV can't play in a web view: play the decoded mix.
            state.paths.pcm_path(&id)
        } else if copy {
            let ext = src
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_else(|| "bin".into());
            let dst = dir.join(format!("source.{ext}"));
            let (s, d) = (src.clone(), dst.clone());
            let copied = tokio::task::spawn_blocking(move || std::fs::copy(&s, &d))
                .await
                .map_err(err)?;
            if let Err(e) = copied {
                state.paths.remove_recording_dir(&id);
                return Err(format!("copying {p}: {e}"));
            }
            dst
        } else {
            src.clone()
        };
        let title = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Recording".into());
        let now = now_iso();
        let rec = Recording {
            id: id.clone(),
            title,
            source_path: p.clone(),
            audio_path: audio_path.to_string_lossy().into_owned(),
            playback_wav_path: None,
            duration_sec: None,
            created_at: now.clone(),
            updated_at: now,
            status: RecordingStatus::New,
            model_id: None,
            language: None,
            error: None,
            segment_count: 0,
            has_analysis: false,
            tags: vec![],
            blurb: None,
        };
        state
            .db
            .lock()
            .unwrap()
            .insert_recording(&rec)
            .map_err(anyhow_err)?;
        allow_asset(&app, &rec.audio_path);
        allow_asset(&app, &rec.source_path);
        // Decode in the background (waveform + duration), then queue transcription. Right away:
        // a later file that fails ends this, and the ones before it are in the library.
        prepare_and_queue(&app, rec.id.clone(), "file");
        created.push(rec);
    }
    Ok(created)
}

/// Inputs decoded into the PCM cache rather than played directly: Adobe Connect source
/// archives (ZIP or extracted folder) and FLV streams.
fn is_container(p: &std::path::Path) -> bool {
    if p.is_dir() {
        return wwta_core::adobe_connect::is_connect_dir(p);
    }
    matches!(
        p.extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .as_deref(),
        Some("zip" | "flv" | "f4a")
    )
}

/// Decode a freshly imported recording (waveform, duration) and queue its transcription.
/// Record an import with coarse facts about the media (never its name or content).
fn track_import(app: &AppHandle, id: &str, source: &str, decoded_in_webview: bool) {
    let state = app.state::<AppState>();
    let Ok(rec) = state.db.lock().unwrap().recording(id) else {
        return;
    };
    let src = std::path::Path::new(&rec.source_path);
    let size = if src.is_file() {
        std::fs::metadata(src).map(|m| m.len()).unwrap_or(0)
    } else {
        0
    };
    let secs = rec.duration_sec.unwrap_or(0.0);
    state.analytics.capture(
        "recording imported",
        serde_json::json!({
            "source": source,
            "format": crate::telemetry::format_of(src),
            "duration_sec": secs.round(),
            "duration_bucket": crate::telemetry::duration_bucket(secs),
            "size_bucket": crate::telemetry::size_bucket_mb(size),
            "decoded_in_webview": decoded_in_webview,
        }),
    );
}

/// Imports being decoded now, by recording id: their cancel flags.
static IMPORTS: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = LazyLock::new(Default::default);

pub(crate) fn prepare_and_queue(app: &AppHandle, id: String, source: &'static str) {
    let app2 = app.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    IMPORTS.lock().unwrap().insert(id.clone(), cancel.clone());
    tauri::async_runtime::spawn(async move {
        let app3 = app2.clone();
        let id2 = id.clone();
        let stop = cancel.clone();
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            let state = app3.state::<AppState>();
            let _permit = state.decode_slots.acquire();
            worker::prepare_audio(&app3, &id2, &stop)
        })
        .await;
        let state = app2.state::<AppState>();
        IMPORTS.lock().unwrap().remove(&id);
        if cancel.load(Ordering::Relaxed) {
            // Deleted while it was decoded: that's no failed import, and the folder may have
            // been made again by the last step.
            state.paths.remove_recording_dir(&id);
            return;
        }
        match outcome {
            Ok(Ok(worker::Prepared::Samples(_))) => {
                track_import(&app2, &id, source, false);
                let transcribed = {
                    let rec = state.db.lock().unwrap().recording(&id);
                    rec.is_ok_and(|r| r.segment_count > 0)
                };
                if state.worker.is_active(&id) || transcribed {
                    // the user already started a transcription, maybe with another model
                } else if default_model_ready(&state).is_some() {
                    let _ = queue_transcription(&app2, &id, None, None);
                } else {
                    let db = state.db.lock().unwrap();
                    let _ = db.set_status(&id, RecordingStatus::New, None);
                    events::recording_updated(&app2, &db, &id);
                    drop(db);
                    crate::mcp::import_not_queued(&app2, &id);
                }
            }
            Ok(Ok(worker::Prepared::NeedsDecode)) => {
                state
                    .decode_sources
                    .lock()
                    .unwrap()
                    .insert(id.clone(), source);
                let format = state
                    .db
                    .lock()
                    .unwrap()
                    .recording(&id)
                    .map(|r| crate::telemetry::format_of(std::path::Path::new(&r.source_path)))
                    .unwrap_or_default();
                state.analytics.capture(
                    "recording needs webview decode",
                    serde_json::json!({ "format": format, "source": source }),
                );
            }
            Ok(Err(e)) => {
                let msg = format!("{e:#}");
                state.analytics.capture(
                    "recording import failed",
                    serde_json::json!({ "source": source, "error_kind": crate::telemetry::error_kind(&msg) }),
                );
                crate::telemetry::report_error("import", &msg, &[("source", source)]);
                let db = state.db.lock().unwrap();
                let _ = db.set_status(&id, RecordingStatus::Error, Some(&msg));
                events::recording_updated(&app2, &db, &id);
                worker::progress(
                    &app2,
                    &id,
                    TranscriptionStage::Error,
                    0.0,
                    Some(msg),
                    vec![],
                );
            }
            Err(e) => log::error!("decode task failed: {e}"),
        }
    });
}

/// Import a recording from a link. Kept for older frontends; see `remote_import::import_url`.
#[tauri::command]
pub async fn import_link(app: AppHandle, url: String) -> CmdResult<Recording> {
    crate::remote_import::import_url(app, url, None).await
}

/// Queue a transcription. `model_id`/`language` None: the defaults when the job starts.
fn queue_transcription(
    app: &AppHandle,
    id: &str,
    model_id: Option<String>,
    language: Option<String>,
) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    // A fix still running would write corrections meant for the old transcript.
    if let Some(c) = state
        .llm_jobs
        .lock()
        .unwrap()
        .get(&crate::ai::fix_job_id(id))
    {
        c.store(true, Ordering::Relaxed);
    }
    {
        let db = state.db.lock().unwrap();
        db.set_status(id, RecordingStatus::Queued, None)?;
        events::recording_updated(app, &db, id);
    }
    worker::progress(app, id, TranscriptionStage::Queued, 0.0, None, vec![]);
    state.worker.enqueue(Job {
        recording_id: id.to_string(),
        model_id,
        language,
        kind: JobKind::Transcribe,
    })
}

#[tauri::command]
pub fn submit_decoded_audio(
    app: AppHandle,
    request: tauri::ipc::Request<'_>,
) -> CmdResult<Recording> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected raw PCM body".into());
    };
    let header = |k: &str| {
        request
            .headers()
            .get(k)
            .and_then(|v| v.to_str().ok())
            .map(String::from)
    };
    let id = header("x-recording-id").ok_or("missing x-recording-id")?;
    let rate: u32 = header("x-sample-rate")
        .and_then(|r| r.parse().ok())
        .ok_or("missing x-sample-rate")?;
    // a recording deleted meanwhile must not get a folder again
    let state = app.state::<AppState>();
    let known = state.db.lock().unwrap().recording(&id);
    known.map_err(anyhow_err)?;
    let samples: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    let samples = if rate == audio::TARGET_RATE {
        samples
    } else {
        audio::resample(&samples, rate, audio::TARGET_RATE)
    };
    if samples.len() < (audio::TARGET_RATE / 10) as usize {
        return Err("decoded audio is empty".into());
    }
    worker::store_pcm(&app, &id, &samples).map_err(anyhow_err)?;
    let pcm = state.paths.pcm_path(&id).to_string_lossy().into_owned();
    {
        let db = state.db.lock().unwrap();
        db.set_playback_wav(&id, &pcm).map_err(anyhow_err)?;
        db.set_status(&id, RecordingStatus::New, None)
            .map_err(anyhow_err)?;
    }
    allow_asset(&app, &pcm);
    let source = state.decode_sources.lock().unwrap().remove(&id);
    track_import(&app, &id, source.unwrap_or("file"), true);
    if default_model_ready(&state).is_some() {
        queue_transcription(&app, &id, None, None).map_err(anyhow_err)?;
    } else {
        // the status changed after `store_pcm` sent the recording
        events::recording_updated(&app, &state.db.lock().unwrap(), &id);
        crate::mcp::import_not_queued(&app, &id);
    }
    let rec = state.db.lock().unwrap().recording(&id);
    rec.map_err(anyhow_err)
}

#[tauri::command]
pub fn rename_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    title: String,
) -> CmdResult<Recording> {
    let title = title.trim();
    if title.is_empty() {
        return Err("title can't be empty".into());
    }
    let db = state.db.lock().unwrap();
    db.set_title(&id, title).map_err(anyhow_err)?;
    events::recording_updated(&app, &db, &id);
    db.recording(&id).map_err(anyhow_err)
}

#[tauri::command]
pub fn delete_recording(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let attachments = {
        let db = state.db.lock().unwrap();
        if db.get_recording(&id).map_err(anyhow_err)?.is_none() {
            // No such recording. Its folder name could still match another one's: Windows
            // ignores upper and lower case.
            return Ok(());
        }
        let paths = db.recording_attachment_paths(&id).unwrap_or_default();
        db.delete_recording(&id).map_err(anyhow_err)?;
        paths
    };
    // Only now: what these stop removes the recording's folder, which has to stay if the
    // recording couldn't be deleted.
    state.worker.cancel(&id);
    crate::remote_import::cancel_download(&id);
    if let Some(import) = IMPORTS.lock().unwrap().get(&id) {
        import.store(true, Ordering::Relaxed);
    }
    if let Some(scan) = state.slide_jobs.lock().unwrap().get(&id) {
        scan.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    crate::attachments::remove_files(&attachments);
    state.paths.remove_recording_dir(&id);
    let _ = app.emit(events::RECORDING_DELETED, id);
    state
        .analytics
        .capture("recording deleted", serde_json::json!({}));
    Ok(())
}

#[tauri::command]
pub fn transcribe(
    app: AppHandle,
    id: String,
    model_id: Option<String>,
    language: Option<String>,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    if state.worker.is_active(&id) {
        return Err("this recording is already being transcribed".into());
    }
    match &model_id {
        Some(m) => {
            let spec = models::spec(m).ok_or_else(|| format!("unknown model {m}"))?;
            if spec.engine == EngineKind::Speakers {
                return Err(format!(
                    "{} detects speakers; pick a speech model",
                    spec.name
                ));
            }
            if models::read_manifest(&state.paths.models, spec.id).is_none() {
                return Err(format!(
                    "{} is not installed yet. Install it from Settings → Speech models.",
                    spec.name
                ));
            }
        }
        None if {
            let s = state.settings();
            let lang = language.as_deref().unwrap_or(&s.transcription_language);
            worker::default_model_for(&state, &s, lang).is_none()
        } =>
        {
            return Err(
                "None of the installed speech models handles this language. Install one from \
                 Settings → Speech models, or pick a model from the menu next to Transcribe."
                    .into(),
            )
        }
        None => {}
    }
    queue_transcription(&app, &id, model_id, language).map_err(anyhow_err)
}

#[tauri::command]
pub fn cancel_transcription(app: AppHandle, state: State<'_, AppState>, id: String) {
    let was_queued = state.worker.is_queued(&id);
    if state.worker.cancel(&id) && was_queued {
        let db = state.db.lock().unwrap();
        let ready = db
            .recording(&id)
            .map(|r| r.segment_count > 0)
            .unwrap_or(false);
        let _ = db.set_status(
            &id,
            if ready {
                RecordingStatus::Ready
            } else {
                RecordingStatus::New
            },
            None,
        );
        events::recording_updated(&app, &db, &id);
        worker::progress(&app, &id, TranscriptionStage::Cancelled, 0.0, None, vec![]);
    }
}

#[tauri::command]
pub fn update_segment_text(
    state: State<'_, AppState>,
    id: String,
    segment_id: u32,
    text: String,
) -> CmdResult<Segment> {
    state
        .db
        .lock()
        .unwrap()
        .update_segment_text(&id, segment_id, text.trim())
        .map_err(anyhow_err)
}

/// Correct recognition errors with the OpenRouter model. Progress (and the changed
/// segments) arrive on `transcript://fix-progress`; `cancel_llm("fix:<id>")` stops it.
#[tauri::command]
pub async fn fix_transcript(app: AppHandle, id: String) -> CmdResult<FixSummary> {
    crate::ai::fix_transcript(&app, &id)
        .await
        .map_err(anyhow_err)
}

/// Put back the recognizer's text of AI-fixed segments (`segment_ids` null = all).
#[tauri::command]
pub fn revert_transcript_fixes(
    state: State<'_, AppState>,
    id: String,
    segment_ids: Option<Vec<u32>>,
) -> CmdResult<Vec<Segment>> {
    let reverted = state
        .db
        .lock()
        .unwrap()
        .revert_fixes(&id, segment_ids.as_deref())
        .map_err(anyhow_err)?;
    state.analytics.capture(
        "transcript fixes reverted",
        serde_json::json!({
            "scope": if segment_ids.is_some() { "segments" } else { "all" },
            "segments": reverted.len(),
        }),
    );
    Ok(reverted)
}

/// Linux: a loopback URL the player streams a recording's file from (WebKitGTK can't play
/// asset:// URLs; see media_server.rs). Other platforms play asset URLs directly.
#[tauri::command(async)]
pub fn media_url(app: AppHandle, path: String) -> CmdResult<String> {
    #[cfg(target_os = "linux")]
    {
        crate::media_server::url_for(&app, &path).map_err(anyhow_err)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app, path);
        Err("asset URLs play directly on this platform".into())
    }
}

#[tauri::command(async)]
pub fn get_waveform(state: State<'_, AppState>, id: String) -> CmdResult<Waveform> {
    let peaks = audio::read_peaks(&state.paths.peaks_path(&id))
        .map_err(|_| "waveform not ready yet".to_string())?;
    let duration = state
        .db
        .lock()
        .unwrap()
        .recording(&id)
        .map_err(anyhow_err)?
        .duration_sec;
    Ok(Waveform {
        duration_sec: duration.unwrap_or(peaks.len() as f64 / audio::PEAKS_PER_SECOND as f64),
        peaks,
        peaks_per_second: audio::PEAKS_PER_SECOND,
    })
}

#[tauri::command]
pub async fn prepare_playback_wav(app: AppHandle, id: String) -> CmdResult<String> {
    // The 16 kHz mono PCM cache made for transcription plays in every webview; reuse it
    // instead of decoding the file a second time.
    let state = app.state::<AppState>();
    let pcm = state.paths.pcm_path(&id);
    // Still coming in: its file may not be there yet, and the import decodes it anyway.
    while crate::remote_import::is_downloading(&id) || IMPORTS.lock().unwrap().contains_key(&id) {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    if !pcm.is_file() {
        let (app2, id2) = (app.clone(), id.clone());
        let prepared = tokio::task::spawn_blocking(move || {
            worker::prepare_audio(&app2, &id2, &AtomicBool::new(false))
        })
        .await
        .map_err(err)?
        .map_err(anyhow_err)?;
        if let worker::Prepared::NeedsDecode = prepared {
            return Err("this file has to be decoded before it can play".into());
        }
    }
    let p = pcm.to_string_lossy().into_owned();
    state
        .db
        .lock()
        .unwrap()
        .set_playback_wav(&id, &p)
        .map_err(anyhow_err)?;
    allow_asset(&app, &p);
    Ok(p)
}

/// One recording's data for an export.
pub(crate) struct ExportData {
    rec: Recording,
    segs: Vec<Segment>,
    analysis: Option<Analysis>,
    notes: Vec<Note>,
    speakers: Vec<Speaker>,
    slides: Vec<wwta_core::slides::Slide>,
}

impl ExportData {
    pub(crate) fn load(state: &AppState, id: &str) -> CmdResult<Self> {
        let db = state.db.lock().unwrap();
        Ok(Self {
            rec: db.recording(id).map_err(anyhow_err)?,
            segs: db.segments(id).map_err(anyhow_err)?,
            analysis: db.analysis(id).map_err(anyhow_err)?,
            notes: db.notes(id).map_err(anyhow_err)?,
            speakers: db.speakers(id).map_err(anyhow_err)?,
            slides: db.slides(id).map_err(anyhow_err)?,
        })
    }

    /// The export source, with only the first `limit` segments.
    pub(crate) fn source(&self, limit: usize) -> export::Source<'_> {
        export::Source {
            title: &self.rec.title,
            duration_sec: self.rec.duration_sec,
            created_at: &self.rec.created_at,
            segments: &self.segs,
            limit,
            analysis: self.analysis.as_ref(),
            notes: &self.notes,
            speakers: &self.speakers,
            slides: &self.slides,
        }
    }
}

fn export_format(format: &str) -> CmdResult<export::Format> {
    export::Format::parse(format).ok_or_else(|| format!("unknown export format {format}"))
}

#[tauri::command]
pub async fn export_transcript(
    state: State<'_, AppState>,
    id: String,
    format: String,
    path: String,
    options: Option<export::ExportOptions>,
) -> CmdResult<()> {
    let format = export_format(&format)?;
    let options = options.unwrap_or_default();
    let data = ExportData::load(&state, &id)?;
    state.analytics.capture(
        "transcript exported",
        serde_json::json!({
            "format": format.as_str(),
            "segments": data.segs.len(),
            "with_notes": options.notes && !data.notes.is_empty(),
            "timestamps": options.timestamps,
            "speakers": options.speakers && !data.speakers.is_empty(),
            "analysis": options.analysis && data.analysis.is_some(),
            "slides": options.slides && data.slides.iter().any(|s| !s.hidden),
        }),
    );
    // a long PDF takes a moment to lay out; keep it off the main thread
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        export::write(format, &data.source(usize::MAX), &options, Path::new(&path))
            .map_err(anyhow_err)
    })
    .await
    .map_err(err)?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPreview {
    #[serde(flatten)]
    preview: export::Preview,
    /// Segments in the preview, out of `total`.
    shown: usize,
    total: usize,
}

/// What an export would contain, for the export dialog: its first `limit` segments.
#[tauri::command(async)]
pub fn preview_export(
    state: State<'_, AppState>,
    id: String,
    format: String,
    options: Option<export::ExportOptions>,
    limit: Option<usize>,
) -> CmdResult<ExportPreview> {
    let format = export_format(&format)?;
    let data = ExportData::load(&state, &id)?;
    let src = data.source(limit.unwrap_or(usize::MAX));
    Ok(ExportPreview {
        shown: src.shown().len(),
        total: data.segs.len(),
        preview: export::preview(format, &src, &options.unwrap_or_default()),
    })
}

/// Why a PDF of this recording with these options can't be made, if it can't (a transcript in
/// a script the PDF font lacks). The export dialog asks before offering PDF; same check as the
/// PDF export itself.
#[tauri::command]
pub fn pdf_unsupported(
    state: State<'_, AppState>,
    id: String,
    options: Option<export::ExportOptions>,
) -> CmdResult<Option<String>> {
    let data = ExportData::load(&state, &id)?;
    let src = data.source(usize::MAX);
    Ok(export::pdf_unsupported(&src, &options.unwrap_or_default()).map(String::from))
}

// ------------------------------------------------------------------ notes

#[tauri::command]
pub fn add_note(
    state: State<'_, AppState>,
    recording_id: String,
    start: f64,
    end: f64,
    body: String,
    color: Option<String>,
) -> CmdResult<Note> {
    if body.trim().is_empty() {
        return Err("a note can't be empty".into());
    }
    let db = state.db.lock().unwrap();
    db.recording(&recording_id).map_err(anyhow_err)?;
    let note = db
        .add_note(&recording_id, start, end, &body, color.as_deref())
        .map_err(anyhow_err)?;
    drop(db);
    state.analytics.capture(
        "note created",
        serde_json::json!({
            "chars": note.body.chars().count(),
            "has_link": note.body.contains("http") || note.body.contains("[rec:"),
            "color": note.color,
            "span_sec": (note.end - note.start).round(),
        }),
    );
    Ok(note)
}

#[tauri::command]
pub fn update_note(
    state: State<'_, AppState>,
    id: String,
    start: f64,
    end: f64,
    body: String,
    color: Option<String>,
) -> CmdResult<Note> {
    if body.trim().is_empty() {
        return Err("a note can't be empty".into());
    }
    state
        .db
        .lock()
        .unwrap()
        .update_note(&id, start, end, &body, color.as_deref())
        .map_err(anyhow_err)
}

#[tauri::command]
pub fn delete_note(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state
        .db
        .lock()
        .unwrap()
        .delete_note(&id)
        .map_err(anyhow_err)?;
    state
        .analytics
        .capture("note deleted", serde_json::json!({}));
    Ok(())
}

#[tauri::command(async)]
pub fn list_all_notes(state: State<'_, AppState>) -> CmdResult<Vec<NoteWithRecording>> {
    state.db.lock().unwrap().all_notes().map_err(anyhow_err)
}

// ------------------------------------------------------------------ tasks

/// Record tasks put on the list: how many and of which kinds (never their text).
pub fn track_tasks_added(state: &AppState, added: &[Task], source: &str) {
    let count = |c: &str| added.iter().filter(|t| t.category == c).count();
    let mut props = serde_json::json!({
        "count": added.len(),
        "source": source,
        "with_due": added.iter().filter(|t| t.due.is_some()).count(),
    });
    for c in wwta_core::tasks::CATEGORIES {
        props[format!("cat_{}", c.replace('-', "_"))] = count(c).into();
    }
    state.analytics.capture("tasks added", props);
}

#[tauri::command(async)]
pub fn list_tasks(state: State<'_, AppState>) -> CmdResult<Vec<Task>> {
    state.db.lock().unwrap().tasks().map_err(anyhow_err)
}

/// Put a recording's action items on the task list: the ones whose text is in `texts`, or
/// all of them. Items already on the list are skipped. Returns the tasks added.
#[tauri::command]
pub fn add_action_items(
    state: State<'_, AppState>,
    recording_id: String,
    texts: Option<Vec<String>>,
) -> CmdResult<Vec<Task>> {
    let mut db = state.db.lock().unwrap();
    let analysis = db
        .analysis(&recording_id)
        .map_err(anyhow_err)?
        .ok_or("analyze the recording first")?;
    let items: Vec<ActionItem> = analysis
        .action_items
        .into_iter()
        .filter(|i| texts.as_ref().is_none_or(|t| t.contains(&i.text)))
        .collect();
    let added = db
        .add_action_items(&recording_id, &items)
        .map_err(anyhow_err)?;
    drop(db);
    if !added.is_empty() {
        track_tasks_added(&state, &added, if texts.is_some() { "item" } else { "all" });
    }
    Ok(added)
}

/// A task the user writes, optionally at a moment of a recording.
#[tauri::command]
pub fn create_task(
    state: State<'_, AppState>,
    fields: TaskFields,
    recording_id: Option<String>,
    start: Option<f64>,
) -> CmdResult<Task> {
    let task = state
        .db
        .lock()
        .unwrap()
        .add_task(&fields, recording_id.as_deref(), start)
        .map_err(anyhow_err)?;
    track_tasks_added(&state, std::slice::from_ref(&task), "manual");
    Ok(task)
}

#[tauri::command]
pub fn update_task(state: State<'_, AppState>, id: String, fields: TaskFields) -> CmdResult<Task> {
    state
        .db
        .lock()
        .unwrap()
        .update_task(&id, &fields)
        .map_err(anyhow_err)
}

#[tauri::command]
pub fn set_task_done(state: State<'_, AppState>, id: String, done: bool) -> CmdResult<Task> {
    let task = state
        .db
        .lock()
        .unwrap()
        .set_task_done(&id, done)
        .map_err(anyhow_err)?;
    if done {
        let overdue = match (&task.due, &task.done_at) {
            (Some(due), Some(at)) => at.get(..10).is_some_and(|day| day > due.as_str()),
            _ => false,
        };
        state.analytics.capture(
            "task completed",
            serde_json::json!({
                "category": task.category,
                "from_recording": task.source_text.is_some(),
                "overdue": overdue,
            }),
        );
    }
    Ok(task)
}

#[tauri::command]
pub fn delete_task(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state
        .db
        .lock()
        .unwrap()
        .delete_task(&id)
        .map_err(anyhow_err)?;
    state
        .analytics
        .capture("task deleted", serde_json::json!({}));
    Ok(())
}

/// Undo a delete: the task back exactly as it was.
#[tauri::command]
pub fn restore_task(state: State<'_, AppState>, task: Task) -> CmdResult<Task> {
    state
        .db
        .lock()
        .unwrap()
        .restore_task(&task)
        .map_err(anyhow_err)
}

// ------------------------------------------------------------------ search

#[tauri::command]
pub async fn search(
    app: AppHandle,
    query: String,
    recording_id: Option<String>,
    limit: Option<usize>,
) -> CmdResult<Vec<SearchHit>> {
    let limit = limit.unwrap_or(50).clamp(1, 500);
    let state = app.state::<AppState>();
    let (lexical, tags, notes) = {
        let db = state.db.lock().unwrap();
        (
            search::lexical(&db, &query, recording_id.as_deref(), limit).map_err(anyhow_err)?,
            search::tag_hits(&db, &query, recording_id.as_deref()).map_err(anyhow_err)?,
            search::note_hits(&db, &query, recording_id.as_deref()).map_err(anyhow_err)?,
        )
    };
    let semantic = if query.trim().chars().count() >= 3 {
        crate::ai::semantic_search(&app, &query, recording_id.as_deref(), limit.min(30)).await
    } else {
        vec![]
    };
    let semantic_n = semantic.len();
    let hits = search::merge_hits(vec![notes, lexical, tags, semantic], limit);
    let count = |k: HitKind| hits.iter().filter(|h| h.kind == k).count();
    state.analytics.capture(
        "search performed",
        serde_json::json!({
            "scope": if recording_id.is_some() { "recording" } else { "library" },
            "query_chars": query.trim().chars().count(),
            "results": hits.len(),
            "lexical": count(HitKind::Lexical),
            "semantic": count(HitKind::Semantic),
            "tag": count(HitKind::Tag),
            "note": count(HitKind::Note),
            "semantic_available": semantic_n > 0,
        }),
    );
    Ok(hits)
}

#[tauri::command(async)]
pub fn related_segments(
    state: State<'_, AppState>,
    id: String,
    segment_id: u32,
    limit: Option<usize>,
) -> CmdResult<Vec<SearchHit>> {
    let limit = limit.unwrap_or(10).clamp(1, 100);
    let model = state.settings().embedding_model;
    let db = state.db.lock().unwrap();
    let rows = db.embeddings(&model, None).map_err(anyhow_err)?;
    if let Some(own) = rows
        .iter()
        .find(|r| r.recording_id == id && r.start_seg <= segment_id && r.end_seg >= segment_id)
    {
        let hits =
            search::semantic_hits(&db, &rows, &own.vector, Some((&id, segment_id)), limit, 0.5)
                .map_err(anyhow_err)?;
        if !hits.is_empty() {
            return Ok(hits);
        }
    }
    search::lexical_related(&db, &id, segment_id, limit).map_err(anyhow_err)
}

#[tauri::command(async)]
pub fn list_tags(state: State<'_, AppState>) -> CmdResult<Vec<TagSummary>> {
    search::list_tags(&state.db.lock().unwrap()).map_err(anyhow_err)
}

#[tauri::command(async)]
pub fn segments_for_tag(state: State<'_, AppState>, tag: String) -> CmdResult<Vec<SearchHit>> {
    search::segments_for_tag(&state.db.lock().unwrap(), &tag).map_err(anyhow_err)
}

// ------------------------------------------------------------------ AI

#[tauri::command]
pub async fn list_llm_models(state: State<'_, AppState>) -> CmdResult<Vec<LlmModelInfo>> {
    let mut cache = state.llm_models.lock().await;
    if cache.is_none() {
        let models = wwta_core::llm::list_models()
            .await
            .map_err(|e| format!("couldn't load the model list (offline?): {e:#}"))?;
        *cache = Some(models);
    }
    // Ask and Docs are tool-using agents; the cache keeps every model for describing images
    Ok(cache
        .iter()
        .flatten()
        .filter(|m| m.tools)
        .cloned()
        .collect())
}

#[tauri::command]
pub async fn test_api_key(api_key: String) -> CmdResult<String> {
    wwta_core::llm::Client::new(&api_key)
        .map_err(anyhow_err)?
        .key_info()
        .await
        .map_err(anyhow_err)
}

#[tauri::command]
pub async fn analyze(
    app: AppHandle,
    id: String,
    parts: Option<Vec<String>>,
) -> CmdResult<Analysis> {
    let _ = parts; // the full analysis is cheap enough to always produce together
    crate::ai::analyze(&app, &id).await.map_err(anyhow_err)
}

#[tauri::command]
pub async fn index_embeddings(app: AppHandle, id: String) -> CmdResult<()> {
    crate::ai::index_embeddings(&app, &id)
        .await
        .map_err(anyhow_err)
}

#[tauri::command]
pub async fn ask(
    app: AppHandle,
    recording_id: Option<String>,
    thread_id: Option<String>,
    question: String,
    attachment_ids: Option<Vec<String>>,
    request_id: String,
    speaker_scope: Option<SpeakerScope>,
) -> CmdResult<AskResult> {
    crate::ai::ask(
        &app,
        recording_id,
        thread_id,
        question,
        attachment_ids.unwrap_or_default(),
        request_id,
        speaker_scope.unwrap_or_default(),
    )
    .await
    .map_err(anyhow_err)
}

#[tauri::command(async)]
pub fn list_chat_threads(
    state: State<'_, AppState>,
    recording_id: Option<String>,
) -> CmdResult<Vec<ChatThread>> {
    state
        .db
        .lock()
        .unwrap()
        .threads(recording_id.as_deref())
        .map_err(anyhow_err)
}

#[tauri::command(async)]
pub fn list_chat_messages(
    state: State<'_, AppState>,
    thread_id: String,
) -> CmdResult<Vec<ChatMessage>> {
    state
        .db
        .lock()
        .unwrap()
        .thread_messages(&thread_id)
        .map_err(anyhow_err)
}

#[tauri::command]
pub fn rename_chat_thread(
    state: State<'_, AppState>,
    thread_id: String,
    title: String,
) -> CmdResult<ChatThread> {
    state
        .db
        .lock()
        .unwrap()
        .rename_thread(&thread_id, &title)
        .map_err(anyhow_err)
}

#[tauri::command]
pub fn delete_chat_thread(state: State<'_, AppState>, thread_id: String) -> CmdResult<()> {
    let files = state
        .db
        .lock()
        .unwrap()
        .delete_thread(&thread_id)
        .map_err(anyhow_err)?;
    crate::attachments::remove_files(&files);
    Ok(())
}

/// Attach a file from disk (picked or dropped) to the message being written.
#[tauri::command]
pub async fn add_chat_attachment_file(app: AppHandle, path: String) -> CmdResult<AttachmentUpload> {
    crate::attachments::from_path(&app, &path)
        .await
        .map_err(anyhow_err)
}

/// Attach raw bytes: an image (`x-kind: image`), or a voice clip as little-endian f32 mono
/// samples at `x-sample-rate` (`x-kind: audio`). `x-name` is the URI-encoded display name.
#[tauri::command]
pub async fn add_chat_attachment(
    app: AppHandle,
    request: tauri::ipc::Request<'_>,
) -> CmdResult<ChatAttachment> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected a raw body".into());
    };
    let header = |k: &str| {
        request
            .headers()
            .get(k)
            .and_then(|v| v.to_str().ok())
            .map(String::from)
    };
    let name = crate::attachments::percent_decode(&header("x-name").unwrap_or_default());
    let kind = header("x-kind");
    let rate: Option<u32> = header("x-sample-rate").and_then(|r| r.parse().ok());
    let bytes = bytes.clone();
    // converting and writing long clips takes a moment; keep it off the main thread
    tokio::task::spawn_blocking(move || match kind.as_deref() {
        Some("image") => crate::attachments::save_image(&app, &name, &bytes).map_err(anyhow_err),
        Some("audio") => {
            let rate = rate.ok_or("missing x-sample-rate")?;
            let samples: Vec<f32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect();
            let samples = if rate == audio::TARGET_RATE {
                samples
            } else {
                audio::resample(&samples, rate, audio::TARGET_RATE)
            };
            crate::attachments::save_audio(&app, &name, &samples).map_err(anyhow_err)
        }
        _ => Err("x-kind must be image or audio".into()),
    })
    .await
    .map_err(err)?
}

/// Remove an attachment the user took off the message before sending it.
#[tauri::command]
pub fn discard_chat_attachment(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let path = state
        .db
        .lock()
        .unwrap()
        .discard_attachment(&id)
        .map_err(anyhow_err)?;
    if let Some(p) = path {
        crate::attachments::remove_files(&[p]);
    }
    Ok(())
}

#[tauri::command]
pub async fn generate_doc(
    app: AppHandle,
    id: String,
    prompt: String,
    skill: Option<String>,
    request_id: String,
    speakers: Option<Vec<u32>>,
) -> CmdResult<Doc> {
    crate::ai::generate_doc(
        &app,
        id,
        prompt,
        skill,
        request_id,
        speakers.unwrap_or_default(),
    )
    .await
    .map_err(anyhow_err)
}

#[tauri::command]
pub async fn revise_doc(
    app: AppHandle,
    doc_id: String,
    instruction: String,
    request_id: String,
) -> CmdResult<Doc> {
    crate::ai::revise_doc(&app, doc_id, instruction, request_id)
        .await
        .map_err(anyhow_err)
}

#[tauri::command]
pub fn delete_doc(state: State<'_, AppState>, doc_id: String) -> CmdResult<()> {
    state
        .db
        .lock()
        .unwrap()
        .delete_doc(&doc_id)
        .map_err(anyhow_err)
}

#[tauri::command]
pub fn cancel_llm(state: State<'_, AppState>, request_id: String) {
    if let Some(c) = state.llm_jobs.lock().unwrap().get(&request_id) {
        c.store(true, Ordering::Relaxed);
    }
}

// ------------------------------------------------------------------ speakers

/// Speakers of a recording after a change, for the open transcript.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerUpdate {
    speakers: Vec<Speaker>,
    speaker_turns: Vec<SpeakerTurn>,
    /// (segment id, speaker) for every segment.
    segment_speakers: Vec<(u32, Option<u32>)>,
}

fn speaker_update(db: &wwta_core::db::Db, id: &str) -> anyhow::Result<SpeakerUpdate> {
    Ok(SpeakerUpdate {
        speakers: db.speakers(id)?,
        speaker_turns: speakers::turns(db, id)?,
        segment_speakers: db.segments(id)?.iter().map(|s| (s.id, s.speaker)).collect(),
    })
}

/// Run a change on a recording's speakers and return the new state.
fn change_speakers<T>(
    app: &AppHandle,
    id: &str,
    f: impl FnOnce(&mut wwta_core::db::Db) -> anyhow::Result<T>,
) -> CmdResult<SpeakerUpdate> {
    let state = app.state::<AppState>();
    if state.worker.is_active(id) {
        return Err("wait until the transcription or speaker detection finishes".into());
    }
    let mut db = state.db.lock().unwrap();
    f(&mut db).map_err(anyhow_err)?;
    speaker_update(&db, id).map_err(anyhow_err)
}

fn speaker_thresholds(db: &wwta_core::db::Db, id: &str) -> speakers::Thresholds {
    let model = db
        .speaker_window_model(id)
        .ok()
        .flatten()
        .unwrap_or_default();
    models::speaker_thresholds(&model)
}

/// Queue speaker detection of a transcribed recording (no re-transcription). Progress on
/// `speakers://progress`.
#[tauri::command]
pub fn detect_speakers(app: AppHandle, id: String) -> CmdResult<()> {
    let state = app.state::<AppState>();
    if state.worker.is_active(&id) {
        return Err("this recording is being transcribed or analyzed already".into());
    }
    let Some((spec, _)) = worker::speaker_model(&app) else {
        return Err(
            "Install a speaker model from Settings → Speech models to detect speakers.".into(),
        );
    };
    let rec = state
        .db
        .lock()
        .unwrap()
        .recording(&id)
        .map_err(anyhow_err)?;
    if rec.segment_count == 0 {
        return Err("transcribe the recording before detecting speakers".into());
    }
    worker::speaker_progress(&app, &id, SpeakerStage::Queued, 0.0, None);
    state
        .worker
        .enqueue(Job {
            recording_id: id,
            model_id: Some(spec.id.into()),
            language: None,
            kind: JobKind::Speakers,
        })
        .map_err(anyhow_err)
}

#[tauri::command]
pub fn cancel_speakers(app: AppHandle, state: State<'_, AppState>, id: String) {
    let was_queued = state.worker.is_queued(&id);
    if state.worker.cancel(&id) && was_queued {
        worker::speaker_progress(&app, &id, SpeakerStage::Cancelled, 0.0, None);
    }
}

/// Re-cluster the stored voice embeddings into `count` speakers (null = automatic).
#[tauri::command]
pub fn set_speaker_count(
    app: AppHandle,
    id: String,
    count: Option<u32>,
) -> CmdResult<SpeakerUpdate> {
    change_speakers(&app, &id, |db| {
        let th = speaker_thresholds(db, &id);
        speakers::recluster(db, &id, count.map(|c| c.clamp(1, 50) as usize), &th)
    })
}

#[tauri::command]
pub fn merge_speakers(
    app: AppHandle,
    id: String,
    from: u32,
    into: u32,
) -> CmdResult<SpeakerUpdate> {
    change_speakers(&app, &id, |db| speakers::merge(db, &id, from, into))
}

#[tauri::command]
pub fn split_speaker(app: AppHandle, id: String, speaker: u32) -> CmdResult<SpeakerUpdate> {
    change_speakers(&app, &id, |db| speakers::split(db, &id, speaker))
}

/// Give a segment to another speaker by hand (`speaker` null = a new speaker).
#[tauri::command]
pub fn set_segment_speaker(
    app: AppHandle,
    id: String,
    segment_id: u32,
    speaker: Option<u32>,
) -> CmdResult<SpeakerUpdate> {
    change_speakers(&app, &id, |db| {
        speakers::assign_segment(db, &id, segment_id, speaker)
    })
}

/// Name a speaker; with `remember`, its voice is saved under the name and recognized in
/// other recordings.
#[tauri::command]
pub fn rename_speaker(
    app: AppHandle,
    id: String,
    speaker: u32,
    name: String,
    remember: bool,
) -> CmdResult<SpeakerUpdate> {
    let r = change_speakers(&app, &id, |db| {
        let th = speaker_thresholds(db, &id);
        speakers::rename(db, &id, speaker, &name, remember, &th)
    })?;
    app.state::<AppState>().analytics.capture(
        "speaker renamed",
        serde_json::json!({ "remember": remember && !name.trim().is_empty() }),
    );
    Ok(r)
}

/// Name the recording's unnamed speakers from what is said in it (needs the AI model).
#[tauri::command]
pub async fn name_speakers(app: AppHandle, id: String) -> CmdResult<SpeakerUpdate> {
    if app.state::<AppState>().worker.is_active(&id) {
        return Err("wait until the transcription or speaker detection finishes".into());
    }
    crate::ai::name_speakers(&app, &id)
        .await
        .map_err(anyhow_err)?;
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    speaker_update(&db, &id).map_err(anyhow_err)
}

/// Remove the detected speakers of a recording.
#[tauri::command]
pub fn clear_speakers(app: AppHandle, id: String) -> CmdResult<SpeakerUpdate> {
    change_speakers(&app, &id, |db| db.clear_speakers(&id))
}

#[tauri::command(async)]
pub fn list_speaker_profiles(state: State<'_, AppState>) -> CmdResult<Vec<SpeakerProfile>> {
    state.db.lock().unwrap().profiles().map_err(anyhow_err)
}

#[tauri::command]
pub fn rename_speaker_profile(
    state: State<'_, AppState>,
    profile_id: String,
    name: String,
) -> CmdResult<()> {
    state
        .db
        .lock()
        .unwrap()
        .rename_profile(&profile_id, &name)
        .map_err(anyhow_err)
}

#[tauri::command]
pub fn delete_speaker_profile(state: State<'_, AppState>, profile_id: String) -> CmdResult<()> {
    state
        .db
        .lock()
        .unwrap()
        .delete_profile(&profile_id)
        .map_err(anyhow_err)
}

// ------------------------------------------------------------------ local agents (ACP)

/// The agent presets and what is installed of each.
#[tauri::command]
pub async fn detect_agents() -> Vec<wwta_core::acp::PresetStatus> {
    tauri::async_runtime::spawn_blocking(wwta_core::acp::presets::detect)
        .await
        .unwrap_or_default()
}

/// Result of "Test" in Settings: start the agent, handshake, one tiny prompt.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProbe {
    pub ok: bool,
    pub info: Option<wwta_core::acp::AgentInfo>,
    /// "missing" | "auth" | "crashed" | "timeout" | "other"
    pub error_kind: Option<String>,
    pub message: Option<String>,
    pub hint: Option<String>,
    pub reply_ms: Option<u64>,
}

/// The tiny prompt of a probe.
const PROBE_PROMPT: &str = "Reply with the single word: ready";
/// A probe gives up after this long, whatever the agent is doing (an npx download included).
const PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(300);

impl AgentProbe {
    /// A failed probe. `info` is what the agent said before failing, if it got that far.
    /// When it needs sign-in, `info.authMethods` carries its methods (in an otherwise empty
    /// info when it failed before telling us anything else), for the Sign in button.
    fn failed(e: &wwta_core::acp::AcpError, info: Option<wwta_core::acp::AgentInfo>) -> Self {
        use wwta_core::acp::{AcpError, AgentInfo, SystemPromptSupport};
        let hint = match e {
            AcpError::Missing { hint } | AcpError::Auth { hint, .. } => Some(hint.clone()),
            _ => None,
        };
        let info = match (info, e) {
            (Some(mut i), AcpError::Auth { methods, .. }) => {
                if i.auth_methods.is_empty() {
                    i.auth_methods = methods.clone();
                }
                Some(i)
            }
            (None, AcpError::Auth { methods, .. }) if !methods.is_empty() => Some(AgentInfo {
                name: String::new(),
                version: String::new(),
                image: false,
                audio: false,
                system_prompt: SystemPromptSupport::None,
                models: vec![],
                current_model: None,
                auth_methods: methods.clone(),
                context_size: None,
            }),
            (i, _) => i,
        };
        Self {
            ok: false,
            info,
            error_kind: Some(e.kind().into()),
            message: Some(e.to_string()),
            hint,
            reply_ms: None,
        }
    }
}

/// Start, handshake, one prompt. `reply_ms` is the time from start to the reply (what the
/// user waits for the first time).
async fn run_probe(client: &wwta_core::acp::AgentClient) -> AgentProbe {
    let started = std::time::Instant::now();
    let info = match client.info().await {
        Ok(i) => i,
        Err(e) => return AgentProbe::failed(&e, None),
    };
    let cancel = AtomicBool::new(false);
    let prompt = [wwta_core::llm::Msg::user(PROBE_PROMPT)];
    let reply = client.complete(&prompt, false, &cancel).await;
    let reply_ms = started.elapsed().as_millis() as u64;
    // after a session it also knows the agent's models and context size
    let info = client.info().await.unwrap_or(info);
    match reply {
        // Ask and Docs fail on an empty answer, so a test does too
        Ok((text, _)) if text.trim().is_empty() => AgentProbe::failed(
            &wwta_core::acp::AcpError::Protocol("the agent's reply was empty".into()),
            Some(info),
        ),
        Ok(_) => AgentProbe {
            ok: true,
            info: Some(info),
            error_kind: None,
            message: None,
            hint: None,
            reply_ms: Some(reply_ms),
        },
        Err(e) => match e.downcast_ref::<wwta_core::acp::AcpError>() {
            Some(a) => AgentProbe::failed(a, Some(info)),
            None => AgentProbe {
                ok: false,
                info: Some(info),
                error_kind: Some("other".into()),
                message: Some(format!("{e:#}")),
                hint: None,
                reply_ms: None,
            },
        },
    }
}

/// Try the agent `agent` describes (not necessarily the saved one) in a process of its own,
/// stopped afterwards.
#[tauri::command]
pub async fn probe_agent(app: AppHandle, agent: AgentSettings) -> CmdResult<AgentProbe> {
    let state = app.state::<AppState>();
    let effort = state.settings().llm_effort;
    let mut cfg = match state.agent_config(&agent, &effort) {
        Ok(c) => c,
        Err(e) => return Ok(AgentProbe::failed(&e, None)),
    };
    // Gemini CLI opens a browser to sign in on its own when it isn't; a test mustn't. Not for
    // the others: Codex's adapter, for one, then leaves out its ChatGPT sign-in method, which
    // the Sign in button needs.
    if cfg.preset == "gemini" {
        cfg.env.push(("NO_BROWSER".into(), "1".into()));
    }
    let client = wwta_core::acp::AgentClient::new(cfg);
    let probe = match tokio::time::timeout(PROBE_LIMIT, run_probe(&client)).await {
        Ok(p) => p,
        Err(_) => AgentProbe::failed(&wwta_core::acp::AcpError::Timeout("test"), None),
    };
    client.shutdown().await;
    if let Some(m) = &probe.message {
        log::info!("agent test failed: {m}");
    }
    Ok(probe)
}

/// Sign in to the configured agent with one of its own methods.
#[tauri::command]
pub async fn authenticate_agent(app: AppHandle, method_id: String) -> CmdResult<()> {
    let client = app.state::<AppState>().agent_client().map_err(err)?;
    client.authenticate(&method_id).await.map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wwta_core::acp::{AcpError, AuthMethod};

    fn method() -> AuthMethod {
        AuthMethod {
            id: "chat-gpt".into(),
            name: "ChatGPT".into(),
            description: None,
            terminal: false,
        }
    }

    #[test]
    fn failed_probes_carry_kind_hint_and_sign_in_methods() {
        let p = AgentProbe::failed(
            &AcpError::Missing {
                hint: "install".into(),
            },
            None,
        );
        assert!(!p.ok);
        assert_eq!(p.error_kind.as_deref(), Some("missing"));
        assert_eq!(p.hint.as_deref(), Some("install"));
        assert!(p.message.unwrap().starts_with("agent not installed"));
        assert!(p.info.is_none());

        let auth = AcpError::Auth {
            hint: "sign in".into(),
            methods: vec![method()],
        };
        let p = AgentProbe::failed(&auth, None);
        assert_eq!(p.error_kind.as_deref(), Some("auth"));
        assert_eq!(p.info.unwrap().auth_methods, vec![method()]);

        let p = AgentProbe::failed(&AcpError::Timeout("test"), None);
        assert_eq!(p.error_kind.as_deref(), Some("timeout"));
        assert!(p.hint.is_none());
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["errorKind"], "timeout");
        assert_eq!(v["replyMs"], serde_json::Value::Null);
    }
}
