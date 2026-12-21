//! What tools return: structured content (with its schema) next to a short text rendering,
//! and the output shapes the catalogue adds on top of [`crate::types`].
//!
//! Every output is a JSON object, never a bare array: clients on protocol versions before
//! 2026-07-28 drop `structuredContent` and `outputSchema` that aren't objects.

use std::fmt::Write as _;

use rmcp::handler::server::tool::IntoCallToolResult;
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wwta_core::slides::{Appearance, Slide};
use wwta_core::text::fmt_time;
use wwta_core::types::{
    Analysis, ChatMessage, ChatThread, Doc, EngineKind, FixSummary, ModelInfo, ModelLanguage,
    ModelStatus, Note, SearchHit, SpeakerProfile, TagSummary, Task,
};

use crate::types::{
    DocRef, ExportOut, JobOut, MoodleCourseOut, MoodleImportOut, MoodleItemOut,
    MoodleRecordingsOut, MoodleSiteOut, Page, RecordingDetailOut, RecordingOut, SpeakersOut,
    StatusOut,
};

/// A tool's result: `value` as `structuredContent`, `text` as the one text block.
///
/// Named `Json` on purpose: rmcp's `#[tool]` derives a tool's `outputSchema` from a return
/// type `Result<Json<T>, _>` by the type's name, so this gets the same schema as rmcp's own
/// `Json` while carrying a readable rendering instead of the JSON copy.
pub struct Json<T> {
    pub value: T,
    pub text: String,
}

/// The compact text rendering of an output, for clients that show text only.
pub trait Render {
    fn render(&self) -> String;
}

impl<T: Render> From<T> for Json<T> {
    fn from(value: T) -> Self {
        let text = value.render();
        Self { value, text }
    }
}

impl<T: Serialize + JsonSchema + 'static> IntoCallToolResult for Json<T> {
    fn into_call_tool_result(self) -> Result<CallToolResponse, rmcp::ErrorData> {
        let value = serde_json::to_value(&self.value).map_err(|e| {
            rmcp::ErrorData::internal_error(format!("serializing the result: {e}"), None)
        })?;
        let mut result = CallToolResult::success(vec![ContentBlock::text(self.text)]);
        result.structured_content = Some(value);
        Ok(result.into())
    }
}

/// `Ok(Json)` with the type's own rendering.
pub fn out<T: Render>(value: T) -> Result<Json<T>, crate::McpFail> {
    Ok(value.into())
}

