//! The loopback HTTP listener: hyper accepts connections on `127.0.0.1:<port>`, every request
//! goes through [`guard::check`] first, then to rmcp's Streamable HTTP service.
//!
//! Tool calls are also counted here for the `mcp request` event: only this layer sees which
//! transport a call came through (the stdio proxy marks what it forwards) and which client
//! made it. The event carries the tool's name, never its arguments or results.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, Full, Limited};
use hyper::body::{Bytes, Frame, Incoming, SizeHint};
use hyper::header::{HeaderValue, ALLOW, CONTENT_TYPE, WWW_AUTHENTICATE};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use wwta_mcp::{Backend, CancellationToken};

use super::guard::{self, GuardConfig};

type Body = BoxBody<Bytes, Infallible>;

/// Header the stdio proxy puts on what it forwards (value `stdio`).
pub use wwta_mcp::proxy::VIA_HEADER;
const SESSION_HEADER: &str = "mcp-session-id";

/// One tool call, for telemetry.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub tool: String,
    /// "http", or "stdio" when a `--mcp` process forwarded it.
    pub transport: &'static str,
    /// The client's name (e.g. "claude-code"): from its `initialize`, or from the request's own
    /// `_meta` since protocol 2026-07-28, which has no handshake and no sessions.
    pub client: Option<String>,
    pub success: bool,
    pub latency_ms: u64,
}

/// What the listener reports to the app.
pub struct Hooks {
    /// A request passed the guard (its transport).
    pub on_request: Box<dyn Fn(&'static str) + Send + Sync>,
    /// A tool call finished.
    pub on_call: Box<dyn Fn(Call) + Send + Sync>,
}

/// Binds the loopback port (IPv4 only).
pub async fn bind(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await
}

/// Serves until `ct` is cancelled; then stops accepting and closes open connections.
pub async fn serve<B: Backend>(
    listener: TcpListener,
    backend: Arc<B>,
    token: String,
    ct: CancellationToken,
    hooks: Hooks,
) {
    let hooks = Arc::new(hooks);
    let clients = Arc::new(Clients::default());
    let port = match listener.local_addr() {
        Ok(a) => a.port(),
        Err(e) => {
            log::error!("MCP listener has no address: {e}");
            return;
        }
    };
    // telemetry records only the catalogue's own tool names
    let known: Arc<std::collections::HashSet<String>> = Arc::new(
        wwta_mcp::WwtaServer::new(backend.clone())
            .all_tools()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect(),
    );
    let service = wwta_mcp::http_service(backend, port, ct.child_token());
    let cfg = Arc::new(GuardConfig {
        port,
        token,
        max_body: wwta_mcp::server::MAX_REQUEST_BODY_BYTES,
    });
    loop {
        let stream = tokio::select! {
            r = listener.accept() => match r {
                Ok((s, _)) => s,
                Err(e) => {
                    // e.g. too many open files: wait a moment instead of spinning
                    log::warn!("MCP accept failed: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                }
            },
            _ = ct.cancelled() => break,
        };
        let (service, cfg, ct, hooks, clients, known) = (
            service.clone(),
            cfg.clone(),
            ct.clone(),
            hooks.clone(),
            clients.clone(),
            known.clone(),
        );
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                let (service, cfg, hooks, clients, known) = (
                    service.clone(),
                    cfg.clone(),
                    hooks.clone(),
                    clients.clone(),
                    known.clone(),
                );
                async move {
                    let (parts, body) = req.into_parts();
                    if let Err(status) = guard::check(&parts, &cfg) {
                        return Ok::<_, Infallible>(reject(status));
                    }
                    let transport = transport(&parts.headers);
                    (hooks.on_request)(transport);
                    if parts.method != Method::POST {
                        return Ok(service.handle(Request::from_parts(parts, body)).await);
                    }
                    // read the body (within the limit) to see which tool is called
                    let bytes = match Limited::new(body, cfg.max_body).collect().await {
                        Ok(b) => b.to_bytes(),
                        Err(_) => return Ok(reject(StatusCode::PAYLOAD_TOO_LARGE)),
                    };
                    let rpc = Rpc::parse(&bytes);
                    let session = header(&parts.headers, SESSION_HEADER);
                    let started = Instant::now();
                    let resp = service
                        .handle(Request::from_parts(parts, Full::new(bytes)))
                        .await;
                    Ok(match rpc {
                        Some(Rpc::Initialize { client }) => {
                            if let Some(sid) = header(resp.headers(), SESSION_HEADER) {
                                clients.remember(sid, client);
                            }
                            resp
                        }
                        Some(Rpc::ToolCall { tool, client }) => {
                            let tool = if known.contains(&tool) {
                                tool
                            } else {
                                "other".to_string()
                            };
                            let client = client.or_else(|| session.and_then(|s| clients.get(&s)));
                            let ok = resp.status() == StatusCode::OK;
                            let done = move |success: bool, latency: Duration| {
                                (hooks.on_call)(Call {
                                    tool,
                                    transport,
                                    client,
                                    success: ok && success,
                                    latency_ms: latency.as_millis() as u64,
                                })
                            };
                            resp.map(|b| Watched::new(b, started, Box::new(done)).boxed())
                        }
                        None => resp,
                    })
                }
            });
            let conn = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), svc);
            tokio::pin!(conn);
            tokio::select! {
                _ = conn.as_mut() => {}
                _ = ct.cancelled() => {
                    conn.as_mut().graceful_shutdown();
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), conn).await;
                }
            }
        });
    }
    // the listener drops here, freeing the port
}

