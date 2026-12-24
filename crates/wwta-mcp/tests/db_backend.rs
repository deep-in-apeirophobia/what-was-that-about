//! `DbBackend` through the `Backend` trait, over a temporary library built with `Db::open`
//! and closed again (as the app leaves it when it quits).

use std::path::Path;
use std::time::Duration;

use wwta_core::db::{test_util::sample_recording, Db};
use wwta_core::slides::{Appearance, Slide};
use wwta_core::types::{
    Analysis, ChatAttachment, ChatMessage, Doc, RecordingStatus, Segment, TaskFields,
};
use wwta_mcp::db_backend::DbBackend;
use wwta_mcp::error::WRITE_OFF;
use wwta_mcp::types::{
    AskIn, DocIn, ExportIn, JobKey, JobKind, ListRecordings, NoteIn, SearchIn, TaskIn, TaskPatch,
};
use wwta_mcp::{Backend, CancellationToken, McpFail};

const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0, 0x10, b'J', b'F', b'I', b'F'];

fn seg(id: u32, start: f64, text: &str, speaker: Option<u32>) -> Segment {
    Segment {
        id,
        start,
        end: start + 4.0,
        text: text.into(),
        words: vec![],
        original_text: None,
        speaker,
    }
}

/// Three recordings (newest first: r3, r2, r1); r1 has a transcript, analysis, note, task,
/// doc, chat with an attachment, a named speaker and a slide.
fn build_library(dir: &Path, settings: &str) {
    std::fs::write(dir.join("settings.json"), settings).unwrap();
    let mut db = Db::open(&dir.join("library.sqlite")).unwrap();
    for (id, title, created, status) in [
        (
            "r1",
            "Physics lecture",
            "2026-01-01T10:00:00Z",
            RecordingStatus::Ready,
        ),
        (
            "r2",
            "Team meeting",
            "2026-02-01T10:00:00Z",
            RecordingStatus::New,
        ),
        (
            "r3",
            "Budget call",
            "2026-03-01T10:00:00Z",
            RecordingStatus::Error,
        ),
    ] {
        let mut r = sample_recording(id);
        r.title = title.into();
        r.created_at = created.into();
        r.status = status;
        db.insert_recording(&r).unwrap();
    }
    db.replace_segments(
        "r1",
        "parakeet-tdt-0.6b-v2",
        Some("en"),
        &[
            seg(0, 0.0, "gravity pulls the apples down", Some(0)),
            seg(1, 4.0, "the moon orbits the earth", Some(0)),
            seg(2, 8.0, "apples fall again", Some(0)),
        ],
    )
    .unwrap();
    db.add_speaker("r1", 0).unwrap();
    db.name_speaker("r1", 0, "Sara", None, false).unwrap();
    let analysis: Analysis = serde_json::from_value(serde_json::json!({
        "title": "Gravity",
        "summary": "Why apples fall.",
        "keyPoints": ["things fall"],
        "chapters": [{"title": "Apples", "startSegment": 0, "endSegment": 2}],
        "tags": [{"name": "Gravity", "segments": [0, 2]}],
        "actionItems": [],
        "model": "m",
        "createdAt": "2026-01-01T11:00:00Z"
    }))
    .unwrap();
    db.save_analysis("r1", &analysis).unwrap();
    db.conn
        .execute(
            "UPDATE recordings SET blurb = ?2 WHERE id = ?1",
            ["r2", "weekly planning"],
        )
        .unwrap();
    db.add_note("r1", 0.0, 4.0, "remember Newton", None)
        .unwrap();
    db.add_task(
        &TaskFields {
            title: "Read chapter 2".into(),
            ..Default::default()
        },
        Some("r1"),
        Some(4.0),
    )
    .unwrap();
    db.save_doc(&Doc {
        id: "d1".into(),
        recording_id: "r1".into(),
        title: "Quiz".into(),
        prompt: "make a quiz".into(),
        html: "<h1>Quiz</h1>".into(),
        model: "m".into(),
        created_at: "2026-01-02T00:00:00Z".into(),
        updated_at: "2026-01-02T00:00:00Z".into(),
        speakers: vec![],
    })
    .unwrap();
    let thread = db.create_thread(Some("r1"), "Apples?").unwrap();
    let attachment = ChatAttachment {
        id: "a1".into(),
        kind: "image".into(),
        name: "board.png".into(),
        mime: "image/png".into(),
        size_bytes: 3,
        duration_sec: None,
        path: dir
            .join("attachments/a1.png")
            .to_string_lossy()
            .into_owned(),
        text: Some("a whiteboard".into()),
        text_model: None,
    };
    db.add_attachment(&attachment).unwrap();
    db.add_chat(&ChatMessage {
        id: "m1".into(),
        recording_id: Some("r1".into()),
        thread_id: thread.id.clone(),
        role: "user".into(),
        content: "why do apples fall?".into(),
        created_at: "2026-01-03T00:00:00Z".into(),
        model: None,
        attachments: vec![attachment],
        context_note: None,
    })
    .unwrap();
    let slide_dir = dir.join("library/r1/slides");
    std::fs::create_dir_all(&slide_dir).unwrap();
    std::fs::write(slide_dir.join("s1.jpg"), JPEG).unwrap();
    db.add_slide(&Slide {
        id: "s1".into(),
        recording_id: "r1".into(),
        idx: 0,
        image_path: slide_dir.join("s1.jpg").to_string_lossy().into_owned(),
        width: 640,
        height: 360,
        hash: "00".into(),
        origin: "manual".into(),
        hidden: false,
        appearances: vec![Appearance {
            start: 0.0,
            end: 8.0,
        }],
        created_at: "2026-01-01T10:30:00Z".into(),
    })
    .unwrap();
}

