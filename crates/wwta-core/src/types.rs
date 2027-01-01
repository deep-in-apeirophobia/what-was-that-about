//! Wire types shared with the UI. Keep in sync with `src/lib/types.ts`.

use serde::{Deserialize, Serialize};

pub use crate::tasks::ActionItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum EngineKind {
    /// whisper.cpp (GPU through Vulkan/Metal, or CPU)
    Whisper,
    /// sherpa-onnx (CPU)
    #[serde(alias = "shenava")]
    Onnx,
    /// TinyASR (CPU)
    TinyAsr,
    /// Voice embeddings for speaker detection (not a speech recognizer).
    Speakers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum ModelStatus {
    NotInstalled,
    Downloading,
    Converting,
    Ready,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ManualFile {
    pub name: String,
    pub url: String,
    pub size_bytes: Option<u64>,
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub engine: EngineKind,
    pub description: String,
    pub license: String,
    /// Attribution or terms worth knowing (e.g. CC-BY credit).
    pub license_note: Option<String>,
    pub recommended_for: String,
    /// Parameter count, e.g. "600M".
    pub params: String,
    /// Supported languages; ones with a published error rate first.
    pub languages: Vec<ModelLanguage>,
    /// Can run on a GPU (whisper.cpp); otherwise CPU only.
    pub gpu: bool,
    pub download_bytes: u64,
    pub disk_bytes: u64,
    pub homepage: String,
    pub status: ModelStatus,
    pub error: Option<String>,
    pub install_dir: String,
    pub manual_files: Vec<ManualFile>,
    pub manual_instructions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ModelLanguage {
    /// ISO 639-1 code ("yue" for Cantonese).
    pub code: String,
    /// Word error rate in percent (character error rate for Chinese and Japanese).
    pub error_rate: Option<f32>,
    /// Test set the error rate comes from, e.g. "FLEURS".
    pub benchmark: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelProgressStage {
    Downloading,
    Converting,
    Verifying,
    Done,
    Error,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProgress {
    pub model_id: String,
    pub stage: ModelProgressStage,
    pub file: Option<String>,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub message: Option<String>,
}

/// An old speech model was deleted after its replacement transcribed a recording.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelReplaced {
    /// Name of the deleted model.
    pub old_name: String,
    pub new_name: String,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum RecordingStatus {
    New,
    NeedsDecode,
    Queued,
    Transcribing,
    Ready,
    Error,
}

impl RecordingStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::NeedsDecode => "needsDecode",
            Self::Queued => "queued",
            Self::Transcribing => "transcribing",
            Self::Ready => "ready",
            Self::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "needsDecode" => Self::NeedsDecode,
            "queued" => Self::Queued,
            "transcribing" => Self::Transcribing,
            "ready" => Self::Ready,
            "error" => Self::Error,
            _ => Self::New,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
    pub id: String,
    pub title: String,
    pub source_path: String,
    pub audio_path: String,
    pub playback_wav_path: Option<String>,
    pub duration_sec: Option<f64>,
    pub created_at: String,
    pub updated_at: String,
    pub status: RecordingStatus,
    pub model_id: Option<String>,
    /// Language the transcript was made in (ISO 639-1), when known.
    #[serde(default)]
    pub language: Option<String>,
    pub error: Option<String>,
    pub segment_count: u32,
    pub has_analysis: bool,
    pub tags: Vec<String>,
    pub blurb: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub id: u32,
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<Word>,
    /// The speech recognizer's text, kept when an AI fix changed `text`; None otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_text: Option<String>,
    /// Who speaks (a [`Speaker`] id of the recording), once speakers were detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u32>,
}

/// A voice in one recording. Ids are stable per recording ("Speaker 3" stays 3 when others
/// are merged away or the count changes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Speaker {
    pub id: u32,
    /// Empty when unnamed; the UI then shows "Speaker {id + 1}".
    pub name: String,
    /// The saved voice this speaker is linked to (named by the user or matched automatically).
    pub profile_id: Option<String>,
    /// Named from a saved voice profile, not by the user.
    pub auto_named: bool,
    /// Named by the AI analysis from what is said in the recording ("I'm Dr. Ahmadi"),
    /// not by the user. A saved voice or the user's own name replaces it.
    #[serde(default)]
    pub ai_named: bool,
    /// Why the AI chose the name, for the user to check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_reason: Option<String>,
    /// Seconds of speech and number of segments assigned to this speaker.
    pub speech_sec: f64,
    pub segment_count: u32,
}

impl Speaker {
    pub fn label(&self) -> String {
        speaker_label(self.id, &self.name)
    }
}

pub fn speaker_label(id: u32, name: &str) -> String {
    match name.trim() {
        "" => format!("Speaker {}", id + 1),
        n => n.to_string(),
    }
}

/// Who speaks when, in time order (finer than segments: a segment can hold a change).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SpeakerTurn {
    pub start: f64,
    pub end: f64,
    pub speaker: u32,
}

/// A voice the user named, recognized again in other recordings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SpeakerProfile {
    pub id: String,
    pub name: String,
    /// Speaker embedding model the voice print was made with.
    pub model: String,
    /// Recordings where a speaker is linked to this voice.
    pub recording_count: u32,
    pub created_at: String,
}

/// Limits what Ask and Docs may read to some speakers. Empty lists mean no limit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SpeakerScope {
    /// Speakers of the recording (Ask about a recording, Docs).
    pub speakers: Vec<u32>,
    /// Saved voices (Ask your library).
    pub profiles: Vec<String>,
}

