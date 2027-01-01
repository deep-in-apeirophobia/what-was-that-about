//! The catalogue end to end: an rmcp client over an in-process duplex pipe against
//! `WwtaServer<FakeBackend>`.
//!
//! `UPDATE_SNAPSHOTS=1 cargo test -p wwta-mcp --test catalogue` rewrites
//! `tests/snapshots/tools.json` after a deliberate catalogue change.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientRequest, GetPromptRequestParams,
    ProgressNotificationParam, ReadResourceRequestParams, Request, ResourceContents, ServerResult,
};
use rmcp::service::{NotificationContext, PeerRequestOptions, RunningService};
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{json, Value};
use wwta_mcp::error::{AI_OFF, WRITE_OFF};
use wwta_mcp::testing::{
    FakeBackend, DOC, LIBRARY_DIR, MCP_TOKEN, MODEL, OPENROUTER_KEY, R1, R2, SLIDE, THREAD,
};
use wwta_mcp::types::{JobKind, JobOut};
use wwta_mcp::WwtaServer;

/// A client that keeps the progress notifications it receives.
#[derive(Clone, Default)]
struct Client {
    progress: Arc<Mutex<Vec<ProgressNotificationParam>>>,
}

impl ClientHandler for Client {
    async fn on_progress(
        &self,
        params: ProgressNotificationParam,
        _context: NotificationContext<RoleClient>,
    ) {
        self.progress.lock().unwrap().push(params);
    }
}

type Conn = RunningService<RoleClient, Client>;

async fn connect(backend: Arc<FakeBackend>) -> (Conn, Client) {
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let server = WwtaServer::new(backend);
    tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server starts");
        let _ = running.waiting().await;
    });
    let handler = Client::default();
    let client = handler
        .clone()
        .serve(client_io)
        .await
        .expect("client connects");
    (client, handler)
}

fn params(name: &str, args: Value) -> CallToolRequestParams {
    let p = CallToolRequestParams::new(name.to_string());
    match args {
        Value::Object(m) => p.with_arguments(m),
        _ => p,
    }
}

