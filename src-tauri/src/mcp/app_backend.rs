//! The running app as an MCP [`Backend`]: each call goes through the same command functions
//! the UI invokes, so events, asset-scope updates and analytics behave as if the user had
//! done it. Writes the UI doesn't hear about through an event of their own are followed by
//! `tasks://changed` or `library://recording-changed`, so open views refresh.
//!
//! The database lock is taken for one query at a time and never held across an `await`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use wwta_core::db::Db;
use wwta_core::models;
use wwta_core::slides::Slide;
use wwta_core::types::{
    Analysis, ChatMessage, ChatThread, Doc, EngineKind, FixSummary, ModelInfo, ModelStatus, Note,
    NoteWithRecording, Recording, RecordingStatus, SearchHit, Segment, Speaker, SpeakerProfile,
    SpeakerScope, TagSummary, Task, TaskFields,
};
use wwta_mcp::types::{
    AskIn, AskOut, DocIn, ExportIn, ExportOut, ImageOut, JobKey, JobKind, JobOut, ListRecordings,
    MoodleCourseOut, MoodleImportOut, MoodleRecordingsOut, MoodleSiteOut, NoteIn, Page,
    RecordingDetailOut, RecordingOut, SearchIn, SlideExportIn, SpeakersOut, StatusOut, TaskIn,
    TaskPatch,
};
use wwta_mcp::{Access, BResult, Backend, CancellationToken, McpFail};

use super::jobs::{self, JobTracker};
use crate::commands;
use crate::events;
use crate::state::AppState;
use wwta_mcp::db_backend as reads;

/// An agent changed a recording's notes, transcript, speakers or docs (payload: its id).
pub const RECORDING_CHANGED: &str = "library://recording-changed";

pub struct AppBackend {
    app: AppHandle,
    jobs: Arc<JobTracker>,
    /// Moodle item ids as agents see them (opaque) → the app's own. The app's can hold a
    /// link's query string, which may carry a signed download credential.
    moodle_ids: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

/// An agent-facing id for a Moodle item: stable for the same site, course and item.
fn moodle_item_id(site_id: &str, course_id: i64, real: &str) -> String {
    use std::hash::{Hash, Hasher};
    // DefaultHasher::new() has fixed keys, so the id survives a restart of the app
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (site_id, course_id, real).hash(&mut h);
    format!("item-{:016x}", h.finish())
}

fn failed(e: String) -> McpFail {
    McpFail::Failed(e)
}

/// Where a note goes: from the first segment (default the start of the recording) to the last
/// (default the first one). With neither it sits at the start.
fn note_range(
    from: Option<u32>,
    to: Option<u32>,
    segment: impl Fn(u32) -> BResult<Segment>,
) -> BResult<(f64, f64)> {
    if matches!((from, to), (Some(f), Some(t)) if t < f) {
        return Err(McpFail::invalid("toSegment comes before fromSegment."));
    }
    let first = from.map(&segment).transpose()?;
    let last = to.map(&segment).transpose()?;
    let start = first.as_ref().map_or(0.0, |s| s.start);
    let end = last.or(first).map_or(0.0, |s| s.end);
    Ok((start, end))
}

/// The error for a file that couldn't be imported. It names the ones already in the library, so
/// the agent doesn't import them again.
fn partial_import(ids: &[&str], total: usize, error: &str) -> String {
    if ids.is_empty() {
        return error.to_string();
    }
    format!(
        "Imported the first {} of {total} files (recording ids: {}). File {} failed and the rest \
         weren't tried: {error}",
        ids.len(),
        ids.join(", "),
        ids.len() + 1,
    )
}

impl AppBackend {
    /// Follow a new recording's import. Its download or decoding runs on its own and may have
    /// ended before this, so its state now is applied too.
    fn track_import(&self, id: &str) {
        let transcribes = crate::worker::default_model(&self.state()).is_some();
        self.jobs.import_started(id, transcribes);
        let now = self.state().db.lock().unwrap().get_recording(id);
        if let Ok(Some(now)) = now {
            if let Ok(v) = serde_json::to_value(&now) {
                self.jobs.recording_changed(&v);
            }
        }
    }

    pub fn new(app: AppHandle, jobs: Arc<JobTracker>) -> Self {
        Self {
            app,
            jobs,
            moodle_ids: Default::default(),
        }
    }