const SETTINGS: &str = r#"{"transcriptionLanguage":"en","mcp":{"enabled":true}}"#;

fn library() -> (tempfile::TempDir, DbBackend) {
    let dir = tempfile::tempdir().unwrap();
    build_library(dir.path(), SETTINGS);
    let backend = DbBackend::new(dir.path().to_path_buf());
    (dir, backend)
}

fn invalid<T: std::fmt::Debug>(r: Result<T, McpFail>) -> String {
    match r {
        Err(McpFail::Invalid(msg)) => msg,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

fn ids(page: &wwta_mcp::types::Page<wwta_mcp::types::RecordingOut>) -> Vec<&str> {
    page.items.iter().map(|r| r.id.as_str()).collect()
}

#[tokio::test]
async fn lists_filters_and_pages_recordings() {
    let (_dir, b) = library();
    let all = b.list_recordings(ListRecordings::default()).await.unwrap();
    assert_eq!(ids(&all), ["r3", "r2", "r1"], "newest first");
    assert_eq!(all.total, 3);
    assert_eq!(all.next_cursor, None);
    let r1 = &all.items[2];
    assert_eq!(r1.segment_count, 3);
    assert!(r1.has_analysis);
    assert_eq!(r1.topics, ["Gravity"]);

    let q = |f: fn(&mut ListRecordings)| {
        let mut q = ListRecordings::default();
        f(&mut q);
        q
    };
    let ready = b
        .list_recordings(q(|q| q.status = Some("ready".into())))
        .await
        .unwrap();
    assert_eq!(ids(&ready), ["r1"]);
    let words = b
        .list_recordings(q(|q| q.query = Some("WEEKLY".into())))
        .await
        .unwrap();
    assert_eq!(ids(&words), ["r2"], "matches the blurb, ignoring case");
    let title = b
        .list_recordings(q(|q| q.query = Some("physics lec".into())))
        .await
        .unwrap();
    assert_eq!(ids(&title), ["r1"]);
    let topic = b
        .list_recordings(q(|q| q.topic = Some("gravity".into())))
        .await
        .unwrap();
    assert_eq!(ids(&topic), ["r1"]);

    let first = b.list_recordings(q(|q| q.limit = Some(2))).await.unwrap();
    assert_eq!(ids(&first), ["r3", "r2"]);
    assert_eq!(first.total, 3);
    let next = first.next_cursor.clone().expect("a next page");
    let second = b
        .list_recordings(ListRecordings {
            limit: Some(2),
            cursor: Some(next),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&second), ["r1"]);
    assert_eq!(second.next_cursor, None);

    invalid(
        b.list_recordings(q(|q| q.cursor = Some("abc".into())))
            .await,
    );
    invalid(
        b.list_recordings(q(|q| q.status = Some("done".into())))
            .await,
    );
}

#[tokio::test]
async fn serves_every_read() {
    let (dir, b) = library();

    let status = b.status().await.unwrap();
    assert_eq!(status.recordings, 3);
    assert!(!status.app_running);
    assert_eq!(status.default_language, "en");
    assert!(status.speech_models_installed.is_empty());

    let detail = b.recording("r1").await.unwrap();
    assert_eq!(detail.recording.title, "Physics lecture");
    assert_eq!(detail.summary.as_deref(), Some("Why apples fall."));
    assert_eq!(detail.chapters, 1);
    assert_eq!(detail.notes, 1);
    assert_eq!(detail.slides, 1);
    assert_eq!(detail.docs.len(), 1);
    assert_eq!(detail.docs[0].title, "Quiz");
    assert_eq!(detail.speakers.len(), 1);
    assert_eq!(detail.speakers[0].name, "Sara");
    assert!(!detail.semantic_search);
    assert!(detail.job.is_none());
    let json = serde_json::to_string(&detail).unwrap();
    assert!(!json.contains("/tmp/a.mp3"), "no file paths: {json}");
    invalid(b.recording("nope").await);

    let (segments, speakers) = b.segments("r1").await.unwrap();
    assert_eq!(segments.len(), 3);
    assert_eq!(speakers[0].name, "Sara");
    invalid(b.segments("nope").await);

    let hits = b
        .search(SearchIn {
            query: "apples".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(!hits.is_empty());
    assert!(hits.iter().all(|h| h.recording_id == "r1"), "{hits:?}");
    let none = b
        .search(SearchIn {
            query: "apples".into(),
            recording_id: Some("r2".into()),
            limit: None,
        })
        .await
        .unwrap();
    assert!(none.is_empty());
    b.related("r1", 0, 5).await.unwrap();
    invalid(b.related("nope", 0, 5).await);

    let topics = b.topics().await.unwrap();
    assert!(topics.iter().any(|t| t.name == "Gravity"), "{topics:?}");
    assert!(!b.topic_segments("Gravity").await.unwrap().is_empty());

    assert_eq!(
        b.analysis("r1").await.unwrap().unwrap().summary,
        "Why apples fall."
    );
    assert!(b.analysis("r2").await.unwrap().is_none());
    invalid(b.analysis("nope").await);

    let sp = b.speakers("r1").await.unwrap();
    assert_eq!(sp.speakers.len(), 1);
    assert!(b.speaker_profiles().await.unwrap().is_empty());

    let slides = b.slides("r1").await.unwrap();
    assert_eq!(slides.len(), 1);
    assert_eq!(slides[0].image_path, "", "no library paths");
    assert_eq!(slides[0].appearances.len(), 1);
    let image = b.slide_image("s1").await.unwrap();
    assert_eq!(image.mime, "image/jpeg");
    assert_eq!(image.data, JPEG);
    invalid(b.slide_image("nope").await);

    let all_notes = b.notes(None).await.unwrap();
    assert_eq!(all_notes.len(), 1);
    let notes = b.notes(Some("r1")).await.unwrap();
    assert_eq!(notes[0].note.body, "remember Newton");
    assert_eq!(notes[0].recording_title, "Physics lecture");
    assert!(b.notes(Some("r2")).await.unwrap().is_empty());

    let tasks = b.tasks().await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].title, "Read chapter 2");

    assert_eq!(b.docs("r1").await.unwrap().len(), 1);
    assert_eq!(b.doc("d1").await.unwrap().html, "<h1>Quiz</h1>");
    invalid(b.doc("nope").await);

    let threads = b.threads(Some("r1")).await.unwrap();
    assert_eq!(threads.len(), 1);
    assert!(
        b.threads(None).await.unwrap().is_empty(),
        "library-wide only"
    );
    let messages = b.thread_messages(&threads[0].id).await.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].attachments[0].path, "", "no library paths");
    assert_eq!(
        messages[0].attachments[0].text.as_deref(),
        Some("a whiteboard")
    );
    invalid(b.thread_messages("nope").await);

    let models = b.speech_models().await.unwrap();
    assert!(!models.is_empty());
    assert!(models.iter().all(|m| m.install_dir.is_empty()));
    let models_json = serde_json::to_string(&models).unwrap();
    assert!(
        !models_json.contains(&*dir.path().to_string_lossy()),
        "no data dir paths"
    );
}

