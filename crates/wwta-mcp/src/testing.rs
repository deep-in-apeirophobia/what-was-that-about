//! Test doubles for the catalogue's tests (feature `test-util`).
//!
//! [`FakeBackend`] serves a small library from an in-memory [`Db`] (two recordings, one
//! transcribed and analyzed, with notes, a task, a doc, slides, a chat and two speakers) plus
//! canned jobs that tests drive with [`FakeBackend::set_job`]. Its recordings, slides, chat
//! attachments and models carry file paths under [`LIBRARY_DIR`], and it holds the
//! [`OPENROUTER_KEY`] and [`MCP_TOKEN`] the way the app's state does, so tests can check that
//! none of them leaks into a tool result.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use wwta_core::db::Db;
use wwta_core::export::{self, Format};
use wwta_core::slides::{Appearance, Slide};
use wwta_core::tasks::ActionItem;
use wwta_core::types::{
    now_iso, Analysis, Chapter, ChatAttachment, ChatMessage, ChatThread, Doc, EngineKind,
    FixSummary, ModelInfo, ModelLanguage, ModelStatus, Note, NoteWithRecording, Recording,
    RecordingStatus, SearchHit, Segment, Speaker, SpeakerProfile, SpeakerTurn, Tag, TagSummary,
    Task, TaskFields,
};

use crate::backend::{Access, Backend};
use crate::error::{BResult, McpFail};
use crate::types::{
    AccessOut, AskIn, AskOut, DocIn, DocRef, ExportIn, ExportOut, ImageOut, JobKey, JobKind,
    JobOut, ListRecordings, MoodleCourseOut, MoodleImportOut, MoodleItemOut, MoodleRecordingsOut,
    MoodleSectionOut, MoodleSiteOut, NoteIn, Page, RecordingDetailOut, RecordingOut, SearchIn,
    SlideExportIn, SpeakerRef, SpeakersOut, StatusOut, TaskIn, TaskPatch,
};

/// Where the fake library lives; no tool result may contain it.
pub const LIBRARY_DIR: &str = "/home/fake-user/.local/share/com.whatwasthatabout.desktop";
/// The fake app's OpenRouter key and MCP token; no tool result may contain them.
pub const OPENROUTER_KEY: &str = "sk-or-v1-FAKEOPENROUTERKEY0123456789";
pub const MCP_TOKEN: &str = "FAKE-MCP-TOKEN-ZXCVBNM0987654321";

/// The transcribed recording and the one still waiting.
pub const R1: &str = "rec-lecture";
pub const R2: &str = "rec-sync";
pub const SLIDE: &str = "slide-1";
pub const DOC: &str = "doc-1";
pub const THREAD: &str = "thread-1";
pub const MODEL: &str = "whisper-small";
/// A tiny PNG (1×1).
pub const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

struct Lib {
    db: Db,
    speakers: HashMap<String, Vec<Speaker>>,
    /// Who speaks in which segment (the real Db derives it from speaker windows).
    seg_speakers: HashMap<(String, u32), u32>,
    slides: Vec<Slide>,
    threads: Vec<ChatThread>,
    messages: Vec<ChatMessage>,
    indexed: Vec<String>,
}

pub struct FakeBackend {
    lib: Mutex<Lib>,
    access: Mutex<Access>,
    jobs: watch::Sender<HashMap<JobKey, JobOut>>,
    /// Every call that changes something, as "tool args" lines, for assertions.
    calls: Mutex<Vec<String>>,
    /// How long an AI call takes.
    ai_delay: Mutex<Duration>,
    /// Kept like the app keeps them, to prove they never reach a result.
    pub openrouter_key: String,
    pub mcp_token: String,
}

fn rec(id: &str, title: &str, status: RecordingStatus, created_at: &str) -> Recording {
    Recording {
        id: id.into(),
        title: title.into(),
        source_path: format!("{LIBRARY_DIR}/library/{id}/source.mp4"),
        audio_path: format!("{LIBRARY_DIR}/library/{id}/audio.wav"),
        playback_wav_path: Some(format!("{LIBRARY_DIR}/library/{id}/playback.wav")),
        duration_sec: Some(600.0),
        created_at: created_at.into(),
        updated_at: created_at.into(),
        status,
        model_id: None,
        language: None,
        error: None,
        segment_count: 0,
        has_analysis: false,
        tags: vec![],
        blurb: None,
    }
}

fn seg(id: u32, start: f64, text: &str, speaker: u32) -> Segment {
    Segment {
        id,
        start,
        end: start + 9.5,
        text: text.into(),
        words: vec![],
        original_text: None,
        speaker: Some(speaker),
    }
}

fn speaker(id: u32, name: &str, segment_count: u32) -> Speaker {
    Speaker {
        id,
        name: name.into(),
        profile_id: None,
        auto_named: false,
        ai_named: false,
        name_reason: None,
        speech_sec: 19.0,
        segment_count,
    }
}