fn header(h: &hyper::HeaderMap, name: &str) -> Option<String> {
    h.get(name).and_then(|v| v.to_str().ok()).map(String::from)
}

fn transport(h: &hyper::HeaderMap) -> &'static str {
    match h.get(VIA_HEADER) {
        Some(v) if v.as_bytes().eq_ignore_ascii_case(b"stdio") => "stdio",
        _ => "http",
    }
}

/// What a JSON-RPC message is, as far as telemetry cares.
#[derive(Debug, PartialEq)]
enum Rpc {
    Initialize {
        client: String,
    },
    ToolCall {
        tool: String,
        /// Named in the request itself (protocol 2026-07-28 and later).
        client: Option<String>,
    },
}

/// Where a request without a session names its client.
const CLIENT_INFO_META: &str = "io.modelcontextprotocol/clientInfo";

impl Rpc {
    fn parse(body: &[u8]) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_slice(body).ok()?;
        match v["method"].as_str()? {
            "initialize" => Some(Self::Initialize {
                client: clean(v["params"]["clientInfo"]["name"].as_str().unwrap_or("")),
            }),
            "tools/call" => Some(Self::ToolCall {
                tool: clean(v["params"]["name"].as_str()?),
                client: v["params"]["_meta"][CLIENT_INFO_META]["name"]
                    .as_str()
                    .map(clean)
                    .filter(|c| !c.is_empty()),
            }),
            _ => None,
        }
    }
}

/// A short name safe to record: letters, digits and `-_. `, at most 64 characters. Anything
/// with a slash may be a path: `other`.
fn clean(s: &str) -> String {
    if s.contains(['/', '\\']) {
        return "other".into();
    }
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || "-_. ".contains(*c))
        .take(64)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Client names by session id.
#[derive(Default)]
struct Clients(Mutex<HashMap<String, String>>);

impl Clients {
    fn remember(&self, session: String, client: String) {
        let mut m = self.0.lock().unwrap();
        // sessions aren't told when they end; keep this small
        if m.len() >= 256 {
            m.clear();
        }
        m.insert(session, client);
    }

    fn get(&self, session: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap()
            .get(session)
            .cloned()
            .filter(|c| !c.is_empty())
    }
}

type Done = Box<dyn FnOnce(bool, Duration) + Send + Sync>;

/// A tool call's response body, passed through unchanged, watched for its result: a tool
/// error (`"isError":true`) or a JSON-RPC error makes the call unsuccessful. Reports when the
/// body ends or is dropped, with the time the result arrived.
struct Watched {
    inner: Body,
    started: Instant,
    /// The last bytes of the previous frame, for markers split across frames.
    tail: Vec<u8>,
    result_at: Option<Duration>,
    error: bool,
    done: Option<Done>,
}

impl Watched {
    fn new(inner: Body, started: Instant, done: Done) -> Self {
        Self {
            inner,
            started,
            tail: Vec::new(),
            result_at: None,
            error: false,
            done: Some(done),
        }
    }

    fn scan(&mut self, data: &[u8]) {
        let mut hay = std::mem::take(&mut self.tail);
        hay.extend_from_slice(data);
        let has = |m: &[u8]| hay.windows(m.len()).any(|w| w == m);
        if has(b"\"isError\":true") || has(b"\"error\":{") {
            self.error = true;
        }
        if self.result_at.is_none() && (has(b"\"result\":") || has(b"\"error\":{")) {
            self.result_at = Some(self.started.elapsed());
        }
        let keep = hay.len().saturating_sub(16);
        self.tail = hay[keep..].to_vec();
    }

    fn finish(&mut self) {
        if let Some(done) = self.done.take() {
            let latency = self.result_at.unwrap_or_else(|| self.started.elapsed());
            done(self.result_at.is_some() && !self.error, latency);
        }
    }
}

