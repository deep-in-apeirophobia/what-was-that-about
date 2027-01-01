//! The library straight from `library.sqlite`, read-only, for the stdio entry while the app is
//! closed. Jobs, writes and AI answer [`McpFail::NeedsApp`].
//!
//! Each read is also a plain function over a [`Db`] ([`list_recordings`], [`recording_detail`],
//! [`search`], …) so the app's backend can give the same answers from its own connection.
//! None of them returns a file path of the library: slide image paths, chat attachment paths
//! and model install folders are blanked.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use wwta_core::db::Db;
use wwta_core::export::{self, ExportOptions, Format};
use wwta_core::slides::Slide;
use wwta_core::types::{
    Analysis, ChatMessage, ChatThread, Doc, EngineKind, FixSummary, ModelInfo, Note,
    NoteWithRecording, Recording, RecordingStatus, SearchHit, Segment, Settings, Speaker,
    SpeakerProfile, TagSummary, Task,
};

use crate::backend::{Access, Backend};
use crate::error::{BResult, McpFail, WRITE_OFF};
use crate::types::{
    AskIn, AskOut, DocIn, DocRef, ExportIn, ExportOut, ImageOut, JobKey, JobOut, ListRecordings,
    NoteIn, Page, RecordingDetailOut, RecordingOut, SearchIn, SpeakerRef, SpeakersOut, StatusOut,
    TaskIn, TaskPatch,
};

/// Default and largest page of `list_recordings`.
pub const LIST_DEFAULT: usize = 50;
pub const LIST_MAX: usize = 100;
/// Default and largest number of `search` hits.
pub const SEARCH_DEFAULT: usize = 20;
pub const SEARCH_MAX: usize = 100;
/// Default and largest number of `related_segments` hits.
pub const RELATED_DEFAULT: usize = 10;
pub const RELATED_MAX: usize = 100;

const OLD_LIBRARY: &str = "The library was last opened by an older version of What Was That \
About. Open the app once to update it";

pub struct DbBackend {
    data_dir: PathBuf,
}

impl DbBackend {
    pub fn new(data_dir: PathBuf) -> Self {
        Self { data_dir }
    }

    /// `settings.json` as it is now: read for every request, so turning a switch off in the
    /// app takes effect for a client that is already connected.
    fn settings(&self) -> Settings {
        read_settings(&self.data_dir)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn library_db(&self) -> PathBuf {
        self.data_dir.join("library.sqlite")
    }

    /// Runs `f` on the library, opened read-only for this request and closed after it, on a
    /// blocking thread. Before the app's first run there is no library: `f` then sees an
    /// empty one.
    async fn read<T, F>(&self, f: F) -> BResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&Db) -> BResult<T> + Send + 'static,
    {
        let path = self.library_db();
        tokio::task::spawn_blocking(move || f(&open_library(&path)?))
            .await
            .map_err(McpFail::failed)?
    }
}

