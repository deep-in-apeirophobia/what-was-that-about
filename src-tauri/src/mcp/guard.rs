//! Checks every HTTP request passes before it reaches rmcp: path and method, Host and Origin
//! (DNS rebinding), then the bearer token. Pure: no Tauri types, so it is easy to test (and
//! to move into `wwta-mcp` later, where CI would run its tests).

use hyper::header::{AUTHORIZATION, CONTENT_LENGTH, HOST, ORIGIN};
use hyper::http::request::Parts;
use hyper::{Method, StatusCode};
use subtle::ConstantTimeEq;

/// The one path the server answers on.
pub const PATH: &str = "/mcp";

#[derive(Debug, Clone)]
pub struct GuardConfig {
    /// The port the listener is bound to.
    pub port: u16,
    /// The access token from the settings. Empty: every request is refused.
    pub token: String,
    /// Largest body announced in `Content-Length`.
    pub max_body: usize,
}

/// `Ok` when the request may go on to rmcp; else the status to answer with (`401` gets a
/// `WWW-Authenticate: Bearer` header, `405` an `Allow` header, from the caller).
pub fn check(parts: &Parts, cfg: &GuardConfig) -> Result<(), StatusCode> {
    // 1. path and method
    if parts.uri.path() != PATH {
        return Err(StatusCode::NOT_FOUND);
    }
    if ![Method::POST, Method::GET, Method::DELETE].contains(&parts.method) {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }
    // 2. Host: only the loopback names, with our port
    let host = parts
        .headers
        .get(HOST)
        .and_then(|h| h.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)?;
    if !is_local_authority(host, cfg.port) {
        return Err(StatusCode::FORBIDDEN);
    }
    // 3. Origin, when a browser sent one
    if let Some(origin) = parts.headers.get(ORIGIN) {
        let origin = origin.to_str().map_err(|_| StatusCode::FORBIDDEN)?;
        let local = origin
            .strip_prefix("http://")
            .is_some_and(|rest| is_local_authority(rest, cfg.port));
        if !local {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    // 4. bearer token, compared in constant time
    let given = parts
        .headers
        .get(AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(bearer)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if cfg.token.is_empty() || !bool::from(given.as_bytes().ct_eq(cfg.token.as_bytes())) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    // 5. body size, when announced (rmcp enforces the same limit while reading)
    if let Some(len) = parts.headers.get(CONTENT_LENGTH) {
        let len: usize = len
            .to_str()
            .ok()
            .and_then(|l| l.trim().parse().ok())
            .ok_or(StatusCode::BAD_REQUEST)?;
        if len > cfg.max_body {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
    }
    Ok(())
}

/// `127.0.0.1:<port>` or `localhost:<port>` (the name in any case).
fn is_local_authority(authority: &str, port: u16) -> bool {
    let Some((name, p)) = authority.rsplit_once(':') else {
        return false;
    };
    p == port.to_string() && (name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost"))
}

/// The token of an `Authorization: Bearer <token>` header (scheme in any case).
fn bearer(header: &str) -> Option<&str> {
    let (scheme, token) = header.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper::Request;

    fn cfg() -> GuardConfig {
        GuardConfig {
            port: 47821,
            token: "secret-token".into(),
            max_body: 4 << 20,
        }
    }

    fn req(
        f: impl FnOnce(hyper::http::request::Builder) -> hyper::http::request::Builder,
    ) -> Parts {
        let b = Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(HOST, "127.0.0.1:47821")
            .header(AUTHORIZATION, "Bearer secret-token");
        f(b).body(()).unwrap().into_parts().0
    }

    #[test]
    fn good_request_passes() {
        assert_eq!(check(&req(|b| b), &cfg()), Ok(()));
        let p = with(
            "LocalHost:47821",
            Some("http://localhost:47821"),
            Some("Bearer secret-token"),
        );
        assert_eq!(check(&p, &cfg()), Ok(()));
        let p = req(|b| b.method(Method::GET));
        assert_eq!(check(&p, &cfg()), Ok(()));
        let p = req(|b| b.method(Method::DELETE));
        assert_eq!(check(&p, &cfg()), Ok(()));
    }

    fn with(host: &str, origin: Option<&str>, auth: Option<&str>) -> Parts {
        let mut b = Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(HOST, host);
        if let Some(o) = origin {
            b = b.header(ORIGIN, o);
        }
        if let Some(a) = auth {
            b = b.header(AUTHORIZATION, a);
        }
        b.body(()).unwrap().into_parts().0
    }

    #[test]
    fn path_and_method() {
        let p = req(|b| b.uri("/other"));
        assert_eq!(check(&p, &cfg()), Err(StatusCode::NOT_FOUND));
        let p = req(|b| b.uri("/mcp/"));
        assert_eq!(check(&p, &cfg()), Err(StatusCode::NOT_FOUND));
        let p = req(|b| b.method(Method::PUT));
        assert_eq!(check(&p, &cfg()), Err(StatusCode::METHOD_NOT_ALLOWED));
        // query strings don't change the path
        let p = req(|b| b.uri("/mcp?x=1"));
        assert_eq!(check(&p, &cfg()), Ok(()));
    }

    #[test]
    fn host_must_be_loopback_with_our_port() {
        let bad = [
            "evil.example",
            "evil.example:47821",
            "127.0.0.1",
            "127.0.0.1:80",
            "localhost:4782",
            "0.0.0.0:47821",
            "[::1]:47821",
            "127.0.0.1.evil.example:47821",
        ];
        for h in bad {
            let p = with(h, None, Some("Bearer secret-token"));
            assert_eq!(check(&p, &cfg()), Err(StatusCode::FORBIDDEN), "{h}");
        }
        let mut p = with("127.0.0.1:47821", None, Some("Bearer secret-token"));
        p.headers.remove(HOST);
        assert_eq!(check(&p, &cfg()), Err(StatusCode::FORBIDDEN));
    }

    #[test]
    fn origin_when_present_must_be_local() {
        for o in [
            "https://evil.example",
            "http://evil.example:47821",
            "https://127.0.0.1:47821",
            "http://127.0.0.1:1",
            "null",
            "http://localhost:47821.evil.example",
        ] {
            let p = with("127.0.0.1:47821", Some(o), Some("Bearer secret-token"));
            assert_eq!(check(&p, &cfg()), Err(StatusCode::FORBIDDEN), "{o}");
        }
        let p = with(
            "127.0.0.1:47821",
            Some("http://127.0.0.1:47821"),
            Some("Bearer secret-token"),
        );
        assert_eq!(check(&p, &cfg()), Ok(()));
    }

    #[test]
    fn token() {
        for a in [
            None,
            Some("secret-token"),
            Some("Bearer"),
            Some("Bearer "),
            Some("Bearer secret-toke"),
            Some("Bearer secret-token2"),
            Some("Basic secret-token"),
        ] {
            let p = with("127.0.0.1:47821", None, a);
            assert_eq!(check(&p, &cfg()), Err(StatusCode::UNAUTHORIZED), "{a:?}");
        }
        let p = with("127.0.0.1:47821", None, Some("bearer secret-token"));
        assert_eq!(check(&p, &cfg()), Ok(()));
        // no token configured: nothing gets in
        let empty = GuardConfig {
            token: String::new(),
            ..cfg()
        };
        let p = with("127.0.0.1:47821", None, Some("Bearer x"));
        assert_eq!(check(&p, &empty), Err(StatusCode::UNAUTHORIZED));
    }

    #[test]
    fn host_checked_before_token() {
        // a rebinding page without the token learns nothing about the token check
        let p = with("evil.example:47821", None, None);
        assert_eq!(check(&p, &cfg()), Err(StatusCode::FORBIDDEN));
    }

    #[test]
    fn body_limit() {
        let p = req(|b| b.header(CONTENT_LENGTH, (5u64 << 20).to_string()));
        assert_eq!(check(&p, &cfg()), Err(StatusCode::PAYLOAD_TOO_LARGE));
        let p = req(|b| b.header(CONTENT_LENGTH, "100"));
        assert_eq!(check(&p, &cfg()), Ok(()));
    }
}