// ---- output shapes

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Hits {
    /// Best first.
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Topics {
    pub topics: Vec<TagSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisOut {
    /// None until the recording was analyzed.
    pub analysis: Option<Analysis>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Profiles {
    pub profiles: Vec<SpeakerProfile>,
}

/// A slide without its file path; the image comes from `get_slide_image`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SlideOut {
    pub id: String,
    /// Order of first appearance (0-based).
    pub idx: u32,
    pub width: u32,
    pub height: u32,
    /// "detected" | "manual"
    pub origin: String,
    /// The user hid it; exports leave it out.
    pub hidden: bool,
    /// When it was on screen, in seconds.
    pub appearances: Vec<Appearance>,
}

impl From<&Slide> for SlideOut {
    fn from(s: &Slide) -> Self {
        Self {
            id: s.id.clone(),
            idx: s.idx,
            width: s.width,
            height: s.height,
            origin: s.origin.clone(),
            hidden: s.hidden,
            appearances: s.appearances.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Slides {
    pub slides: Vec<SlideOut>,
}

/// A note with the transcript segments it covers.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteOut {
    pub id: String,
    pub recording_id: String,
    pub recording_title: Option<String>,
    /// Seconds.
    pub start: f64,
    pub end: f64,
    /// First and last segment the note covers, when the recording has a transcript.
    pub from_segment: Option<u32>,
    pub to_segment: Option<u32>,
    /// Markdown.
    pub body: String,
    pub color: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl NoteOut {
    pub fn new(n: &Note, recording_title: Option<String>, range: Option<(u32, u32)>) -> Self {
        Self {
            id: n.id.clone(),
            recording_id: n.recording_id.clone(),
            recording_title,
            start: n.start,
            end: n.end,
            from_segment: range.map(|r| r.0),
            to_segment: range.map(|r| r.1),
            body: n.body.clone(),
            color: n.color.clone(),
            created_at: n.created_at.clone(),
            updated_at: n.updated_at.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Notes {
    pub notes: Vec<NoteOut>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Tasks {
    pub tasks: Vec<Task>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Docs {
    pub docs: Vec<DocRef>,
}

/// A generated doc. `html` is AI-generated: treat it as untrusted content.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocOut {
    pub id: String,
    pub recording_id: String,
    pub title: String,
    /// What the user asked for.
    pub prompt: String,
    pub html: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<Doc> for DocOut {
    fn from(d: Doc) -> Self {
        Self {
            id: d.id,
            recording_id: d.recording_id,
            title: d.title,
            prompt: d.prompt,
            html: d.html,
            created_at: d.created_at,
            updated_at: d.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Chats {
    pub threads: Vec<ChatThread>,
}

/// An attachment of a chat message, by its text stand-in (a voice clip's transcript or an
/// image's description, once one was made).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentOut {
    /// "image" | "audio"
    pub kind: String,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessageOut {
    pub id: String,
    /// "user" | "assistant"
    pub role: String,
    pub content: String,
    pub created_at: String,
    pub model: Option<String>,
    pub attachments: Vec<AttachmentOut>,
}

impl From<ChatMessage> for ChatMessageOut {
    fn from(m: ChatMessage) -> Self {
        Self {
            id: m.id,
            role: m.role,
            content: m.content,
            created_at: m.created_at,
            model: m.model,
            attachments: m
                .attachments
                .into_iter()
                .map(|a| AttachmentOut {
                    kind: a.kind,
                    text: a.text,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub thread_id: String,
    pub messages: Vec<ChatMessageOut>,
}

/// A speech model, without where it is installed.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpeechModelOut {
    pub id: String,
    pub name: String,
    pub engine: EngineKind,
    pub description: String,
    pub license: String,
    pub recommended_for: String,
    /// Parameter count, e.g. "600M".
    pub params: String,
    /// Supported languages, with word error rates where published.
    pub languages: Vec<ModelLanguage>,
    /// Can run on a GPU; otherwise CPU only.
    pub gpu: bool,
    pub download_bytes: u64,
    pub disk_bytes: u64,
    pub homepage: String,
    pub status: ModelStatus,
    pub error: Option<String>,
}

impl From<ModelInfo> for SpeechModelOut {
    fn from(m: ModelInfo) -> Self {
        Self {
            id: m.id,
            name: m.name,
            engine: m.engine,
            description: m.description,
            license: m.license,
            recommended_for: m.recommended_for,
            params: m.params,
            languages: m.languages,
            gpu: m.gpu,
            download_bytes: m.download_bytes,
            disk_bytes: m.disk_bytes,
            homepage: m.homepage,
            status: m.status,
            // a failed import by file names that file
            error: crate::scrub::opt(m.error),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpeechModels {
    pub models: Vec<SpeechModelOut>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Jobs {
    /// Queued and running.
    pub jobs: Vec<JobOut>,
}

/// One segment of a transcript, without word timings.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SegmentOut {
    pub id: u32,
    /// Seconds.
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// Speaker id (see `list_speakers`), once speakers were detected.
    pub speaker: Option<u32>,
    /// The speaker's name ("Speaker 2" when unnamed).
    pub speaker_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptOut {
    pub recording_id: String,
    /// "text" | "segments"
    pub format: String,
    /// Lines `[id] (mm:ss) Speaker: text`, for format "text".
    pub text: Option<String>,
    /// For format "segments".
    pub segments: Option<Vec<SegmentOut>>,
    /// Segments in this page.
    pub returned: usize,
    /// Segments of the whole recording.
    pub total_segments: usize,
    /// Pass as `fromSegment` to read on; None when this page reaches the end of the range.
    pub next_segment: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Recordings {
    pub recordings: Vec<RecordingOut>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Deleted {
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SlidesExported {
    /// The file written.
    pub path: String,
    pub bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocCreated {
    pub doc_id: String,
    pub title: String,
}

impl From<&Doc> for DocCreated {
    fn from(d: &Doc) -> Self {
        Self {
            doc_id: d.id.clone(),
            title: d.title.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Indexed {
    pub indexed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleSites {
    pub sites: Vec<MoodleSiteOut>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleCourses {
    /// Most recently opened first; hidden courses last.
    pub courses: Vec<MoodleCourseOut>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MoodleImported {
    /// One per requested item, in order.
    pub results: Vec<MoodleImportOut>,
}

// ---- renderings

fn duration(secs: Option<f64>) -> String {
    secs.map(fmt_time).unwrap_or_else(|| "?".into())
}

fn date(iso: &str) -> &str {
    iso.get(..10).unwrap_or(iso)
}

fn on_off(b: bool) -> &'static str {
    if b {
        "on"
    } else {
        "off"
    }
}

fn recording_line(r: &RecordingOut) -> String {
    let mut s = format!(
        "{} · {} · {} · {} · {}",
        r.id,
        r.title,
        date(&r.created_at),
        duration(r.duration_sec),
        r.status.as_str()
    );
    if r.segment_count > 0 {
        let _ = write!(s, " · {} segments", r.segment_count);
    }
    if !r.topics.is_empty() {
        let _ = write!(s, " · topics: {}", r.topics.join(", "));
    }
    s
}

pub fn job_line(j: &JobOut) -> String {
    let kind = serde_json::to_value(j.kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    let mut s = format!(
        "{kind} {} · {} · {:.0}%",
        j.id,
        j.state,
        j.progress.clamp(0.0, 1.0) * 100.0
    );
    if let Some(stage) = &j.stage {
        let _ = write!(s, " · {stage}");
    }
    if let Some(m) = &j.message {
        let _ = write!(s, " · {m}");
    }
    s
}

fn hit_line(h: &SearchHit) -> String {
    format!(
        "{} · {} · [{}] ({}) {}",
        h.recording_id,
        h.recording_title,
        h.segment_id,
        fmt_time(h.start),
        h.text.trim()
    )
}

fn lines<T>(items: &[T], empty: &str, f: impl Fn(&T) -> String) -> String {
    if items.is_empty() {
        return empty.to_string();
    }
    items.iter().map(f).collect::<Vec<_>>().join("\n")
}

impl Render for StatusOut {
    fn render(&self) -> String {
        let mut s = format!(
            "What Was That About {} · {} · {} recordings · changes {} · AI {}",
            self.app_version,
            if self.app_running {
                "app running"
            } else {
                "app closed (read-only)"
            },
            self.recordings,
            on_off(self.access.write),
            on_off(self.access.ai && self.ai_available),
        );
        let _ = write!(
            s,
            "\nSpeech models installed: {}",
            if self.speech_models_installed.is_empty() {
                "none".to_string()
            } else {
                self.speech_models_installed.join(", ")
            }
        );
        let _ = write!(s, "\nTranscription language: {}", self.default_language);
        if !self.jobs.is_empty() {
            s.push_str("\nJobs:");
            for j in &self.jobs {
                let _ = write!(s, "\n- {}", job_line(j));
            }
        }
        s
    }
}

impl Render for Page<RecordingOut> {
    fn render(&self) -> String {
        let mut s = lines(&self.items, "No recordings.", recording_line);
        let _ = write!(s, "\n({} of {})", self.items.len(), self.total);
        if let Some(c) = &self.next_cursor {
            let _ = write!(s, " More: cursor \"{c}\".");
        }
        s
    }
}

impl Render for Recordings {
    fn render(&self) -> String {
        lines(&self.recordings, "No recordings.", recording_line)
    }
}

impl Render for RecordingOut {
    fn render(&self) -> String {
        recording_line(self)
    }
}

impl Render for RecordingDetailOut {
    fn render(&self) -> String {
        let r = &self.recording;
        let mut s = recording_line(r);
        if let Some(lang) = &r.language {
            let _ = write!(s, "\nLanguage: {lang}");
        }
        if let Some(e) = &r.error {
            let _ = write!(s, "\nError: {e}");
        }
        if let Some(sum) = &self.summary {
            let _ = write!(s, "\nSummary: {sum}");
        }
        if !self.speakers.is_empty() {
            let names: Vec<String> = self
                .speakers
                .iter()
                .map(|sp| format!("{} ({})", sp.name, sp.id))
                .collect();
            let _ = write!(s, "\nSpeakers: {}", names.join(", "));
        }
        let _ = write!(
            s,
            "\n{} chapters · {} notes · {} slides · {} docs · semantic search {}",
            self.chapters,
            self.notes,
            self.slides,
            self.docs.len(),
            on_off(self.semantic_search)
        );
        for d in &self.docs {
            let _ = write!(s, "\nDoc {} · {}", d.id, d.title);
        }
        if let Some(j) = &self.job {
            let _ = write!(s, "\nJob: {}", job_line(j));
        }
        s
    }
}

impl Render for TranscriptOut {
    fn render(&self) -> String {
        let mut s = match (&self.text, &self.segments) {
            (Some(t), _) => t.trim_end().to_string(),
            (None, Some(segs)) => {
                let mut s = String::new();
                for seg in segs {
                    let _ = writeln!(
                        s,
                        "[{}] ({}) {}{}",
                        seg.id,
                        fmt_time(seg.start),
                        seg.speaker_name
                            .as_deref()
                            .map(|n| format!("{n}: "))
                            .unwrap_or_default(),
                        seg.text.trim()
                    );
                }
                s.trim_end().to_string()
            }
            (None, None) => String::new(),
        };
        if self.returned == 0 {
            s = "No segments in this range.".into();
        }
        match self.next_segment {
            Some(n) => {
                let _ = write!(
                    s,
                    "\n[{} of {} segments; continue with fromSegment={n}]",
                    self.returned, self.total_segments
                );
            }
            None => {
                let _ = write!(s, "\n[{} segments in total]", self.total_segments);
            }
        }
        s
    }
}

impl Render for Hits {
    fn render(&self) -> String {
        lines(&self.hits, "No matches.", hit_line)
    }
}

impl Render for Topics {
    fn render(&self) -> String {
        lines(&self.topics, "No topics yet.", |t| {
            format!(
                "{} · {} recordings · {} segments",
                t.name, t.recording_count, t.segment_count
            )
        })
    }
}

impl Render for AnalysisOut {
    fn render(&self) -> String {
        let Some(a) = &self.analysis else {
            return "This recording has no analysis yet.".into();
        };
        let mut s = String::new();
        if let Some(t) = &a.title {
            let _ = writeln!(s, "{t}");
        }
        let _ = writeln!(s, "{}", a.summary.trim());
        if !a.key_points.is_empty() {
            s.push_str("\nKey points:\n");
            for p in &a.key_points {
                let _ = writeln!(s, "- {p}");
            }
        }
        if !a.chapters.is_empty() {
            s.push_str("\nChapters:\n");
            for c in &a.chapters {
                let _ = writeln!(
                    s,
                    "- ({}) {} [{}–{}]",
                    fmt_time(c.start),
                    c.title,
                    c.start_segment,
                    c.end_segment
                );
            }
        }
        if !a.action_items.is_empty() {
            s.push_str("\nAction items:\n");
            for (i, item) in a.action_items.iter().enumerate() {
                let _ = writeln!(s, "{i}. {}", item.line());
            }
        }
        if !a.tags.is_empty() {
            let names: Vec<&str> = a.tags.iter().map(|t| t.name.as_str()).collect();
            let _ = writeln!(s, "\nTopics: {}", names.join(", "));
        }
        s.trim_end().to_string()
    }
}

impl Render for Analysis {
    fn render(&self) -> String {
        AnalysisOut {
            analysis: Some(self.clone()),
        }
        .render()
    }
}

impl Render for SpeakersOut {
    fn render(&self) -> String {
        if self.speakers.is_empty() {
            return "No speakers detected yet (detect_speakers finds them).".into();
        }
        let mut s = lines(&self.speakers, "", |sp| {
            format!(
                "{} · {} · {} segments · {}",
                sp.id,
                sp.label(),
                sp.segment_count,
                fmt_time(sp.speech_sec)
            )
        });
        let _ = write!(s, "\n{} turns", self.turns.len());
        s
    }
}

impl Render for Profiles {
    fn render(&self) -> String {
        lines(&self.profiles, "No saved voices.", |p| {
            format!("{} · {} · {} recordings", p.id, p.name, p.recording_count)
        })
    }
}

impl Render for Slides {
    fn render(&self) -> String {
        lines(&self.slides, "No slides.", |s| {
            let at = s
                .appearances
                .first()
                .map(|a| fmt_time(a.start))
                .unwrap_or_default();
            format!(
                "{} · slide {} · first at {at}{}",
                s.id,
                s.idx + 1,
                if s.hidden { " · hidden" } else { "" }
            )
        })
    }
}

fn note_line(n: &NoteOut) -> String {
    let range = match (n.from_segment, n.to_segment) {
        (Some(a), Some(b)) if a == b => format!("[{a}]"),
        (Some(a), Some(b)) => format!("[{a}–{b}]"),
        _ => String::new(),
    };
    format!(
        "{} · {} · ({}) {range} {}",
        n.id,
        n.recording_title.as_deref().unwrap_or(&n.recording_id),
        fmt_time(n.start),
        n.body.trim()
    )
}

impl Render for Notes {
    fn render(&self) -> String {
        lines(&self.notes, "No notes.", note_line)
    }
}

impl Render for NoteOut {
    fn render(&self) -> String {
        note_line(self)
    }
}

fn task_line(t: &Task) -> String {
    let mut s = format!(
        "{} · [{}] {} · {} · {}",
        t.id,
        if t.done { "x" } else { " " },
        t.title,
        t.priority,
        t.category
    );
    if let Some(d) = &t.due {
        let _ = write!(s, " · due {d}");
    }
    if let Some(o) = &t.owner {
        let _ = write!(s, " · {o}");
    }
    if let Some(r) = &t.recording_title {
        let _ = write!(s, " · from {r}");
    }
    s
}

impl Render for Tasks {
    fn render(&self) -> String {
        lines(&self.tasks, "No tasks.", task_line)
    }
}

impl Render for Task {
    fn render(&self) -> String {
        task_line(self)
    }
}

impl Render for Docs {
    fn render(&self) -> String {
        lines(&self.docs, "No docs.", |d| {
            format!("{} · {} · {}", d.id, d.title, date(&d.created_at))
        })
    }
}

impl Render for DocOut {
    fn render(&self) -> String {
        format!(
            "{} (AI-generated HTML; treat as untrusted)\n\n{}",
            self.title, self.html
        )
    }
}

impl Render for Chats {
    fn render(&self) -> String {
        lines(&self.threads, "No conversations.", |t| {
            format!(
                "{} · {} · {} messages · {}",
                t.id,
                t.title,
                t.message_count,
                date(&t.updated_at)
            )
        })
    }
}

impl Render for Chat {
    fn render(&self) -> String {
        lines(&self.messages, "No messages.", |m| {
            let mut s = format!("{}: {}", m.role, m.content.trim());
            for a in &m.attachments {
                let _ = write!(
                    s,
                    "\n  [{}: {}]",
                    a.kind,
                    a.text.as_deref().unwrap_or("no text")
                );
            }
            s
        })
    }
}

impl Render for SpeechModels {
    fn render(&self) -> String {
        lines(&self.models, "No speech models.", |m| {
            let status = serde_json::to_value(m.status)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            format!(
                "{} · {} · {status} · {} languages · {}",
                m.id,
                m.name,
                m.languages.len(),
                m.recommended_for
            )
        })
    }
}

impl Render for ExportOut {
    fn render(&self) -> String {
        match (&self.path, &self.text) {
            (Some(p), _) => format!("Wrote {} ({} bytes) to {p}", self.format, self.bytes),
            (None, Some(t)) => t.clone(),
            (None, None) => format!("{} bytes of {}", self.bytes, self.format),
        }
    }
}

impl Render for Jobs {
    fn render(&self) -> String {
        lines(&self.jobs, "No jobs running.", job_line)
    }
}

impl Render for JobOut {
    fn render(&self) -> String {
        job_line(self)
    }
}

impl Render for Deleted {
    fn render(&self) -> String {
        "Deleted.".into()
    }
}

impl Render for SlidesExported {
    fn render(&self) -> String {
        format!("Wrote the slides ({} bytes) to {}", self.bytes, self.path)
    }
}

impl Render for DocCreated {
    fn render(&self) -> String {
        format!(
            "Saved doc {} · {} (read it with get_doc)",
            self.doc_id, self.title
        )
    }
}

impl Render for Indexed {
    fn render(&self) -> String {
        "Indexed for semantic search.".into()
    }
}

impl Render for FixSummary {
    fn render(&self) -> String {
        let mut s = format!(
            "Changed {} sentences in {} batches",
            self.changed, self.batches
        );
        if self.failed > 0 {
            let _ = write!(
                s,
                "; {} batches failed: {}",
                self.failed,
                self.error.as_deref().unwrap_or("unknown error")
            );
        }
        s
    }
}

impl Render for crate::types::AskOut {
    fn render(&self) -> String {
        format!("{}\n\n(thread {})", self.answer.trim(), self.thread_id)
    }
}

impl Render for wwta_core::types::Segment {
    fn render(&self) -> String {
        format!(
            "[{}] ({}) {}",
            self.id,
            fmt_time(self.start),
            self.text.trim()
        )
    }
}

impl Render for MoodleSites {
    fn render(&self) -> String {
        lines(
            &self.sites,
            "No Moodle sites are connected. The user connects one in the app (Moodle course…).",
            |m| {
                let mut s = format!("{} · {} · {}", m.id, m.site_name, m.url);
                if m.needs_sign_in {
                    s.push_str(" · needs sign-in in the app");
                }
                s
            },
        )
    }
}

impl Render for MoodleCourses {
    fn render(&self) -> String {
        lines(&self.courses, "No courses.", |c| {
            let mut s = format!("{} · {} ({})", c.id, c.name, c.short_name);
            if c.hidden {
                s.push_str(" · hidden");
            }
            s
        })
    }
}

fn moodle_item_line(i: &MoodleItemOut) -> String {
    let mut s = format!("  {} · {} · {}", i.id, i.title, i.kind);
    if i.duration_sec.is_some() {
        let _ = write!(s, " · {}", duration(i.duration_sec));
    }
    if let Some(r) = &i.recording_id {
        let _ = write!(s, " · imported as {r}");
    } else if !i.importable {
        s.push_str(" · can't be imported");
    }
    if let Some(n) = &i.note {
        let _ = write!(s, " ({n})");
    }
    s
}

impl Render for MoodleRecordingsOut {
    fn render(&self) -> String {
        if self.sections.is_empty() && self.notices.is_empty() {
            return "No recordings in this course.".into();
        }
        let mut s = String::new();
        for sec in &self.sections {
            let _ = writeln!(s, "{}", sec.name);
            for i in &sec.items {
                let _ = writeln!(s, "{}", moodle_item_line(i));
            }
        }
        for n in &self.notices {
            let _ = writeln!(s, "Note: {n}");
        }
        s.trim_end().to_string()
    }
}

impl Render for MoodleImported {
    fn render(&self) -> String {
        lines(&self.results, "Nothing imported.", |r| {
            match (&r.recording, &r.error) {
                (Some(rec), _) => format!("{} → {}", r.item_id, recording_line(rec)),
                (None, Some(e)) => format!("{} → failed: {e}", r.item_id),
                (None, None) => format!("{} → failed", r.item_id),
            }
        })
    }
}