    fn state(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    /// Runs `f` on the app's database connection, holding the lock for this call only.
    fn with_db<T>(&self, f: impl FnOnce(&Db) -> BResult<T>) -> BResult<T> {
        let state = self.state();
        let db = state.db.lock().unwrap();
        f(&db)
    }

    /// The recording, or an `Invalid` error naming the id.
    fn rec(&self, id: &str) -> BResult<Recording> {
        self.with_db(|db| reads::require_recording(db, id))
    }

    fn changed(&self, recording_id: &str) {
        let _ = self.app.emit(RECORDING_CHANGED, recording_id);
    }

    fn tasks_changed(&self) {
        let _ = self.app.emit(events::TASKS_CHANGED, ());
    }

    fn speakers_out(&self, id: &str) -> BResult<SpeakersOut> {
        self.with_db(|db| reads::speakers(db, id))
    }

    fn note(&self, id: &str) -> BResult<Note> {
        self.state()
            .db
            .lock()
            .unwrap()
            .all_notes()
            .map_err(McpFail::anyhow)?
            .into_iter()
            .map(|n| n.note)
            .find(|n| n.id == id)
            .ok_or_else(|| McpFail::invalid(format!("No note with id {id}.")))
    }

    fn segment(&self, recording_id: &str, segment: u32) -> BResult<Segment> {
        self.state()
            .db
            .lock()
            .unwrap()
            .segments(recording_id)
            .map_err(McpFail::anyhow)?
            .into_iter()
            .find(|s| s.id == segment)
            .ok_or_else(|| McpFail::invalid(format!("No segment {segment} in this recording.")))
    }

    /// What a job is doing when the tracker hasn't seen an event for it (it ran before the
    /// tracker started, or never ran).
    fn derive(&self, key: &JobKey) -> BResult<JobOut> {
        let state = self.state();
        let id = key.id.as_str();
        let job = |s: &str, stage: Option<&str>, p: f32| jobs::job(key.kind, id, s, stage, p);
        if key.kind == JobKind::ModelInstall {
            let spec =
                models::spec(id).ok_or_else(|| McpFail::invalid(format!("Unknown model {id}.")))?;
            if state.model_jobs.lock().unwrap().contains_key(id) {
                return Ok(job("running", Some("downloading"), 0.0));
            }
            if models::read_manifest(&state.paths.models, spec.id).is_some() {
                return Ok(job("done", Some("done"), 1.0));
            }
            if let Some((ModelStatus::Error, msg)) = state.model_status.lock().unwrap().get(id) {
                let mut j = job("error", Some("error"), 0.0);
                j.message = wwta_mcp::scrub::opt(msg.clone());
                return Ok(j);
            }
            return Ok(job("idle", None, 0.0));
        }
        let rec = self.rec(id)?;
        Ok(match key.kind {
            JobKind::Import => match rec.status {
                RecordingStatus::NeedsDecode => {
                    let mut j = job("running", Some("needsDecode"), 0.0);
                    j.message = Some("Waiting for the app window to decode this format.".into());
                    j
                }
                RecordingStatus::New if rec.duration_sec.is_none() => {
                    job("running", Some("decoding"), 0.0)
                }
                RecordingStatus::Error if rec.duration_sec.is_none() => {
                    let mut j = job("error", Some("error"), 0.0);
                    j.message = wwta_mcp::scrub::opt(rec.error.clone());
                    j
                }
                _ => job("done", Some("done"), 1.0),
            },
            JobKind::Transcription => {
                let current = state
                    .worker
                    .current
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|(c, _)| c == id);
                let queued = state.worker.is_queued(&key.id);
                match rec.status {
                    _ if current => job("running", None, 0.0),
                    _ if queued => job("queued", Some("queued"), 0.0),
                    RecordingStatus::Ready => job("done", Some("done"), 1.0),
                    RecordingStatus::Error => {
                        let mut j = job("error", Some("error"), 0.0);
                        j.message = wwta_mcp::scrub::opt(rec.error.clone());
                        j
                    }
                    _ => job("idle", None, 0.0),
                }
            }
            JobKind::Speakers => {
                let has = !state
                    .db
                    .lock()
                    .unwrap()
                    .speakers(id)
                    .map_err(McpFail::anyhow)?
                    .is_empty();
                if has {
                    job("done", Some("done"), 1.0)
                } else {
                    job("idle", None, 0.0)
                }
            }
            JobKind::Slides => {
                if state.slide_jobs.lock().unwrap().contains_key(id) {
                    job("running", Some("running"), 0.0)
                } else if state
                    .db
                    .lock()
                    .unwrap()
                    .slide_scan(id)
                    .map_err(McpFail::anyhow)?
                    .is_some()
                {
                    job("done", Some("done"), 1.0)
                } else {
                    job("idle", None, 0.0)
                }
            }
            JobKind::ModelInstall => unreachable!(),
        })
    }

    fn current_job(&self, key: &JobKey) -> BResult<JobOut> {
        match self.jobs.get(key) {
            Some(j) => Ok(j),
            None => self.derive(key),
        }
    }

    /// Starts a job with `run` (the app's command). The tracker shows `queued` first, so
    /// whatever the job reports from then on, however soon, wins over it (an earlier run's
    /// final state doesn't). If the command refuses, the tracker goes back to what it had.
    fn start(&self, queued: JobOut, run: impl FnOnce() -> Result<(), String>) -> BResult<JobOut> {
        let key = jobs::key(queued.kind, &queued.id);
        let before = self.jobs.get(&key);
        self.jobs.set(queued.clone());
        if let Err(e) = run() {
            self.jobs.restore(&queued, before);
            return Err(failed(e));
        }
        Ok(self.jobs.get(&key).unwrap_or(queued))
    }