fn read_settings(data_dir: &Path) -> Settings {
    let json = std::fs::read(data_dir.join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    Settings::from_stored(json, false)
}

/// `path` read-only, or an empty in-memory library when the file doesn't exist yet.
fn open_library(path: &Path) -> BResult<Db> {
    if !path.exists() {
        return Db::open_in_memory().map_err(db_err);
    }
    // the error names the file; the agent doesn't need the library's location
    Db::open_read_only(path)
        .map_err(|e| McpFail::Failed(format!("Couldn't open the library: {}", e.root_cause())))
}

/// A database error as the agent should read it. Missing tables or columns mean the library
/// predates this build (the read-only open runs no migrations).
pub fn db_err(e: anyhow::Error) -> McpFail {
    let msg = format!("{e:#}");
    // SQLite's errors for SQL that names them, rusqlite's for `SELECT *` rows read by name
    let old = ["no such column", "no such table", "Invalid column name"];
    if old.iter().any(|o| msg.contains(o)) {
        McpFail::Failed(format!("{OLD_LIBRARY} ({msg})."))
    } else {
        McpFail::Failed(msg)
    }
}

fn sql_err(e: impl Into<anyhow::Error>) -> McpFail {
    db_err(e.into())
}

/// The recording, or [`McpFail::Invalid`] when there is none with that id.
pub fn require_recording(db: &Db, id: &str) -> BResult<Recording> {
    db.get_recording(id)
        .map_err(db_err)?
        .ok_or_else(|| McpFail::Invalid(format!("No recording with id {id}.")))
}

// ---------------------------------------------------------------- reads over a Db

/// `list_recordings`: newest first, filtered and paged.
pub fn list_recordings(db: &Db, q: &ListRecordings) -> BResult<Page<RecordingOut>> {
    page_recordings(db.list_recordings().map_err(db_err)?, q)
}

/// Filters and pages recordings already sorted newest first. The cursor is the offset of the
/// page's first item.
pub fn page_recordings(all: Vec<Recording>, q: &ListRecordings) -> BResult<Page<RecordingOut>> {
    let status = match q.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => Some(parse_status(s)?),
        None => None,
    };
    let terms: Vec<String> = q
        .query
        .as_deref()
        .unwrap_or("")
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let topic = q
        .topic
        .as_deref()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty());
    let matches: Vec<Recording> = all
        .into_iter()
        .filter(|r| status.is_none_or(|s| r.status == s))
        .filter(|r| {
            topic
                .as_ref()
                .is_none_or(|t| r.tags.iter().any(|tag| tag.trim().to_lowercase() == *t))
        })
        .filter(|r| {
            if terms.is_empty() {
                return true;
            }
            let hay = format!(
                "{} {}",
                r.title.to_lowercase(),
                r.blurb.as_deref().unwrap_or("").to_lowercase()
            );
            terms.iter().all(|t| hay.contains(t.as_str()))
        })
        .collect();
    let total = matches.len();
    let limit = q.limit.unwrap_or(LIST_DEFAULT).clamp(1, LIST_MAX);
    let start = match q.cursor.as_deref().filter(|c| !c.is_empty()) {
        Some(c) => c.parse::<usize>().map_err(|_| {
            McpFail::invalid("That cursor isn't valid. Pass nextCursor from the previous page.")
        })?,
        None => 0,
    };
    let items: Vec<RecordingOut> = matches
        .iter()
        .skip(start)
        .take(limit)
        .map(RecordingOut::from)
        .collect();
    let end = start.saturating_add(items.len());
    Ok(Page {
        items,
        next_cursor: (end < total).then(|| end.to_string()),
        total,
    })
}

fn parse_status(s: &str) -> BResult<RecordingStatus> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).map_err(|_| {
        McpFail::Invalid(format!(
            "Unknown status {s}. Use new, needsDecode, queued, transcribing, ready or error."
        ))
    })
}

/// `get_recording` without the job (the caller knows its jobs; the database doesn't).
pub fn recording_detail(db: &Db, id: &str, embedding_model: &str) -> BResult<RecordingDetailOut> {
    let rec = require_recording(db, id)?;
    let analysis = db.analysis(id).map_err(db_err)?;
    Ok(RecordingDetailOut {
        recording: RecordingOut::from(&rec),
        summary: analysis
            .as_ref()
            .map(|a| a.summary.clone())
            .filter(|s| !s.trim().is_empty()),
        chapters: analysis.as_ref().map_or(0, |a| a.chapters.len()),
        notes: db.notes(id).map_err(db_err)?.len(),
        slides: db.slides(id).map_err(db_err)?.len(),
        docs: db
            .docs(id)
            .map_err(db_err)?
            .iter()
            .map(DocRef::from)
            .collect(),
        speakers: db
            .speakers(id)
            .map_err(db_err)?
            .iter()
            .map(SpeakerRef::from)
            .collect(),
        semantic_search: db.has_embeddings(id, embedding_model).unwrap_or(false),
        job: None,
    })
}

pub fn segments(db: &Db, id: &str) -> BResult<(Vec<Segment>, Vec<Speaker>)> {
    require_recording(db, id)?;
    Ok((
        db.segments(id).map_err(db_err)?,
        db.speakers(id).map_err(db_err)?,
    ))
}

/// `search` without semantic hits (those need the AI provider to embed the query): words in
/// transcripts, topics and notes, merged as the app merges them.
pub fn search(db: &Db, q: &SearchIn) -> BResult<Vec<SearchHit>> {
    let limit = q.limit.unwrap_or(SEARCH_DEFAULT).clamp(1, SEARCH_MAX);
    let rid = q.recording_id.as_deref().filter(|r| !r.is_empty());
    if let Some(rid) = rid {
        require_recording(db, rid)?;
    }
    let lexical = wwta_core::search::lexical(db, &q.query, rid, limit).map_err(db_err)?;
    let tags = wwta_core::search::tag_hits(db, &q.query, rid).map_err(db_err)?;
    let notes = wwta_core::search::note_hits(db, &q.query, rid).map_err(db_err)?;
    Ok(wwta_core::search::merge_hits(
        vec![notes, lexical, tags],
        limit,
    ))
}

