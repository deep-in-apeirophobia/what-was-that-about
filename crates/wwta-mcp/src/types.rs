//! DTOs of the MCP catalogue that the app's wire types (`wwta_core::types`) don't cover.
//! All camelCase on the wire. Nothing here carries a file path of the library.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wwta_core::export::ExportOptions;
use wwta_core::types::{Recording, RecordingStatus, Speaker, SpeakerTurn, Task, TaskFields};

use crate::backend::Access;

/// One page of a list; pass `nextCursor` back as `cursor` for the next one.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
    /// Matches over all pages.
    pub total: usize,
}

/// A recording without its file paths.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecordingOut {
    pub id: String,
    pub title: String,
    /// RFC 3339.
    pub created_at: String,
    pub duration_sec: Option<f64>,
    pub status: RecordingStatus,
    /// Language of the transcript (ISO 639-1), when known.
    pub language: Option<String>,
    /// Speech model the transcript was made with.
    pub model_id: Option<String>,
    pub segment_count: u32,
    pub has_analysis: bool,
    pub topics: Vec<String>,
    pub blurb: Option<String>,
    pub error: Option<String>,
}

impl From<&Recording> for RecordingOut {
    fn from(r: &Recording) -> Self {
        Self {
            id: r.id.clone(),
            title: r.title.clone(),
            created_at: r.created_at.clone(),
            duration_sec: r.duration_sec,
            status: r.status,
            language: r.language.clone(),
            model_id: r.model_id.clone(),
            segment_count: r.segment_count,
            has_analysis: r.has_analysis,
            topics: r.tags.clone(),
            blurb: r.blurb.clone(),
            // the app's error text can name a file
            error: crate::scrub::opt(r.error.clone()),
        }
    }
}

impl From<Recording> for RecordingOut {
    fn from(r: Recording) -> Self {
        Self::from(&r)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecordingDetailOut {
    #[serde(flatten)]
    pub recording: RecordingOut,
    /// The AI analysis's summary, when there is one.
    pub summary: Option<String>,
    pub chapters: usize,
    pub notes: usize,
    pub slides: usize,
    pub docs: Vec<DocRef>,
    pub speakers: Vec<SpeakerRef>,
    /// Indexed for semantic search.
    pub semantic_search: bool,
    /// The job running on this recording, if any.
    pub job: Option<JobOut>,
}

/// A generated doc, without its HTML.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocRef {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<&wwta_core::types::Doc> for DocRef {
    fn from(d: &wwta_core::types::Doc) -> Self {
        Self {
            id: d.id.clone(),
            title: d.title.clone(),
            created_at: d.created_at.clone(),
            updated_at: d.updated_at.clone(),
        }
    }
}

/// A speaker of a recording by id and display name ("Speaker 2" when unnamed).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerRef {
    pub id: u32,
    pub name: String,
    pub segment_count: u32,
}

impl From<&Speaker> for SpeakerRef {
    fn from(s: &Speaker) -> Self {
        Self {
            id: s.id,
            name: s.label(),
            segment_count: s.segment_count,
        }
    }
}

/// A recording's speakers and who speaks when.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpeakersOut {
    pub speakers: Vec<Speaker>,
    pub turns: Vec<SpeakerTurn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum JobKind {
    Import,
    Transcription,
    Speakers,
    Slides,
    ModelInstall,
}

/// Names a job: its kind and the recording id (or the model id for `modelInstall`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JobKey {
    pub kind: JobKind,
    /// Recording id, or model id for `modelInstall`.
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JobOut {
    pub kind: JobKind,
    pub id: String,
    /// "queued" | "running" | "done" | "error" | "cancelled" | "idle"
    pub state: String,
    /// The app's own stage name, e.g. "loadingModel".
    pub stage: Option<String>,
    /// 0..1
    pub progress: f32,
    pub message: Option<String>,
    /// RFC 3339.
    pub updated_at: String,
}

/// What `update_task` changes; None keeps the task's value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskPatch {
    pub title: Option<String>,
    pub details: Option<String>,
    pub category: Option<String>,
    pub priority: Option<String>,
    /// "" clears it.
    pub due: Option<String>,
    /// "" clears it.
    pub owner: Option<String>,
}

impl TaskPatch {
    pub fn apply(self, old: Task) -> TaskFields {
        let optional = |new: Option<String>, old: Option<String>| match new {
            None => old,
            Some(s) if s.trim().is_empty() => None,
            Some(s) => Some(s),
        };
        TaskFields {
            title: self.title.unwrap_or(old.title),
            details: self.details.unwrap_or(old.details),
            category: self.category.unwrap_or(old.category),
            priority: self.priority.unwrap_or(old.priority),
            due: optional(self.due, old.due),
            owner: optional(self.owner, old.owner),
        }
    }
}

impl JobOut {
    /// States after which a job doesn't change again.
    pub fn is_terminal(&self) -> bool {
        matches!(self.state.as_str(), "done" | "error" | "cancelled" | "idle")
    }
}

/// What the connected agent may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccessOut {
    /// Tools that change the library are available.
    pub write: bool,
    /// Tools that run the app's AI features are available (they need changes allowed too,
    /// since they save what they make).
    pub ai: bool,
}