    /// `Backend::export_slides` (appended to the contract by M1; see the shim at the end of
    /// the `impl Backend` below): the recording's visible slides, in order, to `path`.
    /// `format`: "pdf" (default) | "images" | "md"; `layout`: "unique" (default) | "timeline".
    pub async fn export_slides_to(
        &self,
        recording_id: &str,
        path: &str,
        format: Option<&str>,
        layout: Option<&str>,
        overwrite: bool,
    ) -> BResult<ExportOut> {
        use wwta_core::slides::export::{SlideExportOptions, SlideFormat, SlideLayout};
        if !self.access().write {
            return Err(McpFail::Disabled(wwta_mcp::error::WRITE_OFF));
        }
        let format = match format.unwrap_or("pdf") {
            "pdf" => SlideFormat::Pdf,
            "images" => SlideFormat::Images,
            "md" => SlideFormat::Md,
            f => {
                return Err(McpFail::invalid(format!(
                    "format must be pdf, images or md, not \"{f}\""
                )))
            }
        };
        let layout = match layout.unwrap_or("unique") {
            "unique" => SlideLayout::Unique,
            "timeline" => SlideLayout::Timeline,
            l => {
                return Err(McpFail::invalid(format!(
                    "layout must be unique or timeline, not \"{l}\""
                )))
            }
        };
        self.rec(recording_id)?;
        let target = reads::export_target(path, overwrite, &self.state().paths.data)?;
        let slide_ids: Vec<String> = self
            .state()
            .db
            .lock()
            .unwrap()
            .slides(recording_id)
            .map_err(McpFail::anyhow)?
            .into_iter()
            .filter(|s| !s.hidden)
            .map(|s| s.id)
            .collect();
        if slide_ids.is_empty() {
            return Err(McpFail::invalid(
                "This recording has no slides to export; scan_slides finds them.",
            ));
        }
        let options = SlideExportOptions {
            format,
            layout,
            include_transcript: format == SlideFormat::Md,
        };
        let out = target.to_string_lossy().into_owned();
        crate::slides::export_slides(
            self.app.clone(),
            recording_id.into(),
            slide_ids,
            options,
            out.clone(),
        )
        .await
        .map_err(failed)?;
        let bytes = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0) as usize;
        Ok(ExportOut {
            format: match format {
                SlideFormat::Pdf => "pdf",
                SlideFormat::Images => "images",
                SlideFormat::Md => "md",
            }
            .into(),
            path: Some(out),
            text: None,
            bytes,
        })
    }

    /// Runs an AI call; when the agent cancels, the job `request_id` is asked to stop (and the
    /// call ends soon after), or without one the call is dropped.
    async fn cancellable<T>(
        &self,
        cancel: CancellationToken,
        request_id: Option<String>,
        f: impl std::future::Future<Output = Result<T, String>>,
    ) -> BResult<T> {
        let stop = request_id.map(|rid| move || commands::cancel_llm(self.state(), rid));
        run_cancellable(cancel, stop, f).await
    }
}

/// Runs `f` until it ends or `cancel` fires. Then `stop` asks it to end and it gets a moment
/// to do so; without `stop` it is dropped.
async fn run_cancellable<T>(
    cancel: CancellationToken,
    stop: Option<impl FnOnce()>,
    f: impl std::future::Future<Output = Result<T, String>>,
) -> BResult<T> {
    let cancelled = || Err(McpFail::Failed("Cancelled.".into()));
    // `f` registers the job `stop` stops when it is first polled, so it must not start once
    // cancelled: `stop` would find nothing and the job would run
    if cancel.is_cancelled() {
        return cancelled();
    }
    tokio::pin!(f);
    tokio::select! {
        biased; // `f` first, so it has registered its job before `stop`
        r = &mut f => r.map_err(failed),
        _ = cancel.cancelled() => {
            let Some(stop) = stop else { return cancelled() };
            stop();
            match tokio::time::timeout(Duration::from_secs(30), f).await {
                Ok(r) => r.map_err(failed),
                Err(_) => cancelled(),
            }
        }
    }
}

fn request_id() -> String {
    format!("mcp-{}", uuid::Uuid::new_v4())
}

impl Backend for AppBackend {
    fn access(&self) -> Access {
        let s = self.state().settings();
        Access {
            write: s.mcp.allow_write,
            ai: s.mcp.allow_ai,
            app_running: true,
        }
    }

    // ---- reads: the same functions the stdio entry answers with while the app is closed,
    // over the app's own connection (locked for one call, never across an await)

    async fn status(&self) -> BResult<StatusOut> {
        let state = self.state();
        let s = state.settings();
        let recordings = self
            .with_db(|db| db.list_recordings().map_err(reads::db_err))?
            .len();
        Ok(StatusOut {
            app_version: env!("WWTA_APP_VERSION").into(),
            app_running: true,
            access: self.access().into(),
            ai_available: s.mcp.allow_ai && s.mcp.allow_write && s.ai_ready(),
            recordings,
            jobs: self.jobs.active(),
            speech_models_installed: reads::installed_speech_models(&state.paths.models),
            default_language: s.transcription_language,
        })
    }

    async fn list_recordings(&self, q: ListRecordings) -> BResult<Page<RecordingOut>> {
        self.with_db(|db| reads::list_recordings(db, &q))
    }

    async fn recording(&self, id: &str) -> BResult<RecordingDetailOut> {
        let model = self.state().settings().embedding_model;
        let detail = self.with_db(|db| reads::recording_detail(db, id, &model))?;
        Ok(RecordingDetailOut {
            job: self.jobs.active_for(id),
            ..detail
        })
    }

    async fn segments(&self, id: &str) -> BResult<(Vec<Segment>, Vec<Speaker>)> {
        self.with_db(|db| reads::segments(db, id))
    }

