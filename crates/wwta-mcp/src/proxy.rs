//! Forwarding to the running app: an rmcp client over Streamable HTTP to the endpoint in
//! `mcp-endpoint.json`.
//!
//! It passes requests and results through untouched and knows no tool schemas, so an older
//! installed executable keeps working against a newer app. The app's progress notifications
//! reach the caller under the caller's own progress token, and a caller's cancellation cancels
//! the app's request.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::header::{HeaderName, HeaderValue};
use rmcp::model::{
    CancelledNotificationParam, ClientCapabilities, ClientConfig, ClientRequest, GetMeta,
    Implementation, ProgressNotificationParam, ProgressToken, RequestMetaObject, ServerResult,
};
use rmcp::service::{NotificationContext, PeerRequestOptions, RequestContext, RunningService};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::{ClientHandler, ErrorData, Peer, RoleClient, RoleServer, ServiceError, ServiceExt};

use crate::discovery::Endpoint;

/// Header on every request to the app: the call came through the stdio entry (the app's
/// telemetry tells the transports apart by it).
pub const VIA_HEADER: &str = "x-wwta-via";

/// The handshake with the app; it answers on loopback in milliseconds.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Why a forwarded request has no result.
#[derive(Debug)]
pub enum ForwardError {
    /// The app went away (or never answered): serve the request locally instead.
    Unreachable(String),
    /// The app answered with a protocol error: pass it on.
    Mcp(ErrorData),
    /// The caller cancelled the request (the app was told).
    Cancelled,
}

fn classify(e: ServiceError) -> ForwardError {
    match e {
        ServiceError::McpError(e) => ForwardError::Mcp(e),
        ServiceError::TransportSend(_) | ServiceError::TransportClosed => {
            ForwardError::Unreachable(e.to_string())
        }
        ServiceError::Cancelled { .. } => ForwardError::Cancelled,
        e => ForwardError::Mcp(ErrorData::internal_error(
            format!("What Was That About didn't answer properly: {e}"),
            None,
        )),
    }
}

/// A connection to the app's MCP endpoint.
pub struct Upstream {
    endpoint: Endpoint,
    token: String,
    service: RunningService<RoleClient, Relay>,
    routes: Arc<Routes>,
}

impl Upstream {
    /// Connects and initializes a session. `client` is the identity passed on to the app (the
    /// stdio caller's own clientInfo, so the app sees who is asking).
    pub async fn connect(
        endpoint: &Endpoint,
        token: &str,
        client: Implementation,
    ) -> anyhow::Result<Self> {
        // reqwest is built without a default rustls provider; building a client without
        // one panics even for plain http
        wwta_core::ensure_crypto_provider();
        // the endpoint is loopback: never through a proxy from the environment (it would see
        // the token), and no redirects
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT)
            .pool_max_idle_per_host(0)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let mut headers = HashMap::new();
        headers.insert(
            HeaderName::from_static(VIA_HEADER),
            HeaderValue::from_static("stdio"),
        );
        let mut config =
            StreamableHttpClientTransportConfig::with_uri(endpoint.url()).custom_headers(headers);
        if !token.is_empty() {
            config = config.auth_header(token.to_string());
        }
        let transport = StreamableHttpClientTransport::with_client(http, config);
        let routes = Arc::new(Routes::default());
        let relay = Relay {
            routes: routes.clone(),
            info: ClientConfig::new(ClientCapabilities::default(), client),
        };
        let service = tokio::time::timeout(CONNECT_TIMEOUT, relay.serve(transport))
            .await
            .map_err(|_| anyhow::anyhow!("no answer within {CONNECT_TIMEOUT:?}"))??;
        Ok(Self {
            endpoint: endpoint.clone(),
            token: token.to_string(),
            service,
            routes,
        })
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// The connection ended (the app closed its side).
    pub fn is_closed(&self) -> bool {
        self.service.is_closed()
    }

