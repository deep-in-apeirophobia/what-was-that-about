//! SQLite-backed library: recordings, transcripts, AI analysis, chat threads, docs, notes,
//! tasks, embeddings and condensed-transcript digests.

use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};

use crate::speakers::{SpeakerOverride, SpeakerWindow};
use crate::tasks::{self as task_fields, item_key, ActionItem};
use crate::text::normalize_for_search;
use crate::types::{
    now_iso, Analysis, ChatAttachment, ChatMessage, ChatThread, Doc, Note, NoteWithRecording,
    Recording, RecordingStatus, Segment, Speaker, SpeakerProfile, Task, TaskFields, Word,
    NOTE_COLORS,
};

/// (recording_id, title, tag, segment ids), as returned by [`Db::all_tags`].
pub type TagRow = (String, String, String, Vec<u32>);

pub struct Db {
    pub conn: Connection,
}

/// How long a statement waits for another connection's lock before failing.
const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS recordings (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    source_path TEXT NOT NULL,
    audio_path TEXT NOT NULL,
    playback_wav_path TEXT,
    duration_sec REAL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    status TEXT NOT NULL,
    model_id TEXT,
    error TEXT,
    tags_json TEXT NOT NULL DEFAULT '[]',
    blurb TEXT,
    title_custom INTEGER NOT NULL DEFAULT 0,
    language TEXT
);
CREATE TABLE IF NOT EXISTS segments (
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    start REAL NOT NULL,
    end REAL NOT NULL,
    text TEXT NOT NULL,
    norm TEXT NOT NULL,
    words TEXT NOT NULL DEFAULT '[]',
    original_text TEXT,
    speaker INTEGER,
    PRIMARY KEY (recording_id, idx)
);
CREATE TABLE IF NOT EXISTS analyses (
    recording_id TEXT PRIMARY KEY REFERENCES recordings(id) ON DELETE CASCADE,
    json TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS analysis_tags (
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    tag TEXT NOT NULL,
    norm TEXT NOT NULL,
    segments TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS analysis_tags_norm ON analysis_tags(norm);
CREATE TABLE IF NOT EXISTS chat_threads (
    id TEXT PRIMARY KEY,
    recording_id TEXT REFERENCES recordings(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    summary TEXT,
    compacted_count INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS chat_threads_recording ON chat_threads(recording_id, updated_at);
CREATE TABLE IF NOT EXISTS chat_messages (
    id TEXT PRIMARY KEY,
    recording_id TEXT REFERENCES recordings(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    created_at TEXT NOT NULL,
    model TEXT,
    thread_id TEXT REFERENCES chat_threads(id) ON DELETE CASCADE,
    context_note TEXT
);
CREATE TABLE IF NOT EXISTS chat_attachments (
    id TEXT PRIMARY KEY,
    message_id TEXT REFERENCES chat_messages(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    mime TEXT NOT NULL,
    path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    duration_sec REAL,
    text TEXT,
    text_model TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS chat_attachments_message ON chat_attachments(message_id);
CREATE TABLE IF NOT EXISTS transcript_digests (
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    level INTEGER NOT NULL,
    start_seg INTEGER NOT NULL,
    end_seg INTEGER NOT NULL,
    fingerprint TEXT NOT NULL,
    text TEXT NOT NULL,
    model TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (recording_id, level, start_seg, end_seg)
);
CREATE TABLE IF NOT EXISTS docs (
    id TEXT PRIMARY KEY,
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    prompt TEXT NOT NULL,
    html TEXT NOT NULL,
    model TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    speakers TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS notes (
    id TEXT PRIMARY KEY,
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    start REAL NOT NULL,
    end REAL NOT NULL,
    body TEXT NOT NULL,
    norm TEXT NOT NULL,
    color TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS notes_recording ON notes(recording_id, start);
CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY,
    recording_id TEXT REFERENCES recordings(id) ON DELETE SET NULL,
    recording_title TEXT,
    start REAL,
    title TEXT NOT NULL,
    details TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL,
    priority TEXT NOT NULL,
    due TEXT,
    due_text TEXT,
    owner TEXT,
    source_text TEXT,
    done INTEGER NOT NULL DEFAULT 0,
    done_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS tasks_recording ON tasks(recording_id);
CREATE TABLE IF NOT EXISTS embeddings (
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    chunk INTEGER NOT NULL,
    start_seg INTEGER NOT NULL,
    end_seg INTEGER NOT NULL,
    model TEXT NOT NULL,
    vector BLOB NOT NULL,
    PRIMARY KEY (recording_id, chunk)
);
CREATE TABLE IF NOT EXISTS slides (
    id TEXT PRIMARY KEY,
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    image_path TEXT NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    hash TEXT NOT NULL,
    origin TEXT NOT NULL,
    hidden INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS slides_recording ON slides(recording_id, idx);
CREATE TABLE IF NOT EXISTS slide_appearances (
    slide_id TEXT NOT NULL REFERENCES slides(id) ON DELETE CASCADE,
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    start REAL NOT NULL,
    end REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS slide_appearances_slide ON slide_appearances(slide_id, start);
CREATE TABLE IF NOT EXISTS slide_scans (
    recording_id TEXT PRIMARY KEY REFERENCES recordings(id) ON DELETE CASCADE,
    crop TEXT,
    source TEXT NOT NULL,
    frames INTEGER NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS speaker_profiles (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    model TEXT NOT NULL,
    vector BLOB NOT NULL,
    weight REAL NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS speakers (
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    id INTEGER NOT NULL,
    name TEXT,
    profile_id TEXT REFERENCES speaker_profiles(id) ON DELETE SET NULL,
    auto_named INTEGER NOT NULL DEFAULT 0,
    ai_named INTEGER NOT NULL DEFAULT 0,
    name_reason TEXT,
    voice BLOB,
    PRIMARY KEY (recording_id, id)
);
CREATE TABLE IF NOT EXISTS speaker_windows (
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    start REAL NOT NULL,
    end REAL NOT NULL,
    whole INTEGER NOT NULL,
    model TEXT NOT NULL,
    vector BLOB NOT NULL,
    speaker INTEGER
);
CREATE INDEX IF NOT EXISTS speaker_windows_recording ON speaker_windows(recording_id, start);
-- recordings imported from a Moodle course: which Moodle item each one came from, so the
-- connector can mark what's already in the library (see moodle.rs for the item ids)
CREATE TABLE IF NOT EXISTS moodle_items (
    site TEXT NOT NULL,
    item_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    course_id INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (site, item_id)
);
CREATE INDEX IF NOT EXISTS moodle_items_recording ON moodle_items(recording_id);
CREATE TABLE IF NOT EXISTS speaker_overrides (
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    start REAL NOT NULL,
    end REAL NOT NULL,
    speaker INTEGER NOT NULL
);
"#;

#[derive(Debug, Clone)]
pub struct EmbeddingRow {
    pub recording_id: String,
    pub chunk: u32,
    pub start_seg: u32,
    pub end_seg: u32,
    pub vector: Vec<f32>,
}

fn recording_from_row(r: &Row) -> rusqlite::Result<Recording> {
    let tags_json: String = r.get("tags_json")?;
    Ok(Recording {
        id: r.get("id")?,
        title: r.get("title")?,
        source_path: r.get("source_path")?,
        audio_path: r.get("audio_path")?,
        playback_wav_path: r.get("playback_wav_path")?,
        duration_sec: r.get("duration_sec")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        status: RecordingStatus::parse(&r.get::<_, String>("status")?),
        model_id: r.get("model_id")?,
        language: r.get("language")?,
        error: r.get("error")?,
        segment_count: r.get::<_, i64>("segment_count")? as u32,
        has_analysis: r.get::<_, i64>("has_analysis")? != 0,
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
        blurb: r.get("blurb")?,
    })
}

const RECORDING_SELECT: &str = "SELECT r.*, \
    (SELECT COUNT(*) FROM segments s WHERE s.recording_id = r.id) AS segment_count, \
    EXISTS(SELECT 1 FROM analyses a WHERE a.recording_id = r.id) AS has_analysis \
    FROM recordings r";

/// Drops the condensed-transcript notes covering one segment (`?1` recording, `?2` segment).
const DELETE_SEGMENT_DIGESTS: &str =
    "DELETE FROM transcript_digests WHERE recording_id = ?1 AND start_seg <= ?2 AND end_seg >= ?2";

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::init(conn)
    }

    /// Opens an existing library for reading only, without migrations (the MCP server when
    /// the app is closed). Queries fail if the schema is older than this build expects.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("opening {} read-only", path.display()))?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        // Another process (the MCP server while the app was closed) may be reading; wait it
        // out instead of failing a write.
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(SCHEMA)?;
        // migrations for libraries created by earlier builds
        let has_title_custom: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('recordings') WHERE name = 'title_custom'")?
            .exists([])?;
        if !has_title_custom {
            conn.execute_batch(
                "ALTER TABLE recordings ADD COLUMN title_custom INTEGER NOT NULL DEFAULT 0",
            )?;
        }
        let has_language: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('recordings') WHERE name = 'language'")?
            .exists([])?;
        if !has_language {
            conn.execute_batch("ALTER TABLE recordings ADD COLUMN language TEXT")?;
        }
        let has_original_text: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('segments') WHERE name = 'original_text'")?
            .exists([])?;
        if !has_original_text {
            conn.execute_batch("ALTER TABLE segments ADD COLUMN original_text TEXT")?;
        }
        let has_speaker: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('segments') WHERE name = 'speaker'")?
            .exists([])?;
        if !has_speaker {
            conn.execute_batch("ALTER TABLE segments ADD COLUMN speaker INTEGER")?;
        }
        let has_ai_named: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('speakers') WHERE name = 'ai_named'")?
            .exists([])?;
        if !has_ai_named {
            conn.execute_batch(
                "ALTER TABLE speakers ADD COLUMN ai_named INTEGER NOT NULL DEFAULT 0; \
                 ALTER TABLE speakers ADD COLUMN name_reason TEXT;",
            )?;
        }
        let has_doc_speakers: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('docs') WHERE name = 'speakers'")?
            .exists([])?;
        if !has_doc_speakers {
            conn.execute_batch("ALTER TABLE docs ADD COLUMN speakers TEXT NOT NULL DEFAULT '[]'")?;
        }
        let has_thread_id: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('chat_messages') WHERE name = 'thread_id'")?
            .exists([])?;
        if !has_thread_id {
            conn.execute_batch(
                "ALTER TABLE chat_messages ADD COLUMN thread_id TEXT REFERENCES chat_threads(id) ON DELETE CASCADE; \
                 ALTER TABLE chat_messages ADD COLUMN context_note TEXT;",
            )?;
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS chat_messages_thread ON chat_messages(thread_id, created_at)",
        )?;
        let db = Self { conn };
        db.adopt_threadless_messages()?;
        Ok(db)
    }

    /// Chats from builds without threads become one thread per recording (and one for the
    /// library), titled after their first question.
    fn adopt_threadless_messages(&self) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let scopes: Vec<Option<String>> = {
            let mut st = tx.prepare(
                "SELECT DISTINCT recording_id FROM chat_messages WHERE thread_id IS NULL",
            )?;
            let v = st
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            v
        };
        for rid in scopes {
            let (first, created, updated): (Option<String>, String, String) = tx.query_row(
                "SELECT (SELECT content FROM chat_messages WHERE thread_id IS NULL AND recording_id IS ?1 \
                 AND role = 'user' ORDER BY created_at, rowid LIMIT 1), MIN(created_at), MAX(created_at) \
                 FROM chat_messages WHERE thread_id IS NULL AND recording_id IS ?1",
                [&rid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let id = uuid::Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO chat_threads (id, recording_id, title, created_at, updated_at) VALUES (?1,?2,?3,?4,?5)",
                params![id, rid, thread_title(first.as_deref().unwrap_or(""), &[]), created, updated],
            )?;
            tx.execute(
                "UPDATE chat_messages SET thread_id = ?1 WHERE thread_id IS NULL AND recording_id IS ?2",
                params![id, rid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// After a crash/quit mid-job, put queued/transcribing recordings back to a resting state.
    pub fn reset_interrupted(&self) -> Result<()> {
        self.conn.execute(
            "UPDATE recordings SET status = CASE WHEN EXISTS(SELECT 1 FROM segments s WHERE s.recording_id = recordings.id) \
             THEN 'ready' ELSE 'new' END WHERE status IN ('queued', 'transcribing')",
            [],
        )?;
        Ok(())
    }

    // ---- recordings

    pub fn insert_recording(&self, r: &Recording) -> Result<()> {
        self.conn.execute(
            "INSERT INTO recordings (id, title, source_path, audio_path, playback_wav_path, duration_sec, \
             created_at, updated_at, status, model_id, error) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                r.id,
                r.title,
                r.source_path,
                r.audio_path,
                r.playback_wav_path,
                r.duration_sec,
                r.created_at,
                r.updated_at,
                r.status.as_str(),
                r.model_id,
                r.error
            ],
        )?;
        Ok(())
    }

    // ---- Moodle sources

    /// Remember that `recording_id` was imported from Moodle item `item_id` of `site` (the
    /// site's root address). Importing the same item again points it at the new recording.
    pub fn link_moodle_item(
        &self,
        site: &str,
        item_id: &str,
        recording_id: &str,
        course_id: i64,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO moodle_items (site, item_id, recording_id, course_id, created_at) VALUES (?1,?2,?3,?4,?5) \
             ON CONFLICT(site, item_id) DO UPDATE SET recording_id = excluded.recording_id, \
             course_id = excluded.course_id, created_at = excluded.created_at",
            params![site, item_id, recording_id, course_id, now_iso()],
        )?;
        Ok(())
    }

    /// Item id → recording id for everything imported from `site` that is still in the library.
    pub fn moodle_items(&self, site: &str) -> Result<std::collections::HashMap<String, String>> {
        let mut st = self
            .conn
            .prepare("SELECT item_id, recording_id FROM moodle_items WHERE site = ?1")?;
        let rows = st.query_map([site], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn list_recordings(&self) -> Result<Vec<Recording>> {
        let mut st = self
            .conn
            .prepare(&format!("{RECORDING_SELECT} ORDER BY r.created_at DESC"))?;
        let rows = st.query_map([], recording_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_recording(&self, id: &str) -> Result<Option<Recording>> {
        Ok(self
            .conn
            .query_row(
                &format!("{RECORDING_SELECT} WHERE r.id = ?1"),
                [id],
                recording_from_row,
            )
            .optional()?)
    }

    pub fn recording(&self, id: &str) -> Result<Recording> {
        self.get_recording(id)?
            .ok_or_else(|| anyhow::anyhow!("recording {id} not found"))
    }

    pub fn set_status(&self, id: &str, status: RecordingStatus, error: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE recordings SET status = ?2, error = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, status.as_str(), error, now_iso()],
        )?;
        Ok(())
    }

    /// Title chosen by the user (AI analysis won't replace it).
    pub fn set_title(&self, id: &str, title: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE recordings SET title = ?2, title_custom = 1, updated_at = ?3 WHERE id = ?1",
            params![id, title, now_iso()],
        )?;
        Ok(())
    }

    /// Replace the title with an AI suggestion unless the user named the recording.
    pub fn set_suggested_title(&self, id: &str, title: &str) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE recordings SET title = ?2, updated_at = ?3 WHERE id = ?1 AND title_custom = 0",
            params![id, title, now_iso()],
        )?;
        Ok(n > 0)
    }

    pub fn set_duration(&self, id: &str, secs: f64) -> Result<()> {
        self.conn.execute(
            "UPDATE recordings SET duration_sec = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, secs, now_iso()],
        )?;
        Ok(())
    }

    pub fn set_playback_wav(&self, id: &str, path: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE recordings SET playback_wav_path = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, path, now_iso()],
        )?;
        Ok(())
    }

    /// Point a recording at its original file in a new place. When the recording plays
    /// straight from that file (not copied into the library), playback follows it.
    /// Point a recording at its moved original. The file played changes with it when it was
    /// the original, or when `replace_audio` (the library copy is gone too).
    pub fn relink_source(&self, id: &str, path: &str, replace_audio: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE recordings SET audio_path = CASE WHEN audio_path = source_path OR ?4 THEN ?2 ELSE audio_path END, \
             source_path = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, path, now_iso(), replace_audio],
        )?;
        Ok(())
    }

    pub fn delete_recording(&self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM recordings WHERE id = ?1", [id])?;
        Ok(())
    }

    // ---- segments

    /// Store a new transcript made by `model_id` in `language` (ISO 639-1, if known).
    pub fn replace_segments(
        &mut self,
        id: &str,
        model_id: &str,
        language: Option<&str>,
        segs: &[Segment],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM segments WHERE recording_id = ?1", [id])?;
        tx.execute("DELETE FROM embeddings WHERE recording_id = ?1", [id])?;
        tx.execute(
            "DELETE FROM transcript_digests WHERE recording_id = ?1",
            [id],
        )?;
        // A new transcript renumbers segments, so the old analysis (chapters/tags point at
        // segment ids) no longer fits; docs and chat history are kept.
        tx.execute("DELETE FROM analyses WHERE recording_id = ?1", [id])?;
        tx.execute("DELETE FROM analysis_tags WHERE recording_id = ?1", [id])?;
        tx.execute(
            "UPDATE recordings SET tags_json = '[]', blurb = NULL WHERE id = ?1",
            [id],
        )?;
        {
            let mut st = tx.prepare(
                "INSERT INTO segments (recording_id, idx, start, end, text, norm, words) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            )?;
            for s in segs {
                st.execute(params![
                    id,
                    s.id,
                    s.start,
                    s.end,
                    s.text,
                    normalize_for_search(&s.text),
                    serde_json::to_string(&s.words)?
                ])?;
            }
        }
        tx.execute(
            "UPDATE recordings SET model_id = ?2, language = ?4, status = 'ready', error = NULL, updated_at = ?3 WHERE id = ?1",
            params![id, model_id, now_iso(), language],
        )?;
        tx.commit()?;
        // detected speakers are anchored in time, so they carry over to the new segments
        crate::speakers::refresh(self, id)
    }

    pub fn segments(&self, id: &str) -> Result<Vec<Segment>> {
        let mut st = self.conn.prepare(
            "SELECT idx, start, end, text, words, original_text, speaker FROM segments WHERE recording_id = ?1 ORDER BY idx",
        )?;
        let rows = st.query_map([id], |r| {
            let words: String = r.get(4)?;
            Ok(Segment {
                id: r.get::<_, i64>(0)? as u32,
                start: r.get(1)?,
                end: r.get(2)?,
                text: r.get(3)?,
                words: serde_json::from_str::<Vec<Word>>(&words).unwrap_or_default(),
                original_text: r.get(5)?,
                speaker: r.get::<_, Option<i64>>(6)?.map(|v| v as u32),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn segments_with_ids(&self, id: &str, ids: &[u32]) -> Result<Vec<Segment>> {
        Ok(self
            .segments(id)?
            .into_iter()
            .filter(|s| ids.contains(&s.id))
            .collect())
    }

    pub fn update_segment_text(&self, id: &str, seg: u32, text: &str) -> Result<Segment> {
        // Edited text invalidates word timings; keep the segment's overall span. The AI-fix
        // original is kept, unless the edit restores it.
        self.conn.execute(
            "UPDATE segments SET text = ?3, norm = ?4, words = '[]', \
             original_text = NULLIF(original_text, ?3) WHERE recording_id = ?1 AND idx = ?2",
            params![id, seg, text, normalize_for_search(text)],
        )?;
        self.conn.execute(
            "DELETE FROM embeddings WHERE recording_id = ?1 AND start_seg <= ?2 AND end_seg >= ?2",
            params![id, seg],
        )?;
        self.conn
            .execute(DELETE_SEGMENT_DIGESTS, params![id, seg])?;
        self.segments(id)?
            .into_iter()
            .find(|s| s.id == seg)
            .ok_or_else(|| anyhow::anyhow!("segment not found"))
    }

    /// Apply AI corrections as `(segment, text it was corrected from, corrected text)`. A
    /// segment whose text changed in the meantime (edited by the user) is skipped. The
    /// recognizer's text is kept in `original_text`, and word timings stay so the karaoke
    /// highlight still finds the unchanged words. Returns the segments that changed.
    ///
    /// A fix touches much of a transcript, so the recording's semantic index is dropped as
    /// a whole (like after re-transcribing) rather than left with holes; the UI then offers
    /// to build it again.
    pub fn apply_fixes(
        &mut self,
        id: &str,
        fixes: &[(u32, String, String)],
    ) -> Result<Vec<Segment>> {
        let tx = self.conn.transaction()?;
        let mut changed = Vec::new();
        for (seg, old, new) in fixes {
            if old == new {
                continue;
            }
            let n = tx.execute(
                "UPDATE segments SET original_text = NULLIF(COALESCE(original_text, text), ?4), \
                 text = ?4, norm = ?5 WHERE recording_id = ?1 AND idx = ?2 AND text = ?3",
                params![id, seg, old, new, normalize_for_search(new)],
            )?;
            if n > 0 {
                tx.execute(DELETE_SEGMENT_DIGESTS, params![id, seg])?;
                changed.push(*seg);
            }
        }
        if !changed.is_empty() {
            tx.execute("DELETE FROM embeddings WHERE recording_id = ?1", [id])?;
        }
        tx.commit()?;
        if changed.is_empty() {
            return Ok(vec![]);
        }
        self.segments_with_ids(id, &changed)
    }

    /// Put back the recognizer's text for AI-fixed segments (`only` = these ids, else all).
    /// Drops the semantic index like [`Db::apply_fixes`]. Returns the segments that changed.
    pub fn revert_fixes(&mut self, id: &str, only: Option<&[u32]>) -> Result<Vec<Segment>> {
        let fixed: Vec<(u32, String)> = {
            let mut st = self.conn.prepare(
                "SELECT idx, original_text FROM segments WHERE recording_id = ?1 AND original_text IS NOT NULL",
            )?;
            let rows = st.query_map([id], |r| Ok((r.get::<_, i64>(0)? as u32, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .filter(|(seg, _)| only.is_none_or(|ids| ids.contains(seg)))
                .collect()
        };
        if fixed.is_empty() {
            return Ok(vec![]);
        }
        let tx = self.conn.transaction()?;
        for (seg, original) in &fixed {
            tx.execute(
                "UPDATE segments SET text = ?3, norm = ?4, original_text = NULL WHERE recording_id = ?1 AND idx = ?2",
                params![id, seg, original, normalize_for_search(original)],
            )?;
            tx.execute(DELETE_SEGMENT_DIGESTS, params![id, seg])?;
        }
        tx.execute("DELETE FROM embeddings WHERE recording_id = ?1", [id])?;
        tx.commit()?;
        let ids: Vec<u32> = fixed.iter().map(|(seg, _)| *seg).collect();
        self.segments_with_ids(id, &ids)
    }

    // ---- analysis

    pub fn save_analysis(&mut self, id: &str, a: &Analysis) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO analyses (recording_id, json, created_at) VALUES (?1, ?2, ?3)",
            params![id, serde_json::to_string(a)?, a.created_at],
        )?;
        tx.execute("DELETE FROM analysis_tags WHERE recording_id = ?1", [id])?;
        for t in &a.tags {
            tx.execute(
                "INSERT INTO analysis_tags (recording_id, tag, norm, segments) VALUES (?1,?2,?3,?4)",
                params![id, t.name, normalize_for_search(&t.name), serde_json::to_string(&t.segments)?],
            )?;
        }
        let mut tags: Vec<&crate::types::Tag> = a.tags.iter().collect();
        tags.sort_by_key(|t| std::cmp::Reverse(t.segments.len()));
        let top: Vec<&str> = tags.iter().take(6).map(|t| t.name.as_str()).collect();
        let blurb = a
            .summary
            .split("\n\n")
            .map(|p| p.trim().trim_start_matches(['#', '-', '*', ' ']))
            .find(|p| !p.is_empty())
            .map(|p| {
                let mut s: String = p.chars().take(240).collect();
                if p.chars().count() > 240 {
                    s.push('…');
                }
                s
            });
        tx.execute(
            "UPDATE recordings SET tags_json = ?2, blurb = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, serde_json::to_string(&top)?, blurb, now_iso()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn analysis(&self, id: &str) -> Result<Option<Analysis>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT json FROM analyses WHERE recording_id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
    }

    /// (recording_id, title, tag, segment ids) for every tag in the library.
    pub fn all_tags(&self) -> Result<Vec<TagRow>> {
        let mut st = self.conn.prepare(
            "SELECT t.recording_id, r.title, t.tag, t.segments FROM analysis_tags t \
             JOIN recordings r ON r.id = t.recording_id ORDER BY r.created_at DESC",
        )?;
        let rows = st.query_map([], |r| {
            let segs: String = r.get(3)?;
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                serde_json::from_str(&segs).unwrap_or_default(),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- chat threads

    fn thread_from_row(r: &Row) -> rusqlite::Result<ChatThread> {
        Ok(ChatThread {
            id: r.get("id")?,
            recording_id: r.get("recording_id")?,
            title: r.get("title")?,
            created_at: r.get("created_at")?,
            updated_at: r.get("updated_at")?,
            message_count: r.get::<_, i64>("message_count")? as u32,
            summary: r.get("summary")?,
            compacted_count: r.get::<_, i64>("compacted_count")? as u32,
        })
    }

    const THREAD_SELECT: &'static str = "SELECT t.*, \
        (SELECT COUNT(*) FROM chat_messages m WHERE m.thread_id = t.id) AS message_count \
        FROM chat_threads t";

    pub fn create_thread(&self, recording_id: Option<&str>, title: &str) -> Result<ChatThread> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_iso();
        self.conn.execute(
            "INSERT INTO chat_threads (id, recording_id, title, created_at, updated_at) VALUES (?1,?2,?3,?4,?4)",
            params![id, recording_id, title, now],
        )?;
        self.thread(&id)
    }

    pub fn thread(&self, id: &str) -> Result<ChatThread> {
        self.conn
            .query_row(
                &format!("{} WHERE t.id = ?1", Self::THREAD_SELECT),
                [id],
                Self::thread_from_row,
            )
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("this conversation no longer exists"))
    }

    /// Threads of one recording (or the library when `None`), most recently active first.
    pub fn threads(&self, recording_id: Option<&str>) -> Result<Vec<ChatThread>> {
        let mut st = self.conn.prepare(&format!(
            "{} WHERE t.recording_id IS ?1 ORDER BY t.updated_at DESC, t.rowid DESC",
            Self::THREAD_SELECT
        ))?;
        let rows = st.query_map([recording_id], Self::thread_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn rename_thread(&self, id: &str, title: &str) -> Result<ChatThread> {
        let title = title.trim();
        if title.is_empty() {
            anyhow::bail!("a conversation needs a name");
        }
        let title: String = title.chars().take(120).collect();
        self.conn.execute(
            "UPDATE chat_threads SET title = ?2 WHERE id = ?1",
            params![id, title],
        )?;
        self.thread(id)
    }

    /// Deletes a thread with its messages; returns the attachment files to remove.
    pub fn delete_thread(&self, id: &str) -> Result<Vec<String>> {
        let paths = self.thread_attachment_paths("m.thread_id = ?1", id)?;
        self.conn
            .execute("DELETE FROM chat_threads WHERE id = ?1", [id])?;
        Ok(paths)
    }

    /// Attachment files of every conversation about a recording (to delete with it).
    pub fn recording_attachment_paths(&self, recording_id: &str) -> Result<Vec<String>> {
        self.thread_attachment_paths("m.recording_id = ?1", recording_id)
    }

    fn thread_attachment_paths(&self, cond: &str, arg: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT a.path FROM chat_attachments a JOIN chat_messages m ON m.id = a.message_id WHERE {cond}"
        ))?;
        let v = st
            .query_map([arg], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    pub fn set_thread_summary(&self, id: &str, summary: &str, compacted_count: u32) -> Result<()> {
        self.conn.execute(
            "UPDATE chat_threads SET summary = ?2, compacted_count = ?3 WHERE id = ?1",
            params![id, summary, compacted_count],
        )?;
        Ok(())
    }

    /// Store a message (linking its attachments) and mark the thread as active.
    pub fn add_chat(&self, m: &ChatMessage) -> Result<()> {
        self.conn.execute(
            "INSERT INTO chat_messages (id, recording_id, role, content, created_at, model, thread_id, context_note) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                m.id,
                m.recording_id,
                m.role,
                m.content,
                m.created_at,
                m.model,
                m.thread_id,
                m.context_note
            ],
        )?;
        for a in &m.attachments {
            self.conn.execute(
                "UPDATE chat_attachments SET message_id = ?2 WHERE id = ?1",
                params![a.id, m.id],
            )?;
        }
        self.conn.execute(
            "UPDATE chat_threads SET updated_at = ?2 WHERE id = ?1",
            params![m.thread_id, now_iso()],
        )?;
        Ok(())
    }

    /// Messages of a thread in order, with their attachments.
    pub fn thread_messages(&self, thread_id: &str) -> Result<Vec<ChatMessage>> {
        let mut atts: std::collections::HashMap<String, Vec<ChatAttachment>> =
            std::collections::HashMap::new();
        {
            let mut st = self.conn.prepare(
                "SELECT a.*, a.message_id AS mid FROM chat_attachments a JOIN chat_messages m ON m.id = a.message_id \
                 WHERE m.thread_id = ?1 ORDER BY a.created_at, a.rowid",
            )?;
            let rows = st.query_map([thread_id], |r| {
                Ok((r.get::<_, String>("mid")?, Self::attachment_from_row(r)?))
            })?;
            for row in rows {
                let (mid, a) = row?;
                atts.entry(mid).or_default().push(a);
            }
        }
        let mut st = self.conn.prepare(
            "SELECT id, recording_id, role, content, created_at, model, thread_id, context_note \
             FROM chat_messages WHERE thread_id = ?1 ORDER BY created_at, rowid",
        )?;
        let rows = st.query_map([thread_id], |r| {
            Ok(ChatMessage {
                id: r.get(0)?,
                recording_id: r.get(1)?,
                role: r.get(2)?,
                content: r.get(3)?,
                created_at: r.get(4)?,
                model: r.get(5)?,
                thread_id: r.get(6)?,
                context_note: r.get(7)?,
                attachments: vec![],
            })
        })?;
        let mut out: Vec<ChatMessage> = rows.collect::<rusqlite::Result<_>>()?;
        for m in &mut out {
            if let Some(a) = atts.remove(&m.id) {
                m.attachments = a;
            }
        }
        Ok(out)
    }

    /// Deletes every thread of a recording (or of the library); returns attachment files.
    pub fn clear_chat(&self, recording_id: Option<&str>) -> Result<Vec<String>> {
        let mut paths = Vec::new();
        for t in self.threads(recording_id)? {
            paths.extend(self.delete_thread(&t.id)?);
        }
        Ok(paths)
    }

    // ---- chat attachments

    fn attachment_from_row(r: &Row) -> rusqlite::Result<ChatAttachment> {
        Ok(ChatAttachment {
            id: r.get("id")?,
            kind: r.get("kind")?,
            name: r.get("name")?,
            mime: r.get("mime")?,
            size_bytes: r.get::<_, i64>("size_bytes")? as u64,
            duration_sec: r.get("duration_sec")?,
            path: r.get("path")?,
            text: r.get("text")?,
            text_model: r.get("text_model")?,
        })
    }

    /// Register an uploaded attachment; it stays pending until a message links it.
    pub fn add_attachment(&self, a: &ChatAttachment) -> Result<()> {
        self.conn.execute(
            "INSERT INTO chat_attachments (id, message_id, kind, name, mime, path, size_bytes, duration_sec, text, \
             text_model, created_at) VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                a.id,
                a.kind,
                a.name,
                a.mime,
                a.path,
                a.size_bytes as i64,
                a.duration_sec,
                a.text,
                a.text_model,
                now_iso()
            ],
        )?;
        Ok(())
    }

    /// A pending attachment (not yet sent with a message).
    pub fn pending_attachment(&self, id: &str) -> Result<ChatAttachment> {
        self.conn
            .query_row(
                "SELECT * FROM chat_attachments WHERE id = ?1 AND message_id IS NULL",
                [id],
                Self::attachment_from_row,
            )
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("the attachment is gone; attach the file again"))
    }

    pub fn set_attachment_text(&self, id: &str, text: &str, model: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE chat_attachments SET text = ?2, text_model = ?3 WHERE id = ?1",
            params![id, text, model],
        )?;
        Ok(())
    }

    /// Removes a pending attachment; returns its file path.
    pub fn discard_attachment(&self, id: &str) -> Result<Option<String>> {
        let path: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM chat_attachments WHERE id = ?1 AND message_id IS NULL",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        self.conn.execute(
            "DELETE FROM chat_attachments WHERE id = ?1 AND message_id IS NULL",
            [id],
        )?;
        Ok(path)
    }

    /// Forget attachments never sent (pending ones don't survive a restart) and return the
    /// files that are still referenced.
    pub fn prune_attachments(&self) -> Result<std::collections::HashSet<String>> {
        self.conn
            .execute("DELETE FROM chat_attachments WHERE message_id IS NULL", [])?;
        let mut st = self.conn.prepare("SELECT path FROM chat_attachments")?;
        let v = st
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    // ---- condensed transcript digests

    /// Cached digest of a transcript stretch, if it was made from the same input.
    pub fn digest(
        &self,
        recording_id: &str,
        level: u32,
        start_seg: u32,
        end_seg: u32,
        fingerprint: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT text FROM transcript_digests WHERE recording_id = ?1 AND level = ?2 AND start_seg = ?3 \
                 AND end_seg = ?4 AND fingerprint = ?5",
                params![recording_id, level, start_seg, end_seg, fingerprint],
                |r| r.get(0),
            )
            .optional()?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_digest(
        &self,
        recording_id: &str,
        level: u32,
        start_seg: u32,
        end_seg: u32,
        fingerprint: &str,
        text: &str,
        model: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO transcript_digests (recording_id, level, start_seg, end_seg, fingerprint, text, \
             model, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![recording_id, level, start_seg, end_seg, fingerprint, text, model, now_iso()],
        )?;
        Ok(())
    }

    // ---- docs

    pub fn save_doc(&self, d: &Doc) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO docs (id, recording_id, title, prompt, html, model, created_at, updated_at, \
             speakers) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                d.id,
                d.recording_id,
                d.title,
                d.prompt,
                d.html,
                d.model,
                d.created_at,
                d.updated_at,
                serde_json::to_string(&d.speakers)?
            ],
        )?;
        Ok(())
    }

    fn doc_from_row(r: &Row) -> rusqlite::Result<Doc> {
        Ok(Doc {
            id: r.get(0)?,
            recording_id: r.get(1)?,
            title: r.get(2)?,
            prompt: r.get(3)?,
            html: r.get(4)?,
            model: r.get(5)?,
            created_at: r.get(6)?,
            updated_at: r.get(7)?,
            speakers: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
        })
    }

    pub fn docs(&self, recording_id: &str) -> Result<Vec<Doc>> {
        let mut st = self.conn.prepare(
            "SELECT id, recording_id, title, prompt, html, model, created_at, updated_at, speakers FROM docs \
             WHERE recording_id = ?1 ORDER BY created_at DESC",
        )?;
        let rows = st.query_map([recording_id], Self::doc_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn doc(&self, id: &str) -> Result<Doc> {
        Ok(self.conn.query_row(
            "SELECT id, recording_id, title, prompt, html, model, created_at, updated_at, speakers FROM docs WHERE id = ?1",
            [id],
            Self::doc_from_row,
        )?)
    }

    pub fn delete_doc(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM docs WHERE id = ?1", [id])?;
        Ok(())
    }

    // ---- notes

    fn note_from_row(r: &Row) -> rusqlite::Result<Note> {
        Ok(Note {
            id: r.get("id")?,
            recording_id: r.get("recording_id")?,
            start: r.get("start")?,
            end: r.get("end")?,
            body: r.get("body")?,
            color: r.get("color")?,
            created_at: r.get("created_at")?,
            updated_at: r.get("updated_at")?,
        })
    }

    fn clean_note(start: f64, end: f64, color: Option<&str>) -> Result<(f64, f64, Option<String>)> {
        if !start.is_finite() || !end.is_finite() || start < 0.0 {
            anyhow::bail!("invalid note time range");
        }
        let (a, b) = if end < start {
            (end, start)
        } else {
            (start, end)
        };
        let color = color.filter(|c| NOTE_COLORS.contains(c)).map(String::from);
        Ok((a, b, color))
    }

    pub fn add_note(
        &self,
        recording_id: &str,
        start: f64,
        end: f64,
        body: &str,
        color: Option<&str>,
    ) -> Result<Note> {
        let (start, end, color) = Self::clean_note(start, end, color)?;
        let now = now_iso();
        let note = Note {
            id: uuid::Uuid::new_v4().to_string(),
            recording_id: recording_id.to_string(),
            start,
            end,
            body: body.trim().to_string(),
            color,
            created_at: now.clone(),
            updated_at: now,
        };
        self.conn.execute(
            "INSERT INTO notes (id, recording_id, start, end, body, norm, color, created_at, updated_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                note.id,
                note.recording_id,
                note.start,
                note.end,
                note.body,
                normalize_for_search(&note.body),
                note.color,
                note.created_at,
                note.updated_at
            ],
        )?;
        Ok(note)
    }

    pub fn update_note(
        &self,
        id: &str,
        start: f64,
        end: f64,
        body: &str,
        color: Option<&str>,
    ) -> Result<Note> {
        let (start, end, color) = Self::clean_note(start, end, color)?;
        let n = self.conn.execute(
            "UPDATE notes SET start = ?2, end = ?3, body = ?4, norm = ?5, color = ?6, updated_at = ?7 WHERE id = ?1",
            params![id, start, end, body.trim(), normalize_for_search(body), color, now_iso()],
        )?;
        if n == 0 {
            anyhow::bail!("note not found");
        }
        Ok(self.conn.query_row(
            "SELECT * FROM notes WHERE id = ?1",
            [id],
            Self::note_from_row,
        )?)
    }

    /// Replace only a note's text; its time and color stay as they are now.
    pub fn update_note_body(&self, id: &str, body: &str) -> Result<Note> {
        let n = self.conn.execute(
            "UPDATE notes SET body = ?2, norm = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, body.trim(), normalize_for_search(body), now_iso()],
        )?;
        if n == 0 {
            anyhow::bail!("note not found");
        }
        Ok(self.conn.query_row(
            "SELECT * FROM notes WHERE id = ?1",
            [id],
            Self::note_from_row,
        )?)
    }

    pub fn delete_note(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM notes WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn notes(&self, recording_id: &str) -> Result<Vec<Note>> {
        let mut st = self
            .conn
            .prepare("SELECT * FROM notes WHERE recording_id = ?1 ORDER BY start, created_at")?;
        let rows = st.query_map([recording_id], Self::note_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn all_notes(&self) -> Result<Vec<NoteWithRecording>> {
        let mut st = self.conn.prepare(
            "SELECT n.*, r.title AS recording_title FROM notes n JOIN recordings r ON r.id = n.recording_id \
             ORDER BY r.created_at DESC, n.start, n.created_at",
        )?;
        let rows = st.query_map([], |r| {
            Ok(NoteWithRecording {
                note: Self::note_from_row(r)?,
                recording_title: r.get("recording_title")?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes whose normalized body contains every term (already normalized, LIKE-escaped).
    pub fn search_notes(
        &self,
        like_terms: &[String],
        recording_id: Option<&str>,
    ) -> Result<Vec<NoteWithRecording>> {
        let mut sql = String::from(
            "SELECT n.*, r.title AS recording_title FROM notes n JOIN recordings r ON r.id = n.recording_id WHERE 1=1",
        );
        let mut args: Vec<String> = Vec::new();
        for t in like_terms {
            args.push(t.clone());
            sql.push_str(&format!(" AND n.norm LIKE ?{} ESCAPE '\\'", args.len()));
        }
        if let Some(id) = recording_id {
            args.push(id.to_string());
            sql.push_str(&format!(" AND n.recording_id = ?{}", args.len()));
        }
        sql.push_str(" ORDER BY r.created_at DESC, n.start LIMIT 200");
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok(NoteWithRecording {
                note: Self::note_from_row(r)?,
                recording_title: r.get("recording_title")?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- tasks

    fn task_from_row(r: &Row) -> rusqlite::Result<Task> {
        Ok(Task {
            id: r.get("id")?,
            recording_id: r.get("recording_id")?,
            recording_title: r.get("title_now")?,
            start: r.get("start")?,
            title: r.get("title")?,
            details: r.get("details")?,
            category: r.get("category")?,
            priority: r.get("priority")?,
            due: r.get("due")?,
            due_text: r.get("due_text")?,
            owner: r.get("owner")?,
            source_text: r.get("source_text")?,
            done: r.get::<_, i64>("done")? != 0,
            done_at: r.get("done_at")?,
            created_at: r.get("created_at")?,
            updated_at: r.get("updated_at")?,
        })
    }

    const TASK_SELECT: &'static str =
        "SELECT t.*, COALESCE(r.title, t.recording_title) AS title_now \
        FROM tasks t LEFT JOIN recordings r ON r.id = t.recording_id";

    pub fn task(&self, id: &str) -> Result<Task> {
        self.conn
            .query_row(
                &format!("{} WHERE t.id = ?1", Self::TASK_SELECT),
                [id],
                Self::task_from_row,
            )
            .optional()?
            .context("task not found")
    }

    /// Every task: open ones first, then by deadline (none last), priority and age.
    pub fn tasks(&self) -> Result<Vec<Task>> {
        let mut st = self.conn.prepare(&format!(
            "{} ORDER BY t.done, t.due IS NULL, t.due, \
             CASE t.priority WHEN 'high' THEN 0 WHEN 'medium' THEN 1 ELSE 2 END, t.created_at",
            Self::TASK_SELECT
        ))?;
        let rows = st.query_map([], Self::task_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn open_task_count(&self) -> Result<usize> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM tasks WHERE done = 0", [], |r| {
                r.get(0)
            })?;
        Ok(n as usize)
    }

    /// Validated fields: a title, known category and priority, a real date or none.
    fn clean_task(f: &TaskFields) -> Result<TaskFields> {
        let title = f.title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() {
            anyhow::bail!("a task needs a title");
        }
        Ok(TaskFields {
            title,
            details: f.details.trim().to_string(),
            category: task_fields::category(&f.category),
            priority: task_fields::priority(&f.priority),
            due: f.due.as_deref().and_then(task_fields::due_date),
            owner: task_fields::short_text(f.owner.as_deref()),
        })
    }

    fn insert_task(conn: &Connection, t: &Task) -> Result<()> {
        conn.execute(
            "INSERT INTO tasks (id, recording_id, recording_title, start, title, details, category, priority, \
             due, due_text, owner, source_text, done, done_at, created_at, updated_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            params![
                t.id,
                t.recording_id,
                t.recording_title,
                t.start,
                t.title,
                t.details,
                t.category,
                t.priority,
                t.due,
                t.due_text,
                t.owner,
                t.source_text,
                t.done as i64,
                t.done_at,
                t.created_at,
                t.updated_at
            ],
        )?;
        Ok(())
    }

    /// A task the user wrote, optionally tied to a moment of a recording.
    pub fn add_task(
        &self,
        fields: &TaskFields,
        recording_id: Option<&str>,
        start: Option<f64>,
    ) -> Result<Task> {
        let f = Self::clean_task(fields)?;
        let recording_title = match recording_id {
            Some(id) => Some(self.recording(id)?.title),
            None => None,
        };
        let now = now_iso();
        let t = Task {
            id: uuid::Uuid::new_v4().to_string(),
            recording_id: recording_id.map(String::from),
            recording_title,
            start: start.filter(|s| s.is_finite() && *s >= 0.0),
            title: f.title,
            details: f.details,
            category: f.category,
            priority: f.priority,
            due: f.due,
            due_text: None,
            owner: f.owner,
            source_text: None,
            done: false,
            done_at: None,
            created_at: now.clone(),
            updated_at: now,
        };
        Self::insert_task(&self.conn, &t)?;
        Ok(t)
    }

    /// Put action items of a recording on the task list, skipping ones it already has (same
    /// wording, case and spacing ignored). Returns the tasks added.
    pub fn add_action_items(
        &mut self,
        recording_id: &str,
        items: &[ActionItem],
    ) -> Result<Vec<Task>> {
        let title = self.recording(recording_id)?.title;
        let mut have: std::collections::HashSet<String> = {
            let mut st = self.conn.prepare(
                "SELECT COALESCE(source_text, title) FROM tasks WHERE recording_id = ?1",
            )?;
            let v = st
                .query_map([recording_id], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            v.iter().map(|s| item_key(s)).collect()
        };
        let tx = self.conn.transaction()?;
        let mut added = Vec::new();
        for item in items {
            if item.text.trim().is_empty() || !have.insert(item_key(&item.text)) {
                continue;
            }
            let now = now_iso();
            let t = Task {
                id: uuid::Uuid::new_v4().to_string(),
                recording_id: Some(recording_id.to_string()),
                recording_title: Some(title.clone()),
                start: item.start,
                title: item.text.trim().to_string(),
                details: item.details.clone(),
                category: task_fields::category(&item.category),
                priority: task_fields::priority(&item.priority),
                due: item.due.as_deref().and_then(task_fields::due_date),
                due_text: item.due_text.clone(),
                owner: item.owner.clone(),
                source_text: Some(item.text.clone()),
                done: false,
                done_at: None,
                created_at: now.clone(),
                updated_at: now,
            };
            Self::insert_task(&tx, &t)?;
            added.push(t);
        }
        tx.commit()?;
        Ok(added)
    }

    /// Save the user's edits. A changed deadline drops the wording it was said in.
    pub fn update_task(&self, id: &str, fields: &TaskFields) -> Result<Task> {
        let f = Self::clean_task(fields)?;
        let old = self.task(id)?;
        let due_text = if old.due == f.due { old.due_text } else { None };
        self.conn.execute(
            "UPDATE tasks SET title = ?2, details = ?3, category = ?4, priority = ?5, due = ?6, due_text = ?7, \
             owner = ?8, updated_at = ?9 WHERE id = ?1",
            params![id, f.title, f.details, f.category, f.priority, f.due, due_text, f.owner, now_iso()],
        )?;
        self.task(id)
    }

    pub fn set_task_done(&self, id: &str, done: bool) -> Result<Task> {
        let now = now_iso();
        let n = self.conn.execute(
            "UPDATE tasks SET done = ?2, done_at = CASE WHEN ?2 THEN ?3 ELSE NULL END, updated_at = ?3 WHERE id = ?1",
            params![id, done, now],
        )?;
        if n == 0 {
            anyhow::bail!("task not found");
        }
        self.task(id)
    }

    pub fn delete_task(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM tasks WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Put a deleted task back as it was (Undo): the same id, the deadline as it was said
    /// and the action item it came from, so the recording still knows it's added. Its
    /// recording link is kept only while that recording exists.
    pub fn restore_task(&self, t: &Task) -> Result<Task> {
        let f = Self::clean_task(&TaskFields {
            title: t.title.clone(),
            details: t.details.clone(),
            category: t.category.clone(),
            priority: t.priority.clone(),
            due: t.due.clone(),
            owner: t.owner.clone(),
        })?;
        let recording_id = t
            .recording_id
            .as_deref()
            .filter(|id| self.recording(id).is_ok())
            .map(String::from);
        let restored = Task {
            recording_id,
            title: f.title,
            details: f.details,
            category: f.category,
            priority: f.priority,
            due: f.due,
            owner: f.owner,
            ..t.clone()
        };
        Self::insert_task(&self.conn, &restored)?;
        self.task(&restored.id)
    }

    // ---- embeddings

    pub fn replace_embeddings(
        &mut self,
        id: &str,
        model: &str,
        rows: &[EmbeddingRow],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM embeddings WHERE recording_id = ?1", [id])?;
        {
            let mut st = tx.prepare(
                "INSERT INTO embeddings (recording_id, chunk, start_seg, end_seg, model, vector) VALUES (?1,?2,?3,?4,?5,?6)",
            )?;
            for r in rows {
                let bytes: Vec<u8> = r.vector.iter().flat_map(|v| v.to_le_bytes()).collect();
                st.execute(params![id, r.chunk, r.start_seg, r.end_seg, model, bytes])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn has_embeddings(&self, id: &str, model: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM embeddings WHERE recording_id = ?1 AND model = ?2)",
            params![id, model],
            |r| r.get::<_, i64>(0),
        )? != 0)
    }

    pub fn embeddings(&self, model: &str, recording_id: Option<&str>) -> Result<Vec<EmbeddingRow>> {
        let mut st = self.conn.prepare(
            "SELECT recording_id, chunk, start_seg, end_seg, vector FROM embeddings \
             WHERE model = ?1 AND (?2 IS NULL OR recording_id = ?2)",
        )?;
        let rows = st.query_map(params![model, recording_id], |r| {
            let blob: Vec<u8> = r.get(4)?;
            Ok(EmbeddingRow {
                recording_id: r.get(0)?,
                chunk: r.get::<_, i64>(1)? as u32,
                start_seg: r.get::<_, i64>(2)? as u32,
                end_seg: r.get::<_, i64>(3)? as u32,
                vector: blob
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- speakers

    /// Embedded windows of a recording in time order.
    pub fn speaker_windows(&self, id: &str) -> Result<Vec<SpeakerWindow>> {
        let mut st = self.conn.prepare(
            "SELECT start, end, whole, vector, speaker FROM speaker_windows WHERE recording_id = ?1 \
             ORDER BY start, rowid",
        )?;
        let rows = st.query_map([id], |r| {
            let blob: Vec<u8> = r.get(3)?;
            Ok(SpeakerWindow {
                start: r.get(0)?,
                end: r.get(1)?,
                whole: r.get::<_, i64>(2)? != 0,
                vector: floats(&blob),
                speaker: r.get::<_, Option<i64>>(4)?.map(|v| v as u32),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The embedding model of a recording's stored windows.
    pub fn speaker_window_model(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT model FROM speaker_windows WHERE recording_id = ?1 LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Store a recording's windows (all of them, with their labels).
    pub fn replace_speaker_windows(
        &mut self,
        id: &str,
        model: &str,
        windows: &[SpeakerWindow],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM speaker_windows WHERE recording_id = ?1", [id])?;
        {
            let mut st = tx.prepare(
                "INSERT INTO speaker_windows (recording_id, start, end, whole, model, vector, speaker) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
            )?;
            for w in windows {
                st.execute(params![
                    id,
                    w.start,
                    w.end,
                    w.whole as i64,
                    model,
                    blob(&w.vector),
                    w.speaker
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// New labels for the stored windows (same windows, same order as [`Db::speaker_windows`]).
    pub fn set_window_speakers(&mut self, id: &str, windows: &[SpeakerWindow]) -> Result<()> {
        let model = self
            .speaker_window_model(id)?
            .ok_or_else(|| anyhow::anyhow!("no speaker embeddings for this recording"))?;
        self.replace_speaker_windows(id, &model, windows)
    }

    /// Forget detected speakers of a recording (embeddings, manual changes and names).
    pub fn clear_speakers(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM speaker_windows WHERE recording_id = ?1", [id])?;
        tx.execute(
            "DELETE FROM speaker_overrides WHERE recording_id = ?1",
            [id],
        )?;
        tx.execute("DELETE FROM speakers WHERE recording_id = ?1", [id])?;
        tx.execute(
            "UPDATE segments SET speaker = NULL WHERE recording_id = ?1",
            [id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn speaker_overrides(&self, id: &str) -> Result<Vec<SpeakerOverride>> {
        let mut st = self.conn.prepare(
            "SELECT start, end, speaker FROM speaker_overrides WHERE recording_id = ?1 ORDER BY rowid",
        )?;
        let rows = st.query_map([id], |r| {
            Ok(SpeakerOverride {
                start: r.get(0)?,
                end: r.get(1)?,
                speaker: r.get::<_, i64>(2)? as u32,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A manual assignment; replaces earlier ones of (mostly) the same stretch.
    pub fn add_speaker_override(&self, id: &str, o: &SpeakerOverride) -> Result<()> {
        self.conn.execute(
            "DELETE FROM speaker_overrides WHERE recording_id = ?1 \
             AND MIN(end, ?3) - MAX(start, ?2) >= 0.5 * MIN(end - start, ?3 - ?2)",
            params![id, o.start, o.end],
        )?;
        self.conn.execute(
            "INSERT INTO speaker_overrides (recording_id, start, end, speaker) VALUES (?1,?2,?3,?4)",
            params![id, o.start, o.end, o.speaker],
        )?;
        Ok(())
    }

    /// Speakers of a recording with their share of the transcript.
    pub fn speakers(&self, id: &str) -> Result<Vec<Speaker>> {
        let mut st = self.conn.prepare(
            "SELECT p.id, p.name, p.profile_id, p.auto_named, p.ai_named, p.name_reason, \
             (SELECT COALESCE(SUM(s.end - s.start), 0) FROM segments s WHERE s.recording_id = p.recording_id AND s.speaker = p.id), \
             (SELECT COUNT(*) FROM segments s WHERE s.recording_id = p.recording_id AND s.speaker = p.id) \
             FROM speakers p WHERE p.recording_id = ?1 ORDER BY p.id",
        )?;
        let rows = st.query_map([id], |r| {
            Ok(Speaker {
                id: r.get::<_, i64>(0)? as u32,
                name: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                profile_id: r.get(2)?,
                auto_named: r.get::<_, i64>(3)? != 0,
                ai_named: r.get::<_, i64>(4)? != 0,
                name_reason: r.get(5)?,
                speech_sec: r.get(6)?,
                segment_count: r.get::<_, i64>(7)? as u32,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Speakers that were never named, or only named by the AI (saved voices and the AI
    /// analysis may name them).
    pub fn unnamed_speakers(&self, id: &str) -> Result<Vec<u32>> {
        let mut st = self.conn.prepare(
            "SELECT id FROM speakers WHERE recording_id = ?1 AND (name IS NULL OR ai_named = 1) ORDER BY id",
        )?;
        let v = st
            .query_map([id], |r| Ok(r.get::<_, i64>(0)? as u32))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    /// Remember each speaker's voice print, so a speaker that disappears (fewer speakers
    /// chosen) comes back with its name when the count goes up again.
    pub fn set_speaker_voices(&mut self, id: &str, voices: &[(u32, Vec<f32>)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for (s, v) in voices {
            tx.execute(
                "UPDATE speakers SET voice = ?3 WHERE recording_id = ?1 AND id = ?2",
                params![id, s, blob(v)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Voice prints of the named speakers that have no segments now.
    pub fn idle_named_voices(&self, id: &str) -> Result<Vec<(u32, Vec<f32>)>> {
        let mut st = self.conn.prepare(
            "SELECT p.id, p.voice FROM speakers p WHERE p.recording_id = ?1 AND p.voice IS NOT NULL \
             AND COALESCE(p.name, '') <> '' \
             AND NOT EXISTS(SELECT 1 FROM segments s WHERE s.recording_id = p.recording_id AND s.speaker = p.id)",
        )?;
        let rows = st.query_map([id], |r| {
            let b: Vec<u8> = r.get(1)?;
            Ok((r.get::<_, i64>(0)? as u32, floats(&b)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keep the speakers `keep` (new ones unnamed) and the named ones; drop the rest.
    pub fn sync_speakers(&mut self, id: &str, keep: &std::collections::HashSet<u32>) -> Result<()> {
        let tx = self.conn.transaction()?;
        let have: Vec<u32> = {
            let mut st = tx.prepare(
                "SELECT id FROM speakers WHERE recording_id = ?1 AND COALESCE(name, '') = ''",
            )?;
            let v = st
                .query_map([id], |r| Ok(r.get::<_, i64>(0)? as u32))?
                .collect::<rusqlite::Result<_>>()?;
            v
        };
        for s in &have {
            if !keep.contains(s) {
                tx.execute(
                    "DELETE FROM speakers WHERE recording_id = ?1 AND id = ?2",
                    params![id, s],
                )?;
            }
        }
        for s in keep {
            tx.execute(
                "INSERT OR IGNORE INTO speakers (recording_id, id) VALUES (?1, ?2)",
                params![id, s],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn add_speaker(&self, id: &str, speaker: u32) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO speakers (recording_id, id) VALUES (?1, ?2)",
            params![id, speaker],
        )?;
        Ok(())
    }

    /// An id no speaker, window or manual assignment of the recording uses.
    pub fn next_speaker_id(&self, id: &str) -> Result<u32> {
        let max: Option<i64> = self.conn.query_row(
            "SELECT MAX(m) FROM (SELECT MAX(id) AS m FROM speakers WHERE recording_id = ?1 \
             UNION ALL SELECT MAX(speaker) FROM speaker_windows WHERE recording_id = ?1 \
             UNION ALL SELECT MAX(speaker) FROM speaker_overrides WHERE recording_id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        Ok(max.map(|m| m as u32 + 1).unwrap_or(0))
    }

    /// Everything of speaker `from` becomes `into`; `from` goes away. `into` keeps its name,
    /// or takes `from`'s when it has none.
    pub fn relabel_speaker(&mut self, id: &str, from: u32, into: u32) -> Result<()> {
        let tx = self.conn.transaction()?;
        for table in ["speaker_windows", "speaker_overrides", "segments"] {
            tx.execute(
                &format!(
                    "UPDATE {table} SET speaker = ?3 WHERE recording_id = ?1 AND speaker = ?2"
                ),
                params![id, from, into],
            )?;
        }
        tx.execute(
            "UPDATE speakers SET name = f.name, profile_id = f.profile_id, auto_named = f.auto_named, \
             ai_named = f.ai_named, name_reason = f.name_reason \
             FROM (SELECT name, profile_id, auto_named, ai_named, name_reason FROM speakers WHERE recording_id = ?1 AND id = ?2) AS f \
             WHERE recording_id = ?1 AND id = ?3 AND COALESCE(speakers.name, '') = '' AND COALESCE(f.name, '') <> ''",
            params![id, from, into],
        )?;
        tx.execute(
            "DELETE FROM speakers WHERE recording_id = ?1 AND id = ?2",
            params![id, from],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Store the speaker of every segment.
    pub fn set_segment_speakers(
        &mut self,
        id: &str,
        segs: &[Segment],
        speakers: &[Option<u32>],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx
                .prepare("UPDATE segments SET speaker = ?3 WHERE recording_id = ?1 AND idx = ?2")?;
            for (s, sp) in segs.iter().zip(speakers) {
                if s.speaker != *sp {
                    st.execute(params![id, s.id, sp])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Name a speaker ("" = unnamed on purpose: saved voices won't name it either).
    pub fn name_speaker(
        &self,
        id: &str,
        speaker: u32,
        name: &str,
        profile_id: Option<&str>,
        auto: bool,
    ) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE speakers SET name = ?3, profile_id = ?4, auto_named = ?5, ai_named = 0, name_reason = NULL \
             WHERE recording_id = ?1 AND id = ?2",
            params![id, speaker, name, profile_id, auto as i64],
        )?;
        if n == 0 {
            anyhow::bail!("unknown speaker");
        }
        Ok(())
    }

    /// Replace the AI's speaker names with `names` (speaker, name, reason). Earlier AI names
    /// are dropped; names the user typed or a saved voice gave are never touched.
    pub fn set_ai_speaker_names(
        &mut self,
        id: &str,
        names: &[(u32, String, String)],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE speakers SET name = NULL, ai_named = 0, name_reason = NULL WHERE recording_id = ?1 AND ai_named = 1",
            [id],
        )?;
        for (speaker, name, reason) in names {
            tx.execute(
                "UPDATE speakers SET name = ?3, name_reason = ?4, ai_named = 1 \
                 WHERE recording_id = ?1 AND id = ?2 AND name IS NULL",
                params![id, speaker, name, (!reason.is_empty()).then_some(reason)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Recordings with detected speakers.
    pub fn recordings_with_speakers(&self) -> Result<Vec<String>> {
        let mut st = self
            .conn
            .prepare("SELECT DISTINCT recording_id FROM speakers")?;
        let v = st
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    }

    // ---- saved voices

    /// Save a speaker's voice under `name`, or add it to the saved voice of that name (and
    /// model). Returns the profile id.
    pub fn upsert_profile(
        &self,
        name: &str,
        model: &str,
        voice: &[f32],
        secs: f64,
        recording_id: &str,
        speaker: u32,
    ) -> Result<String> {
        let existing: Option<(String, Vec<u8>, f64)> = self
            .conn
            .query_row(
                "SELECT id, vector, weight FROM speaker_profiles WHERE model = ?2 AND lower(trim(name)) = lower(trim(?1))",
                params![name, model],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        // the same speaker named again shouldn't count its voice twice
        let already: bool = match &existing {
            Some((pid, ..)) => self
                .conn
                .prepare("SELECT 1 FROM speakers WHERE recording_id = ?1 AND id = ?2 AND profile_id = ?3")?
                .exists(params![recording_id, speaker, pid])?,
            None => false,
        };
        let now = now_iso();
        match existing {
            Some((pid, _, _)) if already => Ok(pid),
            Some((pid, old, weight)) => {
                let old = floats(&old);
                let merged = crate::speakers::centroid([(old.as_slice(), weight), (voice, secs)])
                    .unwrap_or(old);
                self.conn.execute(
                    "UPDATE speaker_profiles SET vector = ?2, weight = ?3, updated_at = ?4 WHERE id = ?1",
                    params![pid, blob(&merged), weight + secs, now],
                )?;
                Ok(pid)
            }
            None => {
                let pid = uuid::Uuid::new_v4().to_string();
                self.conn.execute(
                    "INSERT INTO speaker_profiles (id, name, model, vector, weight, created_at, updated_at) \
                     VALUES (?1,?2,?3,?4,?5,?6,?6)",
                    params![pid, name, model, blob(voice), secs, now],
                )?;
                Ok(pid)
            }
        }
    }

    /// (id, name, voice) of the saved voices made with `model`.
    pub fn profile_voices(&self, model: &str) -> Result<Vec<(String, String, Vec<f32>)>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, vector FROM speaker_profiles WHERE model = ?1 ORDER BY created_at",
        )?;
        let rows = st.query_map([model], |r| {
            let b: Vec<u8> = r.get(2)?;
            Ok((r.get(0)?, r.get(1)?, floats(&b)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn profiles(&self) -> Result<Vec<SpeakerProfile>> {
        let mut st = self.conn.prepare(
            "SELECT p.id, p.name, p.model, p.created_at, \
             (SELECT COUNT(DISTINCT s.recording_id) FROM speakers s WHERE s.profile_id = p.id) \
             FROM speaker_profiles p ORDER BY lower(p.name)",
        )?;
        let rows = st.query_map([], |r| {
            Ok(SpeakerProfile {
                id: r.get(0)?,
                name: r.get(1)?,
                model: r.get(2)?,
                created_at: r.get(3)?,
                recording_count: r.get::<_, i64>(4)? as u32,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Rename a saved voice and every speaker linked to it.
    pub fn rename_profile(&self, profile_id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            anyhow::bail!("a saved voice needs a name");
        }
        self.conn.execute(
            "UPDATE speaker_profiles SET name = ?2, updated_at = ?3 WHERE id = ?1",
            params![profile_id, name, now_iso()],
        )?;
        self.conn.execute(
            "UPDATE speakers SET name = ?2 WHERE profile_id = ?1",
            params![profile_id, name],
        )?;
        Ok(())
    }

    /// Forget a saved voice. Speakers it named automatically become unnamed again; names the
    /// user typed stay.
    pub fn delete_profile(&self, profile_id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE speakers SET name = NULL, auto_named = 0 WHERE profile_id = ?1 AND auto_named = 1",
            [profile_id],
        )?;
        self.conn.execute(
            "UPDATE speakers SET profile_id = NULL WHERE profile_id = ?1",
            [profile_id],
        )?;
        self.conn
            .execute("DELETE FROM speaker_profiles WHERE id = ?1", [profile_id])?;
        Ok(())
    }

    /// (recording, speaker) pairs linked to the saved voices `profile_ids`.
    pub fn profile_speakers(&self, profile_ids: &[String]) -> Result<Vec<(String, u32)>> {
        let mut out = Vec::new();
        let mut st = self
            .conn
            .prepare("SELECT recording_id, id FROM speakers WHERE profile_id = ?1")?;
        for p in profile_ids {
            let rows = st.query_map([p], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u32)))?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }
}

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn floats(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// Title for a new thread: the first line of the question, or what was attached.
pub fn thread_title(question: &str, attachments: &[ChatAttachment]) -> String {
    let line = question.lines().map(str::trim).find(|l| !l.is_empty());
    match line {
        Some(l) => {
            let mut t: String = l.chars().take(60).collect();
            if l.chars().count() > 60 {
                t.push('…');
            }
            t
        }
        None => match attachments.first().map(|a| a.kind.as_str()) {
            Some("audio") => "Voice message".into(),
            Some("image") => "Image".into(),
            _ => "Conversation".into(),
        },
    }
}

/// Fixtures shared with other crates' tests (feature `test-util`).
#[cfg(any(test, feature = "test-util"))]
pub mod test_util {
    use crate::types::{now_iso, Recording, RecordingStatus};

    pub fn sample_recording(id: &str) -> Recording {
        Recording {
            id: id.into(),
            title: "جلسه".into(),
            source_path: "/tmp/a.mp3".into(),
            audio_path: "/tmp/a.mp3".into(),
            playback_wav_path: None,
            duration_sec: Some(10.0),
            created_at: now_iso(),
            updated_at: now_iso(),
            status: RecordingStatus::New,
            model_id: None,
            language: None,
            error: None,
            segment_count: 0,
            has_analysis: false,
            tags: vec![],
            blurb: None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::types::Tag;

    pub use super::test_util::sample_recording;

    #[test]
    fn read_only_open_reads_and_refuses_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.sqlite");
        let db = Db::open(&path).unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        let ro = Db::open_read_only(&path).unwrap();
        assert_eq!(ro.list_recordings().unwrap().len(), 1);
        assert!(ro.insert_recording(&sample_recording("r2")).is_err());
        assert!(Db::open_read_only(&dir.path().join("missing.sqlite")).is_err());
    }

    #[test]
    fn moodle_items_follow_their_recordings() {
        let db = Db::open_in_memory().unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        db.insert_recording(&sample_recording("r2")).unwrap();
        let site = "https://moodle.example.edu";
        db.link_moodle_item(site, "file:501:/a.mp4", "r1", 263)
            .unwrap();
        db.link_moodle_item(site, "bbb:520:12", "r2", 263).unwrap();
        db.link_moodle_item("https://other.example.org", "file:501:/a.mp4", "r2", 9)
            .unwrap();
        let m = db.moodle_items(site).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m["file:501:/a.mp4"], "r1");
        // importing again points the item at the newer recording
        db.link_moodle_item(site, "file:501:/a.mp4", "r2", 263)
            .unwrap();
        assert_eq!(db.moodle_items(site).unwrap()["file:501:/a.mp4"], "r2");
        // deleting a recording frees its items, so they are offered again
        db.delete_recording("r2").unwrap();
        assert!(db.moodle_items(site).unwrap().is_empty());
        assert!(db
            .moodle_items("https://other.example.org")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn roundtrip_recording_segments_analysis() {
        let mut db = Db::open_in_memory().unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        let segs = vec![
            Segment {
                id: 0,
                start: 0.0,
                end: 1.0,
                text: "سلام".into(),
                words: vec![],
                original_text: None,
                speaker: None,
            },
            Segment {
                id: 1,
                start: 1.0,
                end: 2.0,
                text: "خداحافظ".into(),
                words: vec![],
                original_text: None,
                speaker: None,
            },
        ];
        db.replace_segments("r1", "shenava-koochik", Some("fa"), &segs)
            .unwrap();
        let r = db.recording("r1").unwrap();
        assert_eq!(r.segment_count, 2);
        assert_eq!(r.status, RecordingStatus::Ready);
        assert_eq!(db.segments("r1").unwrap(), segs);

        let a = Analysis {
            summary: "خلاصه\n\nادامه".into(),
            tags: vec![Tag {
                name: "خوشامد".into(),
                description: String::new(),
                segments: vec![0],
            }],
            created_at: now_iso(),
            ..Default::default()
        };
        db.save_analysis("r1", &a).unwrap();
        let r = db.recording("r1").unwrap();
        assert!(r.has_analysis);
        assert_eq!(r.tags, vec!["خوشامد".to_string()]);
        assert_eq!(r.blurb.as_deref(), Some("خلاصه"));
        assert_eq!(db.all_tags().unwrap().len(), 1);

        assert!(db.set_suggested_title("r1", "AI title").unwrap());
        db.set_title("r1", "My title").unwrap();
        assert!(!db.set_suggested_title("r1", "Another AI title").unwrap());
        assert_eq!(db.recording("r1").unwrap().title, "My title");

        let s = db.update_segment_text("r1", 1, "بدرود").unwrap();
        assert_eq!(s.text, "بدرود");

        // re-transcribing drops the analysis that referenced the old segment ids
        db.replace_segments("r1", "taraneh-wlarge", None, &segs)
            .unwrap();
        let r = db.recording("r1").unwrap();
        assert!(!r.has_analysis);
        assert!(r.tags.is_empty());
        assert!(db.all_tags().unwrap().is_empty());

        db.delete_recording("r1").unwrap();
        assert!(db.get_recording("r1").unwrap().is_none());
        assert!(db.segments("r1").unwrap().is_empty());
    }

    #[test]
    fn ai_fixes_keep_the_original() {
        let mut db = Db::open_in_memory().unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        let word = |t: &str| Word {
            start: 0.0,
            end: 1.0,
            text: t.into(),
        };
        let seg = |id: u32, text: &str| Segment {
            id,
            start: id as f64,
            end: id as f64 + 1.0,
            text: text.into(),
            words: vec![word(text)],
            original_text: None,
            speaker: None,
        };
        db.replace_segments(
            "r1",
            "m",
            None,
            &[seg(0, "سلام"), seg(1, "خداحافز"), seg(2, "متن")],
        )
        .unwrap();
        let index = |db: &mut Db| {
            let rows: Vec<EmbeddingRow> = [(0, 0, 0), (1, 1, 2)]
                .map(|(chunk, start_seg, end_seg)| EmbeddingRow {
                    recording_id: "r1".into(),
                    chunk,
                    start_seg,
                    end_seg,
                    vector: vec![1.0],
                })
                .into();
            db.replace_embeddings("r1", "e", &rows).unwrap();
        };
        index(&mut db);
        db.apply_fixes("r1", &[(2, "edited meanwhile".into(), "x".into())])
            .unwrap();
        assert!(db.has_embeddings("r1", "e").unwrap());
        let changed = db
            .apply_fixes(
                "r1",
                &[
                    (1, "خداحافز".into(), "خداحافظ".into()),
                    (2, "edited meanwhile".into(), "x".into()),
                    (0, "سلام".into(), "سلام".into()),
                ],
            )
            .unwrap();
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].text, "خداحافظ");
        assert_eq!(changed[0].original_text.as_deref(), Some("خداحافز"));
        assert_eq!(changed[0].words.len(), 1);
        // the whole semantic index goes, not just the chunk with segment 1
        assert!(!db.has_embeddings("r1", "e").unwrap());
        // search sees the fixed text
        let hits = crate::search::lexical(&db, "خداحافظ", Some("r1"), 10).unwrap();
        assert_eq!(hits.len(), 1);

        // a second fix keeps the recognizer's text, not the first fix
        db.apply_fixes("r1", &[(1, "خداحافظ".into(), "خداحافظ!".into())])
            .unwrap();
        let s = &db.segments("r1").unwrap()[1];
        assert_eq!(s.original_text.as_deref(), Some("خداحافز"));
        // a manual edit keeps it too, and restoring the original text drops it
        let s = db.update_segment_text("r1", 1, "خدانگهدار").unwrap();
        assert_eq!(s.original_text.as_deref(), Some("خداحافز"));
        let s = db.update_segment_text("r1", 1, "خداحافز").unwrap();
        assert_eq!(s.original_text, None);

        db.apply_fixes(
            "r1",
            &[
                (0, "سلام".into(), "سلام،".into()),
                (1, "خداحافز".into(), "خداحافظ".into()),
            ],
        )
        .unwrap();
        index(&mut db);
        let reverted = db.revert_fixes("r1", Some(&[0])).unwrap();
        assert!(!db.has_embeddings("r1", "e").unwrap());
        assert_eq!(reverted.len(), 1);
        assert_eq!(
            (
                reverted[0].text.as_str(),
                reverted[0].original_text.as_deref()
            ),
            ("سلام", None)
        );
        assert_eq!(db.revert_fixes("r1", None).unwrap().len(), 1);
        assert!(db
            .segments("r1")
            .unwrap()
            .iter()
            .all(|s| s.original_text.is_none()));
        assert_eq!(db.segments("r1").unwrap()[1].text, "خداحافز");

        // re-transcribing starts over
        db.apply_fixes("r1", &[(2, "متن".into(), "متن.".into())])
            .unwrap();
        db.replace_segments("r1", "m", None, &[seg(0, "سلام")])
            .unwrap();
        assert_eq!(db.segments("r1").unwrap()[0].original_text, None);
    }

    #[test]
    fn notes_crud_and_cascade() {
        let db = Db::open_in_memory().unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        let n = db
            .add_note(
                "r1",
                12.0,
                5.0,
                "  مهم: https://example.com  ",
                Some("blue"),
            )
            .unwrap();
        assert_eq!((n.start, n.end), (5.0, 12.0)); // swapped into order
        assert_eq!(n.body, "مهم: https://example.com");
        let bad = db
            .add_note("r1", 1.0, 2.0, "x", Some("chartreuse"))
            .unwrap();
        assert_eq!(bad.color, None);
        assert!(db.add_note("r1", f64::NAN, 2.0, "x", None).is_err());
        let u = db.update_note(&n.id, 6.0, 8.0, "مهم‌تر", None).unwrap();
        assert_eq!(
            (u.start, u.body.as_str(), u.color.as_deref()),
            (6.0, "مهم‌تر", None)
        );
        assert_eq!(db.notes("r1").unwrap().len(), 2);
        assert_eq!(db.notes("r1").unwrap()[0].id, bad.id); // sorted by start
        let found = db.search_notes(&["%مهمتر%".to_string()], None).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].recording_title, "جلسه");
        assert_eq!(db.all_notes().unwrap().len(), 2);
        db.update_note(&n.id, 6.0, 8.0, "x", Some("red")).unwrap();
        let t = db.update_note_body(&n.id, " متن تازه ").unwrap();
        assert_eq!(
            (t.start, t.end, t.body.as_str(), t.color.as_deref()),
            (6.0, 8.0, "متن تازه", Some("red"))
        );
        assert_eq!(
            db.search_notes(&["%تازه%".to_string()], None)
                .unwrap()
                .len(),
            1
        );
        assert!(db.update_note_body("nope", "x").is_err());
        db.delete_note(&bad.id).unwrap();
        assert_eq!(db.notes("r1").unwrap().len(), 1);
        db.delete_recording("r1").unwrap();
        assert!(db.all_notes().unwrap().is_empty());
    }

    #[test]
    fn tasks_from_action_items_and_by_hand() {
        let mut db = Db::open_in_memory().unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        let mut hw = ActionItem::from("Solve exercises 1-5");
        hw.category = "assignment".into();
        hw.priority = "high".into();
        hw.due = Some("2026-12-12".into());
        hw.due_text = Some("by Friday".into());
        hw.start = Some(42.0);
        let read = ActionItem::from("Read chapter 3");
        let added = db.add_action_items("r1", &[hw.clone(), read]).unwrap();
        assert_eq!(added.len(), 2);
        assert_eq!(added[0].recording_title.as_deref(), Some("جلسه"));
        assert_eq!(added[0].source_text.as_deref(), Some("Solve exercises 1-5"));
        assert_eq!(
            (added[0].start, added[0].due.as_deref()),
            (Some(42.0), Some("2026-12-12"))
        );
        // the same wording again is skipped
        let again = db
            .add_action_items("r1", &[ActionItem::from("solve  EXERCISES 1-5"), hw])
            .unwrap();
        assert!(again.is_empty());

        let mine = db
            .add_task(
                &TaskFields {
                    title: "  Buy   the book ".into(),
                    category: "reading".into(),
                    priority: "bogus".into(),
                    due: Some("2026-12-01".into()),
                    ..Default::default()
                },
                None,
                None,
            )
            .unwrap();
        assert_eq!(
            (mine.title.as_str(), mine.priority.as_str()),
            ("Buy the book", "medium")
        );
        assert!(db.add_task(&TaskFields::default(), None, None).is_err());

        // open first, by deadline (none last)
        let order: Vec<String> = db.tasks().unwrap().into_iter().map(|t| t.title).collect();
        assert_eq!(
            order,
            ["Buy the book", "Solve exercises 1-5", "Read chapter 3"]
        );

        let done = db.set_task_done(&mine.id, true).unwrap();
        assert!(done.done && done.done_at.is_some());
        assert_eq!(db.open_task_count().unwrap(), 2);
        assert_eq!(db.tasks().unwrap().last().unwrap().id, mine.id);
        assert!(!db.set_task_done(&mine.id, false).unwrap().done);

        // keeping the date keeps how it was said; a new date drops it
        let hw_id = &added[0].id;
        let mut f = TaskFields {
            title: "Solve exercises 1-6".into(),
            category: "assignment".into(),
            priority: "high".into(),
            due: Some("2026-12-12".into()),
            ..Default::default()
        };
        assert_eq!(
            db.update_task(hw_id, &f).unwrap().due_text.as_deref(),
            Some("by Friday")
        );
        f.due = Some("2026-12-15".into());
        let moved = db.update_task(hw_id, &f).unwrap();
        assert_eq!(
            (moved.due.as_deref(), moved.due_text),
            (Some("2026-12-15"), None)
        );

        // tasks outlive their recording and keep its title
        db.delete_recording("r1").unwrap();
        let left = db.task(hw_id).unwrap();
        assert_eq!(
            (left.recording_id, left.recording_title.as_deref()),
            (None, Some("جلسه"))
        );
        db.delete_task(hw_id).unwrap();
        assert_eq!(db.tasks().unwrap().len(), 2);

        // Undo puts the very same task back: id, spoken deadline, source wording
        db.insert_recording(&sample_recording("r2")).unwrap();
        let mut said = ActionItem::from("Hand in the essay");
        said.due_text = Some("next session".into());
        let gone = db.add_action_items("r2", &[said]).unwrap().remove(0);
        db.delete_task(&gone.id).unwrap();
        let back = db.restore_task(&gone).unwrap();
        assert_eq!(back, gone);
        // and its recording link only while the recording exists
        db.delete_task(&gone.id).unwrap();
        db.delete_recording("r2").unwrap();
        assert_eq!(db.restore_task(&gone).unwrap().recording_id, None);
    }

    fn msg(thread: &ChatThread, role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            recording_id: thread.recording_id.clone(),
            thread_id: thread.id.clone(),
            role: role.into(),
            content: content.into(),
            created_at: now_iso(),
            model: None,
            attachments: vec![],
            context_note: None,
        }
    }

    fn attachment(id: &str, kind: &str) -> ChatAttachment {
        ChatAttachment {
            id: id.into(),
            kind: kind.into(),
            name: format!("{id}.bin"),
            mime: "application/octet-stream".into(),
            size_bytes: 3,
            duration_sec: None,
            path: format!("/tmp/{id}.bin"),
            text: None,
            text_model: None,
        }
    }

    #[test]
    fn threads_scope_messages_and_attachments() {
        let db = Db::open_in_memory().unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        let t1 = db.create_thread(Some("r1"), "first").unwrap();
        let t2 = db.create_thread(Some("r1"), "second").unwrap();
        let lib = db.create_thread(None, "library").unwrap();
        db.add_attachment(&attachment("img", "image")).unwrap();
        let mut q = msg(&t1, "user", "what is this?");
        q.attachments = vec![db.pending_attachment("img").unwrap()];
        db.add_chat(&q).unwrap();
        db.add_chat(&msg(&t1, "assistant", "a chart")).unwrap();
        db.add_chat(&msg(&lib, "user", "b")).unwrap();
        // the attachment is linked now, so it's no longer pending
        assert!(db.pending_attachment("img").is_err());
        db.set_attachment_text("img", "a bar chart", "openai/gpt-6-luna")
            .unwrap();

        let m = db.thread_messages(&t1.id).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].attachments.len(), 1);
        assert_eq!(m[0].attachments[0].text.as_deref(), Some("a bar chart"));
        assert!(m[1].attachments.is_empty());
        let threads = db.threads(Some("r1")).unwrap();
        assert_eq!(threads.len(), 2);
        assert_eq!(
            threads
                .iter()
                .find(|t| t.id == t1.id)
                .unwrap()
                .message_count,
            2
        );
        assert_eq!(db.threads(None).unwrap().len(), 1);

        db.set_thread_summary(&t1.id, "- asked about a chart", 2)
            .unwrap();
        let t = db.thread(&t1.id).unwrap();
        assert_eq!(
            (t.summary.as_deref(), t.compacted_count),
            (Some("- asked about a chart"), 2)
        );
        assert_eq!(
            db.rename_thread(&t2.id, "  renamed ").unwrap().title,
            "renamed"
        );
        assert!(db.rename_thread(&t2.id, " ").is_err());

        assert_eq!(
            db.delete_thread(&t1.id).unwrap(),
            vec!["/tmp/img.bin".to_string()]
        );
        assert!(db.thread(&t1.id).is_err());
        assert!(db.prune_attachments().unwrap().is_empty());
        db.clear_chat(None).unwrap();
        assert!(db.threads(None).unwrap().is_empty());
        // deleting the recording takes its threads with it
        db.delete_recording("r1").unwrap();
        assert!(db.threads(Some("r1")).unwrap().is_empty());
    }

    #[test]
    fn pending_attachments_can_be_discarded_and_are_pruned() {
        let db = Db::open_in_memory().unwrap();
        db.add_attachment(&attachment("a", "audio")).unwrap();
        db.add_attachment(&attachment("b", "image")).unwrap();
        assert_eq!(
            db.discard_attachment("a").unwrap().as_deref(),
            Some("/tmp/a.bin")
        );
        assert!(db.pending_attachment("a").is_err());
        assert!(db.prune_attachments().unwrap().is_empty());
        assert!(db.pending_attachment("b").is_err());
    }

    #[test]
    fn migrates_threadless_chats_into_threads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.sqlite");
        {
            // a library from a build before threads existed
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE recordings (id TEXT PRIMARY KEY, title TEXT NOT NULL, source_path TEXT NOT NULL, \
                 audio_path TEXT NOT NULL, playback_wav_path TEXT, duration_sec REAL, created_at TEXT NOT NULL, \
                 updated_at TEXT NOT NULL, status TEXT NOT NULL, model_id TEXT, error TEXT, \
                 tags_json TEXT NOT NULL DEFAULT '[]', blurb TEXT, title_custom INTEGER NOT NULL DEFAULT 0); \
                 CREATE TABLE chat_messages (id TEXT PRIMARY KEY, recording_id TEXT REFERENCES recordings(id) \
                 ON DELETE CASCADE, role TEXT NOT NULL, content TEXT NOT NULL, created_at TEXT NOT NULL, model TEXT); \
                 INSERT INTO recordings (id, title, source_path, audio_path, created_at, updated_at, status) \
                 VALUES ('r1', 't', '', '', '2026-01-01', '2026-01-01', 'ready'); \
                 INSERT INTO chat_messages VALUES ('m1', 'r1', 'user', 'چه گفت؟', '2026-01-01T10:00:00Z', NULL); \
                 INSERT INTO chat_messages VALUES ('m2', 'r1', 'assistant', 'این [3]', '2026-01-01T10:00:05Z', 'x'); \
                 INSERT INTO chat_messages VALUES ('m3', NULL, 'user', 'library?', '2026-01-02T10:00:00Z', NULL);",
            )
            .unwrap();
        }
        let db = Db::open(&path).unwrap();
        let threads = db.threads(Some("r1")).unwrap();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].title, "چه گفت؟");
        assert_eq!(threads[0].message_count, 2);
        assert_eq!(threads[0].updated_at, "2026-01-01T10:00:05Z");
        let msgs = db.thread_messages(&threads[0].id).unwrap();
        assert_eq!(msgs[1].content, "این [3]");
        assert_eq!(db.threads(None).unwrap()[0].title, "library?");
        drop(db);
        // opening again doesn't duplicate anything
        let db = Db::open(&path).unwrap();
        assert_eq!(db.threads(Some("r1")).unwrap().len(), 1);
    }

    #[test]
    fn migrates_libraries_without_speakers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.sqlite");
        {
            // segments and docs as earlier builds stored them
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE recordings (id TEXT PRIMARY KEY, title TEXT NOT NULL, source_path TEXT NOT NULL, \
                 audio_path TEXT NOT NULL, playback_wav_path TEXT, duration_sec REAL, created_at TEXT NOT NULL, \
                 updated_at TEXT NOT NULL, status TEXT NOT NULL, model_id TEXT, error TEXT, \
                 tags_json TEXT NOT NULL DEFAULT '[]', blurb TEXT, title_custom INTEGER NOT NULL DEFAULT 0); \
                 CREATE TABLE segments (recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE, \
                 idx INTEGER NOT NULL, start REAL NOT NULL, end REAL NOT NULL, text TEXT NOT NULL, norm TEXT NOT NULL, \
                 words TEXT NOT NULL DEFAULT '[]', original_text TEXT, PRIMARY KEY (recording_id, idx)); \
                 CREATE TABLE docs (id TEXT PRIMARY KEY, recording_id TEXT NOT NULL REFERENCES recordings(id) \
                 ON DELETE CASCADE, title TEXT NOT NULL, prompt TEXT NOT NULL, html TEXT NOT NULL, model TEXT NOT NULL, \
                 created_at TEXT NOT NULL, updated_at TEXT NOT NULL); \
                 INSERT INTO recordings (id, title, source_path, audio_path, created_at, updated_at, status) \
                 VALUES ('r1', 't', '', '', '2026-01-01', '2026-01-01', 'ready'); \
                 INSERT INTO segments (recording_id, idx, start, end, text, norm) VALUES ('r1', 0, 0, 2, 'سلام', 'سلام'); \
                 INSERT INTO docs VALUES ('d1', 'r1', 'Doc', 'p', '<html></html>', 'm', '2026-01-01', '2026-01-01');",
            )
            .unwrap();
        }
        let mut db = Db::open(&path).unwrap();
        assert_eq!(db.segments("r1").unwrap()[0].speaker, None);
        assert!(db.doc("d1").unwrap().speakers.is_empty());
        assert!(db.speakers("r1").unwrap().is_empty());
        // the new tables work on the migrated library
        db.add_speaker("r1", 0).unwrap();
        db.set_segment_speakers("r1", &db.segments("r1").unwrap(), &[Some(0)])
            .unwrap();
        assert_eq!(db.segments("r1").unwrap()[0].speaker, Some(0));
        assert_eq!(db.speakers("r1").unwrap()[0].segment_count, 1);
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.segments("r1").unwrap()[0].speaker, Some(0));
        // speakers go with their recording
        db.delete_recording("r1").unwrap();
        let left: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM speakers", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn digests_are_keyed_by_input_and_dropped_on_edits() {
        let mut db = Db::open_in_memory().unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        let segs: Vec<Segment> = (0..3)
            .map(|i| Segment {
                id: i,
                start: i as f64,
                end: i as f64 + 1.0,
                text: format!("s{i}"),
                words: vec![],
                original_text: None,
                speaker: None,
            })
            .collect();
        db.replace_segments("r1", "m", None, &segs).unwrap();
        db.save_digest("r1", 0, 0, 1, "fp", "notes [0]", "model")
            .unwrap();
        db.save_digest("r1", 0, 2, 2, "fp2", "notes [2]", "model")
            .unwrap();
        assert_eq!(
            db.digest("r1", 0, 0, 1, "fp").unwrap().as_deref(),
            Some("notes [0]")
        );
        assert!(db.digest("r1", 0, 0, 1, "other").unwrap().is_none());
        db.update_segment_text("r1", 1, "edited").unwrap();
        assert!(db.digest("r1", 0, 0, 1, "fp").unwrap().is_none());
        assert!(db.digest("r1", 0, 2, 2, "fp2").unwrap().is_some());
        // AI fixes and restoring the recognized text are edits too
        db.save_digest("r1", 0, 0, 1, "fp", "notes [0]", "model")
            .unwrap();
        db.apply_fixes("r1", &[(0, "s0".into(), "fixed".into())])
            .unwrap();
        assert!(db.digest("r1", 0, 0, 1, "fp").unwrap().is_none());
        assert!(db.digest("r1", 0, 2, 2, "fp2").unwrap().is_some());
        db.save_digest("r1", 0, 0, 1, "fp", "notes [0]", "model")
            .unwrap();
        db.revert_fixes("r1", None).unwrap();
        assert!(db.digest("r1", 0, 0, 1, "fp").unwrap().is_none());
        assert!(db.digest("r1", 0, 2, 2, "fp2").unwrap().is_some());
        db.replace_segments("r1", "m", None, &segs).unwrap();
        assert!(db.digest("r1", 0, 2, 2, "fp2").unwrap().is_none());
    }

    #[test]
    fn titles_threads_from_questions_or_attachments() {
        assert_eq!(
            thread_title("\n  What was decided?\nmore", &[]),
            "What was decided?"
        );
        assert_eq!(
            thread_title("", &[attachment("a", "audio")]),
            "Voice message"
        );
        assert_eq!(thread_title(" ", &[attachment("a", "image")]), "Image");
        assert_eq!(thread_title("", &[]), "Conversation");
        let long = "x".repeat(80);
        assert_eq!(thread_title(&long, &[]).chars().count(), 61);
    }

    #[test]
    fn ai_names_never_replace_the_users_or_a_saved_voice() {
        let mut db = Db::open_in_memory().unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        for s in 0..4 {
            db.add_speaker("r1", s).unwrap();
        }
        db.name_speaker("r1", 1, "Sara", None, false).unwrap();
        db.name_speaker("r1", 2, "", None, false).unwrap(); // the user cleared it
        let names = |db: &Db| {
            db.speakers("r1")
                .unwrap()
                .into_iter()
                .map(|s| (s.name, s.ai_named))
                .collect::<Vec<_>>()
        };
        let ai = |n: &str| (0u32, n.to_string(), "said in [2]".to_string());
        db.set_ai_speaker_names(
            "r1",
            &[
                ai("Reza"),
                (1, "Mina".into(), String::new()),
                (2, "Ali".into(), String::new()),
                (3, "استاد".into(), String::new()),
            ],
        )
        .unwrap();
        assert_eq!(
            names(&db),
            vec![
                ("Reza".into(), true),
                ("Sara".into(), false),
                ("".into(), false),
                ("استاد".into(), true)
            ]
        );
        assert_eq!(
            db.speakers("r1").unwrap()[0].name_reason.as_deref(),
            Some("said in [2]")
        );
        // AI-named speakers stay open to saved voices and the next analysis
        assert_eq!(db.unnamed_speakers("r1").unwrap(), vec![0, 3]);
        // a new analysis replaces the AI's names; ones it no longer gives go back to unnamed
        db.set_ai_speaker_names("r1", &[ai("Reza Karimi")]).unwrap();
        assert_eq!(names(&db)[0], ("Reza Karimi".into(), true));
        assert_eq!(names(&db)[3], ("".into(), false));
        // a saved voice or the user takes over
        db.name_speaker("r1", 0, "Reza (voice)", None, true)
            .unwrap();
        assert_eq!(names(&db)[0], ("Reza (voice)".into(), false));
        assert_eq!(db.unnamed_speakers("r1").unwrap(), vec![3]);
        db.name_speaker("r1", 0, "Reza K.", None, false).unwrap();
        assert_eq!(names(&db)[0], ("Reza K.".into(), false));
        assert_eq!(db.speakers("r1").unwrap()[0].name_reason, None);
    }
}
