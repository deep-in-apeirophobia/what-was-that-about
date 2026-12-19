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
}

fn failed(e: String) -> McpFail {
    McpFail::Failed(e)
}

impl AppBackend {
    pub fn new(app: AppHandle, jobs: Arc<JobTracker>) -> Self {
        Self { app, jobs }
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
                j.message = msg.clone();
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
                    j.message = rec.error.clone();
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
                let queued = state.worker.queue.lock().unwrap().contains(&key.id);
                match rec.status {
                    _ if current => job("running", None, 0.0),
                    _ if queued => job("queued", Some("queued"), 0.0),
                    RecordingStatus::Ready => job("done", Some("done"), 1.0),
                    RecordingStatus::Error => {
                        let mut j = job("error", Some("error"), 0.0);
                        j.message = rec.error.clone();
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

    /// A job just started by a command: what the tracker heard, or `fallback`.
    fn started(&self, kind: JobKind, id: &str, fallback: JobOut) -> JobOut {
        let key = jobs::key(kind, id);
        match self.jobs.get(&key) {
            Some(j) if !j.is_terminal() => j,
            _ => {
                self.jobs.set(fallback.clone());
                fallback
            }
        }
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
        let target = reads::export_target(path, overwrite)?;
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

    /// Runs an AI call; when the agent cancels, `stop` asks it to stop (and the call ends
    /// soon after) or the call is dropped.
    async fn cancellable<T>(
        &self,
        cancel: CancellationToken,
        request_id: Option<String>,
        f: impl std::future::Future<Output = Result<T, String>>,
    ) -> BResult<T> {
        tokio::pin!(f);
        tokio::select! {
            r = &mut f => r.map_err(failed),
            _ = cancel.cancelled() => {
                let Some(rid) = request_id else {
                    return Err(McpFail::Failed("Cancelled.".into()));
                };
                commands::cancel_llm(self.state(), rid);
                match tokio::time::timeout(Duration::from_secs(30), f).await {
                    Ok(r) => r.map_err(failed),
                    Err(_) => Err(McpFail::Failed("Cancelled.".into())),
                }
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
            ai_available: s.mcp.allow_ai && !s.openrouter_api_key.trim().is_empty(),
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
        let library = self.state().paths.data.join("library.sqlite");
        let allow_write = self.access().write;
        let format = x.format.trim().to_string();
        let out = tokio::task::spawn_blocking(move || {
            let db = Db::open_read_only(&library).map_err(McpFail::anyhow)?;
            reads::export(&db, &x, allow_write)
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
                commands::cancel_transcription(self.app.clone(), self.state(), id.clone());
                // a queued placeholder for an import's transcription isn't in the worker yet
                if let Some(j) = self.jobs.get(key) {
                    if j.stage.as_deref() == Some("waitingForImport") {
                        self.jobs
                            .set(jobs::job(key.kind, &id, "cancelled", None, 0.0));
                    }
                }
            }
            JobKind::Speakers => {
                self.rec(&id)?;
                commands::cancel_speakers(self.app.clone(), self.state(), id.clone());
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
        let created = commands::import_files(self.app.clone(), paths)
            .await
            .map_err(failed)?;
        let transcribes = crate::worker::default_model(&self.state()).is_some();
        for r in &created {
            self.jobs.import_started(&r.id, transcribes);
            // decoding runs on its own thread and may have finished already
            if let Ok(Some(now)) = self.state().db.lock().unwrap().get_recording(&r.id) {
                if let Ok(v) = serde_json::to_value(&now) {
                    self.jobs.recording_changed(&v);
                }
            }
        }
        Ok(created.iter().map(RecordingOut::from).collect())
    }

    async fn import_url(&self, url: String, title: Option<String>) -> BResult<RecordingOut> {
        let opts = crate::remote_import::ImportUrlOptions {
            title,
            ..Default::default()
        };
        let rec = crate::remote_import::import_url(self.app.clone(), url, Some(opts))
            .await
            .map_err(failed)?;
        let transcribes = crate::worker::default_model(&self.state()).is_some();
        self.jobs.import_started(&rec.id, transcribes);
        Ok(RecordingOut::from(&rec))
    }

    async fn transcribe(
        &self,
        id: &str,
        model: Option<String>,
        language: Option<String>,
    ) -> BResult<JobOut> {
        self.rec(id)?;
        commands::transcribe(self.app.clone(), id.into(), model, language).map_err(failed)?;
        Ok(self.started(
            JobKind::Transcription,
            id,
            jobs::job(JobKind::Transcription, id, "queued", Some("queued"), 0.0),
        ))
    }

    async fn detect_speakers(&self, id: &str) -> BResult<JobOut> {
        self.rec(id)?;
        commands::detect_speakers(self.app.clone(), id.into()).map_err(failed)?;
        Ok(self.started(
            JobKind::Speakers,
            id,
            jobs::job(JobKind::Speakers, id, "queued", Some("queued"), 0.0),
        ))
    }

    async fn scan_slides(&self, id: &str) -> BResult<JobOut> {
        self.rec(id)?;
        crate::slides::scan_slides(self.app.clone(), id.into(), None).map_err(failed)?;
        Ok(self.started(
            JobKind::Slides,
            id,
            jobs::job(JobKind::Slides, id, "running", Some("running"), 0.0),
        ))
    }

    async fn install_model(&self, model_id: &str) -> BResult<JobOut> {
        if models::spec(model_id).is_none() {
            return Err(McpFail::invalid(format!(
                "Unknown model {model_id}; list_speech_models lists them."
            )));
        }
        commands::install_model(self.app.clone(), model_id.into()).map_err(failed)?;
        Ok(self.started(
            JobKind::ModelInstall,
            model_id,
            jobs::job(
                JobKind::ModelInstall,
                model_id,
                "running",
                Some("downloading"),
                0.0,
            ),
        ))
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
        let (start, end) = match n.from_segment {
            None => (0.0, 0.0),
            Some(from) => {
                let a = self.segment(&n.recording_id, from)?;
                let b = match n.to_segment {
                    Some(to) if to < from => {
                        return Err(McpFail::invalid("toSegment comes before fromSegment."))
                    }
                    Some(to) => self.segment(&n.recording_id, to)?,
                    None => a.clone(),
                };
                (a.start, b.end)
            }
        };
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
        let old = self.note(id)?;
        let note = commands::update_note(
            self.state(),
            id.into(),
            old.start,
            old.end,
            text.into(),
            old.color,
        )
        .map_err(failed)?;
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

    async fn update_task(&self, id: &str, fields: TaskFields) -> BResult<Task> {
        let task = commands::update_task(self.state(), id.into(), fields).map_err(failed)?;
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
        self.cancellable(
            cancel,
            None,
            commands::analyze(self.app.clone(), id.into(), None),
        )
        .await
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

    async fn name_speakers(&self, id: &str) -> BResult<SpeakersOut> {
        self.rec(id)?;
        commands::name_speakers(self.app.clone(), id.into())
            .await
            .map_err(failed)?;
        self.changed(id);
        self.speakers_out(id)
    }

    async fn index_embeddings(&self, id: &str) -> BResult<()> {
        self.rec(id)?;
        commands::index_embeddings(self.app.clone(), id.into())
            .await
            .map_err(failed)?;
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
        convert(list)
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
            item_id: String,
            recording: Option<Recording>,
            error: Option<String>,
        }
        let results =
            crate::moodle::moodle_import(self.app.clone(), site_id.into(), course_id, item_ids)
                .await
                .map_err(failed)?;
        let results: Vec<Row> = convert(results)?;
        let transcribes = crate::worker::default_model(&self.state()).is_some();
        Ok(results
            .into_iter()
            .map(|r| {
                if let Some(rec) = &r.recording {
                    self.jobs.import_started(&rec.id, transcribes);
                }
                MoodleImportOut {
                    item_id: r.item_id,
                    recording: r.recording.as_ref().map(RecordingOut::from),
                    error: r.error,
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
