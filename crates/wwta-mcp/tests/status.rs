//! The scaffold end to end: an rmcp client over an in-process duplex pipe calls `get_status`
//! on `WwtaServer<DbBackend>` over a temporary library.

use std::sync::Arc;

use rmcp::model::CallToolRequestParams;
use rmcp::ServiceExt;
use wwta_core::db::{test_util::sample_recording, Db};
use wwta_mcp::db_backend::DbBackend;
use wwta_mcp::WwtaServer;

#[tokio::test]
async fn get_status_over_duplex() {
    let dir = tempfile::tempdir().unwrap();
    {
        let db = Db::open(&dir.path().join("library.sqlite")).unwrap();
        db.insert_recording(&sample_recording("r1")).unwrap();
        db.insert_recording(&sample_recording("r2")).unwrap();
    }
    std::fs::write(
        dir.path().join("settings.json"),
        r#"{"transcriptionLanguage":"fa","mcp":{"enabled":true,"allowWrite":false}}"#,
    )
    .unwrap();

    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let server = WwtaServer::new(Arc::new(DbBackend::new(dir.path().to_path_buf())));
    tokio::spawn(async move {
        let running = server.serve(server_io).await.expect("server starts");
        let _ = running.waiting().await;
    });
    let client = ().serve(client_io).await.expect("client connects");

    let info = client.peer_info().expect("initialized");
    assert_eq!(info.server_info.as_ref().unwrap().name, "wwta");

    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    assert!(names.contains(&"get_status"), "{names:?}");
    // allowWrite is off in this library's settings: no write tools listed
    assert!(!names.contains(&"transcribe"), "{names:?}");
    let status_tool = tools.iter().find(|t| t.name == "get_status").unwrap();
    assert_eq!(
        status_tool
            .annotations
            .as_ref()
            .and_then(|a| a.read_only_hint),
        Some(true)
    );
    assert!(status_tool.output_schema.is_some());

    let result = client
        .call_tool(CallToolRequestParams::new("get_status"))
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true), "{result:?}");
    let status = result.structured_content.expect("structured content");
    assert_eq!(status["appRunning"], false);
    assert_eq!(status["recordings"], 2);
    assert_eq!(status["defaultLanguage"], "fa");
    assert_eq!(status["access"]["write"], false);
    assert_eq!(status["access"]["ai"], false);
    assert_eq!(status["jobs"], serde_json::json!([]));
    assert_eq!(status["appVersion"], wwta_mcp::VERSION);

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn get_status_without_a_library() {
    let dir = tempfile::tempdir().unwrap();
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let server = WwtaServer::new(Arc::new(DbBackend::new(dir.path().join("missing"))));
    tokio::spawn(async move {
        let _ = server.serve(server_io).await.unwrap().waiting().await;
    });
    let client = ().serve(client_io).await.unwrap();
    let result = client
        .call_tool(CallToolRequestParams::new("get_status"))
        .await
        .unwrap();
    let status = result.structured_content.unwrap();
    assert_eq!(status["recordings"], 0);
    assert_eq!(status["access"]["write"], true, "defaults: writes allowed");
    client.cancel().await.unwrap();
}