impl hyper::body::Body for Watched {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        let this = self.get_mut();
        let r = Pin::new(&mut this.inner).poll_frame(cx);
        match &r {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(d) = frame.data_ref() {
                    let d = d.clone();
                    this.scan(&d);
                }
            }
            Poll::Ready(None) => this.finish(),
            _ => {}
        }
        r
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.finish();
    }
}

/// An answer to a request the guard refused. No CORS headers, ever.
fn reject(status: StatusCode) -> Response<Body> {
    let text = match status {
        StatusCode::UNAUTHORIZED => "missing or wrong access token\n",
        StatusCode::FORBIDDEN => "only local clients may connect\n",
        StatusCode::NOT_FOUND => "not found; the MCP endpoint is /mcp\n",
        StatusCode::METHOD_NOT_ALLOWED => "method not allowed\n",
        StatusCode::PAYLOAD_TOO_LARGE => "request too large\n",
        _ => "",
    };
    let body = if text.is_empty() {
        Empty::new().boxed()
    } else {
        Full::new(Bytes::from_static(text.as_bytes())).boxed()
    };
    let mut r = Response::new(body);
    *r.status_mut() = status;
    let h = r.headers_mut();
    h.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    match status {
        StatusCode::UNAUTHORIZED => {
            h.insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        StatusCode::METHOD_NOT_ALLOWED => {
            h.insert(ALLOW, HeaderValue::from_static("GET, POST, DELETE"));
        }
        _ => {}
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use wwta_mcp::db_backend::DbBackend;

    const INIT: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#;

    /// One raw HTTP/1.1 request; returns the status code and the whole response.
    async fn send(port: u16, host: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let mut req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nContent-Length: {}\r\n",
            body.len()
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        req.push_str(body);
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        // an SSE answer may keep the stream open: read until the result arrived
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let mut buf = [0u8; 4096];
            loop {
                let n = s.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&out);
                if text.contains("\"result\"")
                    || (text.contains("\r\n\r\n") && !text.starts_with("HTTP/1.1 200"))
                {
                    break;
                }
            }
        })
        .await;
        let text = String::from_utf8_lossy(&out).into_owned();
        let code = text
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        (code, text)
    }

    #[test]
    fn rpc_and_names() {
        assert_eq!(
            Rpc::parse(br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_transcript","arguments":{"recordingId":"x"}}}"#),
            Some(Rpc::ToolCall { tool: "get_transcript".into(), client: None })
        );
        assert_eq!(
            Rpc::parse(br#"{"method":"tools/call","params":{"name":"search","_meta":{"io.modelcontextprotocol/clientInfo":{"name":"/home/sam/agent","version":"1"}}}}"#),
            Some(Rpc::ToolCall { tool: "search".into(), client: Some("other".into()) })
        );
        assert_eq!(
            Rpc::parse(
                br#"{"method":"initialize","params":{"clientInfo":{"name":"claude-code\n<b>"}}}"#
            ),
            Some(Rpc::Initialize {
                client: "claude-codeb".into()
            })
        );
        assert_eq!(Rpc::parse(br#"{"method":"tools/list"}"#), None);
        assert_eq!(Rpc::parse(b"not json"), None);
        assert_eq!(clean(&"x".repeat(100)).len(), 64);
        assert_eq!(clean("/home/sam/bin/agent"), "other");
        assert_eq!(clean(r"C:\\Users\\sam"), "other");
    }

    async fn watch(frames: &[&str]) -> (bool, bool) {
        let out = Arc::new(Mutex::new(None));
        let o = out.clone();
        // split into the given frames
        let parts: Vec<Result<Frame<Bytes>, Infallible>> = frames
            .iter()
            .map(|f| Ok(Frame::data(Bytes::from(f.to_string()))))
            .collect();
        let stream = http_body_util::StreamBody::new(futures_util::stream::iter(parts)).boxed();
        let w = Watched::new(
            stream,
            Instant::now(),
            Box::new(move |ok, _| *o.lock().unwrap() = Some(ok)),
        );
        let _ = w.collect().await;
        let r = *out.lock().unwrap();
        (r.is_some(), r.unwrap_or(false))
    }

    #[tokio::test]
    async fn watched_bodies_report_success() {
        assert_eq!(
            watch(&[r#"data: {"jsonrpc":"2.0","id":2,"result":{"content":[],"isError":false}}"#])
                .await,
            (true, true)
        );
        // the marker split across frames
        assert_eq!(
            watch(&[
                r#"data: {"id":2,"result":{"content":[],"isErr"#,
                r#"or":true}}"#
            ])
            .await,
            (true, false)
        );
        assert_eq!(
            watch(&[r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32602,"message":"x"}}"#]).await,
            (true, false)
        );
        // no result at all (the client went away)
        assert_eq!(watch(&["data: \n\n"]).await, (true, false));
    }

    #[tokio::test]
    async fn guard_in_front_of_rmcp() {
        let dir = std::env::temp_dir().join(format!("wwta-mcp-http-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let listener = bind(0).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let ct = CancellationToken::new();
        let count = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(Mutex::new(Vec::<Call>::new()));
        let (c, cs) = (count.clone(), calls.clone());
        let task = tokio::spawn(serve(
            listener,
            Arc::new(DbBackend::new(dir.clone())),
            "tok".into(),
            ct.clone(),
            Hooks {
                on_request: Box::new(move |_| {
                    c.fetch_add(1, Ordering::Relaxed);
                }),
                on_call: Box::new(move |call| cs.lock().unwrap().push(call)),
            },
        ));
        let host = format!("127.0.0.1:{port}");
        let auth = [("Authorization", "Bearer tok")];

        let (code, text) = send(port, &host, &[], INIT).await;
        assert_eq!(code, 401, "{text}");
        assert!(
            text.to_lowercase().contains("www-authenticate: bearer"),
            "{text}"
        );
        assert!(!text.to_lowercase().contains("access-control"), "{text}");
        assert_eq!(
            send(port, &host, &[("Authorization", "Bearer nope")], INIT)
                .await
                .0,
            401
        );
        assert_eq!(send(port, "evil.example", &auth, INIT).await.0, 403);
        let evil = [
            ("Authorization", "Bearer tok"),
            ("Origin", "https://evil.example"),
        ];
        assert_eq!(send(port, &host, &evil, INIT).await.0, 403);
        assert_eq!(
            count.load(Ordering::Relaxed),
            0,
            "refused requests aren't counted"
        );

        let (code, text) = send(port, &host, &auth, INIT).await;
        assert_eq!(code, 200, "{text}");
        assert!(text.contains("\"serverInfo\""), "{text}");
        assert!(text.contains("\"wwta\""), "{text}");
        assert_eq!(count.load(Ordering::Relaxed), 1);

        // a tool call in that session, forwarded by a stdio process, is recorded by name
        let sid = text
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("mcp-session-id:")
                    .map(|_| l)
            })
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string())
            .expect("a session id");
        let pv = ("MCP-Protocol-Version", "2025-06-18");
        let sess = [auth[0], ("Mcp-Session-Id", sid.as_str()), pv];
        let initialized = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(send(port, &host, &sess, initialized).await.0, 202);
        let via = [
            auth[0],
            ("Mcp-Session-Id", sid.as_str()),
            pv,
            (VIA_HEADER, "stdio"),
        ];
        let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_status","arguments":{}}}"#;
        let (code, text) = send(port, &host, &via, call).await;
        assert_eq!(code, 200, "{text}");
        let unknown = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"no_such_tool","arguments":{"secret":"x"}}}"#;
        send(port, &host, &sess, unknown).await;

        // protocol 2026-07-28: no handshake and no session, each request says who it is from
        let meta = r#""_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"modern","version":"1"},"io.modelcontextprotocol/clientCapabilities":{}}"#;
        let modern = |method: &'static str| {
            vec![
                auth[0],
                ("MCP-Protocol-Version", "2026-07-28"),
                ("Mcp-Method", method),
            ]
        };
        let discover =
            format!(r#"{{"jsonrpc":"2.0","id":4,"method":"server/discover","params":{{{meta}}}}}"#);
        let (code, text) = send(port, &host, &modern("server/discover"), &discover).await;
        assert_eq!(code, 200, "{text}");
        assert!(text.contains("2026-07-28"), "{text}");
        let mut named = modern("tools/call");
        named.push(("Mcp-Name", "get_status"));
        let call = format!(
            r#"{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"get_status","arguments":{{}},{meta}}}}}"#
        );
        let (code, text) = send(port, &host, &named, &call).await;
        assert_eq!(code, 200, "{text}");
        assert!(text.contains("structuredContent"), "{text}");
        assert!(
            !text.to_lowercase().contains("mcp-session-id"),
            "no session: {text}"
        );

        // the bodies were dropped with the connections
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let calls = calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert_eq!(calls[0].tool, "get_status");
        assert_eq!(calls[0].transport, "stdio");
        assert_eq!(calls[0].client.as_deref(), Some("test"));
        assert!(calls[0].success, "{calls:?}");
        assert_eq!(calls[1].tool, "other", "unknown tool names aren't recorded");
        assert_eq!(calls[1].transport, "http");
        assert!(!calls[1].success, "{calls:?}");
        assert_eq!(calls[2].tool, "get_status");
        assert_eq!(calls[2].client.as_deref(), Some("modern"));
        assert!(calls[2].success, "{calls:?}");

        // stopping frees the port
        ct.cancel();
        task.await.unwrap();
        bind(port).await.expect("port free again after stop");
        let _ = std::fs::remove_dir_all(dir);
    }
}