    /// The app's own search: with semantic hits when the recording is indexed and the AI
    /// provider is set up (the stdio entry can't embed the query).
    async fn search(&self, q: SearchIn) -> BResult<Vec<SearchHit>> {
        if q.query.trim().is_empty() {
            return Err(McpFail::invalid("query can't be empty."));
        }
        let rid = q.recording_id.filter(|r| !r.is_empty());
        if let Some(id) = &rid {
            self.with_db(|db| reads::require_recording(db, id))?;
        }
        // semantic hits embed the query with the AI provider: only when agents may use it
        let access = self.access();
        if !(access.ai && access.write) {
            let q = SearchIn {
                recording_id: rid,
                ..q
            };
            return self.with_db(|db| reads::search(db, &q));
        }
        let limit = q
            .limit
            .unwrap_or(reads::SEARCH_DEFAULT)
            .clamp(1, reads::SEARCH_MAX);
        commands::search(self.app.clone(), q.query, rid, Some(limit))
            .await
            .map_err(failed)
    }

    async fn related(&self, id: &str, segment: u32, limit: usize) -> BResult<Vec<SearchHit>> {
        let model = self.state().settings().embedding_model;
        self.with_db(|db| reads::related(db, id, segment, limit, &model))
    }

    async fn topics(&self) -> BResult<Vec<TagSummary>> {
        self.with_db(reads::topics)
    }

    async fn topic_segments(&self, topic: &str) -> BResult<Vec<SearchHit>> {
        self.with_db(|db| reads::topic_segments(db, topic))
    }

    async fn analysis(&self, id: &str) -> BResult<Option<Analysis>> {
        self.with_db(|db| reads::analysis(db, id))
    }

    async fn speakers(&self, id: &str) -> BResult<SpeakersOut> {
        self.with_db(|db| reads::speakers(db, id))
    }

    async fn speaker_profiles(&self) -> BResult<Vec<SpeakerProfile>> {
        self.with_db(reads::speaker_profiles)
    }

    async fn slides(&self, id: &str) -> BResult<Vec<Slide>> {
        self.with_db(|db| reads::slides(db, id))
    }

    async fn slide_image(&self, slide_id: &str) -> BResult<ImageOut> {
        let library = self.state().paths.library.clone();
        self.with_db(|db| reads::slide_image(db, &library, slide_id))
    }

    async fn notes(&self, recording: Option<&str>) -> BResult<Vec<NoteWithRecording>> {
        self.with_db(|db| reads::notes(db, recording))
    }

    async fn tasks(&self) -> BResult<Vec<Task>> {
        self.with_db(reads::tasks)
    }

    async fn docs(&self, id: &str) -> BResult<Vec<Doc>> {
        self.with_db(|db| reads::docs(db, id))
    }

    async fn doc(&self, doc_id: &str) -> BResult<Doc> {
        self.with_db(|db| reads::doc(db, doc_id))
    }

    async fn threads(&self, recording: Option<&str>) -> BResult<Vec<ChatThread>> {
        self.with_db(|db| reads::threads(db, recording))
    }

    async fn thread_messages(&self, thread: &str) -> BResult<Vec<ChatMessage>> {
        self.with_db(|db| reads::thread_messages(db, thread))
    }

    /// As the stdio entry lists them, but with the app's live install state (downloading,
    /// converting, failed).
    async fn speech_models(&self) -> BResult<Vec<ModelInfo>> {
        Ok(commands::model_infos(&self.state())
            .into_iter()
            .filter(|m| m.engine != EngineKind::Speakers)
            .map(|mut m| {
                m.install_dir.clear();
                m
            })
            .collect())
    }

    /// Rendered from a read-only connection of its own on a blocking thread, so a long PDF
    /// doesn't hold the app's database lock.
    async fn export(&self, x: ExportIn) -> BResult<ExportOut> {
        let data_dir = self.state().paths.data.clone();
        let library = data_dir.join("library.sqlite");
        let allow_write = self.access().write;
        let format = x.format.trim().to_string();
        let out = tokio::task::spawn_blocking(move || {
            let db = Db::open_read_only(&library).map_err(McpFail::anyhow)?;
            reads::export(&db, &x, allow_write, &data_dir)
        })
        .await
        .map_err(McpFail::failed)??;
        self.state().analytics.capture(
            "transcript exported",
            serde_json::json!({ "format": format, "via": "mcp", "to_file": out.path.is_some() }),
        );
        Ok(out)
    }

    // ---- jobs

    async fn jobs(&self) -> BResult<Vec<JobOut>> {
        Ok(self.jobs.active())
    }

    async fn job(&self, key: &JobKey) -> BResult<JobOut> {
        self.current_job(key)
    }

    async fn job_changed(&self, key: &JobKey, timeout: Duration) -> BResult<JobOut> {
        let initial = self.current_job(key)?;
        let mut rx = self.jobs.subscribe(key, || initial.clone());
        let now = rx.borrow_and_update().clone();
        // a finished job doesn't change again
        if now.is_terminal() {
            return Ok(now);
        }
        match tokio::time::timeout(timeout, rx.changed()).await {
            Ok(Ok(())) => Ok(rx.borrow().clone()),
            _ => Ok(self.jobs.get(key).unwrap_or(now)),
        }
    }

