//! `what-was-that-about --mcp` and `wwta mcp`: MCP over stdin/stdout.
//!
//! It answers `initialize` itself, at once, and then decides per request ([`Router`]): while
//! the app runs and listens (the discovery file names a live process that answers), the
//! request goes to the app ([`crate::proxy`]); otherwise the library is served read-only
//! ([`DbBackend`]). With MCP turned off in settings, lists still answer (so the client's
//! startup doesn't fail) and every call returns [`MCP_OFF`].
//!
//! stdout carries only JSON-RPC. Logs go to stderr.

use std::future::Future;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ClientRequest, CompleteRequestParams, CompleteResult,
    GetPromptRequestParams, GetPromptResponse, Implementation, ListPromptsResult,
    ListResourceTemplatesResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
    ReadResourceRequestParams, ReadResourceResponse, Request, RequestOptionalParam, ServerConfig,
    ServerResult,
};
use rmcp::service::RequestContext;
use rmcp::transport::IntoTransport;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};

use crate::db_backend::DbBackend;
use crate::discovery::{self, Endpoint};
use crate::error::{McpFail, MCP_OFF};
use crate::proxy::{ForwardError, Upstream};
use crate::server::WwtaServer;

/// After the app's endpoint failed to answer, serve locally this long before trying it again
/// (a hung app shouldn't cost every request the connect timeout).
pub const RETRY_AFTER: Duration = Duration::from_secs(5);

/// Serves until stdin closes.
pub async fn run(data_dir: PathBuf) -> anyhow::Result<()> {
    init_stderr_log();
    serve(data_dir, rmcp::transport::stdio()).await
}

/// [`run`] over any transport (tests use an in-process pipe).
pub async fn serve<T, E, A>(data_dir: PathBuf, transport: T) -> anyhow::Result<()>
where
    T: IntoTransport<RoleServer, E, A>,
    E: std::error::Error + Send + Sync + 'static,
{
    log::info!("MCP on stdio for the library in {}", data_dir.display());
    let running = Router::new(data_dir).serve(transport).await?;
    running.waiting().await?;
    Ok(())
}

/// Where one request goes.
enum Route {
    /// MCP is turned off in settings.
    Off,
    /// The library, read-only.
    Local,
    /// The running app.
    App(Arc<Upstream>),
}

/// The app's endpoint that last failed to answer, with the token tried.
struct Failure {
    endpoint: Endpoint,
    token: String,
    at: Instant,
}

#[derive(Default)]
struct Link {
    upstream: Option<Arc<Upstream>>,
    failed: Option<Failure>,
}

/// The stdio server: forwards each request to the running app when there is one, else serves
/// it from the library.
pub struct Router {
    data_dir: PathBuf,
    local: WwtaServer<DbBackend>,
    link: tokio::sync::Mutex<Link>,
}

impl Router {
    pub fn new(data_dir: PathBuf) -> Self {
        let local = WwtaServer::new(Arc::new(DbBackend::new(data_dir.clone())));
        Self {
            data_dir,
            local,
            link: Default::default(),
        }
    }

    /// Settings and the discovery file are read again for every request: the user may turn
    /// MCP off, regenerate the token, or open and close the app while the client runs.
    async fn route(&self, ctx: &RequestContext<RoleServer>) -> Route {
        let settings = discovery::read_settings(&self.data_dir);
        if !settings.enabled {
            self.disconnect("MCP was turned off").await;
            return Route::Off;
        }
        let Some(endpoint) =
            discovery::read(&self.data_dir).filter(|e| discovery::pid_alive(e.pid))
        else {
            self.disconnect("the app closed").await;
            return Route::Local;
        };
        let mut link = self.link.lock().await;
        if let Some(up) = &link.upstream {
            if up.endpoint() == &endpoint && up.token() == settings.token && !up.is_closed() {
                return Route::App(up.clone());
            }
            log::info!("the app's endpoint changed; reconnecting");
            close_later(link.upstream.take());
        }
        if link.failed.as_ref().is_some_and(|f| {
            f.endpoint == endpoint && f.token == settings.token && f.at.elapsed() < RETRY_AFTER
        }) {
            return Route::Local;
        }
        let probe = endpoint.clone();
        let listening = tokio::task::spawn_blocking(move || {
            discovery::accepts(&probe, discovery::PROBE_TIMEOUT)
        })
        .await
        .unwrap_or(false);
        let connected = if listening {
            Upstream::connect(&endpoint, &settings.token, client_identity(ctx)).await
        } else {
            Err(anyhow::anyhow!("nothing listens on port {}", endpoint.port))
        };
        match connected {
            Ok(up) => {
                log::info!("forwarding to the app at {}", endpoint.url());
                let up = Arc::new(up);
                link.upstream = Some(up.clone());
                link.failed = None;
                Route::App(up)
            }
            Err(e) => {
                log::warn!(
                    "the app's endpoint {} isn't answering ({e:#}); serving the library read-only",
                    endpoint.url()
                );
                link.failed = Some(Failure {
                    endpoint,
                    token: settings.token,
                    at: Instant::now(),
                });
                Route::Local
            }
        }
    }

