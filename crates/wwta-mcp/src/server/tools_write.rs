//! Write tools (4.2): listed while "Agents may change things" is on; need the app.

use std::path::Path;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router};
use wwta_core::types::{Note, Segment, Task, TaskFields};

use super::inputs::*;
use super::out::*;
use super::tools_read::check_out_path;
use super::WwtaServer;
use crate::backend::Backend;
use crate::error::McpFail;
use crate::types::{JobOut, NoteIn, RecordingOut, SlideExportIn, SpeakersOut, TaskIn};

/// An optional field of `update_task`: None keeps the old value, "" clears it.
fn opt_field(new: Option<String>, old: Option<String>) -> Option<String> {
    match new {
        None => old,
        Some(s) if s.trim().is_empty() => None,
        Some(s) => Some(s),
    }
}

#[tool_router(router = write_tools, vis = "pub(super)")]
impl<B: Backend> WwtaServer<B> {
    /// Imports audio or video files (absolute paths on this computer) into the library. Each
    /// is copied in and transcribed on its own when a speech model is installed; follow with
    /// `wait_for_job` (kind "import", then "transcription").
    #[tool(annotations(
        title = "Import recordings",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn import_recordings(
        &self,
        Parameters(p): Parameters<ImportIn>,
    ) -> Result<Json<Recordings>, McpFail> {
        if p.paths.is_empty() {
            return Err(McpFail::invalid("paths is empty"));
        }
        for path in &p.paths {
            let f = Path::new(path);
            if !f.is_absolute() {
                return Err(McpFail::invalid(format!("path must be absolute: {path}")));
            }
            if !f.is_file() {
                return Err(McpFail::invalid(format!("no such file: {path}")));
            }
        }
        out(Recordings {
            recordings: self.backend.import_files(p.paths).await?,
        })
    }

