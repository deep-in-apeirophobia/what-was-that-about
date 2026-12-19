//! A copy of the plain read functions over a [`Db`] in `wwta_mcp::db_backend` (chunk M2),
//! so the app answers exactly as the stdio entry does with the app closed. Same names and
//! signatures as there.
//!
//! MERGE(M2): delete this file and `mod reads;`, and put `use wwta_mcp::db_backend as reads;`
//! in `app_backend.rs` instead. Nothing else changes.
// a verbatim copy: the app doesn't use every function
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use wwta_core::db::Db;
use wwta_core::export::{self, ExportOptions, Format};
use wwta_core::slides::Slide;
use wwta_core::types::{
    Analysis, ChatMessage, ChatThread, Doc, EngineKind, ModelInfo, Note, NoteWithRecording,
    Recording, RecordingStatus, SearchHit, Segment, Speaker, SpeakerProfile, TagSummary, Task,
};
use wwta_mcp::error::{BResult, McpFail, WRITE_OFF};
use wwta_mcp::types::{
    DocRef, ExportIn, ExportOut, ImageOut, ListRecordings, Page, RecordingDetailOut, RecordingOut,
    SearchIn, SpeakerRef, SpeakersOut,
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
pub fn export(db: &Db, x: &ExportIn, allow_write: bool) -> BResult<ExportOut> {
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
            Some(export_target(p, x.overwrite)?)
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
/// itself, and not an existing file unless `overwrite`.
pub fn export_target(path: &str, overwrite: bool) -> BResult<PathBuf> {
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
    if p.exists() && !overwrite {
        return Err(McpFail::Invalid(format!(
            "{path} already exists. Pass overwrite: true to replace it."
        )));
    }
    Ok(p)
}
