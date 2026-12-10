//! Linux only: serves recordings to the webview's <audio>/<video> over loopback HTTP.
//!
//! WebKitGTK can't play media from Tauri's asset:// scheme, so the UI used to read the whole
//! file into a blob, which kept all of it in memory (two copies, in WebKit's network and web
//! processes) while the recording was open: hundreds of MB to GB for a video. Over HTTP the
//! player reads only what it plays, with range requests.
//!
//! Bound to 127.0.0.1 on a random port. Each file gets its own random token, handed out only
//! for files the asset scope allows (checked again on every request), so other programs and web
//! pages can't read files through it, and one file's URL doesn't open another. A token stands for
//! the file it was issued for (device, inode and creation time) as it was then (size and
//! modification time), not its path: if another file takes that path or the file is rewritten,
//! the old URL stops working and the next request for the path gets a new token.
//!
//! Before a request names a valid token it costs little: a capped number of connections, a
//! bounded request head read within a deadline, and the connection is closed after a refusal.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use tauri::{AppHandle, Manager};

/// Longest request head (request line and headers).
const MAX_HEAD: u64 = 16 * 1024;
/// Time to send a request head.
const HEAD_DEADLINE: Duration = Duration::from_secs(10);
/// Time a kept-alive connection may wait for its next request, and a response for the player.
const IDLE: Duration = Duration::from_secs(120);
/// Connections served at once; more are closed right away.
const MAX_CONNECTIONS: usize = 32;

/// Which file, and which version of it, a path names: device, inode and creation time (a deleted
/// file's inode can go to the next file made), plus size and modification time (a file rewritten
/// in place must not serve ranges of two versions to one player).
type FileId = (u64, u64, i64, i64, u64, i64, i64);

fn file_id(meta: &std::fs::Metadata) -> FileId {
    // birth time where the filesystem records it, else the inode change time (which also
    // changes when a new file takes the inode)
    let born = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| (d.as_secs() as i64, i64::from(d.subsec_nanos())));
    let (secs, nanos) = born.unwrap_or((meta.ctime(), meta.ctime_nsec()));
    (
        meta.dev(),
        meta.ino(),
        secs,
        nanos,
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
    )
}

#[derive(Default)]
struct Files {
    by_token: HashMap<String, (PathBuf, FileId)>,
    by_path: HashMap<PathBuf, String>,
}

struct Server {
    port: u16,
    files: Mutex<Files>,
    connections: AtomicUsize,
}

/// Set once the server is listening and its thread runs; a failed start can be retried.
static SERVER: Mutex<Option<Arc<Server>>> = Mutex::new(None);

fn server(app: &AppHandle) -> Result<Arc<Server>> {
    let mut slot = SERVER.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(s) = slot.as_ref() {
        return Ok(s.clone());
    }
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let s = Arc::new(Server {
        port: listener.local_addr()?.port(),
        files: Mutex::default(),
        connections: AtomicUsize::new(0),
    });
    let app = app.clone();
    let server = s.clone();
    std::thread::Builder::new()
        .name("media-server".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                if server.connections.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    server.connections.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let app = app.clone();
                let server2 = server.clone();
                let spawned =
                    std::thread::Builder::new()
                        .name("media-conn".into())
                        .spawn(move || {
                            serve(&app, &server2, conn);
                            server2.connections.fetch_sub(1, Ordering::SeqCst);
                        });
                if spawned.is_err() {
                    server.connections.fetch_sub(1, Ordering::SeqCst);
                }
            }
        })?;
    *slot = Some(s.clone());
    Ok(s)
}

