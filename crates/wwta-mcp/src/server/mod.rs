//! The catalogue: tools, resources and prompts over a [`Backend`] (section 4 of the design;
//! M1 fills it in). For now it serves `get_status` only.

use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::{tool, tool_handler, tool_router, Json, ServerHandler};

use crate::backend::Backend;
use crate::error::McpFail;
use crate::types::StatusOut;

/// Sent at initialize: what the server is and how to use it.
pub const INSTRUCTIONS: &str = "What Was That About is the user's library of recordings \
(lectures, meetings, calls) with transcripts made on their computer. Start with get_status \
and list_recordings.";

pub struct WwtaServer<B: Backend> {
    backend: Arc<B>,
    tool_router: ToolRouter<Self>,
}

impl<B: Backend> Clone for WwtaServer<B> {
    fn clone(&self) -> Self {
        Self {
            backend: self.backend.clone(),
            tool_router: self.tool_router.clone(),
        }
    }
}

#[tool_router]
impl<B: Backend> WwtaServer<B> {
    pub fn new(backend: Arc<B>) -> Self {
        Self {
            backend,
            tool_router: Self::tool_router(),
        }
    }

    pub fn backend(&self) -> &Arc<B> {
        &self.backend
    }

    /// The app's version, whether it is running, what agents may do, the number of
    /// recordings, running jobs and installed speech models. Call this first.
    #[tool(annotations(title = "Status", read_only_hint = true, open_world_hint = false))]
    async fn get_status(&self) -> Result<Json<StatusOut>, McpFail> {
        self.backend.status().await.map(Json)
    }
}

#[tool_handler]
impl<B: Backend> ServerHandler for WwtaServer<B> {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("wwta", crate::VERSION).with_title("What Was That About"),
            )
            .with_instructions(INSTRUCTIONS)
    }
}

/// The Streamable HTTP service the app serves on `127.0.0.1:<port>/mcp`, behind its own
/// guard (path, Host, Origin, token). rmcp checks Host and Origin again.
#[cfg(feature = "http")]
pub fn http_service<B: Backend>(
    backend: Arc<B>,
    port: u16,
    ct: tokio_util::sync::CancellationToken,
) -> rmcp::transport::streamable_http_server::StreamableHttpService<
    WwtaServer<B>,
    rmcp::transport::streamable_http_server::session::local::LocalSessionManager,
> {
    use rmcp::transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    };
    let config = StreamableHttpServerConfig::default()
        .with_allowed_hosts([format!("127.0.0.1:{port}"), format!("localhost:{port}")])
        .with_allowed_origins([
            format!("http://127.0.0.1:{port}"),
            format!("http://localhost:{port}"),
        ])
        .with_max_request_body_bytes(MAX_REQUEST_BODY_BYTES)
        .with_cancellation_token(ct);
    StreamableHttpService::new(
        move || Ok(WwtaServer::new(backend.clone())),
        Arc::new(LocalSessionManager::default()),
        config,
    )
}

/// Largest request body the HTTP transport accepts.
pub const MAX_REQUEST_BODY_BYTES: usize = 4 << 20;
