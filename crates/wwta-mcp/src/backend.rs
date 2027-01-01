//! What the catalogue needs from the library: the app ([`crate::Backend`] in
//! `src-tauri/src/mcp/app_backend.rs`) or the database alone ([`crate::db_backend::DbBackend`]).

use std::future::Future;
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use wwta_core::slides::Slide;
use wwta_core::types::{
    Analysis, ChatMessage, ChatThread, Doc, FixSummary, ModelInfo, Note, NoteWithRecording,
    SearchHit, Segment, Speaker, SpeakerProfile, TagSummary, Task,
};

pub use crate::error::{BResult, McpFail};
use crate::types::{
    AskIn, AskOut, DocIn, ExportIn, ExportOut, ImageOut, JobKey, JobOut, ListRecordings,
    MoodleCourseOut, MoodleImportOut, MoodleRecordingsOut, MoodleSiteOut, NoteIn, Page,
    RecordingDetailOut, RecordingOut, SearchIn, SlideExportIn, SpeakersOut, StatusOut, TaskIn,
    TaskPatch,
};

/// What the connected agent may do right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    /// Settings → "Agents may change things".
    pub write: bool,
    /// Settings → "Agents may use the AI features".
    pub ai: bool,
    /// The app is running (jobs, writes and AI need it).
    pub app_running: bool,
}