impl SpeakerScope {
    pub fn is_empty(&self) -> bool {
        self.speakers.is_empty() && self.profiles.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    pub title: String,
    pub start_segment: u32,
    pub end_segment: u32,
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub segments: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub title: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub key_points: Vec<String>,
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    #[serde(default)]
    pub tags: Vec<Tag>,
    /// Things to do, ranked (see [`crate::tasks`]).
    #[serde(default, deserialize_with = "crate::tasks::deserialize_items")]
    pub action_items: Vec<ActionItem>,
    #[serde(default)]
    pub questions: Vec<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub created_at: String,
}

impl Analysis {
    /// The analysis as generated docs see it (`WWTA.analysis`): `actionItems` stay plain
    /// strings, as docs written before items had fields expect, and the fields come in
    /// `actionItemDetails`.
    pub fn for_docs(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        if let Some(o) = v.as_object_mut() {
            let details = o.remove("actionItems").unwrap_or_default();
            let lines: Vec<String> = self.action_items.iter().map(|i| i.line()).collect();
            o.insert("actionItems".into(), lines.into());
            o.insert("actionItemDetails".into(), details);
        }
        v
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub recording_id: Option<String>,
    #[serde(default)]
    pub thread_id: String,
    pub role: String,
    pub content: String,
    pub created_at: String,
    pub model: Option<String>,
    /// Images and voice clips sent with a user message.
    #[serde(default)]
    pub attachments: Vec<ChatAttachment>,
    /// Set on answers whose context had to be reduced, e.g. "condensed transcript".
    #[serde(default)]
    pub context_note: Option<String>,
}

/// An image or voice clip attached to a chat message. Files live in the app's data dir.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ChatAttachment {
    pub id: String,
    /// "image" | "audio"
    pub kind: String,
    pub name: String,
    pub mime: String,
    pub size_bytes: u64,
    pub duration_sec: Option<f64>,
    pub path: String,
    /// Text stand-in for models that can't take this input: the transcript of a voice clip or a
    /// description of an image. Filled the first time such a model needs it.
    pub text: Option<String>,
    /// Model that produced `text` (a speech model id or an OpenRouter model id).
    pub text_model: Option<String>,
}

/// Result of attaching a file from disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum AttachmentUpload {
    Ready {
        attachment: ChatAttachment,
    },
    /// The webview has to convert the file first (decode audio the native decoder can't
    /// read, shrink a large image) and send the result as raw bytes.
    Convert {
        path: String,
        kind: String,
    },
}

/// One conversation in the Ask panel (per recording) or Ask your library (`recording_id` None).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ChatThread {
    pub id: String,
    pub recording_id: Option<String>,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub message_count: u32,
    /// Summary of the first `compacted_count` messages; the model gets it instead of them.
    pub summary: Option<String>,
    pub compacted_count: u32,
}

/// Result of a question: the (possibly new) thread and the two stored messages.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskResult {
    pub thread: ChatThread,
    pub question: ChatMessage,
    pub answer: ChatMessage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Doc {
    pub id: String,
    pub recording_id: String,
    pub title: String,
    pub prompt: String,
    pub html: String,
    pub model: String,
    pub created_at: String,
    pub updated_at: String,
    /// Speakers the doc was limited to (empty = everyone).
    #[serde(default)]
    pub speakers: Vec<u32>,
}