fn export_in(format: &str, path: Option<String>, overwrite: bool) -> ExportIn {
    ExportIn {
        recording_id: "r1".into(),
        format: format.into(),
        options: None,
        path,
        overwrite,
    }
}

#[tokio::test]
async fn exports_inline_and_to_a_path() {
    let (dir, b) = library();
    let txt = b.export(export_in("txt", None, false)).await.unwrap();
    assert_eq!(txt.format, "txt");
    assert_eq!(txt.path, None);
    let text = txt.text.unwrap();
    assert!(text.contains("gravity pulls the apples down"), "{text}");
    assert_eq!(txt.bytes, text.len());
    let csv = b.export(export_in("csv", None, false)).await.unwrap();
    assert!(!csv.text.unwrap().starts_with('\u{feff}'));
    b.export(export_in("md", None, false)).await.unwrap();
    invalid(b.export(export_in("docx", None, false)).await);
    invalid(b.export(export_in("odt", None, false)).await);

    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("lecture.docx");
    let target_s = target.to_string_lossy().into_owned();
    let docx = b
        .export(export_in("docx", Some(target_s.clone()), false))
        .await
        .unwrap();
    assert_eq!(docx.path.as_deref(), Some(target_s.as_str()));
    assert!(docx.text.is_none());
    assert!(docx.bytes > 0);
    assert_eq!(
        std::fs::metadata(&target).unwrap().len() as usize,
        docx.bytes
    );
    let again = invalid(
        b.export(export_in("docx", Some(target_s.clone()), false))
            .await,
    );
    assert!(again.contains("overwrite"), "{again}");
    b.export(export_in("docx", Some(target_s), true))
        .await
        .unwrap();
    invalid(
        b.export(export_in("txt", Some("relative.txt".into()), false))
            .await,
    );
    invalid(
        b.export(export_in(
            "txt",
            Some(
                out.path()
                    .join("missing/x.txt")
                    .to_string_lossy()
                    .into_owned(),
            ),
            false,
        ))
        .await,
    );
    invalid(
        b.export(export_in(
            "txt",
            Some(out.path().to_string_lossy().into_owned()),
            true,
        ))
        .await,
    );

    // never into the app's own data folder, even with overwrite
    for name in ["settings.json", "library.sqlite", "new.txt"] {
        let inside = dir.path().join(name).to_string_lossy().into_owned();
        let msg = invalid(b.export(export_in("txt", Some(inside), true)).await);
        assert!(msg.contains("data folder"), "{msg}");
    }
    assert!(!dir.path().join("new.txt").exists());

    // nor through a link, whether the file itself or the slide images beside a Markdown one
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let settings = dir.path().join("settings.json");
        std::fs::write(&settings, "{}").unwrap();
        for (name, to) in [
            ("l.txt", settings.clone()),
            ("gone.txt", dir.path().join("x")),
        ] {
            let link = out.path().join(name);
            symlink(&to, &link).unwrap();
            let link = link.to_string_lossy().into_owned();
            let msg = invalid(b.export(export_in("txt", Some(link), true)).await);
            assert!(msg.contains("is a link"), "{msg}");
        }
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), "{}");
        assert!(!dir.path().join("x").exists());
    }

    // agents may not change things: writing a file is a change
    std::fs::write(
        dir.path().join("settings.json"),
        r#"{"mcp":{"enabled":true,"allowWrite":false}}"#,
    )
    .unwrap();
    let read_only = DbBackend::new(dir.path().to_path_buf());
    let r = read_only
        .export(export_in(
            "txt",
            Some(out.path().join("t.txt").to_string_lossy().into_owned()),
            false,
        ))
        .await;
    assert!(
        matches!(r, Err(McpFail::Disabled(m)) if m == WRITE_OFF),
        "{r:?}"
    );
    assert!(!out.path().join("t.txt").exists());
    read_only
        .export(export_in("txt", None, false))
        .await
        .expect("inline exports stay available");
}

