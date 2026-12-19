//! `http_service` behind a plain hyper accept loop (as the app hosts it), reached with rmcp's
//! Streamable HTTP client (as the stdio proxy reaches the app).
#![cfg(feature = "http")]

use std::sync::Arc;

use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use rmcp::model::CallToolRequestParams;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::ServiceExt;
use wwta_mcp::db_backend::DbBackend;
use wwta_mcp::{http_service, CancellationToken};

#[tokio::test]
async fn get_status_over_http() {
    let dir = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let ct = CancellationToken::new();
    let service = http_service(
        Arc::new(DbBackend::new(dir.path().to_path_buf())),
        port,
        ct.clone(),
    );
    let stop = ct.clone();
    tokio::spawn(async move {
        loop {
            let (stream, _) = tokio::select! {
                r = listener.accept() => r.unwrap(),
                _ = stop.cancelled() => return,
            };
            let service = TowerToHyperService::new(service.clone());
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });

    // The workspace builds reqwest with rustls but no crypto provider: install ring's first.
    wwta_core::ensure_crypto_provider();
    let transport = StreamableHttpClientTransport::from_uri(format!("http://127.0.0.1:{port}/mcp"));
    let client = ().serve(transport).await.expect("client connects");
    let tools = client.list_all_tools().await.unwrap();
    assert!(tools.iter().any(|t| t.name == "get_status"));
    let result = client
        .call_tool(CallToolRequestParams::new("get_status"))
        .await
        .unwrap();
    assert_eq!(result.structured_content.unwrap()["appRunning"], false);
    client.cancel().await.unwrap();
    ct.cancel();
}