/// A user note/comment on a stretch of a recording, anchored by time so it survives
/// re-transcription and transcript edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub recording_id: String,
    pub start: f64,
    pub end: f64,
    /// Markdown.
    pub body: String,
    /// "yellow" | "green" | "blue" | "purple" | "red"
    pub color: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

pub const NOTE_COLORS: &[&str] = &["yellow", "green", "blue", "purple", "red"];

/// An entry of the library-wide task list: added from a recording's action items or
/// written by the user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    /// The recording it came from; None for tasks the user wrote, or when the recording
    /// was deleted.
    pub recording_id: Option<String>,
    /// That recording's title (as it was when the task was added, once it is deleted).
    pub recording_title: Option<String>,
    /// Where in the recording it was said, in seconds.
    pub start: Option<f64>,
    pub title: String,
    pub details: String,
    /// One of [`crate::tasks::CATEGORIES`].
    pub category: String,
    /// One of [`crate::tasks::PRIORITIES`].
    pub priority: String,
    /// `YYYY-MM-DD`.
    pub due: Option<String>,
    /// The deadline as it was said in the recording ("before next session").
    pub due_text: Option<String>,
    pub owner: Option<String>,
    /// The action item's text it was added from (to tell which items are already added).
    pub source_text: Option<String>,
    pub done: bool,
    pub done_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// The fields of a task the user writes or edits.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", default)]
pub struct TaskFields {
    pub title: String,
    pub details: String,
    pub category: String,
    pub priority: String,
    pub due: Option<String>,
    pub owner: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct NoteWithRecording {
    #[serde(flatten)]
    pub note: Note,
    pub recording_title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingDetail {
    pub recording: Recording,
    pub segments: Vec<Segment>,
    pub notes: Vec<Note>,
    pub analysis: Option<Analysis>,
    pub docs: Vec<Doc>,
    /// Ask conversations about this recording, most recent first.
    pub threads: Vec<ChatThread>,
    pub embeddings_indexed: bool,
    /// Detected speakers (empty until speaker detection ran).
    pub speakers: Vec<Speaker>,
    pub speaker_turns: Vec<SpeakerTurn>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Waveform {
    pub peaks: Vec<f32>,
    pub peaks_per_second: u32,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranscriptionStage {
    Queued,
    Decoding,
    LoadingModel,
    Transcribing,
    Saving,
    Done,
    Error,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionProgress {
    pub recording_id: String,
    pub stage: TranscriptionStage,
    pub progress: f32,
    pub message: Option<String>,
    pub new_segments: Vec<Segment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpeakerStage {
    Queued,
    Decoding,
    LoadingModel,
    Embedding,
    Clustering,
    Done,
    Error,
    Cancelled,
}

/// Event `speakers://progress`: speaker detection of one recording.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerProgress {
    pub recording_id: String,
    pub stage: SpeakerStage,
    /// 0..1 for the current stage
    pub progress: f32,
    pub message: Option<String>,
}

/// Event `transcript://fix-progress`: one batch of an AI transcript fix finished.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixProgress {
    pub recording_id: String,
    /// Batches finished (including failed ones) out of `total`.
    pub done: u32,
    pub total: u32,
    /// Segments this batch changed, with `original_text` set.
    pub changed: Vec<Segment>,
}

/// Outcome of an AI transcript fix.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FixSummary {
    /// Sentences whose text changed.
    pub changed: u32,
    pub batches: u32,
    /// Batches that failed; their sentences were left as they were.
    pub failed: u32,
    /// The first failure, when some batches failed.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum HitKind {
    Lexical,
    Semantic,
    Tag,
    Note,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub recording_id: String,
    pub recording_title: String,
    pub segment_id: u32,
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub score: f32,
    pub kind: HitKind,
    /// UTF-16 code unit ranges, matching JavaScript string indices.
    pub highlights: Vec<(u32, u32)>,
    /// Set for note hits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TagSummary {
    pub name: String,
    pub recording_count: u32,
    pub segment_count: u32,
}

/// The MCP server agents on this computer connect to (off by default).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct McpSettings {
    /// Listen on 127.0.0.1 and let the stdio entry serve requests.
    pub enabled: bool,
    pub port: u16,
    /// Bearer token for the HTTP transport; empty until MCP is first enabled.
    pub token: String,
    /// Expose tools that change the library.
    pub allow_write: bool,
    /// Expose tools that run the app's AI features (they may cost money).
    pub allow_ai: bool,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 47821,
            token: String::new(),
            allow_write: true,
            allow_ai: false,
        }
    }
}