/// `related_segments`, as the app's command: stored embeddings when the recording is indexed
/// (no provider call: the vectors are in the library), else shared words.
pub fn related(
    db: &Db,
    id: &str,
    segment: u32,
    limit: usize,
    embedding_model: &str,
) -> BResult<Vec<SearchHit>> {
    require_recording(db, id)?;
    let limit = limit.clamp(1, RELATED_MAX);
    let rows = db.embeddings(embedding_model, None).map_err(db_err)?;
    if let Some(own) = rows
        .iter()
        .find(|r| r.recording_id == id && r.start_seg <= segment && r.end_seg >= segment)
    {
        let hits = wwta_core::search::semantic_hits(
            db,
            &rows,
            &own.vector,
            Some((id, segment)),
            limit,
            0.5,
        )
        .map_err(db_err)?;
        if !hits.is_empty() {
            return Ok(hits);
        }
    }
    wwta_core::search::lexical_related(db, id, segment, limit).map_err(db_err)
}

pub fn topics(db: &Db) -> BResult<Vec<TagSummary>> {
    wwta_core::search::list_tags(db).map_err(db_err)
}

pub fn topic_segments(db: &Db, topic: &str) -> BResult<Vec<SearchHit>> {
    wwta_core::search::segments_for_tag(db, topic).map_err(db_err)
}

pub fn analysis(db: &Db, id: &str) -> BResult<Option<Analysis>> {
    require_recording(db, id)?;
    db.analysis(id).map_err(db_err)
}

pub fn speakers(db: &Db, id: &str) -> BResult<SpeakersOut> {
    require_recording(db, id)?;
    Ok(SpeakersOut {
        speakers: db.speakers(id).map_err(db_err)?,
        turns: wwta_core::speakers::turns(db, id).map_err(db_err)?,
    })
}

pub fn speaker_profiles(db: &Db) -> BResult<Vec<SpeakerProfile>> {
    db.profiles().map_err(db_err)
}

/// A recording's slides, without their image paths (`get_slide_image` serves the pictures).
pub fn slides(db: &Db, id: &str) -> BResult<Vec<Slide>> {
    require_recording(db, id)?;
    let mut slides = db.slides(id).map_err(db_err)?;
    for s in &mut slides {
        s.image_path.clear();
    }
    Ok(slides)
}

/// A slide's picture from `<library>/<recording>/slides/`. `library_dir` is the app's
/// `library` folder; the stored path is used only when it lies inside it.
pub fn slide_image(db: &Db, library_dir: &Path, slide_id: &str) -> BResult<ImageOut> {
    let slide = db
        .slide(slide_id)
        .map_err(|_| McpFail::Invalid(format!("No slide with id {slide_id}.")))?;
    let expected = wwta_core::slides::image_path(&library_dir.join(&slide.recording_id), &slide.id);
    let stored = PathBuf::from(&slide.image_path);
    let path = if expected.is_file() {
        expected
    } else if stored.starts_with(library_dir) && stored.is_file() {
        stored
    } else {
        return Err(McpFail::failed(
            "This slide's picture is missing from the library.",
        ));
    };
    let data = std::fs::read(&path)
        .map_err(|e| McpFail::Failed(format!("Couldn't read this slide's picture: {e}")))?;
    Ok(ImageOut {
        mime: image_mime(&path, &data).into(),
        data,
    })
}

fn image_mime(path: &Path, data: &[u8]) -> &'static str {
    if data.starts_with(b"\x89PNG") {
        return "image/png";
    }
    if data.starts_with(&[0xff, 0xd8]) {
        return "image/jpeg";
    }
    match path.extension().and_then(|e| e.to_str()) {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "image/jpeg",
    }
}

/// One recording's notes, or every note in the library, with the recording's title.
pub fn notes(db: &Db, recording: Option<&str>) -> BResult<Vec<NoteWithRecording>> {
    match recording.filter(|r| !r.is_empty()) {
        None => db.all_notes().map_err(db_err),
        Some(id) => {
            let rec = require_recording(db, id)?;
            Ok(db
                .notes(id)
                .map_err(db_err)?
                .into_iter()
                .map(|note: Note| NoteWithRecording {
                    note,
                    recording_title: rec.title.clone(),
                })
                .collect())
        }
    }
}

