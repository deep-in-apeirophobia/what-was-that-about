//! Tool inputs the shared DTOs ([`crate::types`]) don't cover. camelCase on the wire; the doc
//! comments become the schema's descriptions.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::types::JobKind;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RecordingIdIn {
    /// A recording's id (from `list_recordings`).
    pub recording_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct OptRecordingIn {
    /// Only this recording; without it, the whole library.
    pub recording_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptIn {
    pub recording_id: String,
    /// First segment id to return (default 0).
    #[serde(default)]
    pub from_segment: Option<u32>,
    /// Last segment id to return, inclusive (default the end).
    #[serde(default)]
    pub to_segment: Option<u32>,
    /// Only segments of these speaker ids (see `list_speakers`).
    #[serde(default)]
    pub speakers: Option<Vec<u32>>,
    /// "text" (default): lines `[id] (mm:ss) Speaker: text`. "segments": objects with
    /// start/end seconds.
    #[serde(default)]
    pub format: Option<String>,
    /// Size of one page in characters: at most 100000, default 24000.
    #[serde(default)]
    pub max_chars: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RelatedIn {
    pub recording_id: String,
    pub segment_id: u32,
    /// At most 50; default 10.
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TopicIn {
    /// A topic's name (from `list_topics`).
    pub topic: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SlideIdIn {
    /// A slide's id (from `list_slides`).
    pub slide_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
pub struct ListTasksIn {
    /// Only done (true) or open (false) tasks.
    pub done: Option<bool>,
    /// Only tasks from this recording.
    pub recording_id: Option<String>,
    /// Only this category, e.g. "assignment".
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocIdIn {
    /// A doc's id (from `list_docs`).
    pub doc_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ThreadIdIn {
    /// A conversation's id (from `list_chats`).
    pub thread_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitIn {
    pub kind: JobKind,
    /// Recording id, or model id for `modelInstall`.
    pub id: String,
    /// Seconds to wait at most: 1 to 50, default 25.
    #[serde(default)]
    pub timeout_sec: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportIn {
    /// Absolute paths of audio or video files on this computer.
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LinkIn {
    /// A link to a media file, or a BigBlueButton or Adobe Connect recording.
    pub url: String,
    /// Title for the new recording; default taken from the link.
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleSiteIn {
    /// From `list_moodle_sites`.
    pub site_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleCourseIn {
    /// From `list_moodle_sites`.
    pub site_id: String,
    /// From `list_moodle_courses`.
    pub course_id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleImportIn {
    /// From `list_moodle_sites`.
    pub site_id: String,
    /// From `list_moodle_courses`.
    pub course_id: i64,
    /// Item ids from `list_moodle_recordings`.
    pub item_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscribeIn {
    pub recording_id: String,
    /// Speech model id (from `list_speech_models`); default the user's choice.
    #[serde(default)]
    pub model_id: Option<String>,
    /// ISO 639-1 code or "auto"; default the user's setting.
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelIdIn {
    /// A speech model's id (from `list_speech_models`).
    pub model_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenameRecordingIn {
    pub recording_id: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EditSegmentIn {
    pub recording_id: String,
    pub segment_id: u32,
    /// The corrected text of the whole segment.
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenameSpeakerIn {
    pub recording_id: String,
    /// Speaker id (from `list_speakers`).
    pub speaker: u32,
    /// Empty to clear the name.
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MergeSpeakersIn {
    pub recording_id: String,
    /// Speaker id that goes away.
    pub from: u32,
    /// Speaker id that gets its segments.
    pub into: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNoteIn {
    pub note_id: String,
    /// Markdown; replaces the note's text.
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteIdIn {
    pub note_id: String,
}

/// Fields to change; the ones left out keep their value.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTaskIn {
    pub task_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub details: Option<String>,
    /// e.g. "assignment", "reading", "exam", "admin", "other".
    #[serde(default)]
    pub category: Option<String>,
    /// "high" | "medium" | "low"
    #[serde(default)]
    pub priority: Option<String>,
    /// `YYYY-MM-DD`; empty string clears it.
    #[serde(default)]
    pub due: Option<String>,
    /// Empty string clears it.
    #[serde(default)]
    pub owner: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetTaskDoneIn {
    pub task_id: String,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskIdIn {
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActionItemsIn {
    pub recording_id: String,
    /// Indexes into the analysis's `actionItems` (0-based); default all of them.
    #[serde(default)]
    pub indexes: Option<Vec<usize>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReviseDocIn {
    pub doc_id: String,
    /// What to change, e.g. "make the quiz harder".
    pub instruction: String,
}
