//! `what-was-that-about --mcp` and `wwta mcp`: MCP over stdin/stdout.
//!
//! For now it serves the library read-only ([`DbBackend`]); forwarding to the running app
//! (`proxy.rs`) comes with M2. Logs go to stderr; stdout carries only JSON-RPC.

use std::path::PathBuf;
use std::sync::Arc;

use rmcp::ServiceExt;

use crate::db_backend::DbBackend;
use crate::server::WwtaServer;

/// Serves until stdin closes.
pub async fn run(data_dir: PathBuf) -> anyhow::Result<()> {
    // reqwest (the proxy's HTTP client) is built without a default rustls provider.
    wwta_core::ensure_crypto_provider();
    let server = WwtaServer::new(Arc::new(DbBackend::new(data_dir)));
    let running = server.serve(rmcp::transport::stdio()).await?;
    running.waiting().await?;
    Ok(())
}