    async fn cancel_job(&self, key: &JobKey) -> BResult<JobOut> {
        let id = key.id.clone();
        match key.kind {
            JobKind::Import => {
                return Err(McpFail::invalid(
                    "An import can't be cancelled; wait for it to finish.",
                ))
            }
            JobKind::Transcription => {
                self.rec(&id)?;
                let tracked = self.jobs.get(key).filter(|j| !j.is_terminal());
                // queued behind an import: it isn't in the worker yet, and the import queues it
                if tracked
                    .as_ref()
                    .is_some_and(|j| j.stage.as_deref() == Some(jobs::AFTER_IMPORT))
                {
                    return Err(McpFail::invalid(
                        "This transcription starts when its import finishes; cancel it then.",
                    ));
                }
                // The worker runs one job per recording and cancels by recording: cancel only
                // when that job is this transcription, not a speaker detection.
                if tracked.is_some() && self.state().worker.is_active(&id) {
                    // first: cancelling a re-transcription sets the recording back to ready,
                    // which would otherwise read as done
                    self.jobs.set(jobs::job(
                        key.kind,
                        &id,
                        "cancelled",
                        Some("cancelled"),
                        0.0,
                    ));
                    commands::cancel_transcription(self.app.clone(), self.state(), id.clone());
                }
            }
            JobKind::Speakers => {
                self.rec(&id)?;
                let tracked = self.jobs.get(key).filter(|j| !j.is_terminal());
                let transcribing = self
                    .jobs
                    .get(&jobs::key(JobKind::Transcription, &id))
                    .is_some_and(|j| !j.is_terminal());
                if tracked.is_some() && !transcribing && self.state().worker.is_active(&id) {
                    self.jobs.set(jobs::job(
                        key.kind,
                        &id,
                        "cancelled",
                        Some("cancelled"),
                        0.0,
                    ));
                    commands::cancel_speakers(self.app.clone(), self.state(), id.clone());
                }
            }
            JobKind::Slides => {
                self.rec(&id)?;
                crate::slides::cancel_slide_scan(self.state(), id.clone());
            }
            JobKind::ModelInstall => {
                commands::cancel_model_install(self.state(), id.clone());
            }
        }
        self.current_job(key)
    }

    // ---- write

    async fn import_files(&self, paths: Vec<String>) -> BResult<Vec<RecordingOut>> {
        if paths.is_empty() {
            return Err(McpFail::invalid("paths can't be empty."));
        }
        for p in &paths {
            let path = Path::new(p);
            if !path.is_absolute() {
                return Err(McpFail::invalid(format!("Not an absolute path: {p}")));
            }
            if !path.exists() {
                return Err(McpFail::invalid(format!("No such file: {p}")));
            }
        }
        // one at a time: a file that fails must not hide the ones imported before it
        let total = paths.len();
        let mut created: Vec<RecordingOut> = Vec::new();
        for p in paths {
            match commands::import_files(self.app.clone(), vec![p]).await {
                Ok(recs) => {
                    for r in &recs {
                        self.track_import(&r.id);
                        created.push(r.into());
                    }
                }
                Err(e) => {
                    let ids: Vec<&str> = created.iter().map(|r| r.id.as_str()).collect();
                    return Err(failed(partial_import(&ids, total, &e)));
                }
            }
        }
        Ok(created)
    }

    async fn import_url(&self, url: String, title: Option<String>) -> BResult<RecordingOut> {
        let opts = crate::remote_import::ImportUrlOptions {
            title,
            ..Default::default()
        };
        let rec = crate::remote_import::import_url(self.app.clone(), url, Some(opts))
            .await
            .map_err(failed)?;
        self.track_import(&rec.id);
        Ok(RecordingOut::from(&rec))
    }

    async fn transcribe(
        &self,
        id: &str,
        model: Option<String>,
        language: Option<String>,
    ) -> BResult<JobOut> {
        self.rec(id)?;
        self.start(
            jobs::job(JobKind::Transcription, id, "queued", Some("queued"), 0.0),
            || commands::transcribe(self.app.clone(), id.into(), model, language),
        )
    }

    async fn detect_speakers(&self, id: &str) -> BResult<JobOut> {
        self.rec(id)?;
        self.start(
            jobs::job(JobKind::Speakers, id, "queued", Some("queued"), 0.0),
            || commands::detect_speakers(self.app.clone(), id.into()),
        )
    }

    async fn scan_slides(&self, id: &str) -> BResult<JobOut> {
        self.rec(id)?;
        self.start(
            jobs::job(JobKind::Slides, id, "running", Some("running"), 0.0),
            || crate::slides::scan_slides(self.app.clone(), id.into(), None),
        )
    }

    async fn install_model(&self, model_id: &str) -> BResult<JobOut> {
        if models::spec(model_id).is_none() {
            return Err(McpFail::invalid(format!(
                "Unknown model {model_id}; list_speech_models lists them."
            )));
        }
        self.start(
            jobs::job(
                JobKind::ModelInstall,
                model_id,
                "running",
                Some("downloading"),
                0.0,
            ),
            || commands::install_model(self.app.clone(), model_id.into()),
        )
    }

    async fn rename_recording(&self, id: &str, title: &str) -> BResult<RecordingOut> {
        self.rec(id)?;
        commands::rename_recording(self.app.clone(), self.state(), id.into(), title.into())
            .map(|r| RecordingOut::from(&r))
            .map_err(failed)
    }

    async fn update_segment(&self, id: &str, segment: u32, text: &str) -> BResult<Segment> {
        self.segment(id, segment)?;
        if text.trim().is_empty() {
            return Err(McpFail::invalid("text can't be empty."));
        }
        let s = commands::update_segment_text(self.state(), id.into(), segment, text.into())
            .map_err(failed)?;
        self.changed(id);
        Ok(s)
    }

    async fn rename_speaker(&self, id: &str, speaker: u32, name: &str) -> BResult<SpeakersOut> {
        self.rec(id)?;
        commands::rename_speaker(self.app.clone(), id.into(), speaker, name.into(), false)
            .map_err(failed)?;
        self.changed(id);
        self.speakers_out(id)
    }