#[tokio::test]
async fn opens_the_library_read_only() {
    let (dir, b) = library();
    let db_path = dir.path().join("library.sqlite");
    let before = std::fs::read(&db_path).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o444)).unwrap();
    }
    b.status().await.unwrap();
    b.list_recordings(ListRecordings::default()).await.unwrap();
    b.recording("r1").await.unwrap();
    b.tasks().await.unwrap();
    b.export(export_in("md", None, false)).await.unwrap();
    assert_eq!(
        std::fs::read(&db_path).unwrap(),
        before,
        "reads leave the library as it was"
    );
}

#[tokio::test]
async fn without_a_library_reads_are_empty() {
    let dir = tempfile::tempdir().unwrap();
    let b = DbBackend::new(dir.path().to_path_buf());
    assert_eq!(
        b.list_recordings(ListRecordings::default())
            .await
            .unwrap()
            .total,
        0
    );
    assert!(b.tasks().await.unwrap().is_empty());
    invalid(b.recording("r1").await);
    assert!(
        !dir.path().join("library.sqlite").exists(),
        "nothing created"
    );
}

#[tokio::test]
async fn an_older_library_asks_to_open_the_app() {
    let dir = tempfile::tempdir().unwrap();
    {
        let db = Db::open(&dir.path().join("library.sqlite")).unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        db.conn
            .execute_batch("ALTER TABLE recordings DROP COLUMN language")
            .unwrap();
    }
    let b = DbBackend::new(dir.path().to_path_buf());
    let r = b.list_recordings(ListRecordings::default()).await;
    match r {
        Err(McpFail::Failed(msg)) => assert!(msg.contains("Open the app once"), "{msg}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn jobs_writes_and_ai_need_the_app() {
    let (_dir, b) = library();
    fn needs_app<T: std::fmt::Debug>(r: Result<T, McpFail>) {
        assert!(matches!(r, Err(McpFail::NeedsApp(_))), "{r:?}");
        let msg = r.unwrap_err().to_string();
        assert!(
            msg.starts_with("What Was That About isn't running. Open it to "),
            "{msg}"
        );
    }
    let key = JobKey {
        kind: JobKind::Transcription,
        id: "r1".into(),
    };
    let ct = CancellationToken::new;
    assert!(b.jobs().await.unwrap().is_empty());
    needs_app(b.job(&key).await);
    needs_app(b.job_changed(&key, Duration::from_millis(10)).await);
    needs_app(b.cancel_job(&key).await);
    needs_app(b.import_files(vec!["/x.mp3".into()]).await);
    needs_app(b.import_url("https://example.com/x".into(), None).await);
    needs_app(b.moodle_sites().await);
    needs_app(b.moodle_courses("s").await);
    needs_app(b.moodle_recordings("s", 1).await);
    needs_app(b.moodle_import("s", 1, vec!["i".into()]).await);
    needs_app(b.transcribe("r1", None, None).await);
    needs_app(b.detect_speakers("r1").await);
    needs_app(b.scan_slides("r1").await);
    needs_app(b.install_model("parakeet-tdt-0.6b-v2").await);
    needs_app(b.rename_recording("r1", "x").await);
    needs_app(b.update_segment("r1", 0, "x").await);
    needs_app(b.rename_speaker("r1", 0, "x").await);
    needs_app(b.merge_speakers("r1", 0, 1).await);
    needs_app(b.add_note(NoteIn::default()).await);
    needs_app(b.update_note("n", "x").await);
    needs_app(b.delete_note("n").await);
    needs_app(b.create_task(TaskIn::default()).await);
    needs_app(b.update_task("t", TaskPatch::default()).await);
    needs_app(b.set_task_done("t", true).await);
    needs_app(b.delete_task("t").await);
    needs_app(b.add_action_items("r1", None).await);
    needs_app(b.analyze("r1", ct()).await);
    needs_app(b.fix_transcript("r1", ct()).await);
    needs_app(b.ask(AskIn::default(), ct()).await);
    needs_app(b.generate_doc(DocIn::default(), ct()).await);
    needs_app(b.revise_doc("d1", "x", ct()).await);
    needs_app(b.name_speakers("r1", CancellationToken::new()).await);
    needs_app(b.index_embeddings("r1", CancellationToken::new()).await);
    let msg = b
        .transcribe("r1", None, None)
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        msg,
        "What Was That About isn't running. Open it to transcribe."
    );
}
