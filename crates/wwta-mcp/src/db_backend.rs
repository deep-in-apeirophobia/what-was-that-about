//! The library straight from `library.sqlite`, read-only, for the stdio entry while the app is
//! closed. Jobs, writes and AI answer [`McpFail::NeedsApp`].
//!
//! Scaffold: only `status` reads the library so far; M2 implements the other reads.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use wwta_core::db::Db;
use wwta_core::slides::Slide;
use wwta_core::types::{
    Analysis, ChatMessage, ChatThread, Doc, EngineKind, FixSummary, ModelInfo, Note,
    NoteWithRecording, SearchHit, Segment, Settings, Speaker, SpeakerProfile, TagSummary, Task,
    TaskFields,
};

use crate::backend::{Access, Backend};
use crate::error::{BResult, McpFail};
use crate::types::{
    AskIn, AskOut, DocIn, ExportIn, ExportOut, ImageOut, JobKey, JobOut, ListRecordings, NoteIn,
    Page, RecordingDetailOut, RecordingOut, SearchIn, SpeakersOut, StatusOut, TaskIn,
};

pub struct DbBackend {
    data_dir: PathBuf,
    settings: Settings,
}

impl DbBackend {
    /// Reads `settings.json` once; the stdio process is restarted by its client often enough.
    pub fn new(data_dir: PathBuf) -> Self {
        let settings = read_settings(&data_dir);
        Self { data_dir, settings }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// The library, opened read-only for one request; None before the app's first run.
    fn db(&self) -> BResult<Option<Db>> {
        let path = self.data_dir.join("library.sqlite");
        if !path.exists() {
            return Ok(None);
        }
        Db::open_read_only(&path).map(Some).map_err(McpFail::anyhow)
    }
}

fn read_settings(data_dir: &Path) -> Settings {
    let json = std::fs::read(data_dir.join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    Settings::from_stored(json, false)
}

fn not_yet<T>() -> BResult<T> {
    Err(McpFail::Failed(
        "This tool isn't available while What Was That About is closed yet.".into(),
    ))
}

impl Backend for DbBackend {
    fn access(&self) -> Access {
        Access {
            write: self.settings.mcp.allow_write,
            ai: self.settings.mcp.allow_ai,
            app_running: false,
        }
    }

    async fn status(&self) -> BResult<StatusOut> {
        let recordings = match self.db()? {
            Some(db) => db.list_recordings().map_err(McpFail::anyhow)?.len(),
            None => 0,
        };
        let models = self.data_dir.join("models");
        let speech_models_installed = wwta_core::models::catalog()
            .iter()
            .filter(|m| m.engine != EngineKind::Speakers)
            .filter(|m| wwta_core::models::read_manifest(&models, m.id).is_some())
            .map(|m| m.id.to_string())
            .collect();
        Ok(StatusOut {
            app_version: crate::VERSION.into(),
            app_running: false,
            access: self.access().into(),
            ai_available: false,
            recordings,
            jobs: vec![],
            speech_models_installed,
            default_language: self.settings.transcription_language.clone(),
        })
    }

    async fn list_recordings(&self, _q: ListRecordings) -> BResult<Page<RecordingOut>> {
        not_yet()
    }
    async fn recording(&self, _id: &str) -> BResult<RecordingDetailOut> {
        not_yet()
    }
    async fn segments(&self, _id: &str) -> BResult<(Vec<Segment>, Vec<Speaker>)> {
        not_yet()
    }
    async fn search(&self, _q: SearchIn) -> BResult<Vec<SearchHit>> {
        not_yet()
    }
    async fn related(&self, _id: &str, _segment: u32, _limit: usize) -> BResult<Vec<SearchHit>> {
        not_yet()
    }
    async fn topics(&self) -> BResult<Vec<TagSummary>> {
        not_yet()
    }
    async fn topic_segments(&self, _topic: &str) -> BResult<Vec<SearchHit>> {
        not_yet()
    }
    async fn analysis(&self, _id: &str) -> BResult<Option<Analysis>> {
        not_yet()
    }
    async fn speakers(&self, _id: &str) -> BResult<SpeakersOut> {
        not_yet()
    }
    async fn speaker_profiles(&self) -> BResult<Vec<SpeakerProfile>> {
        not_yet()
    }
    async fn slides(&self, _id: &str) -> BResult<Vec<Slide>> {
        not_yet()
    }
    async fn slide_image(&self, _slide_id: &str) -> BResult<ImageOut> {
        not_yet()
    }
    async fn notes(&self, _recording: Option<&str>) -> BResult<Vec<NoteWithRecording>> {
        not_yet()
    }
    async fn tasks(&self) -> BResult<Vec<Task>> {
        not_yet()
    }
    async fn docs(&self, _id: &str) -> BResult<Vec<Doc>> {
        not_yet()
    }
    async fn doc(&self, _doc_id: &str) -> BResult<Doc> {
        not_yet()
    }
    async fn threads(&self, _recording: Option<&str>) -> BResult<Vec<ChatThread>> {
        not_yet()
    }
    async fn thread_messages(&self, _thread: &str) -> BResult<Vec<ChatMessage>> {
        not_yet()
    }
    async fn speech_models(&self) -> BResult<Vec<ModelInfo>> {
        not_yet()
    }
    async fn export(&self, _x: ExportIn) -> BResult<ExportOut> {
        not_yet()
    }

    async fn jobs(&self) -> BResult<Vec<JobOut>> {
        Ok(vec![])
    }
    async fn job(&self, _key: &JobKey) -> BResult<JobOut> {
        Err(McpFail::NeedsApp("follow its jobs"))
    }
    async fn job_changed(&self, _key: &JobKey, _timeout: Duration) -> BResult<JobOut> {
        Err(McpFail::NeedsApp("follow its jobs"))
    }
    async fn cancel_job(&self, _key: &JobKey) -> BResult<JobOut> {
        Err(McpFail::NeedsApp("cancel a job"))
    }

    async fn import_files(&self, _paths: Vec<String>) -> BResult<Vec<RecordingOut>> {
        Err(McpFail::NeedsApp("import recordings"))
    }
    async fn import_link(&self, _url: String) -> BResult<RecordingOut> {
        Err(McpFail::NeedsApp("import recordings"))
    }
    async fn transcribe(
        &self,
        _id: &str,
        _model: Option<String>,
        _language: Option<String>,
    ) -> BResult<JobOut> {
        Err(McpFail::NeedsApp("transcribe"))
    }
    async fn detect_speakers(&self, _id: &str) -> BResult<JobOut> {
        Err(McpFail::NeedsApp("detect speakers"))
    }
    async fn scan_slides(&self, _id: &str) -> BResult<JobOut> {
        Err(McpFail::NeedsApp("find slides"))
    }
    async fn install_model(&self, _model_id: &str) -> BResult<JobOut> {
        Err(McpFail::NeedsApp("install a speech model"))
    }
    async fn rename_recording(&self, _id: &str, _title: &str) -> BResult<RecordingOut> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn update_segment(&self, _id: &str, _segment: u32, _text: &str) -> BResult<Segment> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn rename_speaker(&self, _id: &str, _speaker: u32, _name: &str) -> BResult<SpeakersOut> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn merge_speakers(&self, _id: &str, _from: u32, _into: u32) -> BResult<SpeakersOut> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn add_note(&self, _n: NoteIn) -> BResult<Note> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn update_note(&self, _id: &str, _text: &str) -> BResult<Note> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn delete_note(&self, _id: &str) -> BResult<()> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn create_task(&self, _t: TaskIn) -> BResult<Task> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn update_task(&self, _id: &str, _fields: TaskFields) -> BResult<Task> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn set_task_done(&self, _id: &str, _done: bool) -> BResult<Task> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn delete_task(&self, _id: &str) -> BResult<()> {
        Err(McpFail::NeedsApp("make changes"))
    }
    async fn add_action_items(
        &self,
        _id: &str,
        _indexes: Option<Vec<usize>>,
    ) -> BResult<Vec<Task>> {
        Err(McpFail::NeedsApp("make changes"))
    }

    async fn analyze(&self, _id: &str, _cancel: CancellationToken) -> BResult<Analysis> {
        Err(McpFail::NeedsApp("use the AI features"))
    }
    async fn fix_transcript(&self, _id: &str, _cancel: CancellationToken) -> BResult<FixSummary> {
        Err(McpFail::NeedsApp("use the AI features"))
    }
    async fn ask(&self, _q: AskIn, _cancel: CancellationToken) -> BResult<AskOut> {
        Err(McpFail::NeedsApp("use the AI features"))
    }
    async fn generate_doc(&self, _d: DocIn, _cancel: CancellationToken) -> BResult<Doc> {
        Err(McpFail::NeedsApp("use the AI features"))
    }
    async fn revise_doc(
        &self,
        _doc_id: &str,
        _instruction: &str,
        _cancel: CancellationToken,
    ) -> BResult<Doc> {
        Err(McpFail::NeedsApp("use the AI features"))
    }
    async fn name_speakers(&self, _id: &str) -> BResult<SpeakersOut> {
        Err(McpFail::NeedsApp("use the AI features"))
    }
    async fn index_embeddings(&self, _id: &str) -> BResult<()> {
        Err(McpFail::NeedsApp("use the AI features"))
    }
}
