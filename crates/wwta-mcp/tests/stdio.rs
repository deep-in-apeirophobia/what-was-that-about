//! The stdio entry end to end, over in-process pipes: answers on its own, forwards to a fake
//! app (rmcp's Streamable HTTP service on an ephemeral port, as the app hosts it) when the
//! discovery file names a live one, falls back when it goes away, relays progress and
//! cancellation, and refuses calls while MCP is turned off.
#![cfg(feature = "http")]

use std::collections::HashMap;
use std::convert::Infallible;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hyper::header::HeaderMap;
use hyper_util::rt::TokioIo;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ClientRequest, ContentBlock,
    ProgressNotificationParam, Request, ServerCapabilities, ServerConfig, ServerResult,
};
use rmcp::service::{NotificationContext, PeerRequestOptions, RequestContext, RunningService};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ClientHandler, ErrorData, RoleClient, RoleServer, ServerHandler, ServiceExt};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use wwta_core::db::{test_util::sample_recording, Db};
use wwta_mcp::db_backend::DbBackend;
use wwta_mcp::discovery::{self, Endpoint};
use wwta_mcp::error::MCP_OFF;
use wwta_mcp::{http_service, stdio, CancellationToken};

const TOKEN: &str = "s3cret";

fn library(dir: &Path, recordings: usize) {
    let db = Db::open(&dir.join("library.sqlite")).unwrap();
    for i in 0..recordings {
        db.insert_recording(&sample_recording(&format!("r{i}")))
            .unwrap();
    }
}

fn settings(dir: &Path, enabled: bool) {
    std::fs::write(
        dir.join("settings.json"),
        format!(r#"{{"mcp":{{"enabled":{enabled},"token":"{TOKEN}"}}}}"#),
    )
    .unwrap();
}

fn endpoint(dir: &Path, port: u16, pid: u32) {
    discovery::write(
        dir,
        &Endpoint {
            port,
            pid,
            app_version: wwta_mcp::VERSION.into(),
            started_at: "2026-12-19T10:00:00Z".into(),
        },
    )
    .unwrap();
}

/// A process id that no longer runs.
fn dead_pid() -> u32 {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

/// A fake app: `make` builds its MCP service for the port; requests' headers are recorded.
struct App {
    port: u16,
    ct: CancellationToken,
    headers: Arc<Mutex<Vec<HeaderMap>>>,
}

impl App {
    async fn start<S, F>(make: F) -> App
    where
        S: ServerHandler,
        F: FnOnce(u16, CancellationToken) -> StreamableHttpService<S, LocalSessionManager>,
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let ct = CancellationToken::new();
        let service = Arc::new(make(port, ct.clone()));
        let headers = Arc::new(Mutex::new(vec![]));
        let (stop, seen) = (ct.clone(), headers.clone());
        tokio::spawn(async move {
            loop {
                let (stream, _) = tokio::select! {
                    r = listener.accept() => r.unwrap(),
                    _ = stop.cancelled() => return,
                };
                let (service, seen) = (service.clone(), seen.clone());
                let handler = hyper::service::service_fn(move |req: hyper::Request<_>| {
                    seen.lock().unwrap().push(req.headers().clone());
                    let service = service.clone();
                    async move { Ok::<_, Infallible>(service.handle(req).await) }
                });
                let stop = stop.clone();
                tokio::spawn(async move {
                    let conn = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), handler);
                    tokio::select! {
                        _ = conn => {}
                        _ = stop.cancelled() => {}
                    }
                });
            }
        });
        App { port, ct, headers }
    }

    /// The app's library served by `DbBackend` over `dir` (the app's own backend isn't in this
    /// crate; what matters is which library answers).
    async fn library(dir: &Path) -> App {
        let backend = Arc::new(DbBackend::new(dir.to_path_buf()));
        App::start(move |port, ct| http_service(backend, port, ct)).await
    }

    fn requests(&self) -> usize {
        self.headers.lock().unwrap().len()
    }

    fn stop(&self) {
        self.ct.cancel();
    }
}

/// Collects the progress the stdio server sends.
#[derive(Clone)]
struct Collector(mpsc::UnboundedSender<ProgressNotificationParam>);