pub fn tasks(db: &Db) -> BResult<Vec<Task>> {
    db.tasks().map_err(db_err)
}

pub fn docs(db: &Db, id: &str) -> BResult<Vec<Doc>> {
    require_recording(db, id)?;
    db.docs(id).map_err(db_err)
}

pub fn doc(db: &Db, doc_id: &str) -> BResult<Doc> {
    let exists: bool = db
        .conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM docs WHERE id = ?1)",
            [doc_id],
            |r| r.get::<_, i64>(0),
        )
        .map_err(sql_err)?
        != 0;
    if !exists {
        return Err(McpFail::Invalid(format!("No doc with id {doc_id}.")));
    }
    db.doc(doc_id).map_err(db_err)
}

/// Ask conversations of one recording, or the library-wide ones when `recording` is None.
pub fn threads(db: &Db, recording: Option<&str>) -> BResult<Vec<ChatThread>> {
    let recording = recording.filter(|r| !r.is_empty());
    if let Some(id) = recording {
        require_recording(db, id)?;
    }
    db.threads(recording).map_err(db_err)
}

/// A conversation's messages; attachments keep their kind, name and text stand-in, not
/// their file's path.
pub fn thread_messages(db: &Db, thread: &str) -> BResult<Vec<ChatMessage>> {
    db.thread(thread)
        .map_err(|_| McpFail::Invalid(format!("No conversation with id {thread}.")))?;
    let mut messages = db.thread_messages(thread).map_err(db_err)?;
    for m in &mut messages {
        for a in &mut m.attachments {
            a.path.clear();
        }
    }
    Ok(messages)
}

/// The speech models of the catalogue and whether each is installed under `models_dir`,
/// without their install folders.
pub fn speech_models(models_dir: &Path) -> Vec<ModelInfo> {
    wwta_core::models::catalog()
        .iter()
        .filter(|m| m.engine != EngineKind::Speakers)
        .map(|spec| {
            let mut info = wwta_core::models::model_info(models_dir, spec, None);
            info.install_dir.clear();
            info
        })
        .collect()
}

/// Ids of the installed speech models.
pub fn installed_speech_models(models_dir: &Path) -> Vec<String> {
    wwta_core::models::catalog()
        .iter()
        .filter(|m| m.engine != EngineKind::Speakers)
        .filter(|m| wwta_core::models::read_manifest(models_dir, m.id).is_some())
        .map(|m| m.id.to_string())
        .collect()
}

/// `export_transcript`. With `path` it writes the file there (refused when agents may not
/// change things: it writes to disk); without it, text formats come back inline (Markdown
/// without slide pictures, which an inline answer can't carry) and Word and PDF ask for a
/// path.
/// `data_dir`: the app's data folder, which exports never write into.
pub fn export(db: &Db, x: &ExportIn, allow_write: bool, data_dir: &Path) -> BResult<ExportOut> {
    let format = Format::parse(x.format.trim()).ok_or_else(|| {
        McpFail::Invalid(format!(
            "Unknown export format {}. Use txt, md, srt, vtt, csv, json, docx or pdf.",
            x.format
        ))
    })?;
    let target = match x.path.as_deref().filter(|p| !p.trim().is_empty()) {
        Some(p) => {
            if !allow_write {
                return Err(McpFail::Disabled(WRITE_OFF));
            }
            Some(export_target(p, x.overwrite, data_dir)?)
        }
        None => None,
    };
    if target.is_none() && matches!(format, Format::Docx | Format::Pdf) {
        return Err(McpFail::Invalid(format!(
            "A {} export is a file: pass `path` (absolute) to write it to.",
            format.as_str()
        )));
    }

    let rec = require_recording(db, &x.recording_id)?;
    let id = rec.id.as_str();
    let segments = db.segments(id).map_err(db_err)?;
    let analysis = db.analysis(id).map_err(db_err)?;
    let notes = db.notes(id).map_err(db_err)?;
    let speakers = db.speakers(id).map_err(db_err)?;
    let slides = db.slides(id).map_err(db_err)?;
    let src = export::Source {
        title: &rec.title,
        duration_sec: rec.duration_sec,
        created_at: &rec.created_at,
        segments: &segments,
        limit: usize::MAX,
        analysis: analysis.as_ref(),
        notes: &notes,
        speakers: &speakers,
        slides: &slides,
    };
    let mut options: ExportOptions = x.options.unwrap_or_default();

    match target {
        Some(path) => {
            // Markdown puts the slide images in a folder beside the file: don't replace one
            if format == Format::Md && options.slides && !slides.is_empty() {
                let stem = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let dir = path.with_file_name(export::slide_dir_name(&stem));
                refuse_links(&path, Some(&dir))?;
                if dir.exists() && !x.overwrite {
                    return Err(McpFail::Invalid(format!(
                        "{} already exists (the slide images go there). Pass overwrite: true to replace them.",
                        dir.display()
                    )));
                }
            }
            export::write(format, &src, &options, &path).map_err(McpFail::anyhow)?;
            let bytes = std::fs::metadata(&path)
                .map(|m| m.len() as usize)
                .unwrap_or(0);
            Ok(ExportOut {
                format: format.as_str().into(),
                path: Some(path.to_string_lossy().into_owned()),
                text: None,
                bytes,
            })
        }
        None => {
            options.slides = false;
            let body = export::render(format, &src, &options).map_err(McpFail::anyhow)?;
            let text = String::from_utf8(body).map_err(McpFail::failed)?;
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
            Ok(ExportOut {
                format: format.as_str().into(),
                path: None,
                bytes: text.len(),
                text: Some(text),
            })
        }
    }
}