    async fn merge_speakers(&self, id: &str, from: u32, into: u32) -> BResult<SpeakersOut> {
        self.rec(id)?;
        commands::merge_speakers(self.app.clone(), id.into(), from, into).map_err(failed)?;
        self.changed(id);
        self.speakers_out(id)
    }

    async fn add_note(&self, n: NoteIn) -> BResult<Note> {
        self.rec(&n.recording_id)?;
        let (start, end) = note_range(n.from_segment, n.to_segment, |i| {
            self.segment(&n.recording_id, i)
        })?;
        let note = commands::add_note(
            self.state(),
            n.recording_id.clone(),
            start,
            end,
            n.text,
            None,
        )
        .map_err(failed)?;
        self.changed(&n.recording_id);
        Ok(note)
    }

    async fn update_note(&self, id: &str, text: &str) -> BResult<Note> {
        self.note(id)?;
        if text.trim().is_empty() {
            return Err(McpFail::invalid("a note can't be empty"));
        }
        // only the text: a color the user picks meanwhile stays
        let note = self.with_db(|db| db.update_note_body(id, text).map_err(McpFail::anyhow))?;
        self.changed(&note.recording_id);
        Ok(note)
    }

    async fn delete_note(&self, id: &str) -> BResult<()> {
        let old = self.note(id)?;
        commands::delete_note(self.state(), id.into()).map_err(failed)?;
        self.changed(&old.recording_id);
        Ok(())
    }

    async fn create_task(&self, t: TaskIn) -> BResult<Task> {
        if t.text.trim().is_empty() {
            return Err(McpFail::invalid("text can't be empty."));
        }
        let start = match (&t.recording_id, t.segment_id) {
            (Some(rid), Some(seg)) => Some(self.segment(rid, seg)?.start),
            (Some(rid), None) => {
                self.rec(rid)?;
                None
            }
            (None, Some(_)) => {
                return Err(McpFail::invalid("segmentId needs recordingId."));
            }
            (None, None) => None,
        };
        let fields = TaskFields {
            title: t.text,
            details: String::new(),
            category: t.category.unwrap_or_default(),
            priority: t.priority.unwrap_or_default(),
            due: t.due,
            owner: None,
        };
        let task =
            commands::create_task(self.state(), fields, t.recording_id, start).map_err(failed)?;
        self.tasks_changed();
        Ok(task)
    }

    async fn update_task(&self, id: &str, patch: TaskPatch) -> BResult<Task> {
        let task = self.with_db(|db| reads::update_task(db, id, patch))?;
        self.tasks_changed();
        Ok(task)
    }

    async fn set_task_done(&self, id: &str, done: bool) -> BResult<Task> {
        let task = commands::set_task_done(self.state(), id.into(), done).map_err(failed)?;
        self.tasks_changed();
        Ok(task)
    }

    async fn delete_task(&self, id: &str) -> BResult<()> {
        commands::delete_task(self.state(), id.into()).map_err(failed)?;
        self.tasks_changed();
        Ok(())
    }

    async fn add_action_items(&self, id: &str, indexes: Option<Vec<usize>>) -> BResult<Vec<Task>> {
        self.rec(id)?;
        let texts = match indexes {
            None => None,
            Some(ix) => {
                let items = self
                    .state()
                    .db
                    .lock()
                    .unwrap()
                    .analysis(id)
                    .map_err(McpFail::anyhow)?
                    .ok_or_else(|| McpFail::invalid("Analyze the recording first."))?
                    .action_items;
                let mut texts = Vec::with_capacity(ix.len());
                for i in ix {
                    let item = items.get(i).ok_or_else(|| {
                        McpFail::invalid(format!(
                            "No action item {i}; this recording has {}.",
                            items.len()
                        ))
                    })?;
                    texts.push(item.text.clone());
                }
                Some(texts)
            }
        };
        let added = commands::add_action_items(self.state(), id.into(), texts).map_err(failed)?;
        if !added.is_empty() {
            self.tasks_changed();
        }
        Ok(added)
    }

    // ---- AI

    async fn analyze(&self, id: &str, cancel: CancellationToken) -> BResult<Analysis> {
        self.rec(id)?;
        let r = self
            .cancellable(
                cancel,
                None,
                commands::analyze(self.app.clone(), id.into(), None),
            )
            .await;
        // a new analysis of an analyzed recording doesn't change `hasAnalysis`, which is
        // what the open page watches
        if r.is_ok() {
            self.changed(id);
        }
        r
    }

    async fn fix_transcript(&self, id: &str, cancel: CancellationToken) -> BResult<FixSummary> {
        self.rec(id)?;
        let r = self
            .cancellable(
                cancel,
                Some(crate::ai::fix_job_id(id)),
                commands::fix_transcript(self.app.clone(), id.into()),
            )
            .await;
        self.changed(id);
        r
    }

    async fn ask(&self, q: AskIn, cancel: CancellationToken) -> BResult<AskOut> {
        if q.question.trim().is_empty() {
            return Err(McpFail::invalid("question can't be empty."));
        }
        if let Some(id) = &q.recording_id {
            self.rec(id)?;
        }
        let rid = request_id();
        let r = self
            .cancellable(
                cancel,
                Some(rid.clone()),
                commands::ask(
                    self.app.clone(),
                    q.recording_id,
                    q.thread_id,
                    q.question,
                    None,
                    rid,
                    Some(SpeakerScope::default()),
                ),
            )
            .await?;
        Ok(AskOut {
            thread_id: r.thread.id,
            answer: r.answer.content,
        })
    }