impl ClientHandler for Collector {
    async fn on_progress(
        &self,
        params: ProgressNotificationParam,
        _context: NotificationContext<RoleClient>,
    ) {
        let _ = self.0.send(params);
    }
}

type Client = RunningService<RoleClient, Collector>;

/// An MCP client talking to `stdio::serve(dir)` over a pipe.
async fn client(dir: &Path) -> (Client, mpsc::UnboundedReceiver<ProgressNotificationParam>) {
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let dir = dir.to_path_buf();
    tokio::spawn(async move { stdio::serve(dir, server_io).await.unwrap() });
    let (tx, rx) = mpsc::unbounded_channel();
    (Collector(tx).serve(client_io).await.unwrap(), rx)
}

async fn recordings(client: &Client) -> u64 {
    let r = client
        .call_tool(CallToolRequestParams::new("get_status"))
        .await
        .unwrap();
    assert_ne!(r.is_error, Some(true), "{r:?}");
    r.structured_content.unwrap()["recordings"]
        .as_u64()
        .unwrap()
}

#[tokio::test]
async fn answers_with_json_rpc_only_and_at_once() {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path(), 2);
    settings(dir.path(), true);

    let (server_in, mut to_server) = tokio::io::duplex(1 << 16);
    let (from_server, server_out) = tokio::io::duplex(1 << 20);
    let data_dir = dir.path().to_path_buf();
    let started = Instant::now();
    tokio::spawn(async move { stdio::serve(data_dir, (server_in, server_out)).await });
    let mut lines = BufReader::new(from_server).lines();
    let mut send = async |line: &str| {
        to_server.write_all(line.as_bytes()).await.unwrap();
        to_server.write_all(b"\n").await.unwrap();
    };
    send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#).await;
    let first = lines.next_line().await.unwrap().unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "first answer after {elapsed:?}"
    );
    send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await;
    send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).await;
    send(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_status","arguments":{}}}"#).await;

    let mut out = vec![first];
    while !out.last().unwrap().contains(r#""id":3"#) {
        out.push(lines.next_line().await.unwrap().expect("an answer to id 3"));
    }
    for line in &out {
        let v: serde_json::Value =
            serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}"));
        assert_eq!(v["jsonrpc"], "2.0", "{line}");
    }
    let init: serde_json::Value = serde_json::from_str(&out[0]).unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "wwta");
    assert!(out.iter().any(|l| l.contains(r#""get_status""#)));
    let status: serde_json::Value = serde_json::from_str(out.last().unwrap()).unwrap();
    assert_eq!(status["result"]["structuredContent"]["recordings"], 2);
}

/// Protocol 2026-07-28 has no `initialize`: every request carries its version and client. It
/// has to work the same served from the library and forwarded to the app.
#[tokio::test]
async fn serves_clients_without_a_handshake() {
    let dir = tempfile::tempdir().unwrap();
    let app_dir = tempfile::tempdir().unwrap();
    library(dir.path(), 2);
    library(app_dir.path(), 3);
    settings(dir.path(), true);

    let (server_in, mut to_server) = tokio::io::duplex(1 << 16);
    let (from_server, server_out) = tokio::io::duplex(1 << 20);
    let data_dir = dir.path().to_path_buf();
    tokio::spawn(async move { stdio::serve(data_dir, (server_in, server_out)).await });
    let mut lines = BufReader::new(from_server).lines();
    let mut ask = async |id: u32, method: &str, params: serde_json::Value| {
        let mut params = params;
        params["_meta"] = serde_json::json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": { "name": "modern", "version": "1" },
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        let line = serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params,
        });
        to_server
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
            .await
            .unwrap_or_else(|_| panic!("no answer to {method}"))
            .unwrap()
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(v["id"], id, "{answer}");
        v
    };
    let found = ask(1, "server/discover", serde_json::json!({})).await;
    assert!(found.to_string().contains("2026-07-28"), "{found}");
    let tools = ask(2, "tools/list", serde_json::json!({})).await;
    assert!(tools.to_string().contains("get_status"), "{tools}");
    let status = serde_json::json!({ "name": "get_status", "arguments": {} });
    let local = ask(3, "tools/call", status.clone()).await;
    assert_eq!(
        local["result"]["structuredContent"]["recordings"], 2,
        "{local}"
    );

    let app = App::library(app_dir.path()).await;
    endpoint(dir.path(), app.port, std::process::id());
    let forwarded = ask(4, "tools/call", status).await;
    assert_eq!(
        forwarded["result"]["structuredContent"]["recordings"], 3,
        "{forwarded}"
    );
}