/// Where an export may be written: an absolute path in a folder that exists, not a folder
/// itself nor a link, not an existing file unless `overwrite`, and never inside the app's data folder
/// `data_dir` (the library, settings and sign-in tokens live there).
pub fn export_target(path: &str, overwrite: bool, data_dir: &Path) -> BResult<PathBuf> {
    let p = PathBuf::from(path);
    if !p.is_absolute() {
        return Err(McpFail::invalid("`path` must be an absolute path."));
    }
    let parent = p
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .ok_or_else(|| McpFail::invalid("`path` must name a file in a folder."))?;
    if !parent.is_dir() {
        return Err(McpFail::Invalid(format!(
            "The folder {} doesn't exist.",
            parent.display()
        )));
    }
    if p.is_dir() {
        return Err(McpFail::Invalid(format!("{path} is a folder.")));
    }
    let real = |d: &Path| std::fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf());
    if real(parent).starts_with(real(data_dir)) {
        return Err(McpFail::invalid(
            "Exports can't be written into What Was That About's own data folder.",
        ));
    }
    refuse_links(&p, None)?;
    if p.exists() && !overwrite {
        return Err(McpFail::Invalid(format!(
            "{path} already exists. Pass overwrite: true to replace it."
        )));
    }
    Ok(p)
}

/// A file is written through a link, so one could lead into the data folder: `path` itself,
/// and for Markdown the folder for the slide images beside it (`images`) and what is in it,
/// can't be links.
fn refuse_links(path: &Path, images: Option<&Path>) -> BResult<()> {
    let link = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    let refuse = |p: &Path| {
        Err(McpFail::Invalid(format!(
            "{} is a link; exports aren't written through links. Pick another path.",
            p.display()
        )))
    };
    if link(path) {
        return refuse(path);
    }
    let Some(dir) = images else { return Ok(()) };
    if link(dir) {
        return refuse(dir);
    }
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if link(&e.path()) {
            return refuse(&e.path());
        }
    }
    Ok(())
}

/// Apply an agent's partial edit to a task. Call it with the database locked throughout, so an
/// edit made meanwhile in the app isn't undone.
pub fn update_task(db: &Db, id: &str, patch: TaskPatch) -> BResult<Task> {
    let old = db
        .tasks()
        .map_err(db_err)?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| McpFail::invalid(format!("no task {id}")))?;
    db.update_task(id, &patch.apply(old)).map_err(db_err)
}

// ---------------------------------------------------------------- the backend

impl Backend for DbBackend {
    fn access(&self) -> Access {
        let mcp = self.settings().mcp;
        Access {
            write: mcp.allow_write,
            ai: mcp.allow_ai,
            app_running: false,
        }
    }

    async fn status(&self) -> BResult<StatusOut> {
        let recordings = self
            .read(|db| Ok(db.list_recordings().map_err(db_err)?.len()))
            .await?;
        Ok(StatusOut {
            app_version: crate::VERSION.into(),
            app_running: false,
            access: self.access().into(),
            ai_available: false,
            recordings,
            jobs: vec![],
            speech_models_installed: installed_speech_models(&self.data_dir.join("models")),
            default_language: self.settings().transcription_language,
        })
    }