    async fn disconnect(&self, why: &str) {
        let mut link = self.link.lock().await;
        if link.upstream.is_some() {
            log::info!("{why}; serving the library read-only");
            close_later(link.upstream.take());
        }
        link.failed = None;
    }

    /// A forwarded request found the app gone.
    async fn lost(&self, up: &Arc<Upstream>, why: &str) {
        let mut link = self.link.lock().await;
        if link.upstream.as_ref().is_some_and(|u| Arc::ptr_eq(u, up)) {
            log::info!("lost the app ({why}); serving the library read-only");
            link.upstream = None;
            link.failed = Some(Failure {
                endpoint: up.endpoint().clone(),
                token: up.token().to_string(),
                at: Instant::now(),
            });
        }
    }

    /// Forwards `request` when the route is the app, falling back to `local` when the app
    /// can't be reached; [`Route::Off`] is served locally too (lists answer while MCP is off).
    async fn dispatch<T, F, Fut>(
        &self,
        route: Route,
        ctx: RequestContext<RoleServer>,
        request: ClientRequest,
        pick: fn(ServerResult) -> Option<T>,
        local: F,
    ) -> Result<T, ErrorData>
    where
        F: FnOnce(RequestContext<RoleServer>) -> Fut,
        Fut: Future<Output = Result<T, ErrorData>>,
    {
        if let Route::App(up) = route {
            match up.forward(request, &ctx).await {
                Ok(result) => {
                    return pick(result).ok_or_else(|| {
                        ErrorData::internal_error(
                            "What Was That About answered with an unexpected result.",
                            None,
                        )
                    })
                }
                Err(ForwardError::Mcp(e)) => return Err(e),
                Err(ForwardError::Cancelled) => {
                    return Err(ErrorData::internal_error(
                        "The request was cancelled.",
                        None,
                    ))
                }
                Err(ForwardError::Unreachable(why)) => self.lost(&up, &why).await,
            }
        }
        local(ctx).await
    }
}

/// Who the app should see as its client: the stdio caller.
fn client_identity(ctx: &RequestContext<RoleServer>) -> Implementation {
    ctx.client_info()
        .unwrap_or_else(|| Implementation::new("wwta-stdio", crate::VERSION))
}

fn close_later(up: Option<Arc<Upstream>>) {
    if let Some(up) = up.and_then(|up| Arc::try_unwrap(up).ok()) {
        tokio::spawn(up.close());
    }
}

fn off_error() -> ErrorData {
    ErrorData::invalid_request(MCP_OFF, None)
}

fn paginated<M: Default>(
    params: Option<PaginatedRequestParams>,
) -> RequestOptionalParam<M, PaginatedRequestParams> {
    let mut request = RequestOptionalParam {
        method: M::default(),
        params: None,
        extensions: Default::default(),
    };
    request.params = params.map(|mut p| {
        p.meta = None;
        p
    });
    request
}

impl ServerHandler for Router {
    /// The catalogue's own: the app serves the same one.
    fn get_info(&self) -> ServerConfig {
        self.local.get_info()
    }