    async fn generate_doc(&self, d: DocIn, cancel: CancellationToken) -> BResult<Doc> {
        self.rec(&d.recording_id)?;
        let rid = request_id();
        let doc = self
            .cancellable(
                cancel,
                Some(rid.clone()),
                commands::generate_doc(
                    self.app.clone(),
                    d.recording_id.clone(),
                    d.prompt,
                    d.template,
                    rid,
                    None,
                ),
            )
            .await?;
        self.changed(&doc.recording_id);
        Ok(doc)
    }

    async fn revise_doc(
        &self,
        doc_id: &str,
        instruction: &str,
        cancel: CancellationToken,
    ) -> BResult<Doc> {
        let rid = request_id();
        let doc = self
            .cancellable(
                cancel,
                Some(rid.clone()),
                commands::revise_doc(self.app.clone(), doc_id.into(), instruction.into(), rid),
            )
            .await?;
        self.changed(&doc.recording_id);
        Ok(doc)
    }

    // these two have no request id: a cancelled call is dropped where it waits
    // for the provider, so it saves nothing after that
    async fn name_speakers(&self, id: &str, cancel: CancellationToken) -> BResult<SpeakersOut> {
        self.rec(id)?;
        let run = commands::name_speakers(self.app.clone(), id.into());
        self.cancellable(cancel, None, run).await?;
        self.changed(id);
        self.speakers_out(id)
    }

    async fn index_embeddings(&self, id: &str, cancel: CancellationToken) -> BResult<()> {
        self.rec(id)?;
        let run = commands::index_embeddings(self.app.clone(), id.into());
        self.cancellable(cancel, None, run).await?;
        self.changed(id);
        Ok(())
    }

    async fn export_slides(&self, x: SlideExportIn) -> BResult<ExportOut> {
        self.export_slides_to(
            &x.recording_id,
            &x.path,
            x.format.as_deref(),
            x.layout.as_deref(),
            x.overwrite,
        )
        .await
    }

    // ---- Moodle: the app's own commands, converted to the catalogue's shapes (no tokens,
    // usernames or file paths).

    async fn moodle_sites(&self) -> BResult<Vec<MoodleSiteOut>> {
        convert(crate::moodle::moodle_list_sites(self.app.clone()))
    }

    async fn moodle_courses(&self, site_id: &str) -> BResult<Vec<MoodleCourseOut>> {
        let courses = crate::moodle::moodle_list_courses(self.app.clone(), site_id.into())
            .await
            .map_err(failed)?;
        convert(courses)
    }

    async fn moodle_recordings(
        &self,
        site_id: &str,
        course_id: i64,
    ) -> BResult<MoodleRecordingsOut> {
        let list =
            crate::moodle::moodle_list_recordings(self.app.clone(), site_id.into(), course_id)
                .await
                .map_err(failed)?;
        let mut out: MoodleRecordingsOut = convert(list)?;
        // notes and notices quote the app's errors, which can hold a link with its credentials
        out.notices = out
            .notices
            .iter()
            .map(|n| wwta_mcp::scrub::paths(n))
            .collect();
        let mut ids = self.moodle_ids.lock().unwrap();
        for item in out.sections.iter_mut().flat_map(|s| s.items.iter_mut()) {
            item.note = wwta_mcp::scrub::opt(item.note.take());
            let opaque = moodle_item_id(site_id, course_id, &item.id);
            ids.insert(opaque.clone(), std::mem::replace(&mut item.id, opaque));
        }
        Ok(out)
    }

    async fn moodle_import(
        &self,
        site_id: &str,
        course_id: i64,
        item_ids: Vec<String>,
    ) -> BResult<Vec<MoodleImportOut>> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Row {
            recording: Option<Recording>,
            error: Option<String>,
        }
        let lookup = |ids: &[String]| -> Vec<Option<String>> {
            let map = self.moodle_ids.lock().unwrap();
            ids.iter().map(|i| map.get(i).cloned()).collect()
        };
        let mut real = lookup(&item_ids);
        if real.iter().any(Option::is_none) {
            // listed before the app restarted, or never: list the course again
            self.moodle_recordings(site_id, course_id).await?;
            real = lookup(&item_ids);
        }
        // an id that still isn't known gets the command's own "not in the course" answer
        let real: Vec<String> = real
            .into_iter()
            .zip(&item_ids)
            .map(|(r, asked)| r.unwrap_or_else(|| format!("unknown:{asked}")))
            .collect();
        let results =
            crate::moodle::moodle_import(self.app.clone(), site_id.into(), course_id, real)
                .await
                .map_err(failed)?;
        let results: Vec<Row> = convert(results)?;
        // one result per requested item, in order
        Ok(results
            .into_iter()
            .zip(item_ids)
            .map(|(r, asked)| {
                if let Some(rec) = &r.recording {
                    self.track_import(&rec.id);
                }
                MoodleImportOut {
                    item_id: asked,
                    recording: r.recording.as_ref().map(RecordingOut::from),
                    // the app's error can quote the resolved link, with its query
                    error: wwta_mcp::scrub::opt(r.error),
                }
            })
            .collect())
    }
}

