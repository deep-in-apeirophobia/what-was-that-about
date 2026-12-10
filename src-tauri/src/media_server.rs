//! Linux only: serves recordings to the webview's <audio>/<video> over loopback HTTP.
//!
//! WebKitGTK can't play media from Tauri's asset:// scheme, so the UI used to read the whole
//! file into a blob, which kept all of it in memory (two copies, in WebKit's network and web
//! processes) while the recording was open: hundreds of MB to GB for a video. Over HTTP the
//! player reads only what it plays, with range requests.
//!
//! Bound to 127.0.0.1 on a random port; URLs carry a random token and a number standing for a
//! file the asset scope allows (checked again on every request), so other programs and web pages
//! can't read files through it.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{bail, Result};
use tauri::{AppHandle, Manager};

struct Server {
    port: u16,
    token: String,
    /// id -> file, and back (ids are reused for the same file)
    files: Mutex<(Vec<PathBuf>, HashMap<PathBuf, usize>)>,
}

static SERVER: OnceLock<Server> = OnceLock::new();

fn server(app: &AppHandle) -> Result<&'static Server> {
    if let Some(s) = SERVER.get() {
        return Ok(s);
    }
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let token = uuid::Uuid::new_v4().simple().to_string();
    let s = SERVER.get_or_init(|| Server {
        port,
        token,
        files: Mutex::default(),
    });
    // Lost a race with another first call: its listener serves; this one is dropped.
    if s.port == port {
        let app = app.clone();
        std::thread::Builder::new()
            .name("media-server".into())
            .spawn(move || {
                for conn in listener.incoming().flatten() {
                    let app = app.clone();
                    let _ = std::thread::Builder::new()
                        .name("media-conn".into())
                        .spawn(move || serve(&app, conn));
                }
            })?;
    }
    Ok(s)
}

/// URL the webview can stream `path` from. The file must be inside the asset scope.
pub fn url_for(app: &AppHandle, path: &str) -> Result<String> {
    let path = PathBuf::from(path);
    if !app.asset_protocol_scope().is_allowed(&path) {
        bail!("this file can't be played");
    }
    let s = server(app)?;
    let id = {
        let mut files = s.files.lock().unwrap();
        match files.1.get(&path) {
            Some(&id) => id,
            None => {
                let id = files.0.len();
                files.0.push(path.clone());
                files.1.insert(path.clone(), id);
                id
            }
        }
    };
    // The file name at the end helps GStreamer's type detection; only the id is used.
    let name = path
        .file_name()
        .map(|n| percent_encode(&n.to_string_lossy()))
        .unwrap_or_default();
    Ok(format!(
        "http://127.0.0.1:{}/{}/{id}/{name}",
        s.port, s.token
    ))
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

struct Request {
    head: bool,
    target: String,
    range: Option<String>,
    close: bool,
}

/// Read one request's head; None at end of stream or on garbage.
fn read_request(reader: &mut BufReader<TcpStream>) -> Option<Request> {
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let http10 = parts.next() == Some("HTTP/1.0");
    let mut range = None;
    let mut close = http10;
    let mut total = line.len();
    loop {
        let mut h = String::new();
        let n = reader.read_line(&mut h).ok()?;
        total += n;
        if n == 0 || total > 16 * 1024 {
            return None;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim();
            if k == "range" {
                range = Some(v.to_string());
            } else if k == "connection" {
                close = v.eq_ignore_ascii_case("close");
            }
        }
    }
    match method.as_str() {
        "GET" | "HEAD" => Some(Request {
            head: method == "HEAD",
            target,
            range,
            close,
        }),
        _ => None,
    }
}

fn serve(app: &AppHandle, conn: TcpStream) {
    let _ = conn.set_read_timeout(Some(Duration::from_secs(120)));
    let _ = conn.set_write_timeout(Some(Duration::from_secs(120)));
    let Ok(write) = conn.try_clone() else { return };
    let mut reader = BufReader::new(conn);
    let mut out = std::io::BufWriter::with_capacity(256 * 1024, write);
    while let Some(req) = read_request(&mut reader) {
        let ok = respond(app, &req, &mut out).is_ok() && out.flush().is_ok();
        if !ok || req.close {
            break;
        }
    }
}

fn status(out: &mut impl Write, code: &str) -> std::io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {code}\r\nContent-Length: 0\r\nCache-Control: no-store\r\n\r\n"
    )
}

/// The file a request names, if its token matches and the scope still allows it.
fn resolve(app: &AppHandle, target: &str) -> Option<PathBuf> {
    let s = SERVER.get()?;
    let mut parts = target.trim_start_matches('/').split('/');
    let token = parts.next()?;
    if token.len() != s.token.len() || !constant_time_eq(token.as_bytes(), s.token.as_bytes()) {
        return None;
    }
    let id: usize = parts.next()?.parse().ok()?;
    let path = s.files.lock().unwrap().0.get(id)?.clone();
    app.asset_protocol_scope().is_allowed(&path).then_some(path)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn respond(app: &AppHandle, req: &Request, out: &mut impl Write) -> std::io::Result<()> {
    let Some(path) = resolve(app, &req.target) else {
        return status(out, "404 Not Found");
    };
    let Ok(mut file) = std::fs::File::open(&path) else {
        return status(out, "404 Not Found");
    };
    let len = file.metadata()?.len();
    let (start, end, partial) = match req.range.as_deref().map(|r| parse_range(r, len)) {
        None => (0, len.saturating_sub(1), false),
        Some(Some((s, e))) => (s, e, true),
        Some(None) => {
            return write!(
                out,
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\n\r\n"
            );
        }
    };
    let count = if len == 0 { 0 } else { end - start + 1 };
    if partial {
        write!(
            out,
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{len}\r\n"
        )?;
    } else {
        write!(out, "HTTP/1.1 200 OK\r\n")?;
    }
    write!(
        out,
        "Content-Type: {}\r\nContent-Length: {count}\r\nAccept-Ranges: bytes\r\nCache-Control: no-store\r\n\r\n",
        content_type(&path)
    )?;
    if req.head || count == 0 {
        return Ok(());
    }
    file.seek(SeekFrom::Start(start))?;
    let copied = std::io::copy(&mut file.take(count), out)?;
    if copied < count {
        // the file shrank under us: the promised length can't be kept, so end the connection
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

/// Parse a single `bytes=` range against a file of `len` bytes (inclusive bounds).
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    // Several ranges: serve the first (players ask for one).
    let spec = spec.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    if len == 0 {
        return None;
    }
    if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        if n == 0 {
            return None;
        }
        return Some((len.saturating_sub(n), len - 1));
    }
    let start: u64 = a.parse().ok()?;
    if start >= len {
        return None;
    }
    let end = if b.is_empty() {
        len - 1
    } else {
        b.parse::<u64>().ok()?.min(len - 1)
    };
    (start <= end).then_some((start, end))
}

fn content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "m4a" | "aac" => "audio/mp4",
        "webm" => "video/webm",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "flv" | "f4a" => "video/x-flv",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-200", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-500", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=20-10", 100), None);
        assert_eq!(parse_range("bytes=-0", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
    }
}
