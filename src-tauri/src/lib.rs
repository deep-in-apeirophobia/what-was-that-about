//! What Was That About — desktop app (Tauri).

mod ai;
mod attachments;
mod browser;
mod commands;
mod docproto;
mod events;
#[cfg(target_os = "linux")]
mod linux_dpi;
mod mcp;
#[cfg(target_os = "linux")]
mod media_server;
mod moodle;
mod remote_import;
mod slides;
mod state;
mod sysinfo;
mod telemetry;
mod updater;
mod worker;

use std::sync::{Mutex, RwLock};

use tauri::Manager;
use wwta_core::db::Db;

use crate::state::{load_settings, AppState, Paths, Slots};

const IDENTIFIER: &str = "com.whatwasthatabout.desktop";

pub fn run() {
    // The GPU probe child process (see `sysinfo::gpu_devices_cached`) does nothing else.
    if let Some(code) = sysinfo::gpu_probe_main() {
        std::process::exit(code);
    }
    // `--mcp`: an MCP client started this executable as its stdio server. No window, no
    // updater hand-over, no log plugin or crash reporting (stdout is the protocol).
    if let Some(code) = mcp::stdio_main(IDENTIFIER) {
        std::process::exit(code);
    }
    // A local agent starts the app as the stdio MCP server of its tool bridge
    // (`--wwta-tool-relay <port>`); that process only pipes bytes (wwta_core::acp::relay).
    let args = std::env::args_os().skip(1);
    if let Some(code) =
        wwta_core::acp::relay::relay_main(args.map(|a| a.to_string_lossy().into_owned()))
    {
        std::process::exit(code);
    }
    // WebKitGTK polls the system's memory use every second or two for as long as the app runs
    // (most of what the app costs while idle), to trim its caches under memory pressure. The
    // app is one small page with the smallest cache model, so that's little to gain. Set before
    // any thread starts (and before the webview exists); a value the user set wins.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_MEMORY_PRESSURE_MONITOR").is_none() {
        std::env::set_var("WEBKIT_DISABLE_MEMORY_PRESSURE_MONITOR", "1");
    }
    // May hand over to a downloaded executable, so before anything else.
    let early_update = updater::early(IDENTIFIER);
    // Crash reporting starts before anything else (and re-runs in its crash-reporter process).
    let (analytics_on, crash_reports_on) = telemetry::early_settings(IDENTIFIER);
    let sentry = telemetry::init_sentry(IDENTIFIER, crash_reports_on);
    let (_sentry_guard, sentry_plugin) = match sentry {
        Some((g, p)) => (Some(g), Some(p)),
        None => (None, None),
    };
    // Before the builder: Tauri creates the main window and its webview during build.
    #[cfg(target_os = "linux")]
    let dpi_fix = linux_dpi::ensure_font_dpi();
    let mut context = tauri::generate_context!();
    let updater = updater::wrap_assets(&mut context, early_update);
    let mut builder = tauri::Builder::default().manage(updater);
    if let Some(p) = sentry_plugin {
        builder = builder.plugin(p);
    }
    builder
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .level_for("whisper_rs", log::LevelFilter::Warn)
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        // The microphone is only used to record voice messages for Ask.
        .on_permission_request(|_, kind| match kind {
            tauri::webview::PermissionKind::Microphone => tauri::webview::PermissionResponse::Allow,
            _ => tauri::webview::PermissionResponse::Default,
        })
        .register_uri_scheme_protocol("wwta-doc", |ctx, req| {
            // Docs are shown only in the main window; the sign-in window's site view could
            // otherwise frame one and read what it shows.
            if ctx.webview_label() != "main" {
                return tauri::http::Response::builder()
                    .status(tauri::http::StatusCode::FORBIDDEN)
                    .body(std::borrow::Cow::Borrowed(&b""[..]))
                    .unwrap();
            }
            docproto::handle(ctx.app_handle(), req)
        })
        .setup(move |app| {
            let data = app.path().app_data_dir()?;
            let paths = Paths::new(data)?;
            let db = Db::open(&paths.data.join("library.sqlite"))?;
            remote_import::mark_interrupted_downloads(&db, &paths)?;
            db.reset_interrupted()?;
            let scope = app.asset_protocol_scope();
            for r in db.list_recordings()? {
                let _ = scope.allow_file(&r.audio_path);
                let _ = scope.allow_file(&r.source_path);
                if let Some(p) = &r.playback_wav_path {
                    let _ = scope.allow_file(p);
                }
            }
            // Builds before languages were Persian-only and may never have saved settings:
            // recordings or an installed Persian model mark such an install.
            let earlier_install = !db.list_recordings()?.is_empty()
                || ["shenava-koochik", "taraneh-wlarge"]
                    .iter()
                    .any(|id| wwta_core::models::read_manifest(&paths.models, id).is_some());
            let settings = load_settings(&paths.settings, earlier_install);
            // Save on first launch, so a later launch never mistakes this install (once it has
            // recordings) for one from a Persian-only build.
            if !paths.settings.exists() {
                if let Err(e) = crate::state::store_settings(&paths.settings, &settings) {
                    log::warn!("couldn't save the initial settings: {e:#}");
                }
            }
            let analytics =
                telemetry::Analytics::new(&paths.data, settings.analytics_enabled && analytics_on);
            // A downloaded UI may be newer than the executable.
            if let Some(build) = app.state::<updater::Updater>().status().build {
                analytics.set_build(Some(build));
            }
            analytics.spawn_flusher();
            let (worker, rx) = worker::Worker::new();
            log::info!("data dir: {}", paths.data.display());
            #[cfg(target_os = "linux")]
            if let Some(dpi) = dpi_fix {
                log::warn!(
                    "GDK reported no font DPI; set {dpi} so WebKit lays pages out correctly"
                );
            }
            app.manage(browser::Browser::default());
            app.manage(moodle::MoodleState::load(&paths.data));
            app.manage(AppState {
                paths,
                db: Mutex::new(db),
                settings: RwLock::new(settings),
                worker,
                engine: Mutex::new(None),
                decode_slots: Slots::new(2),
                model_jobs: Mutex::default(),
                model_status: Mutex::default(),
                llm_jobs: Mutex::default(),
                slide_jobs: Mutex::default(),
                decode_sources: Mutex::default(),
                llm_models: tokio::sync::Mutex::new(None),
                analytics,
                agent: Mutex::default(),
            });
            telemetry_app_opened(app.handle().clone());
            worker::spawn(app.handle().clone(), rx);
            commands::download_replacements(app.handle());
            attachments::sweep(app.handle());
            updater::spawn_checks(app.handle().clone());
            mcp::start(app.handle().clone());
            // Voice messages record through getUserMedia; WebKitGTK ships with media
            // streams off.
            #[cfg(target_os = "linux")]
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.with_webview(|wv| {
                    use webkit2gtk::{SettingsExt, WebContextExt, WebViewExt};
                    let view = wv.inner();
                    if let Some(s) = WebViewExt::settings(&view) {
                        s.set_enable_media_stream(true);
                    }
                    // One page that never navigates: no back/forward page cache, and the
                    // smallest in-memory resource caches.
                    if let Some(ctx) = view.context() {
                        ctx.set_cache_model(webkit2gtk::CacheModel::DocumentViewer);
                    }
                });
            }
            // Debug builds only: evaluate JS written to the FIFO named by WWTA_E2E_EVAL_FIFO
            // (headless end-to-end runs). It runs in the main webview, or in the webview named
            // on a first line `@<label>` (such as `@browser-site`); the result is logged as
            // `e2e eval <label>: <json>`.
            #[cfg(debug_assertions)]
            if let Ok(fifo) = std::env::var("WWTA_E2E_EVAL_FIFO") {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    while let Ok(text) = std::fs::read_to_string(&fifo) {
                        let (label, js) = match text.strip_prefix('@') {
                            Some(rest) => rest.split_once('\n').unwrap_or((rest, "")),
                            None => ("main", text.as_str()),
                        };
                        let label = label.trim().to_string();
                        if let Some(w) = handle.get_webview(&label) {
                            let _ = w.eval_with_callback(js, move |r| {
                                log::info!("e2e eval {label}: {r}");
                            });
                        }
                    }
                });
            }
            // Debug builds only: import files listed in WWTA_E2E_IMPORT on startup (used for
            // headless end-to-end runs).
            #[cfg(debug_assertions)]
            if let Ok(list) = std::env::var("WWTA_E2E_IMPORT") {
                let paths: Vec<String> = std::env::split_paths(&list)
                    .map(|p| p.to_string_lossy().into_owned())
                    .filter(|p| !p.is_empty())
                    .collect();
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    if paths.is_empty() {
                        return;
                    }
                    if let Err(e) = commands::import_files(handle, paths).await {
                        log::error!("e2e import failed: {e}");
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(guard_commands(tauri::generate_handler![
            commands::get_system_info,
            commands::get_hardware_report,
            commands::send_hardware_profile,
            commands::get_settings,
            commands::save_settings,
            commands::track_ui,
            commands::list_models,
            commands::install_model,
            commands::cancel_model_install,
            commands::import_model_files,
            commands::delete_model,
            commands::list_recordings,
            commands::get_recording,
            commands::import_files,
            commands::import_link,
            remote_import::import_url,
            moodle::moodle_check_site,
            moodle::moodle_add_site,
            moodle::moodle_list_sites,
            moodle::moodle_remove_site,
            moodle::moodle_list_courses,
            moodle::moodle_list_recordings,
            moodle::moodle_import,
            commands::submit_decoded_audio,
            commands::rename_recording,
            commands::delete_recording,
            commands::transcribe,
            commands::cancel_transcription,
            commands::update_segment_text,
            commands::fix_transcript,
            commands::revert_transcript_fixes,
            commands::get_waveform,
            commands::media_url,
            commands::prepare_playback_wav,
            commands::export_transcript,
            commands::preview_export,
            commands::pdf_unsupported,
            commands::add_note,
            commands::update_note,
            commands::delete_note,
            commands::list_all_notes,
            commands::list_tasks,
            commands::add_action_items,
            commands::create_task,
            commands::update_task,
            commands::set_task_done,
            commands::delete_task,
            commands::restore_task,
            commands::search,
            commands::related_segments,
            commands::list_tags,
            commands::segments_for_tag,
            commands::list_llm_models,
            commands::test_api_key,
            commands::analyze,
            commands::index_embeddings,
            commands::ask,
            commands::list_chat_threads,
            commands::list_chat_messages,
            commands::rename_chat_thread,
            commands::delete_chat_thread,
            commands::add_chat_attachment_file,
            commands::add_chat_attachment,
            commands::discard_chat_attachment,
            commands::generate_doc,
            commands::revise_doc,
            commands::delete_doc,
            commands::cancel_llm,
            slides::slides_tool_status,
            slides::set_ffmpeg_path,
            slides::get_slides,
            slides::slide_preview_frame,
            slides::scan_slides,
            slides::cancel_slide_scan,
            slides::add_slide_at,
            slides::set_slide_hidden,
            slides::delete_slide,
            slides::export_slides,
            slides::relink_source,
            commands::detect_speakers,
            commands::cancel_speakers,
            commands::set_speaker_count,
            commands::merge_speakers,
            commands::split_speaker,
            commands::set_segment_speaker,
            commands::rename_speaker,
            commands::name_speakers,
            commands::clear_speakers,
            commands::list_speaker_profiles,
            commands::rename_speaker_profile,
            commands::delete_speaker_profile,
            commands::get_update_status,
            commands::check_for_updates,
            commands::apply_update,
            commands::mark_update_healthy,
            commands::detect_agents,
            commands::probe_agent,
            commands::authenticate_agent,
            browser::browser_open,
            browser::browser_state,
            browser::browser_navigate,
            browser::browser_go,
            browser::browser_set_bar,
            browser::browser_clear,
            browser::browser_import,
            mcp::mcp_status,
            mcp::mcp_regenerate_token,
        ]))
        .build(context)
        .expect("error while building the application")
        .run(|app, event| {
            // Stop a local agent's process (and what it started) before the app goes; the
            // Windows job object and Unix process group cover a crash.
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app.try_state::<AppState>() {
                    tauri::async_runtime::block_on(async {
                        let stop = state.shutdown_agent();
                        if tokio::time::timeout(std::time::Duration::from_secs(3), stop)
                            .await
                            .is_err()
                        {
                            log::warn!("the local agent didn't stop in time");
                        }
                    });
                }
            }
        });
}