/// URL the webview can stream `path` from. The file must be inside the asset scope.
pub fn url_for(app: &AppHandle, path: &str) -> Result<String> {
    let path = PathBuf::from(path);
    // like the asset protocol: a plain absolute path, no `..`
    if !path.is_absolute()
        || path.components().any(|c| matches!(c, Component::ParentDir))
        || !app.asset_protocol_scope().is_allowed(&path)
    {
        bail!("this file can't be played");
    }
    let s = server(app)?;
    let token = {
        let mut files = s.files.lock().unwrap();
        // read under the lock: calls for the same path see the file and the tokens in one order
        let Ok(meta) = std::fs::metadata(&path) else {
            bail!("this file can't be played");
        };
        let id = file_id(&meta);
        let current = files
            .by_path
            .get(&path)
            .filter(|t| files.by_token.get(*t).is_some_and(|(_, fid)| *fid == id))
            .cloned();
        match current {
            Some(t) => t,
            None => {
                // a new file, or another file now at this path: the old token goes
                if let Some(old) = files.by_path.remove(&path) {
                    files.by_token.remove(&old);
                }
                let t = uuid::Uuid::new_v4().simple().to_string();
                files.by_token.insert(t.clone(), (path.clone(), id));
                files.by_path.insert(path.clone(), t.clone());
                t
            }
        }
    };
    // The file name at the end helps GStreamer's type detection; only the token is used.
    let name = path
        .file_name()
        .map(|n| percent_encode(&n.to_string_lossy()))
        .unwrap_or_default();
    Ok(format!("http://127.0.0.1:{}/{token}/{name}", s.port))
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

/// A socket read that fails once `deadline` has passed, however the bytes trickle in.
struct Deadline {
    stream: TcpStream,
    deadline: Instant,
}

impl Read for Deadline {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

/// Read one line of the request head, at most `budget` bytes of it all. None past the budget.
fn read_head_line<R: BufRead>(reader: &mut R, budget: &mut u64) -> Option<String> {
    let mut line = String::new();
    let n = reader.by_ref().take(*budget).read_line(&mut line).ok()? as u64;
    *budget -= n;
    // out of budget before the end of the line
    if n > 0 && !line.ends_with('\n') {
        return None;
    }
    Some(line)
}

/// Read one request's head; None at end of stream, on garbage, or past the size or time limits.
fn read_request<R: BufRead>(reader: &mut R) -> Option<Request> {
    let mut budget = MAX_HEAD;
    let line = read_head_line(reader, &mut budget)?;
    if line.is_empty() {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let http10 = parts.next() == Some("HTTP/1.0");
    let mut range = None;
    let mut close = http10;
    loop {
        let h = read_head_line(reader, &mut budget)?;
        if h.is_empty() {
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

fn serve(app: &AppHandle, server: &Server, conn: TcpStream) {
    let _ = conn.set_write_timeout(Some(IDLE));
    let Ok(mut write) = conn.try_clone() else {
        return;
    };
    let mut reader = BufReader::with_capacity(
        4096,
        Deadline {
            stream: conn,
            deadline: Instant::now() + HEAD_DEADLINE,
        },
    );
    while let Some(req) = read_request(&mut reader) {
        let Some((path, id)) = resolve(app, server, &req.target) else {
            // no valid token: refuse and hang up
            let _ = status(&mut write, "404 Not Found");
            break;
        };
        let mut out = std::io::BufWriter::with_capacity(256 * 1024, &mut write);
        let ok = respond(&path, id, &req, &mut out).is_ok() && out.flush().is_ok();
        if !ok || req.close {
            break;
        }
        // a client with a valid token: wait up to IDLE for its next request
        reader.get_mut().deadline = Instant::now() + IDLE;
    }
}

fn status(out: &mut impl Write, code: &str) -> std::io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {code}\r\nContent-Length: 0\r\nCache-Control: no-store\r\n\r\n"
    )
}

/// The file a request names, if its token is one handed out and the scope still allows it.
fn resolve(app: &AppHandle, server: &Server, target: &str) -> Option<(PathBuf, FileId)> {
    let token = target.trim_start_matches('/').split('/').next()?;
    let (path, id) = server.files.lock().unwrap().by_token.get(token)?.clone();
    app.asset_protocol_scope()
        .is_allowed(&path)
        .then_some((path, id))
}

fn respond(path: &Path, id: FileId, req: &Request, out: &mut impl Write) -> std::io::Result<()> {
    let Ok(mut file) = std::fs::File::open(path) else {
        return status(out, "404 Not Found");
    };
    let meta = file.metadata()?;
    // another file took the path since the token was issued
    if file_id(&meta) != id {
        return status(out, "404 Not Found");
    }
    let len = meta.len();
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
        content_type(path)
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
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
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
    use super::{file_id, parse_range, read_request, MAX_HEAD};
    use std::io::{BufReader, Read};

    /// The Linux config differs from the shared one only by letting media load from this server.
    #[test]
    fn linux_csp_adds_only_the_loopback_media_source() {
        let csp = |json: &str| -> String {
            let v: serde_json::Value = serde_json::from_str(json).unwrap();
            v["app"]["security"]["csp"].as_str().unwrap().to_string()
        };
        let shared = csp(include_str!("../tauri.conf.json"));
        let linux = csp(include_str!("../tauri.linux.conf.json"));
        assert!(!shared.contains("127.0.0.1"));
        assert_eq!(
            linux,
            shared.replacen(
                "http://asset.localhost blob:",
                "http://asset.localhost http://127.0.0.1:* blob:",
                1
            )
        );
    }

    /// A file deleted and made again at the same path is another file, even when it gets the
    /// same inode back; a file rewritten in place is another version.
    #[test]
    fn a_replacement_or_rewrite_is_another_file() {
        let dir =
            std::env::temp_dir().join(format!("wwta-media-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.mp3");
        std::fs::write(&path, b"first").unwrap();
        let first = file_id(&std::fs::metadata(&path).unwrap());
        assert_eq!(first, file_id(&std::fs::metadata(&path).unwrap()));
        std::fs::remove_file(&path).unwrap();
        // past the filesystem clock's tick
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, b"second").unwrap();
        let second = file_id(&std::fs::metadata(&path).unwrap());
        assert_ne!(first, second);
        // rewritten in place: the same file, another version
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, b"!"))
            .unwrap();
        let third = file_id(&std::fs::metadata(&path).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_ne!(second, third);
    }

    #[test]
    fn request_heads() {
        let mut r = BufReader::new(
            &b"GET /t/a.mp3 HTTP/1.1\r\nRange: bytes=5-\r\nConnection: close\r\n\r\n"[..],
        );
        let req = read_request(&mut r).unwrap();
        assert_eq!(req.target, "/t/a.mp3");
        assert_eq!(req.range.as_deref(), Some("bytes=5-"));
        assert!(req.close && !req.head);
        // nothing more on the connection
        assert!(read_request(&mut r).is_none());
    }

    #[test]
    fn request_head_size_is_bounded() {
        // a line that never ends is refused once the budget is spent, not read whole
        let endless = std::io::repeat(b'a').take(MAX_HEAD * 64);
        let mut r = BufReader::new(endless);
        assert!(read_request(&mut r).is_none());
        let mut rest = Vec::new();
        r.read_to_end(&mut rest).unwrap();
        assert!(rest.len() as u64 >= MAX_HEAD * 62);

        let mut big = b"GET / HTTP/1.1\r\n".to_vec();
        for _ in 0..1000 {
            big.extend_from_slice(b"X-Pad: 0123456789012345678901234567890123456789\r\n");
        }
        big.extend_from_slice(b"\r\n");
        assert!(read_request(&mut BufReader::new(&big[..])).is_none());
    }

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