    /// Imports a recording from a link: a direct link to an audio or video file, or a
    /// BigBlueButton or Adobe Connect recording link (with its session, if the server needs
    /// one). The app downloads it from that server, as when the user pastes the link in the
    /// app, then transcribes it; follow with `wait_for_job` (kind "import", then
    /// "transcription"). Links that need the user to sign in first don't work here: the user
    /// imports those in the app.
    #[tool(annotations(
        title = "Import from a link",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    pub async fn import_url(
        &self,
        Parameters(p): Parameters<LinkIn>,
    ) -> Result<Json<RecordingOut>, McpFail> {
        let url = p.url.trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(McpFail::invalid("url must be an http(s) link"));
        }
        let title = p.title.filter(|t| !t.trim().is_empty());
        out(self.backend.import_url(url.to_string(), title).await?)
    }

    /// Queues a transcription of a recording (again, replacing its transcript, if it has
    /// one) and returns the job; follow with `wait_for_job`.
    #[tool(annotations(
        title = "Transcribe",
        read_only_hint = false,
        // again: replaces the transcript, with its corrections, analysis and search index
        destructive_hint = true,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn transcribe(
        &self,
        Parameters(p): Parameters<TranscribeIn>,
    ) -> Result<Json<JobOut>, McpFail> {
        let language = p.language.map(|l| l.trim().to_ascii_lowercase());
        if let Some(l) = &language {
            let code = (2..=3).contains(&l.len()) && l.chars().all(|c| c.is_ascii_lowercase());
            if !(code || l == "auto") {
                return Err(McpFail::invalid(
                    "language must be an ISO 639-1 code such as \"en\" or \"fa\", or \"auto\"",
                ));
            }
        }
        out(self
            .backend
            .transcribe(&p.recording_id, p.model_id, language)
            .await?)
    }

    /// Finds who speaks when in a recording and returns the job; follow with `wait_for_job`.
    #[tool(annotations(
        title = "Detect speakers",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn detect_speakers(
        &self,
        Parameters(p): Parameters<RecordingIdIn>,
    ) -> Result<Json<JobOut>, McpFail> {
        out(self.backend.detect_speakers(&p.recording_id).await?)
    }

    /// Finds the slides shown in a recording's video and returns the job; follow with
    /// `wait_for_job`.
    #[tool(annotations(
        title = "Scan slides",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn scan_slides(
        &self,
        Parameters(p): Parameters<RecordingIdIn>,
    ) -> Result<Json<JobOut>, McpFail> {
        out(self.backend.scan_slides(&p.recording_id).await?)
    }

    /// Downloads and installs a speech model from Hugging Face (hundreds of MB to a few GB)
    /// and returns the job; follow with `wait_for_job` (kind "modelInstall", id the model id).
    #[tool(annotations(
        title = "Install a speech model",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = true
    ))]
    pub async fn install_speech_model(
        &self,
        Parameters(p): Parameters<ModelIdIn>,
    ) -> Result<Json<JobOut>, McpFail> {
        out(self.backend.install_model(&p.model_id).await?)
    }

    /// Renames a recording.
    #[tool(annotations(
        title = "Rename a recording",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn rename_recording(
        &self,
        Parameters(p): Parameters<RenameRecordingIn>,
    ) -> Result<Json<RecordingOut>, McpFail> {
        let title = p.title.trim();
        if title.is_empty() {
            return Err(McpFail::invalid("title is empty"));
        }
        out(self
            .backend
            .rename_recording(&p.recording_id, title)
            .await?)
    }

    /// Replaces the text of one transcript segment (a correction).
    #[tool(annotations(
        title = "Edit a segment",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn edit_segment(
        &self,
        Parameters(p): Parameters<EditSegmentIn>,
    ) -> Result<Json<Segment>, McpFail> {
        if p.text.trim().is_empty() {
            return Err(McpFail::invalid("text is empty"));
        }
        let seg = self
            .backend
            .update_segment(&p.recording_id, p.segment_id, &p.text)
            .await?;
        out(Segment {
            words: vec![],
            ..seg
        })
    }

    /// Names a speaker of a recording (empty name: back to "Speaker N").
    #[tool(annotations(
        title = "Rename a speaker",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn rename_speaker(
        &self,
        Parameters(p): Parameters<RenameSpeakerIn>,
    ) -> Result<Json<SpeakersOut>, McpFail> {
        out(self
            .backend
            .rename_speaker(&p.recording_id, p.speaker, p.name.trim())
            .await?)
    }

    /// Merges speaker `from` into speaker `into` (they were the same person). `from` goes
    /// away.
    #[tool(annotations(
        title = "Merge speakers",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn merge_speakers(
        &self,
        Parameters(p): Parameters<MergeSpeakersIn>,
    ) -> Result<Json<SpeakersOut>, McpFail> {
        if p.from == p.into {
            return Err(McpFail::invalid("from and into are the same speaker"));
        }
        out(self
            .backend
            .merge_speakers(&p.recording_id, p.from, p.into)
            .await?)
    }

    /// Adds a note (Markdown) to a recording, on the segments from `fromSegment` to
    /// `toSegment`.
    #[tool(annotations(
        title = "Add a note",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn add_note(
        &self,
        Parameters(n): Parameters<NoteIn>,
    ) -> Result<Json<NoteOut>, McpFail> {
        if n.text.trim().is_empty() {
            return Err(McpFail::invalid("text is empty"));
        }
        if let (Some(a), Some(b)) = (n.from_segment, n.to_segment) {
            if a > b {
                return Err(McpFail::invalid("fromSegment is after toSegment"));
            }
        }
        let note = self.backend.add_note(n).await?;
        out(self.note_out(note).await)
    }

    /// Replaces a note's text.
    #[tool(annotations(
        title = "Update a note",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn update_note(
        &self,
        Parameters(p): Parameters<UpdateNoteIn>,
    ) -> Result<Json<NoteOut>, McpFail> {
        if p.text.trim().is_empty() {
            return Err(McpFail::invalid(
                "text is empty; delete_note removes a note",
            ));
        }
        let note = self.backend.update_note(&p.note_id, &p.text).await?;
        out(self.note_out(note).await)
    }

    /// Deletes a note.
    #[tool(annotations(
        title = "Delete a note",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn delete_note(
        &self,
        Parameters(p): Parameters<NoteIdIn>,
    ) -> Result<Json<Deleted>, McpFail> {
        self.backend.delete_note(&p.note_id).await?;
        out(Deleted { deleted: true })
    }

    /// Adds a task to the library's task list, optionally from a moment of a recording.
    #[tool(annotations(
        title = "Create a task",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    pub async fn create_task(
        &self,
        Parameters(t): Parameters<TaskIn>,
    ) -> Result<Json<Task>, McpFail> {
        if t.text.trim().is_empty() {
            return Err(McpFail::invalid("text is empty"));
        }
        if t.segment_id.is_some() && t.recording_id.is_none() {
            return Err(McpFail::invalid("segmentId needs recordingId"));
        }
        out(self.backend.create_task(t).await?)
    }

    /// Changes a task's fields; the ones left out keep their value.
    #[tool(annotations(
        title = "Update a task",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn update_task(
        &self,
        Parameters(p): Parameters<UpdateTaskIn>,
    ) -> Result<Json<Task>, McpFail> {
        let old = self
            .backend
            .tasks()
            .await?
            .into_iter()
            .find(|t| t.id == p.task_id)
            .ok_or_else(|| McpFail::invalid(format!("no task {}", p.task_id)))?;
        let fields = TaskFields {
            title: p.title.unwrap_or(old.title),
            details: p.details.unwrap_or(old.details),
            category: p.category.unwrap_or(old.category),
            priority: p.priority.unwrap_or(old.priority),
            due: opt_field(p.due, old.due),
            owner: opt_field(p.owner, old.owner),
        };
        if fields.title.trim().is_empty() {
            return Err(McpFail::invalid("title is empty"));
        }
        out(self.backend.update_task(&p.task_id, fields).await?)
    }

    /// Marks a task done or open again.
    #[tool(annotations(
        title = "Set a task done",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn set_task_done(
        &self,
        Parameters(p): Parameters<SetTaskDoneIn>,
    ) -> Result<Json<Task>, McpFail> {
        out(self.backend.set_task_done(&p.task_id, p.done).await?)
    }

    /// Deletes a task.
    #[tool(annotations(
        title = "Delete a task",
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn delete_task(
        &self,
        Parameters(p): Parameters<TaskIdIn>,
    ) -> Result<Json<Deleted>, McpFail> {
        self.backend.delete_task(&p.task_id).await?;
        out(Deleted { deleted: true })
    }

    /// Adds a recording's action items (from its analysis) to the task list: all of them, or
    /// those at `indexes`. Items already on the list are skipped. Returns the tasks added.
    #[tool(annotations(
        title = "Add action items to tasks",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn add_action_items_to_tasks(
        &self,
        Parameters(p): Parameters<ActionItemsIn>,
    ) -> Result<Json<Tasks>, McpFail> {
        out(Tasks {
            tasks: self
                .backend
                .add_action_items(&p.recording_id, p.indexes)
                .await?,
        })
    }

    /// Writes a recording's slides to a file: "pdf" (default), "images" (a ZIP of the
    /// pictures with a CSV index) or "md" (a ZIP with Markdown next to what was said).
    /// `path` is absolute and its folder must exist; an existing file is replaced only with
    /// `overwrite: true`.
    #[tool(annotations(
        title = "Export slides",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn export_slides(
        &self,
        Parameters(x): Parameters<SlideExportIn>,
    ) -> Result<Json<SlidesExported>, McpFail> {
        if let Some(f) = x.format.as_deref() {
            if !matches!(f, "pdf" | "images" | "md") {
                return Err(McpFail::invalid(format!(
                    "format must be pdf, images or md, not \"{f}\""
                )));
            }
        }
        if let Some(l) = x.layout.as_deref() {
            if !matches!(l, "unique" | "timeline") {
                return Err(McpFail::invalid(format!(
                    "layout must be unique or timeline, not \"{l}\""
                )));
            }
        }
        check_out_path(&x.path, x.overwrite)?;
        let path = x.path.clone();
        let r = self.backend.export_slides(x).await?;
        out(SlidesExported {
            path: r.path.unwrap_or(path),
            bytes: r.bytes,
        })
    }
}

impl<B: Backend> WwtaServer<B> {
    /// A note as the tools return it, with its segment range when the transcript is there.
    async fn note_out(&self, n: Note) -> NoteOut {
        let segs = self
            .backend
            .segments(&n.recording_id)
            .await
            .map(|(s, _)| s)
            .unwrap_or_default();
        let range = super::tools_read::note_range(&n, &segs);
        NoteOut::new(&n, None, range)
    }
}