/// The local coding agent used as the AI provider when `Settings::ai_provider` is "agent"
/// (see the `acp` module).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentSettings {
    /// "" (none chosen) | "claude" | "codex" | "gemini" | "antigravity" | "custom"
    pub preset: String,
    /// Program to run; custom only.
    pub command: String,
    /// Its arguments; custom only.
    pub args: Vec<String>,
    /// Extra environment variables for the agent process, any preset.
    pub env: Vec<(String, String)>,
    /// Run the preset's npm adapter with `npx -y` when it isn't installed.
    pub allow_npx: bool,
    /// Model id from the agent's own list; "" = the agent's default.
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub openrouter_api_key: String,
    pub llm_model: String,
    /// Reasoning effort sent with chat model requests: "default" (the model's own),
    /// "low", "medium" or "high".
    pub llm_effort: String,
    pub embedding_model: String,
    /// "auto" | "en" | "fa"
    pub ai_language: String,
    /// Language the user transcribes in (ISO 639-1, or "auto"); filters and ranks models.
    pub transcription_language: String,
    /// Empty: the best installed model for `transcription_language`.
    pub default_model_id: String,
    pub use_gpu: bool,
    pub threads: u32,
    pub copy_into_library: bool,
    /// "system" | "light" | "dark"
    pub theme: String,
    /// "q8_0" | "f16"
    pub whisper_quant: String,
    pub keep_source_weights: bool,
    pub persian_digits: bool,
    pub precise_word_timings: bool,
    pub auto_analyze: bool,
    /// Put the action items of each analysis on the task list without asking.
    pub auto_add_tasks: bool,
    /// Detect speakers after each transcription (when the speaker model is installed).
    pub detect_speakers: bool,
    pub speaker_model_id: String,
    /// Anonymous usage statistics (PostHog). On by default, opt-out.
    pub analytics_enabled: bool,
    /// Crash and error reports (Sentry). On by default, opt-out.
    pub crash_reports_enabled: bool,
    /// Download and install updates in the background.
    pub auto_update: bool,
    /// "stable" | "nightly"; empty follows the channel the installed build came from.
    pub update_channel: String,
    /// ffmpeg executable for finding slides in videos; empty = look on PATH and in common
    /// install folders.
    pub ffmpeg_path: String,
    pub mcp: McpSettings,
    /// Where chat-model AI features run: "openrouter" | "agent" (a local coding agent).
    pub ai_provider: String,
    pub agent: AgentSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            openrouter_api_key: String::new(),
            llm_model: "deepseek/deepseek-v4-flash".into(),
            llm_effort: "default".into(),
            embedding_model: "baai/bge-m3".into(),
            ai_language: "auto".into(),
            transcription_language: "en".into(),
            default_model_id: String::new(),
            use_gpu: true,
            threads: 0,
            copy_into_library: true,
            theme: "system".into(),
            whisper_quant: "q8_0".into(),
            keep_source_weights: false,
            persian_digits: true,
            precise_word_timings: true,
            auto_analyze: false,
            auto_add_tasks: false,
            detect_speakers: true,
            speaker_model_id: crate::models::DEFAULT_SPEAKER_MODEL.into(),
            analytics_enabled: true,
            crash_reports_enabled: true,
            auto_update: true,
            update_channel: String::new(),
            ffmpeg_path: String::new(),
            mcp: McpSettings::default(),
            ai_provider: "openrouter".into(),
            agent: AgentSettings::default(),
        }
    }
}

impl Settings {
    /// Chat-model AI features can run: a key for OpenRouter, a chosen agent otherwise.
    pub fn ai_ready(&self) -> bool {
        match self.ai_provider.as_str() {
            "agent" => !self.agent.preset.is_empty(),
            _ => !self.openrouter_api_key.trim().is_empty(),
        }
    }