    async fn list_tools(
        &self,
        params: Option<PaginatedRequestParams>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let route = self.route(&ctx).await;
        let request = ClientRequest::ListToolsRequest(paginated(params.clone()));
        self.dispatch(
            route,
            ctx,
            request,
            |r| match r {
                ServerResult::ListToolsResult(r) => Some(r),
                _ => None,
            },
            |ctx| self.local.list_tools(params, ctx),
        )
        .await
    }

    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let route = self.route(&ctx).await;
        if matches!(route, Route::Off) {
            return Ok(McpFail::Disabled(MCP_OFF).into_tool_result().into());
        }
        let mut forwarded = params.clone();
        forwarded.meta = None;
        let request = ClientRequest::CallToolRequest(Request::new(forwarded));
        self.dispatch(
            route,
            ctx,
            request,
            |r| match r {
                ServerResult::CallToolResult(r) => Some(CallToolResponse::Complete(r)),
                ServerResult::InputRequiredResult(r) => Some(CallToolResponse::InputRequired(r)),
                ServerResult::CreateTaskResult(r) => Some(CallToolResponse::Task(r)),
                _ => None,
            },
            |ctx| self.local.call_tool(params, ctx),
        )
        .await
    }

    async fn list_resources(
        &self,
        params: Option<PaginatedRequestParams>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let route = self.route(&ctx).await;
        // the list names recordings: nothing of the library while MCP is off
        if matches!(route, Route::Off) {
            return Ok(ListResourcesResult::with_all_items(vec![]));
        }
        let request = ClientRequest::ListResourcesRequest(paginated(params.clone()));
        self.dispatch(
            route,
            ctx,
            request,
            |r| match r {
                ServerResult::ListResourcesResult(r) => Some(r),
                _ => None,
            },
            |ctx| self.local.list_resources(params, ctx),
        )
        .await
    }

    async fn list_resource_templates(
        &self,
        params: Option<PaginatedRequestParams>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        let route = self.route(&ctx).await;
        let request = ClientRequest::ListResourceTemplatesRequest(paginated(params.clone()));
        self.dispatch(
            route,
            ctx,
            request,
            |r| match r {
                ServerResult::ListResourceTemplatesResult(r) => Some(r),
                _ => None,
            },
            |ctx| self.local.list_resource_templates(params, ctx),
        )
        .await
    }

    async fn read_resource(
        &self,
        params: ReadResourceRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let route = self.route(&ctx).await;
        if matches!(route, Route::Off) {
            return Err(off_error());
        }
        let mut forwarded = params.clone();
        forwarded.meta = None;
        let request = ClientRequest::ReadResourceRequest(Request::new(forwarded));
        self.dispatch(
            route,
            ctx,
            request,
            |r| match r {
                ServerResult::ReadResourceResult(r) => Some(ReadResourceResponse::Complete(r)),
                ServerResult::InputRequiredResult(r) => {
                    Some(ReadResourceResponse::InputRequired(r))
                }
                _ => None,
            },
            |ctx| self.local.read_resource(params, ctx),
        )
        .await
    }

    async fn list_prompts(
        &self,
        params: Option<PaginatedRequestParams>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        let route = self.route(&ctx).await;
        let request = ClientRequest::ListPromptsRequest(paginated(params.clone()));
        self.dispatch(
            route,
            ctx,
            request,
            |r| match r {
                ServerResult::ListPromptsResult(r) => Some(r),
                _ => None,
            },
            |ctx| self.local.list_prompts(params, ctx),
        )
        .await
    }

    async fn get_prompt(
        &self,
        params: GetPromptRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        let route = self.route(&ctx).await;
        if matches!(route, Route::Off) {
            return Err(off_error());
        }
        let mut forwarded = params.clone();
        forwarded.meta = None;
        let request = ClientRequest::GetPromptRequest(Request::new(forwarded));
        self.dispatch(
            route,
            ctx,
            request,
            |r| match r {
                ServerResult::GetPromptResult(r) => Some(GetPromptResponse::Complete(r)),
                ServerResult::InputRequiredResult(r) => Some(GetPromptResponse::InputRequired(r)),
                _ => None,
            },
            |ctx| self.local.get_prompt(params, ctx),
        )
        .await
    }

    async fn complete(
        &self,
        params: CompleteRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CompleteResult, ErrorData> {
        let route = self.route(&ctx).await;
        if matches!(route, Route::Off) {
            return Err(off_error());
        }
        let mut forwarded = params.clone();
        forwarded.meta = None;
        let request = ClientRequest::CompleteRequest(Request::new(forwarded));
        self.dispatch(
            route,
            ctx,
            request,
            |r| match r {
                ServerResult::CompleteResult(r) => Some(r),
                _ => None,
            },
            |ctx| self.local.complete(params, ctx),
        )
        .await
    }
}

// ---------------------------------------------------------------- logging

/// Logs to stderr, the only place a stdio server may write besides the protocol: `info` and
/// above from this crate, `warn` and above from the rest. Does nothing when the process
/// already has a logger (the CLI sets one up, also on stderr).
pub fn init_stderr_log() {
    static LOG: StderrLog = StderrLog;
    if log::set_logger(&LOG).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn
            || (m.level() <= log::Level::Info && m.target().starts_with("wwta"))
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let _ = writeln!(
                std::io::stderr().lock(),
                "[wwta-mcp {}] {}",
                record.level(),
                record.args()
            );
        }
    }

    fn flush(&self) {}
}