async fn call(c: &Conn, name: &str, args: Value) -> CallToolResult {
    c.call_tool(params(name, args))
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// A successful call's structured content.
async fn ok(c: &Conn, name: &str, args: Value) -> Value {
    let r = call(c, name, args).await;
    assert_ne!(r.is_error, Some(true), "{name} failed: {r:?}");
    assert!(
        r.content.first().and_then(|b| b.as_text()).is_some(),
        "{name}: text rendering"
    );
    r.structured_content
        .unwrap_or_else(|| panic!("{name}: no structured content"))
}

/// A failed call's message.
async fn err(c: &Conn, name: &str, args: Value) -> String {
    let r = call(c, name, args).await;
    assert_eq!(r.is_error, Some(true), "{name} should fail: {r:?}");
    text(&r)
}

fn text(r: &CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|b| b.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

const READ_TOOLS: &[&str] = &[
    "get_status",
    "list_recordings",
    "get_recording",
    "get_transcript",
    "search",
    "related_segments",
    "list_topics",
    "get_topic",
    "get_analysis",
    "list_speakers",
    "list_voice_profiles",
    "list_slides",
    "get_slide_image",
    "list_notes",
    "list_tasks",
    "list_docs",
    "get_doc",
    "list_chats",
    "get_chat",
    "list_speech_models",
    "export_transcript",
    "list_jobs",
    "get_job",
    "wait_for_job",
    "list_moodle_sites",
    "list_moodle_courses",
    "list_moodle_recordings",
];
const WRITE_TOOLS: &[&str] = &[
    "import_recordings",
    "import_url",
    "import_moodle_recordings",
    "transcribe",
    "detect_speakers",
    "scan_slides",
    "install_speech_model",
    "cancel_job",
    "rename_recording",
    "edit_segment",
    "rename_speaker",
    "merge_speakers",
    "add_note",
    "update_note",
    "delete_note",
    "create_task",
    "update_task",
    "set_task_done",
    "delete_task",
    "add_action_items_to_tasks",
    "export_slides",
];
const AI_TOOLS: &[&str] = &[
    "analyze_recording",
    "fix_transcript",
    "name_speakers",
    "ask",
    "generate_doc",
    "revise_doc",
    "enable_semantic_search",
];

fn sorted(lists: &[&[&str]]) -> Vec<String> {
    let mut v: Vec<String> = lists
        .iter()
        .flat_map(|l| l.iter().map(|s| s.to_string()))
        .collect();
    v.sort();
    v
}

async fn listed(c: &Conn) -> Vec<String> {
    c.list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect()
}

#[tokio::test]
async fn tools_list_matches_the_design_and_the_snapshot() {
    let (c, _) = connect(Arc::new(FakeBackend::new())).await;
    let tools = c.list_all_tools().await.unwrap();
    let names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    assert_eq!(names, sorted(&[READ_TOOLS, WRITE_TOOLS, AI_TOOLS]));

    let hint = |name: &str| {
        tools
            .iter()
            .find(|t| t.name == name)
            .and_then(|t| t.annotations.clone())
            .unwrap_or_else(|| panic!("{name} has annotations"))
    };
    for t in READ_TOOLS.iter().filter(|t| **t != "export_transcript") {
        assert_eq!(hint(t).read_only_hint, Some(true), "{t} is read-only");
    }
    // listed with the reads, but it can replace a file
    let export = hint("export_transcript");
    assert_eq!(export.read_only_hint, Some(false));
    assert_eq!(export.destructive_hint, Some(true));
    assert_eq!(hint("transcribe").destructive_hint, Some(true));
    for t in WRITE_TOOLS.iter().chain(AI_TOOLS) {
        assert_eq!(hint(t).read_only_hint, Some(false), "{t} writes");
        assert!(
            hint(t).destructive_hint.is_some(),
            "{t}: destructiveHint set"
        );
    }
    for t in ["merge_speakers", "delete_note", "delete_task", "transcribe"] {
        assert_eq!(hint(t).destructive_hint, Some(true), "{t} is destructive");
    }
    for t in [
        "cancel_job",
        "rename_recording",
        "edit_segment",
        "rename_speaker",
        "update_note",
        "delete_note",
        "update_task",
        "set_task_done",
        "delete_task",
    ] {
        assert_eq!(hint(t).idempotent_hint, Some(true), "{t} is idempotent");
    }
    for t in AI_TOOLS {
        let d = tools
            .iter()
            .find(|x| x.name == *t)
            .unwrap()
            .description
            .clone()
            .unwrap();
        assert!(
            d.starts_with("Uses the app's AI provider; may cost money"),
            "{t}: {d}"
        );
    }
    for t in &tools {
        if t.name != "get_slide_image" {
            let schema = t
                .output_schema
                .as_ref()
                .unwrap_or_else(|| panic!("{}: outputSchema", t.name));
            assert_eq!(
                schema.get("type"),
                Some(&json!("object")),
                "{}: object output",
                t.name
            );
        }
    }
    // schemars' numeric formats (uint32, double…) are gone: validating clients warn on them
    let all = serde_json::to_string(&tools).unwrap();
    for f in ["\"uint", "\"int32", "\"int64", "\"double", "\"float"] {
        assert!(
            !all.contains(&format!("\"format\":{f}")),
            "format {f} left in a schema"
        );
    }
    assert!(tools
        .iter()
        .find(|t| t.name == "get_doc")
        .unwrap()
        .description
        .as_deref()
        .unwrap()
        .contains("untrusted"));

    let actual = serde_json::to_string_pretty(&tools).unwrap() + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/snapshots/tools.json");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
        std::fs::write(path, &actual).unwrap();
    }
    let expected = std::fs::read_to_string(path)
        .expect("tests/snapshots/tools.json (run with UPDATE_SNAPSHOTS=1 to create it)");
    // as values: the order of object keys depends on whether a dependency turns on serde_json's
    // `preserve_order`
    let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap();
    assert!(
        parse(&expected) == parse(&actual),
        "tools/list changed; if that's deliberate, rerun with UPDATE_SNAPSHOTS=1"
    );
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn server_info_and_instructions() {
    let (c, _) = connect(Arc::new(FakeBackend::new())).await;
    let info = c.peer_info().unwrap();
    assert_eq!(info.server_info.as_ref().unwrap().name, "wwta");
    let i = info.instructions.clone().unwrap();
    for needle in [
        "get_status",
        "list_recordings",
        "get_transcript",
        "[segmentId]",
        "wait_for_job",
    ] {
        assert!(i.contains(needle), "instructions mention {needle}");
    }
    let caps = &info.capabilities;
    assert!(caps.tools.is_some() && caps.resources.is_some() && caps.prompts.is_some());
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn write_and_ai_switches_hide_and_refuse_tools() {
    let backend = Arc::new(FakeBackend::new().with_access(false, false, true));
    let (c, _) = connect(backend.clone()).await;
    assert_eq!(listed(&c).await, sorted(&[READ_TOOLS]));
    assert_eq!(
        err(&c, "transcribe", json!({"recordingId": R1})).await,
        WRITE_OFF
    );
    assert_eq!(
        err(&c, "delete_task", json!({"taskId": "x"})).await,
        WRITE_OFF
    );
    assert_eq!(
        err(&c, "analyze_recording", json!({"recordingId": R1})).await,
        AI_OFF
    );
    // a read tool that would write a file
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.txt");
    let msg = err(
        &c,
        "export_transcript",
        json!({"recordingId": R1, "format": "txt", "path": path}),
    )
    .await;
    assert_eq!(msg, WRITE_OFF);
    assert!(!path.exists());
    assert!(
        backend.calls().is_empty(),
        "nothing ran: {:?}",
        backend.calls()
    );

    // access is read per request: turning writes on lists them at once
    backend.set_access(wwta_mcp::Access {
        write: true,
        ai: false,
        app_running: true,
    });
    assert_eq!(listed(&c).await, sorted(&[READ_TOOLS, WRITE_TOOLS]));
    assert_eq!(err(&c, "ask", json!({"question": "hi"})).await, AI_OFF);

    // AI on but changes off: the AI tools save what they make, so they stay off too
    backend.set_access(wwta_mcp::Access {
        write: false,
        ai: true,
        app_running: true,
    });
    assert_eq!(listed(&c).await, sorted(&[READ_TOOLS]));
    assert_eq!(
        err(&c, "fix_transcript", json!({"recordingId": R1})).await,
        WRITE_OFF
    );
    // both on: everything
    backend.set_access(wwta_mcp::Access {
        write: true,
        ai: true,
        app_running: true,
    });
    assert_eq!(
        listed(&c).await,
        sorted(&[READ_TOOLS, WRITE_TOOLS, AI_TOOLS])
    );
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn writes_need_the_app() {
    let backend = Arc::new(FakeBackend::new().with_access(true, true, false));
    let (c, _) = connect(backend.clone()).await;
    let msg = err(
        &c,
        "rename_recording",
        json!({"recordingId": R1, "title": "x"}),
    )
    .await;
    assert_eq!(
        msg,
        "What Was That About isn't running. Open it to make changes."
    );
    let msg = err(&c, "ask", json!({"question": "hi"})).await;
    assert!(msg.contains("isn't running"), "{msg}");
    // reads still work
    ok(&c, "list_recordings", json!({})).await;
    assert!(backend.calls().is_empty());
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn read_tools() {
    let (c, _) = connect(Arc::new(FakeBackend::new())).await;

    let s = ok(&c, "get_status", json!({})).await;
    assert_eq!(s["recordings"], 2);
    assert_eq!(s["access"], json!({"write": true, "ai": true}));

    let page = ok(&c, "list_recordings", json!({})).await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"][0]["id"], R2, "newest first");
    let page = ok(&c, "list_recordings", json!({"limit": 1})).await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let next = page["nextCursor"].as_str().unwrap().to_string();
    let page = ok(&c, "list_recordings", json!({"limit": 1, "cursor": next})).await;
    assert_eq!(page["items"][0]["id"], R1);
    assert!(page["nextCursor"].is_null());
    let page = ok(&c, "list_recordings", json!({"query": "biology"})).await;
    assert_eq!(page["total"], 1);

    let r = ok(&c, "get_recording", json!({"recordingId": R1})).await;
    assert_eq!(r["id"], R1);
    assert_eq!(r["segmentCount"], 4);
    assert_eq!(r["notes"], 1);
    assert_eq!(r["slides"], 1);
    assert_eq!(r["docs"][0]["id"], DOC);
    assert_eq!(r["speakers"][1]["name"], "Speaker 2");
    assert!(err(&c, "get_recording", json!({"recordingId": "nope"}))
        .await
        .contains("nope"));

    let hits = ok(&c, "search", json!({"query": "photosynthesis"})).await;
    assert!(!hits["hits"].as_array().unwrap().is_empty());
    assert!(err(&c, "search", json!({"query": "  "}))
        .await
        .contains("empty"));
    ok(
        &c,
        "related_segments",
        json!({"recordingId": R1, "segmentId": 1}),
    )
    .await;

    let topics = ok(&c, "list_topics", json!({})).await;
    assert_eq!(topics["topics"][0]["name"], "photosynthesis");
    let t = ok(&c, "get_topic", json!({"topic": "photosynthesis"})).await;
    assert_eq!(t["hits"].as_array().unwrap().len(), 2);

    let a = ok(&c, "get_analysis", json!({"recordingId": R1})).await;
    assert_eq!(a["analysis"]["actionItems"].as_array().unwrap().len(), 2);
    let a = ok(&c, "get_analysis", json!({"recordingId": R2})).await;
    assert!(a["analysis"].is_null());

    let sp = ok(&c, "list_speakers", json!({"recordingId": R1})).await;
    assert_eq!(sp["speakers"].as_array().unwrap().len(), 2);
    assert_eq!(sp["turns"].as_array().unwrap().len(), 4);
    ok(&c, "list_voice_profiles", json!({})).await;

    let slides = ok(&c, "list_slides", json!({"recordingId": R1})).await;
    assert_eq!(slides["slides"][0]["id"], SLIDE);
    let img = call(&c, "get_slide_image", json!({"slideId": SLIDE})).await;
    assert_ne!(img.is_error, Some(true));
    let i = img.content[0].as_image().expect("image content");
    assert_eq!(i.mime_type, "image/png");

    let notes = ok(&c, "list_notes", json!({})).await;
    let n = &notes["notes"][0];
    assert_eq!(
        (n["fromSegment"].clone(), n["toSegment"].clone()),
        (json!(1), json!(2))
    );
    assert_eq!(n["recordingTitle"], "Biology lecture");

    let tasks = ok(&c, "list_tasks", json!({"done": false})).await;
    assert_eq!(tasks["tasks"].as_array().unwrap().len(), 1);
    let tasks = ok(&c, "list_tasks", json!({"done": true})).await;
    assert!(tasks["tasks"].as_array().unwrap().is_empty());

    let docs = ok(&c, "list_docs", json!({"recordingId": R1})).await;
    assert_eq!(docs["docs"][0]["title"], "Quiz");
    assert!(docs["docs"][0].get("html").is_none());
    let d = ok(&c, "get_doc", json!({"docId": DOC})).await;
    assert!(d["html"].as_str().unwrap().contains("<h1>Quiz"));

    let chats = ok(&c, "list_chats", json!({"recordingId": R1})).await;
    assert_eq!(chats["threads"][0]["id"], THREAD);
    let chat = ok(&c, "get_chat", json!({"threadId": THREAD})).await;
    assert_eq!(
        chat["messages"][0]["attachments"][0],
        json!({"kind": "audio", "text": "what is ATP"})
    );

    let m = ok(&c, "list_speech_models", json!({})).await;
    assert_eq!(m["models"][0]["id"], MODEL);
    assert!(m["models"][0].get("installDir").is_none());

    let x = ok(
        &c,
        "export_transcript",
        json!({"recordingId": R1, "format": "srt"}),
    )
    .await;
    assert!(x["text"].as_str().unwrap().contains("photosynthesis"));
    assert!(err(
        &c,
        "export_transcript",
        json!({"recordingId": R1, "format": "pdf"})
    )
    .await
    .contains("path"));
    assert!(err(
        &c,
        "export_transcript",
        json!({"recordingId": R1, "format": "odt"})
    )
    .await
    .contains("unknown format"));

    let jobs = ok(&c, "list_jobs", json!({})).await;
    assert_eq!(jobs["jobs"], json!([]));
    let j = ok(&c, "get_job", json!({"kind": "transcription", "id": R1})).await;
    assert_eq!(j["state"], "idle");
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn export_to_a_file() {
    let backend = Arc::new(FakeBackend::new());
    let (c, _) = connect(backend.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lecture.md");
    let x = ok(
        &c,
        "export_transcript",
        json!({"recordingId": R1, "format": "md", "path": path}),
    )
    .await;
    assert_eq!(x["path"], json!(path));
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("photosynthesis"));
    // no silent overwrite
    let msg = err(
        &c,
        "export_transcript",
        json!({"recordingId": R1, "format": "md", "path": path}),
    )
    .await;
    assert!(msg.contains("overwrite"), "{msg}");
    ok(
        &c,
        "export_transcript",
        json!({"recordingId": R1, "format": "md", "path": path, "overwrite": true}),
    )
    .await;
    let msg = err(
        &c,
        "export_transcript",
        json!({"recordingId": R1, "format": "md", "path": "rel/x.md"}),
    )
    .await;
    assert!(msg.contains("absolute"), "{msg}");
    let missing = dir.path().join("no-such-dir").join("x.md");
    let msg = err(
        &c,
        "export_transcript",
        json!({"recordingId": R1, "format": "md", "path": missing}),
    )
    .await;
    assert!(msg.contains("doesn't exist"), "{msg}");
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn transcript_pages() {
    let (c, _) = connect(Arc::new(FakeBackend::new())).await;
    let t = ok(&c, "get_transcript", json!({"recordingId": R1})).await;
    assert_eq!(t["totalSegments"], 4);
    assert_eq!(t["returned"], 4);
    assert!(t["nextSegment"].is_null());
    let page = t["text"].as_str().unwrap();
    assert!(page.starts_with("[0] (0:00) Dr. Ahmadi: Today"), "{page}");
    assert!(page.contains("[2] (0:20) Speaker 2: Remember"), "{page}");

    // one line is ~50 chars: a 60-char page holds one, then continues
    let t = ok(
        &c,
        "get_transcript",
        json!({"recordingId": R1, "maxChars": 60}),
    )
    .await;
    assert_eq!(t["returned"], 1);
    assert_eq!(t["nextSegment"], 1);
    let r = call(
        &c,
        "get_transcript",
        json!({"recordingId": R1, "maxChars": 60}),
    )
    .await;
    assert!(text(&r).contains("fromSegment=1"));
    let t = ok(
        &c,
        "get_transcript",
        json!({"recordingId": R1, "fromSegment": 3, "maxChars": 60}),
    )
    .await;
    assert_eq!(t["returned"], 1);
    assert!(t["nextSegment"].is_null());

    let t = ok(
        &c,
        "get_transcript",
        json!({"recordingId": R1, "fromSegment": 1, "toSegment": 2, "format": "segments"}),
    )
    .await;
    let segs = t["segments"].as_array().unwrap();
    assert_eq!(segs.len(), 2);
    assert_eq!(segs[0]["id"], 1);
    assert!(segs[0].get("words").is_none());
    assert!(t["text"].is_null());

    let t = ok(
        &c,
        "get_transcript",
        json!({"recordingId": R1, "speakers": [1]}),
    )
    .await;
    assert_eq!(t["returned"], 1);

    assert!(err(
        &c,
        "get_transcript",
        json!({"recordingId": R1, "format": "xml"})
    )
    .await
    .contains("format"));
    assert!(err(
        &c,
        "get_transcript",
        json!({"recordingId": R1, "fromSegment": 3, "toSegment": 1})
    )
    .await
    .contains("after"));
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn write_tools() {
    let backend = Arc::new(FakeBackend::new());
    let (c, _) = connect(backend.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let audio = dir.path().join("talk.mp3");
    std::fs::write(&audio, b"fake").unwrap();

    let r = ok(&c, "import_recordings", json!({"paths": [audio]})).await;
    assert_eq!(r["recordings"][0]["title"], "talk");
    assert!(err(&c, "import_recordings", json!({"paths": ["talk.mp3"]}))
        .await
        .contains("absolute"));
    let missing = dir.path().join("missing.mp3");
    assert!(err(&c, "import_recordings", json!({"paths": [missing]}))
        .await
        .contains("no such file"));
    let r = ok(
        &c,
        "import_url",
        json!({"url": "https://connect.example.edu/p1/", "title": "Week 3"}),
    )
    .await;
    assert_eq!(r["title"], "Week 3");
    assert!(err(&c, "import_url", json!({"url": "file:///etc/passwd"}))
        .await
        .contains("http"));

    let j = ok(
        &c,
        "transcribe",
        json!({"recordingId": R2, "language": "fa"}),
    )
    .await;
    assert_eq!(j["state"], "queued");
    assert_eq!(j["kind"], "transcription");
    ok(&c, "detect_speakers", json!({"recordingId": R1})).await;
    ok(&c, "scan_slides", json!({"recordingId": R1})).await;
    let j = ok(&c, "install_speech_model", json!({"modelId": "parakeet"})).await;
    assert_eq!(j["kind"], "modelInstall");
    let jobs = ok(&c, "list_jobs", json!({})).await;
    assert!(jobs["jobs"].as_array().unwrap().len() >= 4);
    let j = ok(&c, "cancel_job", json!({"kind": "transcription", "id": R2})).await;
    assert_eq!(j["state"], "cancelled");

    let r = ok(
        &c,
        "rename_recording",
        json!({"recordingId": R1, "title": "Bio 101"}),
    )
    .await;
    assert_eq!(r["title"], "Bio 101");
    let s = ok(
        &c,
        "edit_segment",
        json!({"recordingId": R1, "segmentId": 1, "text": "Plants turn light into sugar."}),
    )
    .await;
    assert_eq!(s["text"], "Plants turn light into sugar.");
    let sp = ok(
        &c,
        "rename_speaker",
        json!({"recordingId": R1, "speaker": 1, "name": "Sara"}),
    )
    .await;
    assert_eq!(sp["speakers"][1]["name"], "Sara");
    assert!(err(
        &c,
        "merge_speakers",
        json!({"recordingId": R1, "from": 1, "into": 1})
    )
    .await
    .contains("same"));
    let sp = ok(
        &c,
        "merge_speakers",
        json!({"recordingId": R1, "from": 1, "into": 0}),
    )
    .await;
    assert_eq!(sp["speakers"].as_array().unwrap().len(), 1);

    let n = ok(
        &c,
        "add_note",
        json!({"recordingId": R1, "text": "Key idea", "fromSegment": 2, "toSegment": 3}),
    )
    .await;
    assert_eq!(
        (n["fromSegment"].clone(), n["toSegment"].clone()),
        (json!(2), json!(3))
    );
    let id = n["id"].as_str().unwrap().to_string();
    let n = ok(
        &c,
        "update_note",
        json!({"noteId": id, "text": "Key idea!"}),
    )
    .await;
    assert_eq!(n["body"], "Key idea!");
    assert_eq!(
        ok(&c, "delete_note", json!({"noteId": id})).await,
        json!({"deleted": true})
    );

    let t = ok(&c, "create_task", json!({"text": "Revise", "due": "2027-01-05", "priority": "high", "recordingId": R1, "segmentId": 3})).await;
    assert_eq!(t["start"], 30.0);
    let id = t["id"].as_str().unwrap().to_string();
    let t = ok(&c, "update_task", json!({"taskId": id, "owner": "Me"})).await;
    assert_eq!(t["title"], "Revise", "fields left out keep their value");
    assert_eq!(t["owner"], "Me");
    assert_eq!(t["priority"], "high");
    let t = ok(&c, "update_task", json!({"taskId": id, "owner": ""})).await;
    assert!(t["owner"].is_null());
    let t = ok(&c, "set_task_done", json!({"taskId": id, "done": true})).await;
    assert_eq!(t["done"], true);
    ok(&c, "delete_task", json!({"taskId": id})).await;
    assert!(err(&c, "update_task", json!({"taskId": id}))
        .await
        .contains("no task"));

    let added = ok(
        &c,
        "add_action_items_to_tasks",
        json!({"recordingId": R1, "indexes": [1]}),
    )
    .await;
    assert_eq!(added["tasks"][0]["title"], "Hand in the lab report");

    let pdf = dir.path().join("slides.pdf");
    let x = ok(&c, "export_slides", json!({"recordingId": R1, "path": pdf})).await;
    assert_eq!(x["path"], json!(pdf));
    assert!(
        err(&c, "export_slides", json!({"recordingId": R1, "path": pdf}))
            .await
            .contains("overwrite")
    );
    assert!(err(
        &c,
        "export_slides",
        json!({"recordingId": R1, "path": pdf, "format": "gif", "overwrite": true})
    )
    .await
    .contains("format"));

    let calls = backend.calls();
    assert!(
        calls.contains(&"transcribe rec-sync  fa".to_string()),
        "{calls:?}"
    );
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn ai_tools() {
    let backend = Arc::new(FakeBackend::new());
    let (c, _) = connect(backend.clone()).await;
    let a = ok(&c, "analyze_recording", json!({"recordingId": R1})).await;
    assert_eq!(a["title"], "Photosynthesis");
    let f = ok(&c, "fix_transcript", json!({"recordingId": R1})).await;
    assert_eq!(f["changed"], 1);
    let s = ok(&c, "name_speakers", json!({"recordingId": R1})).await;
    assert_eq!(s["speakers"][1]["name"], "Sara");
    let a = ok(
        &c,
        "ask",
        json!({"question": "What is ATP?", "recordingId": R1}),
    )
    .await;
    assert_eq!(a["answer"], "You asked: What is ATP?");
    let d = ok(
        &c,
        "generate_doc",
        json!({"recordingId": R1, "prompt": "A study guide"}),
    )
    .await;
    assert_eq!(d, json!({"docId": "doc-generated", "title": "Study guide"}));
    let d = ok(
        &c,
        "revise_doc",
        json!({"docId": DOC, "instruction": "harder"}),
    )
    .await;
    assert_eq!(d["docId"], DOC);
    let i = ok(&c, "enable_semantic_search", json!({"recordingId": R1})).await;
    assert_eq!(i, json!({"indexed": true}));
    let r = ok(&c, "get_recording", json!({"recordingId": R1})).await;
    assert_eq!(r["semanticSearch"], true);
    c.cancel().await.unwrap();
}

/// Sends a `tools/call` with a progress token and returns the handle.
async fn call_with_progress(
    c: &Conn,
    name: &str,
    args: Value,
) -> rmcp::service::RequestHandle<RoleClient> {
    c.send_cancellable_request(
        ClientRequest::CallToolRequest(Request::new(params(name, args))),
        PeerRequestOptions::no_options(),
    )
    .await
    .unwrap()
}

fn as_tool_result(r: ServerResult) -> CallToolResult {
    match r {
        ServerResult::CallToolResult(r) => r,
        other => panic!("not a tool result: {other:?}"),
    }
}

fn job(state: &str, stage: &str, progress: f32) -> JobOut {
    JobOut {
        kind: JobKind::Transcription,
        id: R1.into(),
        state: state.into(),
        stage: Some(stage.into()),
        progress,
        message: None,
        updated_at: "2026-12-19T10:00:00Z".into(),
    }
}

#[tokio::test]
async fn wait_for_job_reports_progress_until_done() {
    let backend = Arc::new(FakeBackend::new());
    backend.set_job(job("running", "loadingModel", 0.0));
    let (c, handler) = connect(backend.clone()).await;
    let driver = {
        let b = backend.clone();
        tokio::spawn(async move {
            for (i, p) in [0.2f32, 0.5, 0.8].into_iter().enumerate() {
                tokio::time::sleep(Duration::from_millis(150)).await;
                b.set_job(job(
                    "running",
                    if i == 0 { "transcribing" } else { "saving" },
                    p,
                ));
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
            b.set_job(job("done", "done", 1.0));
        })
    };
    let started = Instant::now();
    let h = call_with_progress(
        &c,
        "wait_for_job",
        json!({"kind": "transcription", "id": R1}),
    )
    .await;
    let r = as_tool_result(h.await_response().await.unwrap());
    driver.await.unwrap();
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert_eq!(r.structured_content.as_ref().unwrap()["state"], "done");
    assert!(started.elapsed() < Duration::from_secs(5));

    let seen = handler.progress.lock().unwrap().clone();
    assert!(seen.len() >= 3, "{seen:?}");
    assert!(
        seen.windows(2).all(|w| w[0].progress <= w[1].progress),
        "rises: {seen:?}"
    );
    assert_eq!(seen.last().unwrap().progress, 100.0);
    assert_eq!(seen.last().unwrap().total, Some(100.0));
    assert!(seen
        .last()
        .unwrap()
        .message
        .as_deref()
        .unwrap()
        .starts_with("done"));
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn wait_for_job_coalesces_fast_updates() {
    let backend = Arc::new(FakeBackend::new());
    backend.set_job(job("running", "transcribing", 0.0));
    let (c, handler) = connect(backend.clone()).await;
    let b = backend.clone();
    tokio::spawn(async move {
        for i in 1..=50 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            b.set_job(job("running", "transcribing", i as f32 / 100.0));
        }
    });
    let h = call_with_progress(
        &c,
        "wait_for_job",
        json!({"kind": "transcription", "id": R1, "timeoutSec": 2}),
    )
    .await;
    let r = as_tool_result(h.await_response().await.unwrap());
    assert_eq!(r.structured_content.unwrap()["state"], "running");
    let n = handler.progress.lock().unwrap().len();
    // 50 changes over ~1 s, at most 2 notifications a second (+ the first)
    assert!((2..=6).contains(&n), "{n} notifications");
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn wait_for_job_times_out_with_the_current_state() {
    let backend = Arc::new(FakeBackend::new());
    backend.set_job(job("running", "transcribing", 0.4));
    let (c, _) = connect(backend.clone()).await;
    let started = Instant::now();
    let j = ok(
        &c,
        "wait_for_job",
        json!({"kind": "transcription", "id": R1, "timeoutSec": 1}),
    )
    .await;
    let took = started.elapsed();
    assert_eq!(j["state"], "running");
    assert!(
        took >= Duration::from_millis(900) && took < Duration::from_secs(3),
        "{took:?}"
    );
    // the cap: a huge timeout is clamped (checked without waiting 50 s: a terminal job returns at once)
    backend.set_job(job("error", "error", 0.4));
    let j = ok(
        &c,
        "wait_for_job",
        json!({"kind": "transcription", "id": R1, "timeoutSec": 9999}),
    )
    .await;
    assert_eq!(j["state"], "error");
    assert_eq!(wwta_mcp::server::WAIT_DEFAULT_SEC, 25);
    assert_eq!(wwta_mcp::server::WAIT_MAX_SEC, 50);
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn cancelling_wait_for_job_leaves_the_job_running() {
    let backend = Arc::new(FakeBackend::new());
    backend.set_job(job("running", "transcribing", 0.4));
    let (c, _) = connect(backend.clone()).await;
    let h = call_with_progress(
        &c,
        "wait_for_job",
        json!({"kind": "transcription", "id": R1}),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.cancel(Some("user".into())).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let j = ok(&c, "get_job", json!({"kind": "transcription", "id": R1})).await;
    assert_eq!(j["state"], "running");
    assert!(backend.calls().is_empty());
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn cancelling_an_ai_tool_stops_the_provider_call() {
    let backend = Arc::new(FakeBackend::new());
    backend.set_ai_delay(Duration::from_secs(30));
    let (c, _) = connect(backend.clone()).await;
    for (tool, call) in [
        ("analyze_recording", "analyze"),
        ("name_speakers", "name_speakers"),
        ("enable_semantic_search", "index_embeddings"),
    ] {
        let h = call_with_progress(&c, tool, json!({"recordingId": R1})).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        h.cancel(None).await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !backend.calls().contains(&format!("{call} cancelled")) {
            assert!(Instant::now() < deadline, "{:?}", backend.calls());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn ai_tools_send_a_heartbeat() {
    let backend = Arc::new(FakeBackend::new());
    backend.set_ai_delay(Duration::from_millis(5_600));
    let (c, handler) = connect(backend.clone()).await;
    let h = call_with_progress(&c, "ask", json!({"question": "hi"})).await;
    let r = as_tool_result(h.await_response().await.unwrap());
    assert_ne!(r.is_error, Some(true));
    let seen = handler.progress.lock().unwrap().clone();
    // one at the start, one after 5 s
    assert!(seen.len() >= 2, "{seen:?}");
    assert!(seen[1].progress > seen[0].progress);
    c.cancel().await.unwrap();
}

async fn read_resource(c: &Conn, uri: &str) -> (String, Option<String>) {
    let r = c
        .read_resource(ReadResourceRequestParams::new(uri))
        .await
        .unwrap_or_else(|e| panic!("{uri}: {e}"));
    match &r.contents[0] {
        ResourceContents::TextResourceContents {
            text, mime_type, ..
        } => (text.clone(), mime_type.clone()),
        other => panic!("{uri}: {other:?}"),
    }
}

#[tokio::test]
async fn resources_and_templates() {
    let (c, _) = connect(Arc::new(FakeBackend::new())).await;
    let list = c.list_all_resources().await.unwrap();
    let uris: Vec<&str> = list.iter().map(|r| r.uri.as_str()).collect();
    assert_eq!(
        uris,
        [
            "wwta://recordings",
            "wwta://tasks",
            "wwta://topics",
            "wwta://recording/rec-sync",
            "wwta://recording/rec-lecture"
        ]
    );
    assert_eq!(list[4].name, "Biology lecture");

    let templates = c.list_all_resource_templates().await.unwrap();
    let t: Vec<&str> = templates.iter().map(|t| t.uri_template.as_str()).collect();
    assert_eq!(
        t,
        [
            "wwta://recording/{id}",
            "wwta://recording/{id}/transcript",
            "wwta://recording/{id}/analysis",
            "wwta://recording/{id}/notes",
            "wwta://recording/{id}/slides",
            "wwta://doc/{id}"
        ]
    );

    let (recs, mime) = read_resource(&c, "wwta://recordings").await;
    assert_eq!(mime.as_deref(), Some("application/json"));
    assert_eq!(
        serde_json::from_str::<Value>(&recs)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let (tasks, _) = read_resource(&c, "wwta://tasks").await;
    assert_eq!(
        serde_json::from_str::<Value>(&tasks).unwrap()[0]["title"],
        "Buy lab goggles"
    );
    let (topics, _) = read_resource(&c, "wwta://topics").await;
    assert!(topics.contains("photosynthesis"));
    let (r, _) = read_resource(&c, "wwta://recording/rec-lecture").await;
    assert_eq!(serde_json::from_str::<Value>(&r).unwrap()["id"], R1);
    let (t, mime) = read_resource(&c, "wwta://recording/rec-lecture/transcript").await;
    assert_eq!(mime.as_deref(), Some("text/plain"));
    assert!(t.starts_with("[0] (0:00) Dr. Ahmadi: Today"));
    let (a, _) = read_resource(&c, "wwta://recording/rec-lecture/analysis").await;
    assert!(a.contains("Photosynthesis"));
    let (n, _) = read_resource(&c, "wwta://recording/rec-lecture/notes").await;
    assert_eq!(
        serde_json::from_str::<Value>(&n).unwrap()[0]["fromSegment"],
        1
    );
    let (s, _) = read_resource(&c, "wwta://recording/rec-lecture/slides").await;
    assert!(s.contains(SLIDE));
    let (d, mime) = read_resource(&c, "wwta://doc/doc-1").await;
    assert_eq!(mime.as_deref(), Some("text/html"));
    assert!(d.contains("<h1>Quiz"));

    for bad in [
        "wwta://nope",
        "wwta://recording/rec-lecture/audio",
        "wwta://recording/missing",
        "wwta://doc/missing",
    ] {
        assert!(
            c.read_resource(ReadResourceRequestParams::new(bad))
                .await
                .is_err(),
            "{bad}"
        );
    }
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn prompts() {
    let (c, _) = connect(Arc::new(FakeBackend::new())).await;
    let list = c.list_all_prompts().await.unwrap();
    let names: Vec<&str> = list.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "summarize_recording",
            "meeting_minutes",
            "find_action_items",
            "ask_library",
            "transcribe_file"
        ]
    );
    let get = |name: &str, args: Value| {
        let mut p = GetPromptRequestParams::new(name);
        if let Value::Object(m) = args {
            p = p.with_arguments(m);
        }
        p
    };
    let p = c
        .get_prompt(get("summarize_recording", json!({"recordingId": R1})))
        .await
        .unwrap();
    let body = serde_json::to_string(&p.messages).unwrap();
    assert!(
        body.contains("get_transcript") && body.contains(R1),
        "{body}"
    );
    let p = c
        .get_prompt(get("transcribe_file", json!({"path": "/tmp/a.mp3"})))
        .await
        .unwrap();
    let body = serde_json::to_string(&p.messages).unwrap();
    assert!(body.contains("import_recordings") && body.contains("wait_for_job"));
    let p = c
        .get_prompt(get("find_action_items", json!({})))
        .await
        .unwrap();
    assert!(serde_json::to_string(&p.messages)
        .unwrap()
        .contains("list_tasks"));
    for (name, args) in [
        ("meeting_minutes", json!({"recordingId": R1})),
        ("ask_library", json!({"question": "what is ATP?"})),
    ] {
        c.get_prompt(get(name, args)).await.unwrap();
    }
    assert!(c
        .get_prompt(get("meeting_minutes", json!({})))
        .await
        .is_err());
    assert!(c.get_prompt(get("nope", json!({}))).await.is_err());
    c.cancel().await.unwrap();
}

/// No result may carry a file path of the library, the OpenRouter key or the MCP token, even
/// though the backend holds all three.
#[tokio::test]
async fn results_never_contain_paths_or_secrets() {
    let backend = Arc::new(FakeBackend::new());
    assert!(backend.openrouter_key == OPENROUTER_KEY && backend.mcp_token == MCP_TOKEN);
    let (c, _) = connect(backend.clone()).await;
    let calls: Vec<(&str, Value)> = vec![
        ("get_status", json!({})),
        ("get_recording", json!({"recordingId": R1})),
        ("get_recording", json!({"recordingId": R2})),
        ("list_recordings", json!({})),
        ("list_slides", json!({"recordingId": R1})),
        ("get_chat", json!({"threadId": THREAD})),
        ("list_chats", json!({"recordingId": R1})),
        ("list_speech_models", json!({})),
        ("list_notes", json!({})),
        ("get_doc", json!({"docId": DOC})),
        ("rename_recording", json!({"recordingId": R1, "title": "x"})),
        ("transcribe", json!({"recordingId": R1})),
        ("list_jobs", json!({})),
    ];
    let mut everything = String::new();
    for (name, args) in calls {
        let r = call(&c, name, args).await;
        assert_ne!(r.is_error, Some(true), "{name}: {r:?}");
        everything.push_str(&serde_json::to_string(&r).unwrap());
    }
    for uri in [
        "wwta://recordings",
        "wwta://recording/rec-lecture",
        "wwta://recording/rec-lecture/slides",
    ] {
        everything.push_str(&read_resource(&c, uri).await.0);
    }
    // the results are the real thing (ids, titles, the doc), just without paths and secrets
    for present in [R1, "Team sync", "Whisper small", "<h1>Quiz", "what is ATP"] {
        assert!(everything.contains(present), "results include {present}");
    }
    for secret in [
        LIBRARY_DIR,
        OPENROUTER_KEY,
        MCP_TOKEN,
        "sourcePath",
        "audioPath",
        "imagePath",
        "installDir",
    ] {
        assert!(!everything.contains(secret), "a result contains {secret}");
    }
    c.cancel().await.unwrap();
}

#[tokio::test]
async fn moodle_tools() {
    let backend = Arc::new(FakeBackend::new());
    let (c, _) = connect(backend.clone()).await;

    let sites = ok(&c, "list_moodle_sites", json!({})).await;
    assert_eq!(sites["sites"][0]["id"], "site-1");
    let courses = ok(&c, "list_moodle_courses", json!({"siteId": "site-1"})).await;
    assert_eq!(courses["courses"][0]["id"], 7);
    assert!(err(&c, "list_moodle_courses", json!({"siteId": "nope"}))
        .await
        .contains("no Moodle site"));
    let list = ok(
        &c,
        "list_moodle_recordings",
        json!({"siteId": "site-1", "courseId": 7}),
    )
    .await;
    let items = &list["sections"][0]["items"];
    assert_eq!(items[0]["importable"], true);
    assert_eq!(items[1]["importable"], false);

    let r = ok(
        &c,
        "import_moodle_recordings",
        json!({"siteId": "site-1", "courseId": 7, "itemIds": ["file:11:/lecture1.mp4", "link:12"]}),
    )
    .await;
    assert_eq!(r["results"][0]["recording"]["title"], "Lecture 1");
    assert!(r["results"][1]["error"].is_string());
    let id = r["results"][0]["recording"]["id"].as_str().unwrap();
    let j = ok(&c, "get_job", json!({"kind": "import", "id": id})).await;
    assert_ne!(j["state"], "idle");

    assert!(err(
        &c,
        "import_moodle_recordings",
        json!({"siteId": "site-1", "courseId": 7, "itemIds": []})
    )
    .await
    .contains("empty"));
    let many: Vec<String> = (0..51).map(|i| format!("x{i}")).collect();
    assert!(err(
        &c,
        "import_moodle_recordings",
        json!({"siteId": "site-1", "courseId": 7, "itemIds": many})
    )
    .await
    .contains("at most 50"));

    // Read-only: listing still works, importing is refused.
    backend.set_access(wwta_mcp::Access {
        write: false,
        ai: false,
        app_running: true,
    });
    ok(&c, "list_moodle_sites", json!({})).await;
    assert!(!listed(&c)
        .await
        .contains(&"import_moodle_recordings".to_string()));
}