#[tokio::test]
async fn forwards_to_a_live_app_and_falls_back_when_it_goes() {
    let dir = tempfile::tempdir().unwrap();
    let app_dir = tempfile::tempdir().unwrap();
    library(dir.path(), 1);
    library(app_dir.path(), 3);
    settings(dir.path(), true);
    let app = App::library(app_dir.path()).await;
    endpoint(dir.path(), app.port, std::process::id());

    let (client, _) = client(dir.path()).await;
    assert_eq!(recordings(&client).await, 3, "the app answers");
    let tools = client.list_all_tools().await.unwrap();
    assert!(tools.iter().any(|t| t.name == "get_status"));
    {
        let headers = app.headers.lock().unwrap();
        assert!(!headers.is_empty());
        for h in headers.iter() {
            assert_eq!(h["authorization"], format!("Bearer {TOKEN}"));
            assert_eq!(h[wwta_mcp::proxy::VIA_HEADER], "stdio");
        }
    }

    // the app stops listening but its file stays (a crash, or a hang): served locally
    app.stop();
    assert_eq!(recordings(&client).await, 1);
    assert_eq!(recordings(&client).await, 1);

    // a file left by a dead process
    let app = App::library(app_dir.path()).await;
    endpoint(dir.path(), app.port, dead_pid());
    assert_eq!(recordings(&client).await, 1);
    assert_eq!(app.requests(), 0, "a dead pid isn't contacted");

    // the app quits cleanly
    discovery::remove(dir.path());
    assert_eq!(recordings(&client).await, 1);

    // and starts again
    endpoint(dir.path(), app.port, std::process::id());
    assert_eq!(recordings(&client).await, 3);

    // the user regenerates the token: the next request reconnects with the new one
    let before = app.requests();
    std::fs::write(
        dir.path().join("settings.json"),
        r#"{"mcp":{"enabled":true,"token":"other"}}"#,
    )
    .unwrap();
    assert_eq!(recordings(&client).await, 3);
    // (closing the old session still sends the old token, which the app may refuse)
    let new_token = app.headers.lock().unwrap()[before..]
        .iter()
        .any(|h| h["authorization"] == "Bearer other");
    assert!(new_token);

    client.cancel().await.unwrap();
    app.stop();
}

#[tokio::test]
async fn while_mcp_is_off_tools_list_but_calls_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let app_dir = tempfile::tempdir().unwrap();
    library(dir.path(), 1);
    library(app_dir.path(), 3);
    settings(dir.path(), false);
    let app = App::library(app_dir.path()).await;
    endpoint(dir.path(), app.port, std::process::id());

    let (client, _) = client(dir.path()).await;
    let tools = client.list_all_tools().await.unwrap();
    assert!(tools.iter().any(|t| t.name == "get_status"));
    let r = client
        .call_tool(CallToolRequestParams::new("get_status"))
        .await
        .unwrap();
    assert_eq!(r.is_error, Some(true));
    assert_eq!(
        r.content[0].as_text().map(|t| t.text.as_str()),
        Some(MCP_OFF)
    );
    // resources list nothing of the library
    let resources = client.list_all_resources().await.unwrap();
    assert!(resources.is_empty(), "{resources:?}");
    assert_eq!(app.requests(), 0, "the app isn't contacted");

    // turned on again: calls work without restarting the client
    settings(dir.path(), true);
    assert_eq!(recordings(&client).await, 3);
    client.cancel().await.unwrap();
    app.stop();
}

/// An app whose tools report progress (`count`) or run until cancelled (`hang`).
#[derive(Clone)]
struct Slow {
    started: mpsc::UnboundedSender<()>,
    cancelled: mpsc::UnboundedSender<()>,
}