impl From<Access> for AccessOut {
    fn from(a: Access) -> Self {
        Self {
            write: a.write,
            ai: a.ai && a.write,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusOut {
    pub app_version: String,
    /// False: the app is closed and the library is served read-only.
    pub app_running: bool,
    pub access: AccessOut,
    /// The app has an AI provider set up (and agents may use it).
    pub ai_available: bool,
    pub recordings: usize,
    /// Queued and running jobs.
    pub jobs: Vec<JobOut>,
    /// Ids of installed speech models.
    pub speech_models_installed: Vec<String>,
    /// The language the user transcribes in (ISO 639-1, or "auto").
    pub default_language: String,
}

// ---- inputs

/// Filters for `list_recordings`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct ListRecordings {
    /// Words in the title or blurb.
    pub query: Option<String>,
    /// "new" | "needsDecode" | "queued" | "transcribing" | "ready" | "error"
    pub status: Option<String>,
    /// Only recordings with this topic.
    pub topic: Option<String>,
    /// At most 100; default 50.
    pub limit: Option<usize>,
    /// `nextCursor` of the previous page.
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchIn {
    pub query: String,
    /// Search one recording only.
    #[serde(default)]
    pub recording_id: Option<String>,
    /// At most 100; default 20.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// What an export writes or returns.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExportIn {
    pub recording_id: String,
    /// "txt" | "md" | "srt" | "vtt" | "csv" | "json" | "docx" | "pdf"
    pub format: String,
    #[serde(default)]
    pub options: Option<ExportOptions>,
    /// Absolute path to write to. Without it, text formats come back inline.
    #[serde(default)]
    pub path: Option<String>,
    /// Replace an existing file at `path`.
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExportOut {
    pub format: String,
    /// Where the file was written.
    pub path: Option<String>,
    /// The export itself, for text formats without `path`.
    pub text: Option<String>,
    pub bytes: usize,
}

/// An image file's bytes (a slide).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImageOut {
    pub mime: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteIn {
    pub recording_id: String,
    /// Markdown.
    pub text: String,
    /// First segment the note is about; default the start of the recording.
    #[serde(default)]
    pub from_segment: Option<u32>,
    /// Last segment the note is about; default `fromSegment`.
    #[serde(default)]
    pub to_segment: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskIn {
    pub text: String,
    /// `YYYY-MM-DD`.
    #[serde(default)]
    pub due: Option<String>,
    /// "high" | "medium" | "low"
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    /// The recording the task comes from.
    #[serde(default)]
    pub recording_id: Option<String>,
    /// Where in that recording it is said.
    #[serde(default)]
    pub segment_id: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AskIn {
    pub question: String,
    /// Ask about one recording; without it, the whole library.
    #[serde(default)]
    pub recording_id: Option<String>,
    /// Continue this conversation.
    #[serde(default)]
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AskOut {
    pub thread_id: String,
    pub answer: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocIn {
    pub recording_id: String,
    pub prompt: String,
    /// A template's skill name, e.g. "quiz".
    #[serde(default)]
    pub template: Option<String>,
}

/// What `export_slides` writes (M1; append-only addition to the M0 contract).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SlideExportIn {
    pub recording_id: String,
    /// Absolute path of the file to write.
    pub path: String,
    /// "pdf" (default) | "images" (a ZIP of the images with a CSV index) | "md" (a ZIP with a
    /// Markdown file that puts each slide next to what was said).
    #[serde(default)]
    pub format: Option<String>,
    /// "unique" (default: each slide once) | "timeline" (every time a slide was shown).
    #[serde(default)]
    pub layout: Option<String>,
    /// Replace an existing file at `path`.
    #[serde(default)]
    pub overwrite: bool,
}

// ---- Moodle (the app's Moodle connector; app only)

/// A Moodle site the user connected in the app. No tokens and no account details.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleSiteOut {
    pub id: String,
    /// The site's address.
    pub url: String,
    pub site_name: String,
    /// The sign-in expired: the user must sign in again in the app (Moodle course…).
    #[serde(default)]
    pub needs_sign_in: bool,
}

/// A course the user is enrolled in.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleCourseOut {
    pub id: i64,
    pub name: String,
    pub short_name: String,
    /// Unix seconds.
    #[serde(default)]
    pub start_date: Option<i64>,
    #[serde(default)]
    pub end_date: Option<i64>,
    /// When the user last opened it (Unix seconds).
    #[serde(default)]
    pub last_access: Option<i64>,
    /// Hidden from the user's dashboard, or by the teacher.
    #[serde(default)]
    pub hidden: bool,
}

/// One recording found in a course.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleItemOut {
    /// Pass to `import_moodle_recordings`.
    pub id: String,
    /// The course activity it is in.
    pub activity: String,
    /// Title it gets in the library.
    pub title: String,
    /// "file" | "mediaLink" | "youTube" | "aparat" | "bigBlueButton" | "adobeConnect"
    pub kind: String,
    /// Bytes, when known.
    #[serde(default)]
    pub size: Option<u64>,
    /// Unix seconds: when the file was added, or when the class was recorded.
    #[serde(default)]
    pub date: Option<i64>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    pub importable: bool,
    /// Why it can't be imported, or something to know about it.
    #[serde(default)]
    pub note: Option<String>,
    /// The library recording imported from this item before, if any.
    #[serde(default)]
    pub recording_id: Option<String>,
}

/// A course section with the recordings in it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleSectionOut {
    /// Position in the course (0 is the general section at the top).
    pub number: i64,
    pub name: String,
    pub items: Vec<MoodleItemOut>,
}

/// A course's recordings, by section.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleRecordingsOut {
    pub course_id: i64,
    /// Only sections that have recordings, in course order.
    pub sections: Vec<MoodleSectionOut>,
    /// Problems that hid some recordings.
    #[serde(default)]
    pub notices: Vec<String>,
}

/// What happened to one item of `import_moodle_recordings`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleImportOut {
    pub item_id: String,
    /// The new recording (it downloads, then transcribes like any import).
    pub recording: Option<RecordingOut>,
    pub error: Option<String>,
}