pub trait Backend: Send + Sync + 'static {
    fn access(&self) -> Access;

    // ---- read (both backends)
    fn status(&self) -> impl Future<Output = BResult<StatusOut>> + Send;
    fn list_recordings(
        &self,
        q: ListRecordings,
    ) -> impl Future<Output = BResult<Page<RecordingOut>>> + Send;
    fn recording(&self, id: &str) -> impl Future<Output = BResult<RecordingDetailOut>> + Send;
    fn segments(
        &self,
        id: &str,
    ) -> impl Future<Output = BResult<(Vec<Segment>, Vec<Speaker>)>> + Send;
    fn search(&self, q: SearchIn) -> impl Future<Output = BResult<Vec<SearchHit>>> + Send;
    fn related(
        &self,
        id: &str,
        segment: u32,
        limit: usize,
    ) -> impl Future<Output = BResult<Vec<SearchHit>>> + Send;
    fn topics(&self) -> impl Future<Output = BResult<Vec<TagSummary>>> + Send;
    fn topic_segments(&self, topic: &str) -> impl Future<Output = BResult<Vec<SearchHit>>> + Send;
    fn analysis(&self, id: &str) -> impl Future<Output = BResult<Option<Analysis>>> + Send;
    fn speakers(&self, id: &str) -> impl Future<Output = BResult<SpeakersOut>> + Send;
    fn speaker_profiles(&self) -> impl Future<Output = BResult<Vec<SpeakerProfile>>> + Send;
    fn slides(&self, id: &str) -> impl Future<Output = BResult<Vec<Slide>>> + Send;
    fn slide_image(&self, slide_id: &str) -> impl Future<Output = BResult<ImageOut>> + Send;
    fn notes(
        &self,
        recording: Option<&str>,
    ) -> impl Future<Output = BResult<Vec<NoteWithRecording>>> + Send;
    fn tasks(&self) -> impl Future<Output = BResult<Vec<Task>>> + Send;
    fn docs(&self, id: &str) -> impl Future<Output = BResult<Vec<Doc>>> + Send;
    fn doc(&self, doc_id: &str) -> impl Future<Output = BResult<Doc>> + Send;
    fn threads(
        &self,
        recording: Option<&str>,
    ) -> impl Future<Output = BResult<Vec<ChatThread>>> + Send;
    fn thread_messages(
        &self,
        thread: &str,
    ) -> impl Future<Output = BResult<Vec<ChatMessage>>> + Send;
    fn speech_models(&self) -> impl Future<Output = BResult<Vec<ModelInfo>>> + Send;
    fn export(&self, x: ExportIn) -> impl Future<Output = BResult<ExportOut>> + Send;

    // ---- jobs (app only; DbBackend returns NeedsApp, except `jobs` which returns [])
    fn jobs(&self) -> impl Future<Output = BResult<Vec<JobOut>>> + Send;
    fn job(&self, key: &JobKey) -> impl Future<Output = BResult<JobOut>> + Send;
    /// Resolves at the next change of this job, or after `timeout`.
    fn job_changed(
        &self,
        key: &JobKey,
        timeout: Duration,
    ) -> impl Future<Output = BResult<JobOut>> + Send;
    fn cancel_job(&self, key: &JobKey) -> impl Future<Output = BResult<JobOut>> + Send;

    // ---- write (app only)
    fn import_files(
        &self,
        paths: Vec<String>,
    ) -> impl Future<Output = BResult<Vec<RecordingOut>>> + Send;
    /// Starts an import from a link (a media file, BigBlueButton or Adobe Connect recording).
    fn import_url(
        &self,
        url: String,
        title: Option<String>,
    ) -> impl Future<Output = BResult<RecordingOut>> + Send;
    fn transcribe(
        &self,
        id: &str,
        model: Option<String>,
        language: Option<String>,
    ) -> impl Future<Output = BResult<JobOut>> + Send;
    fn detect_speakers(&self, id: &str) -> impl Future<Output = BResult<JobOut>> + Send;
    fn scan_slides(&self, id: &str) -> impl Future<Output = BResult<JobOut>> + Send;
    fn install_model(&self, model_id: &str) -> impl Future<Output = BResult<JobOut>> + Send;
    fn rename_recording(
        &self,
        id: &str,
        title: &str,
    ) -> impl Future<Output = BResult<RecordingOut>> + Send;
    fn update_segment(
        &self,
        id: &str,
        segment: u32,
        text: &str,
    ) -> impl Future<Output = BResult<Segment>> + Send;
    fn rename_speaker(
        &self,
        id: &str,
        speaker: u32,
        name: &str,
    ) -> impl Future<Output = BResult<SpeakersOut>> + Send;
    fn merge_speakers(
        &self,
        id: &str,
        from: u32,
        into: u32,
    ) -> impl Future<Output = BResult<SpeakersOut>> + Send;
    fn add_note(&self, n: NoteIn) -> impl Future<Output = BResult<Note>> + Send;
    fn update_note(&self, id: &str, text: &str) -> impl Future<Output = BResult<Note>> + Send;
    fn delete_note(&self, id: &str) -> impl Future<Output = BResult<()>> + Send;
    fn create_task(&self, t: TaskIn) -> impl Future<Output = BResult<Task>> + Send;
    /// Fields the patch leaves out keep the value they have when it is applied.
    fn update_task(&self, id: &str, patch: TaskPatch)
        -> impl Future<Output = BResult<Task>> + Send;
    fn set_task_done(&self, id: &str, done: bool) -> impl Future<Output = BResult<Task>> + Send;
    fn delete_task(&self, id: &str) -> impl Future<Output = BResult<()>> + Send;
    fn add_action_items(
        &self,
        id: &str,
        indexes: Option<Vec<usize>>,
    ) -> impl Future<Output = BResult<Vec<Task>>> + Send;

    // ---- AI (app only, access().ai)
    fn analyze(
        &self,
        id: &str,
        cancel: CancellationToken,
    ) -> impl Future<Output = BResult<Analysis>> + Send;
    fn fix_transcript(
        &self,
        id: &str,
        cancel: CancellationToken,
    ) -> impl Future<Output = BResult<FixSummary>> + Send;
    fn ask(
        &self,
        q: AskIn,
        cancel: CancellationToken,
    ) -> impl Future<Output = BResult<AskOut>> + Send;
    fn generate_doc(
        &self,
        d: DocIn,
        cancel: CancellationToken,
    ) -> impl Future<Output = BResult<Doc>> + Send;
    fn revise_doc(
        &self,
        doc_id: &str,
        instruction: &str,
        cancel: CancellationToken,
    ) -> impl Future<Output = BResult<Doc>> + Send;
    fn name_speakers(
        &self,
        id: &str,
        cancel: CancellationToken,
    ) -> impl Future<Output = BResult<SpeakersOut>> + Send;
    fn index_embeddings(
        &self,
        id: &str,
        cancel: CancellationToken,
    ) -> impl Future<Output = BResult<()>> + Send;

    // ---- appended by M1 (defaults keep other backends compiling)

    /// Writes a recording's slides to `x.path` (app only). `x.format`/`x.layout` are already
    /// checked, and the path is absolute with an existing parent; `overwrite` is checked too.
    fn export_slides(&self, x: SlideExportIn) -> impl Future<Output = BResult<ExportOut>> + Send {
        let _ = x;
        async { Err(McpFail::NeedsApp("export slides")) }
    }

    // ---- Moodle (app only: the sites and their sign-in tokens live in the app)

    /// The Moodle sites the user connected in the app.
    fn moodle_sites(&self) -> impl Future<Output = BResult<Vec<MoodleSiteOut>>> + Send {
        async { Err(McpFail::NeedsApp("use its Moodle sites")) }
    }
    /// The courses the user is enrolled in on a connected site.
    fn moodle_courses(
        &self,
        site_id: &str,
    ) -> impl Future<Output = BResult<Vec<MoodleCourseOut>>> + Send {
        let _ = site_id;
        async { Err(McpFail::NeedsApp("use its Moodle sites")) }
    }
    /// A course's recordings, marked with what is already in the library.
    fn moodle_recordings(
        &self,
        site_id: &str,
        course_id: i64,
    ) -> impl Future<Output = BResult<MoodleRecordingsOut>> + Send {
        let _ = (site_id, course_id);
        async { Err(McpFail::NeedsApp("use its Moodle sites")) }
    }
    /// Imports items of a course (ids from `moodle_recordings`), one result per item.
    fn moodle_import(
        &self,
        site_id: &str,
        course_id: i64,
        item_ids: Vec<String>,
    ) -> impl Future<Output = BResult<Vec<MoodleImportOut>>> + Send {
        let _ = (site_id, course_id, item_ids);
        async { Err(McpFail::NeedsApp("import recordings")) }
    }
}