impl ServerHandler for Slow {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        match params.name.as_ref() {
            "count" => {
                let token = ctx.meta.get_progress_token().expect("a progress token");
                for i in 1..=3 {
                    ctx.peer
                        .notify_progress(
                            ProgressNotificationParam::new(token.clone(), f64::from(i) * 10.0)
                                .with_message(format!("step {i}")),
                        )
                        .await
                        .unwrap();
                }
                Ok(CallToolResult::success(vec![ContentBlock::text("counted")]).into())
            }
            "hang" => {
                let _ = self.started.send(());
                ctx.ct.cancelled().await;
                let _ = self.cancelled.send(());
                Err(ErrorData::internal_error("cancelled", None))
            }
            _ => Err(ErrorData::invalid_params("no such tool", None)),
        }
    }
}

#[tokio::test]
async fn relays_progress_and_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path(), 1);
    settings(dir.path(), true);
    let (started_tx, mut started) = mpsc::unbounded_channel();
    let (cancelled_tx, mut cancelled) = mpsc::unbounded_channel();
    let slow = Slow {
        started: started_tx,
        cancelled: cancelled_tx,
    };
    let app = App::start(move |port, ct| {
        let config = StreamableHttpServerConfig::default()
            .with_allowed_hosts([format!("127.0.0.1:{port}")])
            .with_cancellation_token(ct);
        StreamableHttpService::new(
            move || Ok(slow.clone()),
            Arc::new(LocalSessionManager::default()),
            config,
        )
    })
    .await;
    endpoint(dir.path(), app.port, std::process::id());
    let (client, mut progress) = client(dir.path()).await;
    let peer = client.peer().clone();

    // progress comes back under the caller's own token
    let handle = peer
        .send_cancellable_request(
            ClientRequest::CallToolRequest(Request::new(CallToolRequestParams::new("count"))),
            PeerRequestOptions::no_options(),
        )
        .await
        .unwrap();
    let token = handle.progress_token.clone();
    let result = handle.await_response().await.unwrap();
    let ServerResult::CallToolResult(result) = result else {
        panic!("{result:?}")
    };
    assert_eq!(result.content[0].as_text().unwrap().text, "counted");
    let mut seen = HashMap::new();
    while seen.len() < 3 {
        let p = tokio::time::timeout(Duration::from_secs(5), progress.recv())
            .await
            .expect("progress relayed")
            .unwrap();
        assert_eq!(p.progress_token, token);
        seen.insert(p.message.clone().unwrap(), p.progress);
    }
    assert_eq!(seen["step 1"], 10.0);
    assert_eq!(seen["step 3"], 30.0);

    // cancelling the caller's request cancels the app's
    let handle = peer
        .send_cancellable_request(
            ClientRequest::CallToolRequest(Request::new(CallToolRequestParams::new("hang"))),
            PeerRequestOptions::no_options(),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), started.recv())
        .await
        .expect("the app got the call");
    handle.cancel(Some("changed my mind".into())).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), cancelled.recv())
        .await
        .expect("the app's request was cancelled");

    client.cancel().await.unwrap();
    app.stop();
}

#[tokio::test]
async fn switches_turned_off_reach_a_connected_client() {
    let dir = tempfile::tempdir().unwrap();
    library(dir.path(), 1);
    std::fs::write(
        dir.path().join("settings.json"),
        r#"{"mcp":{"enabled":true,"allowWrite":true}}"#,
    )
    .unwrap();
    let (client, _) = client(dir.path()).await;
    // outside the data folder, where an export is allowed
    let target = tempfile::tempdir().unwrap();
    let out = target.path().join("out.txt");
    let export = || {
        let mut p = CallToolRequestParams::new("export_transcript");
        p.arguments = serde_json::json!({
            "recordingId": "r0", "format": "txt", "path": out, "overwrite": true
        })
        .as_object()
        .cloned();
        client.call_tool(p)
    };
    let r = export().await.unwrap();
    assert_ne!(r.is_error, Some(true), "{r:?}");
    assert!(out.is_file());
    std::fs::write(&out, "keep").unwrap();
    // changes turned off in the app while the client stays connected (app closed)
    std::fs::write(
        dir.path().join("settings.json"),
        r#"{"mcp":{"enabled":true,"allowWrite":false}}"#,
    )
    .unwrap();
    let r = export().await.unwrap();
    assert_eq!(r.is_error, Some(true));
    assert_eq!(
        r.content[0].as_text().unwrap().text,
        wwta_mcp::error::WRITE_OFF
    );
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep");
    client.cancel().await.unwrap();
}