    /// Settings from the stored `settings.json` (None: no file). Builds before languages only
    /// transcribed Persian, so their users stay on Persian with the model that was the implicit
    /// default then. That covers files without `transcriptionLanguage`, and installs from those
    /// builds that never saved settings (`earlier_install`: they have recordings or a Persian
    /// model installed).
    pub fn from_stored(json: Option<serde_json::Value>, earlier_install: bool) -> Self {
        let mut s: Settings = json
            .clone()
            .and_then(|j| serde_json::from_value(j).ok())
            .unwrap_or_default();
        let has = |key: &str| json.as_ref().is_some_and(|j| j.get(key).is_some());
        let from_persian_build = match &json {
            Some(_) => !has("transcriptionLanguage"),
            None => earlier_install,
        };
        if from_persian_build {
            s.transcription_language = "fa".into();
            if !has("defaultModelId") {
                s.default_model_id = "shenava-koochik".into();
            }
        }
        s
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuDevice {
    pub name: String,
    pub description: String,
    pub memory_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Engines {
    pub whisper: bool,
    pub onnx: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub os: String,
    pub arch: String,
    pub app_version: String,
    pub cpu_cores: u32,
    pub total_memory_bytes: u64,
    pub gpu_backend: String,
    pub gpu_available: bool,
    pub gpu_devices: Vec<GpuDevice>,
    pub data_dir: String,
    pub engines: Engines,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelInfo {
    pub id: String,
    pub name: String,
    pub context_length: Option<u64>,
    pub prompt_price: Option<f64>,
    pub completion_price: Option<f64>,
    /// "text", "image", "audio", "file"… as reported by OpenRouter.
    #[serde(default)]
    pub input_modalities: Vec<String>,
    /// Unix seconds when OpenRouter added the model.
    #[serde(default)]
    pub created: Option<u64>,
    /// Takes tool definitions, which Ask and Docs need.
    #[serde(default)]
    pub tools: bool,
    /// Takes a reasoning effort.
    #[serde(default)]
    pub reasoning: bool,
}

impl LlmModelInfo {
    pub fn accepts(&self, modality: &str) -> bool {
        self.input_modalities.iter().any(|m| m == modality)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmStreamEvent {
    pub request_id: String,
    pub delta: Option<String>,
    pub done: bool,
    pub error: Option<String>,
    /// What the request is doing before the answer streams ("Transcribing the voice message…",
    /// "Reading the transcript").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Discard the text streamed so far: it was the model's preface to tool calls.
    #[serde(default)]
    pub reset: bool,
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn new_installs_start_in_english() {
        let s = Settings::from_stored(None, false);
        assert_eq!(s.transcription_language, "en");
        assert_eq!(s.default_model_id, "");
    }

    #[test]
    fn persian_builds_stay_persian() {
        let lang_and_model =
            |s: &Settings| (s.transcription_language.clone(), s.default_model_id.clone());
        // a settings file from before languages
        let s = Settings::from_stored(Some(json!({ "useGpu": false })), false);
        assert_eq!(lang_and_model(&s), ("fa".into(), "shenava-koochik".into()));
        assert!(!s.use_gpu);
        // ...with a default the user picked
        let s = Settings::from_stored(Some(json!({ "defaultModelId": "taraneh-wlarge" })), true);
        assert_eq!(lang_and_model(&s), ("fa".into(), "taraneh-wlarge".into()));
        // an earlier install that never saved settings
        let s = Settings::from_stored(None, true);
        assert_eq!(lang_and_model(&s), ("fa".into(), "shenava-koochik".into()));
        // current settings are taken as they are
        let s = Settings::from_stored(Some(json!({ "transcriptionLanguage": "de" })), true);
        assert_eq!(lang_and_model(&s), ("de".into(), String::new()));
    }

    #[test]
    fn ai_ready_follows_the_provider() {
        // older settings files have neither field: OpenRouter, as before
        let mut s = Settings::from_stored(Some(json!({ "openrouterApiKey": " k " })), false);
        assert_eq!(s.ai_provider, "openrouter");
        assert!(s.ai_ready());
        s.openrouter_api_key = "  ".into();
        assert!(!s.ai_ready());
        s.ai_provider = "agent".into();
        assert!(!s.ai_ready());
        s.agent.preset = "claude".into();
        assert!(s.ai_ready());
    }

    #[test]
    fn agent_settings_round_trip_in_camel_case() {
        let v = json!({
            "aiProvider": "agent",
            "agent": { "preset": "custom", "command": "opencode", "args": ["acp"],
                       "env": [["A", "1"]], "allowNpx": true, "model": "m" },
        });
        let s = Settings::from_stored(Some(v), false);
        assert_eq!(s.agent.env, vec![("A".to_string(), "1".to_string())]);
        assert!(s.agent.allow_npx);
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["agent"]["allowNpx"], true);
        assert_eq!(back["agent"]["env"], json!([["A", "1"]]));
        assert_eq!(back["aiProvider"], "agent");
    }
}