/// Refuse every app command from the sign-in window's site view, whatever its origin. Tauri
/// already refuses commands from remote pages; this also covers the site view while it shows
/// a local page (its start page, or an app URL a site framed on Windows).
fn guard_commands<R: tauri::Runtime>(
    handler: impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if browser::is_untrusted(invoke.message.webview_ref().label()) {
            invoke.resolver.reject("not allowed");
            return true;
        }
        handler(invoke)
    }
}

/// Detect the GPU off the main thread, then record the launch with coarse machine facts.
fn telemetry_app_opened(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let devices = sysinfo::gpu_devices_cached();
        let a = &state.analytics;
        a.set_base(
            "gpu_backend",
            serde_json::json!(wwta_core::asr::whisper::GPU_BACKEND),
        );
        a.set_base("gpu_available", serde_json::json!(!devices.is_empty()));
        if let Some(g) = devices.first() {
            a.set_base("gpu", serde_json::json!(g.name));
            a.set_base(
                "gpu_discrete",
                serde_json::json!(g.description.contains("discrete")),
            );
        }
        let installed: Vec<String> = wwta_core::models::catalog()
            .iter()
            .filter(|m| wwta_core::models::read_manifest(&state.paths.models, m.id).is_some())
            .map(|m| m.id.to_string())
            .collect();
        let (recordings, notes, open_tasks) = {
            let db = state.db.lock().unwrap();
            (
                db.list_recordings().map(|r| r.len()).unwrap_or(0),
                db.all_notes().map(|n| n.len()).unwrap_or(0),
                db.open_task_count().unwrap_or(0),
            )
        };
        let s = state.settings();
        a.capture(
            "app opened",
            serde_json::json!({
                "models_installed": installed,
                "recordings": recordings,
                "notes": notes,
                "open_tasks": open_tasks,
                "cpu_cores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
                "ram_gb": (sysinfo::total_memory() as f64 / 1e9).round(),
                "default_model": s.default_model_id,
                "transcription_language": s.transcription_language,
                "llm_model": s.ai_ready().then(|| ai::model_label(&s)),
                "ai_enabled": s.ai_ready(),
                "ai_language": s.ai_language,
                "theme": s.theme,
                "mcp_enabled": s.mcp.enabled,
            }),
        );
    });
}