    /// Sends `request` to the app as it is and waits for its result, relaying progress and
    /// cancellation between the caller (`ctx`) and the app.
    pub async fn forward(
        &self,
        mut request: ClientRequest,
        ctx: &RequestContext<RoleServer>,
    ) -> Result<ServerResult, ForwardError> {
        self.routes.set_caller(ctx.peer.clone());
        // The caller's _meta belongs to its session with us (protocol version, client info,
        // its progress token); rmcp fills in what the app's session needs.
        *request.get_meta_mut() = RequestMetaObject::default();
        let peer = self.service.peer().clone();
        let handle = peer
            .send_cancellable_request(request, PeerRequestOptions::no_options())
            .await
            .map_err(classify)?;
        let id = handle.id.clone();
        // rmcp gave the app's request a token of its own; the app's progress comes back under
        // it and is relayed under the caller's
        let _route = ctx.meta.get_progress_token().map(|caller| {
            self.routes
                .add(handle.progress_token.clone(), ctx.peer.clone(), caller)
        });
        tokio::select! {
            result = handle.await_response() => result.map_err(classify),
            _ = ctx.ct.cancelled() => {
                let reason = "cancelled by the client".to_string();
                let _ = peer
                    .notify_cancelled(CancelledNotificationParam::new(Some(id), Some(reason)))
                    .await;
                Err(ForwardError::Cancelled)
            }
        }
    }

    /// Ends the session (best effort; the app also drops idle sessions).
    pub async fn close(self) {
        let _ = self.service.cancel().await;
    }
}

/// Where the app's progress goes: its token → the caller and the caller's token.
#[derive(Default)]
struct Routes {
    progress: Mutex<HashMap<ProgressToken, (Peer<RoleServer>, ProgressToken)>>,
    /// The latest caller, for list-changed notifications.
    caller: Mutex<Option<Peer<RoleServer>>>,
}

impl Routes {
    fn add(
        self: &Arc<Self>,
        upstream: ProgressToken,
        caller: Peer<RoleServer>,
        token: ProgressToken,
    ) -> RouteGuard {
        self.progress
            .lock()
            .unwrap()
            .insert(upstream.clone(), (caller, token));
        RouteGuard {
            routes: self.clone(),
            token: upstream,
        }
    }

    fn get(&self, upstream: &ProgressToken) -> Option<(Peer<RoleServer>, ProgressToken)> {
        self.progress.lock().unwrap().get(upstream).cloned()
    }

    fn set_caller(&self, peer: Peer<RoleServer>) {
        *self.caller.lock().unwrap() = Some(peer);
    }

    fn caller(&self) -> Option<Peer<RoleServer>> {
        self.caller.lock().unwrap().clone()
    }
}

/// Removes a progress route when its request ends.
struct RouteGuard {
    routes: Arc<Routes>,
    token: ProgressToken,
}

impl Drop for RouteGuard {
    fn drop(&mut self) {
        self.routes.progress.lock().unwrap().remove(&self.token);
    }
}

/// The client side of the connection to the app: relays what the app sends on its own.
struct Relay {
    routes: Arc<Routes>,
    info: ClientConfig,
}

impl ClientHandler for Relay {
    fn get_info(&self) -> ClientConfig {
        self.info.clone()
    }

    async fn on_progress(
        &self,
        params: ProgressNotificationParam,
        _context: NotificationContext<RoleClient>,
    ) {
        let Some((caller, token)) = self.routes.get(&params.progress_token) else {
            return;
        };
        let mut relayed = ProgressNotificationParam::new(token, params.progress);
        relayed.total = params.total;
        relayed.message = params.message;
        if let Err(e) = caller.notify_progress(relayed).await {
            log::debug!("progress not relayed: {e}");
        }
    }

    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        if let Some(caller) = self.routes.caller() {
            let _ = caller.notify_tool_list_changed().await;
        }
    }

    async fn on_resource_list_changed(&self, _context: NotificationContext<RoleClient>) {
        if let Some(caller) = self.routes.caller() {
            let _ = caller.notify_resource_list_changed().await;
        }
    }

    async fn on_prompt_list_changed(&self, _context: NotificationContext<RoleClient>) {
        if let Some(caller) = self.routes.caller() {
            let _ = caller.notify_prompt_list_changed().await;
        }
    }
}