/// The analysis of [`R1`].
pub fn sample_analysis() -> Analysis {
    Analysis {
        title: Some("Photosynthesis".into()),
        summary: "How plants turn light into sugar.".into(),
        key_points: vec!["Light reactions happen in the thylakoids.".into()],
        chapters: vec![Chapter {
            title: "Light reactions".into(),
            start_segment: 0,
            end_segment: 3,
            start: 0.0,
            end: 39.5,
            summary: "The first stage.".into(),
            tags: vec!["photosynthesis".into()],
        }],
        tags: vec![Tag {
            name: "photosynthesis".into(),
            description: "Plants and light.".into(),
            segments: vec![0, 1],
        }],
        action_items: vec![
            ActionItem {
                text: "Read chapter 4".into(),
                details: String::new(),
                category: "reading".into(),
                priority: "medium".into(),
                owner: None,
                due: Some("2027-01-10".into()),
                due_text: Some("next week".into()),
                segments: vec![3],
                start: Some(30.0),
            },
            ActionItem {
                text: "Hand in the lab report".into(),
                details: String::new(),
                category: "assignment".into(),
                priority: "high".into(),
                owner: Some("Sara".into()),
                due: None,
                due_text: None,
                segments: vec![2],
                start: Some(20.0),
            },
        ],
        questions: vec![],
        model: "fake/model".into(),
        language: "en".into(),
        created_at: now_iso(),
    }
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBackend {
    /// The sample library, with the app running and everything allowed.
    pub fn new() -> Self {
        let mut db = Db::open_in_memory().expect("in-memory db");
        db.insert_recording(&rec(
            R1,
            "Biology lecture",
            RecordingStatus::New,
            "2026-12-01T10:00:00Z",
        ))
        .unwrap();
        db.insert_recording(&rec(
            R2,
            "Team sync",
            RecordingStatus::New,
            "2026-12-02T10:00:00Z",
        ))
        .unwrap();
        let segs = vec![
            seg(0, 0.0, "Today we talk about photosynthesis.", 0),
            seg(1, 10.0, "Plants turn light into chemical energy.", 0),
            seg(2, 20.0, "Remember to hand in the lab report.", 1),
            seg(3, 30.0, "And read chapter four for next week.", 0),
        ];
        db.replace_segments(R1, MODEL, Some("en"), &segs).unwrap();
        let seg_speakers = segs
            .iter()
            .filter_map(|s| Some(((R1.to_string(), s.id), s.speaker?)))
            .collect();
        db.save_analysis(R1, &sample_analysis()).unwrap();
        db.add_note(R1, 10.0, 25.0, "Ask about the **lab**.", Some("yellow"))
            .unwrap();
        db.add_task(
            &TaskFields {
                title: "Buy lab goggles".into(),
                details: String::new(),
                category: "other".into(),
                priority: "low".into(),
                due: None,
                owner: None,
            },
            None,
            None,
        )
        .unwrap();
        db.save_doc(&Doc {
            id: DOC.into(),
            recording_id: R1.into(),
            title: "Quiz".into(),
            prompt: "A short quiz".into(),
            html: "<h1>Quiz</h1><p>What do plants make?</p>".into(),
            model: "fake/model".into(),
            created_at: now_iso(),
            updated_at: now_iso(),
            speakers: vec![],
        })
        .unwrap();
        let mut speakers = HashMap::new();
        speakers.insert(
            R1.to_string(),
            vec![speaker(0, "Dr. Ahmadi", 3), speaker(1, "", 1)],
        );
        let slides = vec![Slide {
            id: SLIDE.into(),
            recording_id: R1.into(),
            idx: 0,
            image_path: format!("{LIBRARY_DIR}/library/{R1}/slides/0001.png"),
            width: 1,
            height: 1,
            hash: "00".into(),
            origin: "detected".into(),
            hidden: false,
            appearances: vec![Appearance {
                start: 5.0,
                end: 25.0,
            }],
            created_at: now_iso(),
        }];
        let threads = vec![ChatThread {
            id: THREAD.into(),
            recording_id: Some(R1.into()),
            title: "What is ATP?".into(),
            created_at: now_iso(),
            updated_at: now_iso(),
            message_count: 2,
            summary: None,
            compacted_count: 0,
        }];
        let msg = |id: &str, role: &str, content: &str, attachments| ChatMessage {
            id: id.into(),
            recording_id: Some(R1.into()),
            thread_id: THREAD.into(),
            role: role.into(),
            content: content.into(),
            created_at: now_iso(),
            model: None,
            attachments,
            context_note: None,
        };
        let messages = vec![
            msg(
                "m1",
                "user",
                "What is ATP?",
                vec![ChatAttachment {
                    id: "a1".into(),
                    kind: "audio".into(),
                    name: "question.webm".into(),
                    mime: "audio/webm".into(),
                    size_bytes: 1000,
                    duration_sec: Some(2.0),
                    path: format!("{LIBRARY_DIR}/attachments/a1.webm"),
                    text: Some("what is ATP".into()),
                    text_model: None,
                }],
            ),
            msg("m2", "assistant", "The cell's energy currency [1].", vec![]),
        ];
        Self {
            lib: Mutex::new(Lib {
                db,
                speakers,
                seg_speakers,
                slides,
                threads,
                messages,
                indexed: vec![],
            }),
            access: Mutex::new(Access {
                write: true,
                ai: true,
                app_running: true,
            }),
            jobs: watch::Sender::new(HashMap::new()),
            calls: Mutex::new(vec![]),
            ai_delay: Mutex::new(Duration::from_millis(10)),
            openrouter_key: OPENROUTER_KEY.into(),
            mcp_token: MCP_TOKEN.into(),
        }
    }

    pub fn with_access(self, write: bool, ai: bool, app_running: bool) -> Self {
        self.set_access(Access {
            write,
            ai,
            app_running,
        });
        self
    }

    pub fn set_access(&self, a: Access) {
        *self.access.lock().unwrap() = a;
    }

    /// Sets a job's state (as the app's job tracker would on a progress event) and wakes
    /// `job_changed` waiters.
    pub fn set_job(&self, job: JobOut) {
        self.jobs.send_modify(|m| {
            m.insert(
                JobKey {
                    kind: job.kind,
                    id: job.id.clone(),
                },
                job,
            );
        });
    }

    pub fn set_ai_delay(&self, d: Duration) {
        *self.ai_delay.lock().unwrap() = d;
    }

    /// What changed, in order ("transcribe rec-lecture", "analyze cancelled", …).
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn call(&self, s: impl Into<String>) {
        self.calls.lock().unwrap().push(s.into());
    }

    fn with<T>(&self, f: impl FnOnce(&mut Lib) -> anyhow::Result<T>) -> BResult<T> {
        let mut lib = self.lib.lock().unwrap();
        f(&mut lib).map_err(McpFail::anyhow)
    }

    fn known(&self, id: &str) -> BResult<Recording> {
        self.with(|l| l.db.get_recording(id))?
            .ok_or_else(|| McpFail::invalid(format!("no recording {id}")))
    }

    fn recording_out(l: &Lib, r: &Recording) -> anyhow::Result<RecordingOut> {
        let mut out = RecordingOut::from(r);
        out.segment_count = l.db.segments(&r.id)?.len() as u32;
        Ok(out)
    }

    /// A recording's segments with their speakers.
    fn segs(l: &Lib, id: &str) -> anyhow::Result<Vec<Segment>> {
        let mut segs = l.db.segments(id)?;
        for s in &mut segs {
            s.speaker = l.seg_speakers.get(&(id.to_string(), s.id)).copied();
        }
        Ok(segs)
    }

    fn speakers_out(l: &Lib, id: &str) -> SpeakersOut {
        let speakers = l.speakers.get(id).cloned().unwrap_or_default();
        let segs = Self::segs(l, id).unwrap_or_default();
        let turns = segs
            .iter()
            .filter_map(|s| {
                s.speaker.map(|sp| SpeakerTurn {
                    start: s.start,
                    end: s.end,
                    speaker: sp,
                })
            })
            .collect();
        SpeakersOut { speakers, turns }
    }

    fn job_now(&self, key: &JobKey) -> JobOut {
        self.jobs
            .borrow()
            .get(key)
            .cloned()
            .unwrap_or_else(|| JobOut {
                kind: key.kind,
                id: key.id.clone(),
                state: "idle".into(),
                stage: None,
                progress: 0.0,
                message: None,
                updated_at: now_iso(),
            })
    }

    fn start_job(&self, kind: JobKind, id: &str) -> JobOut {
        let job = JobOut {
            kind,
            id: id.into(),
            state: "queued".into(),
            stage: Some("queued".into()),
            progress: 0.0,
            message: None,
            updated_at: now_iso(),
        };
        self.set_job(job.clone());
        job
    }

    async fn ai<T>(&self, what: &str, cancel: &CancellationToken, v: T) -> BResult<T> {
        self.call(what);
        let delay = *self.ai_delay.lock().unwrap();
        tokio::select! {
            _ = tokio::time::sleep(delay) => Ok(v),
            _ = cancel.cancelled() => {
                self.call(format!("{what} cancelled"));
                Err(McpFail::Failed("Cancelled.".into()))
            }
        }
    }
}

impl Backend for FakeBackend {
    fn access(&self) -> Access {
        *self.access.lock().unwrap()
    }

    async fn status(&self) -> BResult<StatusOut> {
        let recordings = self.with(|l| l.db.list_recordings())?.len();
        let access = self.access();
        Ok(StatusOut {
            app_version: crate::VERSION.into(),
            app_running: access.app_running,
            access: AccessOut::from(access),
            // the key is set up; whether agents may use it is access.ai
            ai_available: !self.openrouter_key.is_empty(),
            recordings,
            jobs: self.jobs().await?,
            speech_models_installed: vec![MODEL.into()],
            default_language: "en".into(),
        })
    }

    async fn list_recordings(&self, q: ListRecordings) -> BResult<Page<RecordingOut>> {
        self.with(|l| {
            let mut all = l.db.list_recordings()?;
            all.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            let words = q.query.as_deref().map(str::to_lowercase);
            let items: Vec<RecordingOut> = all
                .iter()
                .filter(|r| q.status.as_deref().is_none_or(|s| r.status.as_str() == s))
                .filter(|r| {
                    q.topic
                        .as_deref()
                        .is_none_or(|t| r.tags.iter().any(|x| x == t))
                })
                .filter(|r| {
                    words.as_deref().is_none_or(|w| {
                        r.title.to_lowercase().contains(w)
                            || r.blurb.as_deref().unwrap_or("").to_lowercase().contains(w)
                    })
                })
                .map(|r| Self::recording_out(l, r))
                .collect::<anyhow::Result<_>>()?;
            let start: usize = q
                .cursor
                .as_deref()
                .and_then(|c| c.parse().ok())
                .unwrap_or(0);
            let limit = q.limit.unwrap_or(50);
            let total = items.len();
            let page: Vec<RecordingOut> = items.into_iter().skip(start).take(limit).collect();
            let next = start + page.len();
            Ok(Page {
                items: page,
                next_cursor: (next < total).then(|| next.to_string()),
                total,
            })
        })
    }

    async fn recording(&self, id: &str) -> BResult<RecordingDetailOut> {
        let r = self.known(id)?;
        let job = self
            .jobs()
            .await?
            .into_iter()
            .find(|j| j.id == id && j.kind != JobKind::ModelInstall);
        self.with(|l| {
            let analysis = l.db.analysis(id)?;
            let speakers = l.speakers.get(id).cloned().unwrap_or_default();
            Ok(RecordingDetailOut {
                recording: Self::recording_out(l, &r)?,
                summary: analysis.as_ref().map(|a| a.summary.clone()),
                chapters: analysis.as_ref().map_or(0, |a| a.chapters.len()),
                notes: l.db.notes(id)?.len(),
                slides: l.slides.iter().filter(|s| s.recording_id == id).count(),
                docs: l.db.docs(id)?.iter().map(DocRef::from).collect(),
                speakers: speakers.iter().map(SpeakerRef::from).collect(),
                semantic_search: l.indexed.iter().any(|x| x == id),
                job,
            })
        })
    }

    async fn segments(&self, id: &str) -> BResult<(Vec<Segment>, Vec<Speaker>)> {
        self.known(id)?;
        self.with(|l| {
            Ok((
                Self::segs(l, id)?,
                l.speakers.get(id).cloned().unwrap_or_default(),
            ))
        })
    }

    async fn search(&self, q: SearchIn) -> BResult<Vec<SearchHit>> {
        let limit = q.limit.unwrap_or(20);
        self.with(|l| {
            let rid = q.recording_id.as_deref();
            let lists = vec![
                wwta_core::search::lexical(&l.db, &q.query, rid, limit)?,
                wwta_core::search::tag_hits(&l.db, &q.query, rid)?,
                wwta_core::search::note_hits(&l.db, &q.query, rid)?,
            ];
            Ok(wwta_core::search::merge_hits(lists, limit))
        })
    }

    async fn related(&self, id: &str, segment: u32, limit: usize) -> BResult<Vec<SearchHit>> {
        self.with(|l| wwta_core::search::lexical_related(&l.db, id, segment, limit))
    }

    async fn topics(&self) -> BResult<Vec<TagSummary>> {
        self.with(|l| wwta_core::search::list_tags(&l.db))
    }

    async fn topic_segments(&self, topic: &str) -> BResult<Vec<SearchHit>> {
        self.with(|l| wwta_core::search::segments_for_tag(&l.db, topic))
    }

    async fn analysis(&self, id: &str) -> BResult<Option<Analysis>> {
        self.known(id)?;
        self.with(|l| l.db.analysis(id))
    }

    async fn speakers(&self, id: &str) -> BResult<SpeakersOut> {
        self.known(id)?;
        self.with(|l| Ok(Self::speakers_out(l, id)))
    }

    async fn speaker_profiles(&self) -> BResult<Vec<SpeakerProfile>> {
        Ok(vec![SpeakerProfile {
            id: "voice-1".into(),
            name: "Dr. Ahmadi".into(),
            model: "fake-voice".into(),
            recording_count: 1,
            created_at: now_iso(),
        }])
    }

    async fn slides(&self, id: &str) -> BResult<Vec<Slide>> {
        self.known(id)?;
        self.with(|l| {
            Ok(l.slides
                .iter()
                .filter(|s| s.recording_id == id)
                .cloned()
                .collect())
        })
    }

    async fn slide_image(&self, slide_id: &str) -> BResult<ImageOut> {
        self.with(|l| Ok(l.slides.iter().any(|s| s.id == slide_id)))?
            .then(|| ImageOut {
                mime: "image/png".into(),
                data: PNG.to_vec(),
            })
            .ok_or_else(|| McpFail::invalid(format!("no slide {slide_id}")))
    }

    async fn notes(&self, recording: Option<&str>) -> BResult<Vec<NoteWithRecording>> {
        let all = self.with(|l| l.db.all_notes())?;
        Ok(all
            .into_iter()
            .filter(|n| recording.is_none_or(|r| n.note.recording_id == r))
            .collect())
    }

    async fn tasks(&self) -> BResult<Vec<Task>> {
        self.with(|l| l.db.tasks())
    }

    async fn docs(&self, id: &str) -> BResult<Vec<Doc>> {
        self.known(id)?;
        self.with(|l| l.db.docs(id))
    }

    async fn doc(&self, doc_id: &str) -> BResult<Doc> {
        self.with(|l| l.db.doc(doc_id))
            .map_err(|_| McpFail::invalid(format!("no doc {doc_id}")))
    }

    async fn threads(&self, recording: Option<&str>) -> BResult<Vec<ChatThread>> {
        self.with(|l| {
            Ok(l.threads
                .iter()
                .filter(|t| t.recording_id.as_deref() == recording)
                .cloned()
                .collect())
        })
    }

    async fn thread_messages(&self, thread: &str) -> BResult<Vec<ChatMessage>> {
        let msgs: Vec<ChatMessage> = self.with(|l| {
            Ok(l.messages
                .iter()
                .filter(|m| m.thread_id == thread)
                .cloned()
                .collect())
        })?;
        if msgs.is_empty() {
            return Err(McpFail::invalid(format!("no conversation {thread}")));
        }
        Ok(msgs)
    }

    async fn speech_models(&self) -> BResult<Vec<ModelInfo>> {
        Ok(vec![ModelInfo {
            id: MODEL.into(),
            name: "Whisper small".into(),
            engine: EngineKind::Whisper,
            description: "A small multilingual model.".into(),
            license: "MIT".into(),
            license_note: None,
            recommended_for: "Quick drafts".into(),
            params: "244M".into(),
            languages: vec![ModelLanguage {
                code: "en".into(),
                error_rate: Some(10.0),
                benchmark: Some("FLEURS".into()),
            }],
            gpu: true,
            download_bytes: 1,
            disk_bytes: 1,
            homepage: "https://huggingface.co/".into(),
            status: ModelStatus::Ready,
            error: None,
            install_dir: format!("{LIBRARY_DIR}/models/{MODEL}"),
            manual_files: vec![],
            manual_instructions: String::new(),
        }])
    }

    async fn export(&self, x: ExportIn) -> BResult<ExportOut> {
        let format = Format::parse(&x.format)
            .ok_or_else(|| McpFail::invalid(format!("unknown format {}", x.format)))?;
        let r = self.known(&x.recording_id)?;
        let (segs, analysis, notes, speakers) = self.with(|l| {
            Ok((
                Self::segs(l, &r.id)?,
                l.db.analysis(&r.id)?,
                l.db.notes(&r.id)?,
                l.speakers.get(&r.id).cloned().unwrap_or_default(),
            ))
        })?;
        let src = export::Source {
            title: &r.title,
            duration_sec: r.duration_sec,
            created_at: &r.created_at,
            segments: &segs,
            limit: usize::MAX,
            analysis: analysis.as_ref(),
            notes: &notes,
            speakers: &speakers,
            slides: &[],
        };
        let opts = x.options.unwrap_or_default();
        let bytes = export::render(format, &src, &opts).map_err(McpFail::anyhow)?;
        let len = bytes.len();
        match x.path {
            Some(p) => {
                self.call(format!("export {p}"));
                std::fs::write(&p, &bytes).map_err(McpFail::failed)?;
                Ok(ExportOut {
                    format: x.format,
                    path: Some(p),
                    text: None,
                    bytes: len,
                })
            }
            None => Ok(ExportOut {
                format: x.format,
                path: None,
                text: Some(String::from_utf8_lossy(&bytes).into_owned()),
                bytes: len,
            }),
        }
    }

    async fn jobs(&self) -> BResult<Vec<JobOut>> {
        let mut v: Vec<JobOut> = self
            .jobs
            .borrow()
            .values()
            .filter(|j| !j.is_terminal())
            .cloned()
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(v)
    }

    async fn job(&self, key: &JobKey) -> BResult<JobOut> {
        Ok(self.job_now(key))
    }

    async fn job_changed(&self, key: &JobKey, timeout: Duration) -> BResult<JobOut> {
        let mut rx = self.jobs.subscribe();
        let before = rx.borrow_and_update().get(key).cloned();
        let deadline = tokio::time::Instant::now() + timeout;
        while let Ok(Ok(())) = tokio::time::timeout_at(deadline, rx.changed()).await {
            if rx.borrow_and_update().get(key) != before.as_ref() {
                break;
            }
        }
        Ok(self.job_now(key))
    }

    async fn cancel_job(&self, key: &JobKey) -> BResult<JobOut> {
        self.call(format!("cancel {}", key.id));
        let mut job = self.job_now(key);
        if !job.is_terminal() {
            job.state = "cancelled".into();
            job.updated_at = now_iso();
            self.set_job(job.clone());
        }
        Ok(job)
    }

    async fn import_files(&self, paths: Vec<String>) -> BResult<Vec<RecordingOut>> {
        let mut out = vec![];
        for (i, p) in paths.iter().enumerate() {
            self.call(format!("import {p}"));
            let id = format!("rec-imported-{i}");
            let name = std::path::Path::new(p)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let r = rec(&id, &name, RecordingStatus::New, &now_iso());
            self.with(|l| l.db.insert_recording(&r))?;
            self.start_job(JobKind::Import, &id);
            out.push(RecordingOut::from(&r));
        }
        Ok(out)
    }

    async fn import_url(&self, url: String, title: Option<String>) -> BResult<RecordingOut> {
        self.call(format!("import_url {url}"));
        let r = rec(
            "rec-link",
            title.as_deref().unwrap_or("Linked recording"),
            RecordingStatus::New,
            &now_iso(),
        );
        self.with(|l| l.db.insert_recording(&r))?;
        self.start_job(JobKind::Import, &r.id);
        Ok(RecordingOut::from(&r))
    }

    async fn transcribe(
        &self,
        id: &str,
        model: Option<String>,
        language: Option<String>,
    ) -> BResult<JobOut> {
        self.known(id)?;
        self.call(format!(
            "transcribe {id} {} {}",
            model.unwrap_or_default(),
            language.unwrap_or_default()
        ));
        Ok(self.start_job(JobKind::Transcription, id))
    }

    async fn detect_speakers(&self, id: &str) -> BResult<JobOut> {
        self.known(id)?;
        self.call(format!("detect_speakers {id}"));
        Ok(self.start_job(JobKind::Speakers, id))
    }

    async fn scan_slides(&self, id: &str) -> BResult<JobOut> {
        self.known(id)?;
        self.call(format!("scan_slides {id}"));
        Ok(self.start_job(JobKind::Slides, id))
    }

    async fn install_model(&self, model_id: &str) -> BResult<JobOut> {
        self.call(format!("install_model {model_id}"));
        Ok(self.start_job(JobKind::ModelInstall, model_id))
    }

    async fn rename_recording(&self, id: &str, title: &str) -> BResult<RecordingOut> {
        self.known(id)?;
        self.call(format!("rename_recording {id} {title}"));
        self.with(|l| {
            l.db.set_title(id, title)?;
            let r = l.db.recording(id)?;
            Self::recording_out(l, &r)
        })
    }

    async fn update_segment(&self, id: &str, segment: u32, text: &str) -> BResult<Segment> {
        self.call(format!("update_segment {id} {segment}"));
        self.with(|l| l.db.update_segment_text(id, segment, text))
    }

    async fn rename_speaker(&self, id: &str, speaker: u32, name: &str) -> BResult<SpeakersOut> {
        self.call(format!("rename_speaker {id} {speaker} {name}"));
        self.with(|l| {
            let sp = l
                .speakers
                .get_mut(id)
                .and_then(|v| v.iter_mut().find(|s| s.id == speaker))
                .ok_or_else(|| anyhow::anyhow!("no speaker {speaker}"))?;
            sp.name = name.into();
            Ok(Self::speakers_out(l, id))
        })
    }

    async fn merge_speakers(&self, id: &str, from: u32, into: u32) -> BResult<SpeakersOut> {
        self.call(format!("merge_speakers {id} {from} {into}"));
        self.with(|l| {
            if let Some(v) = l.speakers.get_mut(id) {
                v.retain(|s| s.id != from);
            }
            for ((rid, _), sp) in l.seg_speakers.iter_mut() {
                if rid == id && *sp == from {
                    *sp = into;
                }
            }
            Ok(Self::speakers_out(l, id))
        })
    }

    async fn add_note(&self, n: NoteIn) -> BResult<Note> {
        self.call(format!("add_note {}", n.recording_id));
        self.with(|l| {
            let segs = l.db.segments(&n.recording_id)?;
            let from = n.from_segment.unwrap_or(0);
            let to = n.to_segment.unwrap_or(from);
            let start = segs.iter().find(|s| s.id == from).map_or(0.0, |s| s.start);
            let end = segs.iter().find(|s| s.id == to).map_or(start, |s| s.end);
            l.db.add_note(&n.recording_id, start, end, &n.text, None)
        })
    }

    async fn update_note(&self, id: &str, text: &str) -> BResult<Note> {
        self.call(format!("update_note {id}"));
        self.with(|l| {
            let n =
                l.db.all_notes()?
                    .into_iter()
                    .find(|n| n.note.id == id)
                    .ok_or_else(|| anyhow::anyhow!("no note {id}"))?
                    .note;
            l.db.update_note(id, n.start, n.end, text, n.color.as_deref())
        })
    }

    async fn delete_note(&self, id: &str) -> BResult<()> {
        self.call(format!("delete_note {id}"));
        self.with(|l| l.db.delete_note(id))
    }

    async fn create_task(&self, t: TaskIn) -> BResult<Task> {
        self.call(format!("create_task {}", t.text));
        self.with(|l| {
            let start = match (&t.recording_id, t.segment_id) {
                (Some(r), Some(s)) => {
                    l.db.segments(r)?
                        .iter()
                        .find(|x| x.id == s)
                        .map(|x| x.start)
                }
                _ => None,
            };
            let fields = TaskFields {
                title: t.text.clone(),
                details: String::new(),
                category: t.category.clone().unwrap_or_default(),
                priority: t.priority.clone().unwrap_or_default(),
                due: t.due.clone(),
                owner: None,
            };
            l.db.add_task(&fields, t.recording_id.as_deref(), start)
        })
    }

    async fn update_task(&self, id: &str, patch: TaskPatch) -> BResult<Task> {
        self.call(format!("update_task {id}"));
        crate::db_backend::update_task(&self.lib.lock().unwrap().db, id, patch)
    }

    async fn set_task_done(&self, id: &str, done: bool) -> BResult<Task> {
        self.call(format!("set_task_done {id} {done}"));
        self.with(|l| l.db.set_task_done(id, done))
    }

    async fn delete_task(&self, id: &str) -> BResult<()> {
        self.call(format!("delete_task {id}"));
        self.with(|l| l.db.delete_task(id))
    }

    async fn add_action_items(&self, id: &str, indexes: Option<Vec<usize>>) -> BResult<Vec<Task>> {
        self.call(format!("add_action_items {id}"));
        self.with(|l| {
            let a =
                l.db.analysis(id)?
                    .ok_or_else(|| anyhow::anyhow!("analyze the recording first"))?;
            let items: Vec<ActionItem> = a
                .action_items
                .into_iter()
                .enumerate()
                .filter(|(i, _)| indexes.as_ref().is_none_or(|x| x.contains(i)))
                .map(|(_, item)| item)
                .collect();
            l.db.add_action_items(id, &items)
        })
    }

    async fn export_slides(&self, x: SlideExportIn) -> BResult<ExportOut> {
        self.call(format!("export_slides {}", x.path));
        std::fs::write(&x.path, b"%PDF-fake").map_err(McpFail::failed)?;
        Ok(ExportOut {
            format: x.format.unwrap_or_else(|| "pdf".into()),
            path: Some(x.path),
            text: None,
            bytes: 9,
        })
    }

    async fn analyze(&self, id: &str, cancel: CancellationToken) -> BResult<Analysis> {
        self.known(id)?;
        self.ai("analyze", &cancel, sample_analysis()).await
    }

    async fn fix_transcript(&self, id: &str, cancel: CancellationToken) -> BResult<FixSummary> {
        self.known(id)?;
        let summary = FixSummary {
            changed: 1,
            batches: 1,
            failed: 0,
            error: None,
        };
        self.ai("fix_transcript", &cancel, summary).await
    }

    async fn ask(&self, q: AskIn, cancel: CancellationToken) -> BResult<AskOut> {
        let answer = AskOut {
            thread_id: q.thread_id.clone().unwrap_or_else(|| "thread-new".into()),
            answer: format!("You asked: {}", q.question),
        };
        self.ai("ask", &cancel, answer).await
    }

    async fn generate_doc(&self, d: DocIn, cancel: CancellationToken) -> BResult<Doc> {
        self.known(&d.recording_id)?;
        let doc = Doc {
            id: "doc-generated".into(),
            recording_id: d.recording_id.clone(),
            title: "Study guide".into(),
            prompt: d.prompt.clone(),
            html: "<h1>Study guide</h1>".into(),
            model: "fake/model".into(),
            created_at: now_iso(),
            updated_at: now_iso(),
            speakers: vec![],
        };
        let doc = self.ai("generate_doc", &cancel, doc).await?;
        self.with(|l| l.db.save_doc(&doc))?;
        Ok(doc)
    }

    async fn revise_doc(
        &self,
        doc_id: &str,
        instruction: &str,
        cancel: CancellationToken,
    ) -> BResult<Doc> {
        let mut doc = self.doc(doc_id).await?;
        doc.html.push_str(&format!("<p>{instruction}</p>"));
        let doc = self.ai("revise_doc", &cancel, doc).await?;
        self.with(|l| l.db.save_doc(&doc))?;
        Ok(doc)
    }

    async fn name_speakers(&self, id: &str, cancel: CancellationToken) -> BResult<SpeakersOut> {
        self.known(id)?;
        self.ai("name_speakers", &cancel, ()).await?;
        self.with(|l| {
            if let Some(v) = l.speakers.get_mut(id) {
                for s in v.iter_mut().filter(|s| s.name.is_empty()) {
                    s.name = "Sara".into();
                    s.ai_named = true;
                }
            }
            Ok(Self::speakers_out(l, id))
        })
    }

    async fn index_embeddings(&self, id: &str, cancel: CancellationToken) -> BResult<()> {
        self.known(id)?;
        self.ai("index_embeddings", &cancel, ()).await?;
        self.with(|l| {
            l.indexed.push(id.to_string());
            Ok(())
        })
    }

    // One connected site ("site-1") with one course (7) holding an importable lecture and a
    // YouTube link that can't be imported.

    async fn moodle_sites(&self) -> BResult<Vec<MoodleSiteOut>> {
        Ok(vec![MoodleSiteOut {
            id: "site-1".into(),
            url: "https://moodle.example.edu".into(),
            site_name: "Example University".into(),
            needs_sign_in: false,
        }])
    }

    async fn moodle_courses(&self, site_id: &str) -> BResult<Vec<MoodleCourseOut>> {
        Self::moodle_site(site_id)?;
        Ok(vec![MoodleCourseOut {
            id: 7,
            name: "Linear Algebra".into(),
            short_name: "MATH201".into(),
            start_date: None,
            end_date: None,
            last_access: Some(1_760_000_000),
            hidden: false,
        }])
    }

    async fn moodle_recordings(
        &self,
        site_id: &str,
        course_id: i64,
    ) -> BResult<MoodleRecordingsOut> {
        Self::moodle_site(site_id)?;
        if course_id != 7 {
            return Err(McpFail::invalid(format!("no course {course_id}")));
        }
        let item = |id: &str, title: &str, kind: &str, importable: bool| MoodleItemOut {
            id: id.into(),
            activity: "Week 1".into(),
            title: title.into(),
            kind: kind.into(),
            size: None,
            date: None,
            duration_sec: Some(3000.0),
            importable,
            note: (!importable).then(|| "YouTube videos can't be imported.".into()),
            recording_id: None,
        };
        Ok(MoodleRecordingsOut {
            course_id,
            sections: vec![MoodleSectionOut {
                number: 1,
                name: "Week 1".into(),
                items: vec![
                    item("file:11:/lecture1.mp4", "Lecture 1", "file", true),
                    item("link:12", "Intro video", "youTube", false),
                ],
            }],
            notices: vec![],
        })
    }

    async fn moodle_import(
        &self,
        site_id: &str,
        course_id: i64,
        item_ids: Vec<String>,
    ) -> BResult<Vec<MoodleImportOut>> {
        Self::moodle_site(site_id)?;
        let mut out = vec![];
        for (i, item) in item_ids.into_iter().enumerate() {
            self.call(format!("moodle_import {course_id} {item}"));
            if item != "file:11:/lecture1.mp4" {
                out.push(MoodleImportOut {
                    item_id: item,
                    recording: None,
                    error: Some("This item can't be imported.".into()),
                });
                continue;
            }
            let id = format!("rec-moodle-{i}");
            let r = rec(&id, "Lecture 1", RecordingStatus::Transcribing, &now_iso());
            self.with(|l| l.db.insert_recording(&r))?;
            self.start_job(JobKind::Import, &id);
            out.push(MoodleImportOut {
                item_id: item,
                recording: Some(RecordingOut::from(&r)),
                error: None,
            });
        }
        Ok(out)
    }
}

impl FakeBackend {
    fn moodle_site(site_id: &str) -> BResult<()> {
        if site_id == "site-1" {
            Ok(())
        } else {
            Err(McpFail::invalid(format!("no Moodle site {site_id}")))
        }
    }
}