    async fn list_recordings(&self, q: ListRecordings) -> BResult<Page<RecordingOut>> {
        self.read(move |db| list_recordings(db, &q)).await
    }

    async fn recording(&self, id: &str) -> BResult<RecordingDetailOut> {
        let id = id.to_string();
        let model = self.settings().embedding_model;
        self.read(move |db| recording_detail(db, &id, &model)).await
    }

    async fn segments(&self, id: &str) -> BResult<(Vec<Segment>, Vec<Speaker>)> {
        let id = id.to_string();
        self.read(move |db| segments(db, &id)).await
    }

    async fn search(&self, q: SearchIn) -> BResult<Vec<SearchHit>> {
        self.read(move |db| search(db, &q)).await
    }

    async fn related(&self, id: &str, segment: u32, limit: usize) -> BResult<Vec<SearchHit>> {
        let id = id.to_string();
        let model = self.settings().embedding_model;
        let limit = if limit == 0 { RELATED_DEFAULT } else { limit };
        self.read(move |db| related(db, &id, segment, limit, &model))
            .await
    }

    async fn topics(&self) -> BResult<Vec<TagSummary>> {
        self.read(topics).await
    }

    async fn topic_segments(&self, topic: &str) -> BResult<Vec<SearchHit>> {
        let topic = topic.to_string();
        self.read(move |db| topic_segments(db, &topic)).await
    }

    async fn analysis(&self, id: &str) -> BResult<Option<Analysis>> {
        let id = id.to_string();
        self.read(move |db| analysis(db, &id)).await
    }

    async fn speakers(&self, id: &str) -> BResult<SpeakersOut> {
        let id = id.to_string();
        self.read(move |db| speakers(db, &id)).await
    }

    async fn speaker_profiles(&self) -> BResult<Vec<SpeakerProfile>> {
        self.read(speaker_profiles).await
    }

    async fn slides(&self, id: &str) -> BResult<Vec<Slide>> {
        let id = id.to_string();
        self.read(move |db| slides(db, &id)).await
    }

    async fn slide_image(&self, slide_id: &str) -> BResult<ImageOut> {
        let slide_id = slide_id.to_string();
        let library = self.data_dir.join("library");
        self.read(move |db| slide_image(db, &library, &slide_id))
            .await
    }

    async fn notes(&self, recording: Option<&str>) -> BResult<Vec<NoteWithRecording>> {
        let recording = recording.map(str::to_string);
        self.read(move |db| notes(db, recording.as_deref())).await
    }

    async fn tasks(&self) -> BResult<Vec<Task>> {
        self.read(tasks).await
    }

    async fn docs(&self, id: &str) -> BResult<Vec<Doc>> {
        let id = id.to_string();
        self.read(move |db| docs(db, &id)).await
    }

    async fn doc(&self, doc_id: &str) -> BResult<Doc> {
        let doc_id = doc_id.to_string();
        self.read(move |db| doc(db, &doc_id)).await
    }

    async fn threads(&self, recording: Option<&str>) -> BResult<Vec<ChatThread>> {
        let recording = recording.map(str::to_string);
        self.read(move |db| threads(db, recording.as_deref())).await
    }

    async fn thread_messages(&self, thread: &str) -> BResult<Vec<ChatMessage>> {
        let thread = thread.to_string();
        self.read(move |db| thread_messages(db, &thread)).await
    }

    async fn speech_models(&self) -> BResult<Vec<ModelInfo>> {
        let models = self.data_dir.join("models");
        tokio::task::spawn_blocking(move || speech_models(&models))
            .await
            .map_err(McpFail::failed)
    }

    async fn export(&self, x: ExportIn) -> BResult<ExportOut> {
        let allow_write = self.access().write;
        let data_dir = self.data_dir.clone();
        self.read(move |db| export(db, &x, allow_write, &data_dir))
            .await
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
    async fn import_url(&self, _url: String, _title: Option<String>) -> BResult<RecordingOut> {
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
    async fn update_task(&self, _id: &str, _patch: TaskPatch) -> BResult<Task> {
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
    async fn name_speakers(&self, _id: &str, _cancel: CancellationToken) -> BResult<SpeakersOut> {
        Err(McpFail::NeedsApp("use the AI features"))
    }
    async fn index_embeddings(&self, _id: &str, _cancel: CancellationToken) -> BResult<()> {
        Err(McpFail::NeedsApp("use the AI features"))
    }
}