/// One of the app's command results in the catalogue's shape: the same camelCase fields,
/// minus the ones the catalogue leaves out.
fn convert<T: serde::de::DeserializeOwned>(v: impl serde::Serialize) -> BResult<T> {
    serde_json::to_value(v)
        .and_then(serde_json::from_value)
        .map_err(|e| McpFail::Failed(format!("unexpected result: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wwta_core::types::Recording;

    #[test]
    fn a_cancelled_ai_call_never_starts_and_a_running_one_is_stopped() {
        use std::cell::Cell;
        let (polled, stopped) = (Cell::new(false), Cell::new(false));
        let call = || async {
            polled.set(true);
            while !stopped.get() {
                tokio::task::yield_now().await;
            }
            Err::<(), _>("stopped".to_string())
        };
        let stop = || {
            assert!(polled.get(), "stopped before the job was registered");
            stopped.set(true);
        };
        let run = |ct: CancellationToken| {
            let canceller = ct.clone();
            async move {
                let cancel_soon = async {
                    tokio::task::yield_now().await;
                    canceller.cancel();
                };
                tokio::join!(run_cancellable(ct, Some(stop), call()), cancel_soon).0
            }
        };

        let early = CancellationToken::new();
        early.cancel();
        assert!(tauri::async_runtime::block_on(run(early)).is_err());
        assert!(!polled.get() && !stopped.get());

        assert!(tauri::async_runtime::block_on(run(CancellationToken::new())).is_err());
        assert!(polled.get() && stopped.get());
    }

    #[test]
    fn a_note_covers_the_segments_asked_for() {
        let seg = |i: u32| -> BResult<Segment> {
            if i > 5 {
                return Err(McpFail::invalid("no such segment"));
            }
            let t = f64::from(i) * 10.0;
            Ok(serde_json::from_value(serde_json::json!({
                "id": i, "start": t, "end": t + 10.0, "text": "", "words": []
            }))
            .unwrap())
        };
        let range = |from, to| note_range(from, to, seg).ok();
        assert_eq!(range(None, None), Some((0.0, 0.0)));
        assert_eq!(range(Some(1), None), Some((10.0, 20.0)));
        assert_eq!(range(Some(1), Some(3)), Some((10.0, 40.0)));
        assert_eq!(range(None, Some(2)), Some((0.0, 30.0)));
        assert_eq!(range(Some(3), Some(1)), None);
        assert_eq!(range(None, Some(9)), None);
    }

    #[test]
    fn a_failed_import_names_what_was_imported() {
        assert_eq!(partial_import(&[], 2, "copying: denied"), "copying: denied");
        let e = partial_import(&["r1"], 3, "copying: denied");
        assert!(e.contains("first 1 of 3") && e.contains("r1"), "{e}");
        assert!(e.contains("File 2 failed") && e.ends_with("denied"), "{e}");
    }

    #[test]
    fn moodle_item_ids_are_opaque_and_stable() {
        let real = "embed:5:/video.mp4?X-Amz-Signature=secret";
        let a = moodle_item_id("s1", 7, real);
        assert_eq!(a, moodle_item_id("s1", 7, real));
        assert!(!a.contains("secret") && a.starts_with("item-"), "{a}");
        assert_ne!(a, moodle_item_id("s1", 8, real));
    }

    #[test]
    fn moodle_results_drop_account_details() {
        let site = serde_json::json!({
            "id": "s1", "url": "https://moodle.example.edu", "siteName": "Example",
            "username": "student42", "fullName": "Sam Student", "release": "4.5",
            "addedAt": "2026-12-19T10:00:00Z", "needsSignIn": false, "webSessions": true,
        });
        let out: Vec<MoodleSiteOut> = convert(vec![site]).unwrap();
        let json = serde_json::to_string(&out).unwrap();
        assert!(
            !json.contains("student42") && !json.contains("Sam Student"),
            "{json}"
        );
        let item = serde_json::json!({
            "courseId": 7, "notices": [], "sections": [{"id": 1, "number": 1, "name": "W1",
            "items": [{"id": "file:1:/a.mp4", "cmid": 1, "activity": "A", "title": "A",
            "kind": "file", "webUrl": "https://moodle.example.edu/mod/resource/view.php?id=1",
            "mimeType": "video/mp4", "size": 10, "date": null, "durationSec": null,
            "importable": true, "note": null, "recordingId": null}]}],
        });
        let out: MoodleRecordingsOut = convert(item).unwrap();
        assert_eq!(out.sections[0].items[0].kind, "file");
    }

    #[test]
    fn recording_out_has_no_paths() {
        let r = Recording {
            id: "r".into(),
            title: "Lecture".into(),
            source_path: "/home/u/lecture.mp3".into(),
            audio_path: "/home/u/lecture.mp3".into(),
            playback_wav_path: Some("/home/u/pcm.wav".into()),
            duration_sec: Some(60.0),
            created_at: "2026-12-19T10:00:00Z".into(),
            updated_at: "2026-12-19T10:00:00Z".into(),
            status: wwta_core::types::RecordingStatus::Ready,
            model_id: None,
            language: None,
            error: None,
            segment_count: 3,
            has_analysis: false,
            tags: vec![],
            blurb: None,
        };
        let page = reads::page_recordings(vec![r], &ListRecordings::default()).unwrap();
        let json = serde_json::to_string(&page).unwrap();
        assert!(!json.contains("/home/u"), "{json}");
    }
}
