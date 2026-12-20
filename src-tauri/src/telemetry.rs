//! Anonymous usage analytics (PostHog) and crash reporting (Sentry).
//!
//! Both are on by default with an opt-out in Settings → Privacy, and both are compiled in only
//! when their keys are provided at build time (`POSTHOG_KEY`, `SENTRY_DSN`; see `.env.example`).
//! Events carry an anonymous install id and coarse facts (models, formats, durations, timings).
//! They never contain recordings, transcripts, notes, titles, file names, search text or keys.
//! Analytics events queue on disk and are sent in batches when the machine is online.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Map, Value};

pub const POSTHOG_KEY: Option<&str> = option_env!("POSTHOG_KEY");
pub const POSTHOG_HOST: Option<&str> = option_env!("POSTHOG_HOST");
pub const SENTRY_DSN: Option<&str> = option_env!("SENTRY_DSN");
/// "stable" (CI builds of main), "nightly" (CI builds of dev), "ci" (other CI builds),
/// "dev"/"local" otherwise. Only stable and nightly builds update themselves.
pub const CHANNEL: &str = match option_env!("WWTA_CHANNEL") {
    Some(c) => c,
    None if cfg!(debug_assertions) => "dev",
    None => "local",
};
/// CI run number this executable was built from (unset in local builds).
pub const BUILD: Option<&str> = option_env!("WWTA_BUILD");
const MAX_QUEUE: usize = 2000;

pub fn native_build() -> Option<u64> {
    BUILD.and_then(|b| b.trim().parse().ok())
}

/// Version for analytics, as the release tag names it: `0.1.0-build.42` (stable),
/// `0.1.0-nightly.42`, `0.1.0-ci.42`, or `0.1.0-dev` / `0.1.0-local` without a build number.
/// The base version stays the same across builds, so the build number tells them apart.
pub fn app_version(build: Option<u64>) -> String {
    wwta_update::manifest::release_version(env!("WWTA_APP_VERSION"), CHANNEL, build)
}

// ------------------------------------------------------------------ privacy scrubbing

/// Remove things that could identify a person or their content from free text: absolute paths,
/// quoted file names, and tokens and keys.
///
/// File names often contain spaces, so nothing marks where an unquoted path ends. Our errors
/// put the reason after the path (`opening <path>: <reason>`), so see [`path_end`]: when it
/// isn't clear, too much is removed rather than too little.
pub fn scrub(s: &str) -> String {
    static FILE: OnceLock<regex::Regex> = OnceLock::new();
    static CURLY: OnceLock<regex::Regex> = OnceLock::new();
    let curly = CURLY.get_or_init(|| regex::Regex::new("“([^\n]*)”").unwrap());
    static RES: OnceLock<Vec<(regex::Regex, &'static str)>> = OnceLock::new();
    // a quoted name without its folder: the attached file "Notes.pdf" is missing
    let file = FILE.get_or_init(|| {
        regex::Regex::new(r#""[^"\n]*\.([0-9]*[A-Za-z][A-Za-z0-9]*)(\\?)""#).unwrap()
    });
    let res = RES.get_or_init(|| {
        vec![
            (
                regex::Regex::new(r"(?i)(session|token|key)=[^&\s'\x22]+").unwrap(),
                "$1=<redacted>",
            ),
            (
                regex::Regex::new(r"(?i)\b(sk|phc)-[A-Za-z0-9_\-]{8,}").unwrap(),
                "<redacted>",
            ),
        ]
    });
    // The app's own messages put names and user text in curly quotes (a file name, a recording's
    // title, a search), so whatever they enclose goes, before a `/` in it can be taken for a
    // path. A name can contain `”` itself, so the match runs to the last one on the line.
    let out = curly.replace_all(s, |c: &regex::Captures| match &c[1] {
        "…" => c[0].to_string(),
        _ => "“…”".to_string(),
    });
    let mut out = scrub_paths(&out);
    out = file
        .replace_all(&out, |c: &regex::Captures| {
            // a URL stays readable; an extension is at most 10 characters
            match c[0].contains("://") || c[1].len() > 10 {
                true => c[0].to_string(),
                false => format!("\"<file>{}\"", &c[2]),
            }
        })
        .into_owned();
    for (re, rep) in res {
        out = re.replace_all(&out, *rep).into_owned();
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Found {
    Url,
    UnixPath,
    /// Drive letter or network share. Names in it can't contain `: " < > | *`.
    WindowsPath,
}

fn scrub_paths(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while let Some((start, body, kind)) = next_path(s, pos, false) {
        out.push_str(&s[pos..start]);
        if kind == Found::Url {
            out.push_str(&scrub_local_url(&s[start..body]));
            pos = body;
            continue;
        }
        // A path ends at the latest where its line does, or before the next path or URL.
        let line_end = s[body..].find(['\n', '\r']).map_or(s.len(), |i| body + i);
        let limit = next_path(&s[..line_end], body, true).map_or(line_end, |(next, ..)| {
            let before = s[..next].trim_end_matches(is_opener).trim_end();
            before.len().max(body)
        });
        pos = path_end(&s[..limit], start, body, kind, limit < line_end);
        out.push_str("<path>");
    }
    out.push_str(&s[pos..]);
    out
}

/// Characters that can come right before a path that they quote or enclose.
fn is_opener(c: char) -> bool {
    "\"'`“‘«([{<=".contains(c)
}

/// The next absolute path or URL at or after `from`: where it starts, where its recognized
/// prefix ends (the whole of it for a URL), and what it is. With `separate`, only one set apart
/// by a space counts, so that a folder inside the current path isn't taken for a new path.
fn next_path(s: &str, from: usize, separate: bool) -> Option<(usize, usize, Found)> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(
            r#"(?x)
            (?P<url> [A-Za-z][A-Za-z0-9+.\-]+://[^\s"<>]* )
            | (?P<drive> \b[A-Za-z]:[\\/] )
            # \\server\share and \\?\C:\, with the backslashes doubled in Debug output
            | (?P<share> \\\\+[?.]\\+(?:[A-Za-z]:)? | \\\\+[^\\/\s:"<>|*?]+\\ )
            # where people's files usually are, whatever comes before
            | (?P<usual> /(?:home|Users|root|tmp|var|mnt|media|run|Volumes)/ )
            # any other absolute path with a folder in it
            | (?P<other> ~?/{1,2}[^/\n"<>]+/ )
            "#,
        )
        .unwrap()
    });
    let mut at = from;
    loop {
        let c = re.captures_at(s, at)?;
        let m = c.get(0)?;
        let before = &s[..m.start()];
        let last = before.chars().next_back();
        let mut kind = Found::UnixPath;
        let mut ok = true;
        let mut body = m.end();
        if c.name("url").is_some() {
            let scheme = &m.as_str()[..m.as_str().find("://").unwrap_or(0)];
            if ["file", "smb", "afp"]
                .iter()
                .any(|x| scheme.eq_ignore_ascii_case(x))
            {
                body = m.start() + scheme.len() + 3;
            } else {
                kind = Found::Url;
            }
        } else if c.name("drive").is_some() {
            kind = Found::WindowsPath;
        } else if c.name("usual").is_none() {
            if c.name("share").is_some() {
                kind = Found::WindowsPath;
            }
            // not the middle of a word or a relative path, and not the hint about download
            // links in wwta-core's adobe_connect.rs
            ok = last.is_none_or(|l| l.is_whitespace() || is_opener(l) || ":,;|".contains(l))
                && !s[m.start()..].starts_with("/output/download.zip");
            // its first folder ran into a URL (`GET /models failed, see https://…`)
            if c.name("other").is_some() {
                ok &= !(m.as_str().ends_with(":/") && s[m.end()..].starts_with('/'));
            }
        }
        if separate {
            let outside = before.strip_suffix(is_opener).unwrap_or(before);
            ok &= outside.ends_with(char::is_whitespace);
        }
        if ok {
            return Some((m.start(), body, kind));
        }
        at = m.start() + s[m.start()..].chars().next().map_or(1, char::len_utf8);
    }
}

/// Where the path that starts at `start` (and whose prefix ends at `body`) ends in `text`, which
/// stops before the next path or URL if there is one on the line (`more`).
fn path_end(text: &str, start: usize, body: usize, kind: Found, more: bool) -> usize {
    let rest = &text[body..];
    let windows = kind == Found::WindowsPath;
    let quote = match text[..start].chars().next_back() {
        Some(q @ ('"' | '\'' | '`')) => Some(q),
        Some('“') => Some('”'),
        Some('‘') => Some('’'),
        Some('«') => Some('»'),
        _ => None,
    };
    if let Some(end) = quote.and_then(|q| closing_quote(rest, q, windows)) {
        return body + end;
    }
    if windows {
        let end = rest.find([':', '"', '<', '>', '|', '*']);
        return body + end.unwrap_or(rest.len());
    }
    // A Unix name can contain anything, also ": ", so only what follows the last one is taken
    // for the reason, and only if it doesn't look like the rest of a name. Before another path,
    // a reason ends in a colon (`<path>: can't open: <path>`, but not `<path> to <path>`). The
    // search starts with the path, whose first folder can hold the `: ` (`/notes.mp3: reason/…`).
    let rest = rest.trim_end();
    let (rest, colon) = match rest.strip_suffix(':') {
        Some(r) => (r, true),
        None => (rest, false),
    };
    let end = body + rest.len();
    let whole = &text[start..end];
    match whole.rfind(": ").filter(|_| colon || !more) {
        Some(i) if !looks_like_name(&whole[i + 2..]) => start + i,
        _ => end,
    }
}

/// The quote that ends a quoted path. Names contain quotes too (`'/home/ali/Ali's talk.mp3'`),
/// so prefer one that is followed by punctuation, and otherwise take the last one.
fn closing_quote(rest: &str, quote: char, windows: bool) -> Option<usize> {
    let mut last = None;
    for (i, _) in rest.match_indices(quote) {
        let backslashes = rest[..i].bytes().rev().take_while(|b| *b == b'\\').count();
        if quote == '"' && backslashes % 2 == 1 {
            continue; // escaped in Debug output
        }
        let after = &rest[i + quote.len_utf8()..];
        let ends = after.is_empty()
            || after == ":"
            || after.starts_with(": ")
            || after.starts_with([';', ')', ']', '}'])
            || (quote != '\'' && after.starts_with(','));
        if ends || (windows && quote == '"') {
            return Some(i);
        }
        last = Some(i);
    }
    last
}

/// Whether the text after a ": " is more likely the rest of a file name than an error reason.
fn looks_like_name(s: &str) -> bool {
    static EXT: OnceLock<regex::Regex> = OnceLock::new();
    let ext = EXT.get_or_init(|| regex::Regex::new(r"\.([0-9]*[A-Za-z][A-Za-z0-9]*)\W*$").unwrap());
    if s.contains("(os error ") {
        return false;
    }
    // any extension: taking a reason for a name only removes more
    s.replace("I/O", "").contains(['/', '\\']) || ext.is_match(s)
}

/// URLs stay readable, except the app's own file URLs, which hold a local path or file name.
fn scrub_local_url(url: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(
            r"(?i)^((?:asset://[^/]*|https?://(?:asset\.localhost|127\.0\.0\.1(?::\d+)?))/).*?([).,:;']*)$",
        )
        .unwrap()
    });
    match re.captures(url) {
        Some(c) if c[0].len() > c[1].len() => format!("{}<path>{}", &c[1], &c[2]),
        _ => url.to_string(),
    }
}

/// Coarse category for an error message, safe to send as an analytics property.
pub fn error_kind(msg: &str) -> &'static str {
    let m = msg.to_ascii_lowercase();
    if m.contains("cancel") {
        "cancelled"
    // a local agent's errors (wwta_core::acp::AcpError), before the broader words below
    } else if m.contains("agent not installed") {
        "agent_missing"
    } else if m.contains("agent needs sign-in") {
        "agent_auth"
    } else if m.contains("agent stopped unexpectedly") {
        "agent_crashed"
    } else if m.contains("agent timed out") {
        "agent_timeout"
    } else if m.contains("401") || m.contains("api key") {
        "auth"
    } else if m.contains("402") || m.contains("credits") {
        "credits"
    } else if m.contains("429") || m.contains("rate limit") {
        "rate_limited"
    } else if m.contains("checksum") {
        "checksum"
    } else if m.contains("unsupported") || m.contains("decod") {
        "unsupported_media"
    } else if m.contains("vulkan") || m.contains("gpu") {
        "gpu"
    } else if m.contains("not installed") || m.contains("missing") {
        "missing_model"
    } else if m.contains("timed out")
        || m.contains("connect")
        || m.contains("network")
        || m.contains("dns")
    {
        "network"
    } else if m.contains("space") || m.contains("disk") {
        "disk"
    } else {
        "other"
    }
}

pub fn duration_bucket(secs: f64) -> &'static str {
    match secs {
        s if s < 60.0 => "<1m",
        s if s < 600.0 => "1-10m",
        s if s < 1800.0 => "10-30m",
        s if s < 3600.0 => "30-60m",
        s if s < 7200.0 => "1-2h",
        _ => ">2h",
    }
}

pub fn size_bucket_mb(bytes: u64) -> &'static str {
    match bytes / 1_000_000 {
        0..=9 => "<10MB",
        10..=99 => "10-100MB",
        100..=499 => "100-500MB",
        500..=1999 => "0.5-2GB",
        _ => ">2GB",
    }
}

/// Lowercase extension of a path ("folder" for directories), or "none".
pub fn format_of(path: &Path) -> String {
    if path.is_dir() {
        return "folder".into();
    }
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "none".into())
}

// ------------------------------------------------------------------ PostHog

pub struct Analytics {
    enabled: AtomicBool,
    key: Option<&'static str>,
    host: String,
    install_id: String,
    session_id: String,
    queue_path: PathBuf,
    queue: Mutex<Vec<Value>>,
    base: Mutex<Map<String, Value>>,
}

fn os_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "Mac OS X",
        "linux" => "Linux",
        other => other,
    }
}

impl Analytics {
    pub fn new(data_dir: &Path, enabled: bool) -> Arc<Self> {
        let key = POSTHOG_KEY.filter(|k| !k.trim().is_empty());
        if key.is_none() && cfg!(debug_assertions) {
            log::error!(
                "POSTHOG_KEY variable required by PostHog is missing or un-configured, this causes events to be silently \
                 missed. This error stops appearing once POSTHOG_KEY is configured"
            );
        }
        let id_path = data_dir.join("telemetry.json");
        let install_id = std::fs::read(&id_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v["installId"].as_str().map(String::from))
            .unwrap_or_else(|| {
                let id = uuid::Uuid::new_v4().to_string();
                let _ = std::fs::write(&id_path, json!({ "installId": id }).to_string());
                id
            });
        let queue_path = data_dir.join("telemetry-queue.jsonl");
        let queue: Vec<Value> = if enabled {
            std::fs::read_to_string(&queue_path)
                .unwrap_or_default()
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect()
        } else {
            let _ = std::fs::remove_file(&queue_path);
            vec![]
        };
        let mut base = Map::new();
        if let Some(b) = native_build() {
            base.insert("native_build".into(), json!(b));
        }
        base.insert("$os".into(), json!(os_name()));
        base.insert("arch".into(), json!(std::env::consts::ARCH));
        base.insert("channel".into(), json!(CHANNEL));
        base.insert("$lib".into(), json!("wwta-desktop"));
        let this = Arc::new(Self {
            enabled: AtomicBool::new(enabled),
            key,
            host: POSTHOG_HOST
                .filter(|h| !h.trim().is_empty())
                .unwrap_or("https://us.i.posthog.com")
                .trim_end_matches('/')
                .to_string(),
            install_id,
            session_id: uuid::Uuid::new_v4().to_string(),
            queue_path,
            queue: Mutex::new(queue),
            base: Mutex::new(base),
        });
        this.set_build(native_build());
        this
    }

    /// The build in use, which a UI-only update can move past the executable's own build.
    pub fn set_build(&self, build: Option<u64>) {
        let mut base = self.base.lock().unwrap();
        base.insert("$app_version".into(), json!(app_version(build)));
        if let Some(b) = build {
            base.insert("$app_build".into(), json!(b));
        }
    }

    pub fn active(&self) -> bool {
        self.key.is_some() && self.enabled.load(Ordering::Relaxed)
    }

    /// Properties attached to every event (e.g. GPU details once detected).
    pub fn set_base(&self, key: &str, value: Value) {
        self.base.lock().unwrap().insert(key.into(), value);
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        if !on {
            self.queue.lock().unwrap().clear();
            let _ = std::fs::remove_file(&self.queue_path);
        }
    }

    pub fn capture(&self, event: &str, props: Value) {
        if !self.active() {
            return;
        }
        let mut p = self.base.lock().unwrap().clone();
        if let Value::Object(extra) = props {
            p.extend(extra);
        }
        p.insert("distinct_id".into(), json!(self.install_id));
        p.insert("$session_id".into(), json!(self.session_id));
        p.insert("$process_person_profile".into(), json!(false));
        let ev = json!({
            "event": event,
            "properties": p,
            "timestamp": wwta_core::types::now_iso(),
            "uuid": uuid::Uuid::new_v4().to_string(),
        });
        let mut q = self.queue.lock().unwrap();
        if q.len() >= MAX_QUEUE {
            q.remove(0);
        }
        q.push(ev.clone());
        drop(q);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.queue_path)
        {
            use std::io::Write;
            let _ = writeln!(f, "{ev}");
        }
    }

    async fn flush(&self, client: &wwta_core::reqwest::Client) {
        let Some(key) = self.key else { return };
        if !self.active() {
            return;
        }
        let batch: Vec<Value> = {
            let q = self.queue.lock().unwrap();
            if q.is_empty() {
                return;
            }
            q.iter().take(500).cloned().collect()
        };
        let n = batch.len();
        let resp = client
            .post(format!("{}/batch/", self.host))
            .json(&json!({ "api_key": key, "batch": batch }))
            .send()
            .await;
        let sent = match resp {
            Ok(r) if r.status().is_success() => true,
            // malformed batch: drop it instead of retrying forever
            Ok(r) if r.status().is_client_error() && r.status().as_u16() != 429 => {
                log::warn!("analytics batch rejected: {}", r.status());
                true
            }
            Ok(r) => {
                log::debug!("analytics flush failed: {}", r.status());
                false
            }
            Err(e) => {
                log::debug!("analytics offline: {e}");
                false
            }
        };
        if sent {
            let mut q = self.queue.lock().unwrap();
            let k = n.min(q.len());
            q.drain(..k);
            let rest: String = q.iter().map(|e| format!("{e}\n")).collect();
            let _ = std::fs::write(&self.queue_path, rest);
        }
    }

    /// Send queued events every minute (and shortly after start).
    pub fn spawn_flusher(self: &Arc<Self>) {
        if self.key.is_none() {
            return;
        }
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            wwta_core::ensure_crypto_provider();
            let Ok(client) = wwta_core::reqwest::Client::builder()
                .user_agent(concat!("what-was-that-about/", env!("CARGO_PKG_VERSION")))
                .timeout(Duration::from_secs(20))
                .build()
            else {
                return;
            };
            tokio::time::sleep(Duration::from_secs(5)).await;
            loop {
                this.flush(&client).await;
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
    }
}

// ------------------------------------------------------------------ Sentry

static CRASH_REPORTS: AtomicBool = AtomicBool::new(false);

pub fn set_crash_reports(on: bool) {
    CRASH_REPORTS.store(on, Ordering::Relaxed);
}

/// Read the opt-outs straight from settings.json: Sentry must start before Tauri (and runs
/// again inside its crash-reporter process), when Tauri's path helpers aren't available.
pub fn early_settings(identifier: &str) -> (bool, bool) {
    switches(settings_path(identifier).as_deref())
}

fn settings_path(identifier: &str) -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(identifier).join("settings.json"))
}

/// (statistics, crash reports) as settings.json has them; both on when it's missing.
fn switches(settings: Option<&Path>) -> (bool, bool) {
    let v: Value = settings
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    (
        v["analyticsEnabled"].as_bool().unwrap_or(true),
        v["crashReportsEnabled"].as_bool().unwrap_or(true),
    )
}

fn scrub_event(
    mut event: sentry::protocol::Event<'static>,
) -> Option<sentry::protocol::Event<'static>> {
    if !CRASH_REPORTS.load(Ordering::Relaxed) {
        return None;
    }
    clean_event(&mut event);
    Some(event)
}

fn clean_event(event: &mut sentry::protocol::Event<'static>) {
    use sentry::protocol::DebugImage;
    event.server_name = None;
    event.user = None;
    if let Some(sentry::protocol::Context::Device(d)) = event.contexts.get_mut("device") {
        d.name = None;
    }
    // Loaded libraries come with their absolute path, which holds the user name when the app is
    // installed per user (C:\Users\<name>\AppData\Local\…). Sentry finds debug files by their
    // id, so the file name is enough.
    let file_name = |p: &mut String| *p = p.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    for image in event.debug_meta.to_mut().images.iter_mut() {
        match image {
            DebugImage::Apple(i) => file_name(&mut i.name),
            DebugImage::Symbolic(i) => {
                file_name(&mut i.name);
                i.debug_file.as_mut().map(file_name);
            }
            DebugImage::Wasm(i) => {
                file_name(&mut i.name);
                i.debug_file.as_mut().map(file_name);
            }
            _ => {}
        }
    }
    scrub_event_text(event);
}

/// Scrub every free-text field of an event.
fn scrub_event_text(event: &mut sentry::protocol::Event<'static>) {
    if let Some(m) = event.message.as_mut() {
        *m = scrub(m);
    }
    if let Some(l) = event.logentry.as_mut() {
        l.message = scrub(&l.message);
        l.params.iter_mut().for_each(scrub_value);
    }
    for ex in event.exception.values.iter_mut() {
        if let Some(v) = ex.value.as_mut() {
            *v = scrub(v);
        }
    }
    event
        .breadcrumbs
        .values
        .iter_mut()
        .for_each(scrub_breadcrumb);
    event.extra.values_mut().for_each(scrub_value);
}

fn scrub_breadcrumb(b: &mut sentry::Breadcrumb) {
    static ATTR: OnceLock<regex::Regex> = OnceLock::new();
    if let Some(m) = b.message.as_mut() {
        // The UI's click and input breadcrumbs name the element by a selector with the title,
        // aria-label and alt text of it and its parents, which can quote a task or a file name.
        // The SDK doesn't escape quotes in them, so nothing marks where such a value ends:
        // everything from the first one is removed.
        if b.category.as_deref().is_some_and(|c| c.starts_with("ui.")) {
            let attr = ATTR.get_or_init(|| {
                regex::Regex::new(r#"(?s)\[(aria-label|title|alt|name)=".*"#).unwrap()
            });
            *m = attr.replace(m, "[$1=\"…\"]").into_owned();
        }
        *m = scrub(m);
    }
    b.data.values_mut().for_each(scrub_value);
}

/// Scrub all strings in a JSON value (the UI's console breadcrumbs hold their arguments in an
/// array).
fn scrub_value(v: &mut Value) {
    match v {
        Value::String(s) => *s = scrub(s),
        Value::Array(a) => a.iter_mut().for_each(scrub_value),
        Value::Object(o) => o.values_mut().for_each(scrub_value),
        _ => {}
    }
}

/// The same scrubbing as [`scrub_event`], for an event in a raw envelope. Stack traces and
/// `debug_meta` are left alone: they point into the app's own code.
fn scrub_event_json(event: &mut Value) {
    let Value::Object(e) = event else { return };
    e.remove("user");
    e.remove("server_name");
    if let Some(Value::Object(d)) = e.get_mut("contexts").and_then(|c| c.get_mut("device")) {
        d.remove("name");
    }
    for key in ["message", "logentry", "extra", "breadcrumbs"] {
        if let Some(v) = e.get_mut(key) {
            scrub_value(v);
        }
    }
    // `{"values": [...]}`, or a plain list in older SDKs
    let exceptions = match e.get_mut("exception") {
        Some(Value::Object(o)) => o.get_mut("values"),
        other => other,
    };
    if let Some(Value::Array(exceptions)) = exceptions {
        for ex in exceptions {
            if let Some(v) = ex.get_mut("value") {
                scrub_value(v);
            }
        }
    }
}

/// Scrub the events in an envelope that Sentry couldn't parse, as bytes in the envelope format
/// (a header line, then items that each have a header line and a payload). `None` if it isn't
/// a valid envelope.
fn scrub_raw_envelope(raw: &[u8]) -> Option<Vec<u8>> {
    fn line(b: &[u8]) -> (&[u8], &[u8]) {
        match b.iter().position(|&c| c == b'\n') {
            Some(i) => (&b[..i], &b[i + 1..]),
            None => (b, &[]),
        }
    }
    let (header, mut rest) = line(raw);
    serde_json::from_slice::<Map<String, Value>>(header).ok()?;
    let mut out = header.to_vec();
    out.push(b'\n');
    while !rest.is_empty() {
        let (item_header, after) = line(rest);
        if item_header.iter().all(u8::is_ascii_whitespace) {
            rest = after;
            continue;
        }
        let mut item: Map<String, Value> = serde_json::from_slice(item_header).ok()?;
        let (payload, after) = match item.get("length") {
            Some(len) => {
                let len = usize::try_from(len.as_u64()?).ok()?;
                let after_payload = after.get(len..)?;
                (
                    &after[..len],
                    after_payload.strip_prefix(b"\n").unwrap_or(after_payload),
                )
            }
            None => line(after),
        };
        let scrubbed;
        let payload = if item.get("type").and_then(Value::as_str) == Some("event") {
            let mut event: Value = serde_json::from_slice(payload).ok()?;
            scrub_event_json(&mut event);
            scrubbed = serde_json::to_vec(&event).ok()?;
            item.insert("length".into(), json!(scrubbed.len()));
            &scrubbed[..]
        } else {
            payload
        };
        out.extend(serde_json::to_vec(&item).ok()?);
        out.push(b'\n');
        out.extend(payload);
        out.push(b'\n');
        rest = after;
    }
    Some(out)
}

/// Sentry's own transport, behind a last check. `before_send` doesn't see everything:
/// tauri-plugin-sentry forwards UI events that Sentry's types can't parse (those with source-map
/// `debug_meta`) as raw bytes. Here those are scrubbed too, and while crash reports are off
/// nothing more is handed to the HTTP transport. An envelope already in its queue can still be
/// sent: it was captured while crash reports were on.
struct ScrubbingTransport {
    inner: Arc<dyn sentry::Transport>,
    /// In Sentry's crash-reporter process: its settings.json. That process is a second copy of
    /// the app, started while crash reports were on; turning them off in Settings changes only
    /// the app's own switch, so the reporter reads the file again before it sends.
    reporter_settings: Option<PathBuf>,
}

impl ScrubbingTransport {
    fn reports_on(&self) -> bool {
        CRASH_REPORTS.load(Ordering::Relaxed)
            && self
                .reporter_settings
                .as_deref()
                .is_none_or(|p| switches(Some(p)).1)
    }
}

impl sentry::Transport for ScrubbingTransport {
    fn send_envelope(&self, envelope: sentry::Envelope) {
        if !self.reports_on() {
            return;
        }
        // parsed envelopes are events that went through `scrub_event`, sessions or minidumps
        if envelope.items().next().is_some() {
            return self.inner.send_envelope(envelope);
        }
        let mut raw = Vec::new();
        let scrubbed = envelope
            .to_writer(&mut raw)
            .ok()
            .and_then(|()| scrub_raw_envelope(&raw))
            .and_then(|b| sentry::Envelope::from_bytes_raw(b).ok());
        match scrubbed {
            Some(e) => self.inner.send_envelope(e),
            None => log::warn!("dropped a crash report that couldn't be scrubbed"),
        }
    }

    fn flush(&self, timeout: Duration) -> bool {
        self.inner.flush(timeout)
    }

    fn shutdown(&self, timeout: Duration) -> bool {
        self.inner.shutdown(timeout)
    }
}

struct ScrubbingTransportFactory {
    identifier: &'static str,
}

impl sentry::TransportFactory for ScrubbingTransportFactory {
    fn create_transport_with_options(
        &self,
        options: sentry::TransportOptions,
    ) -> Arc<dyn sentry::Transport> {
        let inner =
            sentry::transports::DefaultTransportFactory.create_transport_with_options(options);
        // the variable sentry-minidump sets for its crash-reporter process
        let reporter = std::env::var_os("_SENTRY_CRASH_REPORTER_SERVER").is_some();
        Arc::new(ScrubbingTransport {
            inner,
            reporter_settings: settings_path(self.identifier).filter(|_| reporter),
        })
    }
}

/// Initialise Sentry if a DSN was compiled in and crash reports are enabled. Must run before
/// the Tauri builder. Returns the guard (keep it alive) and the plugin to register.
pub fn init_sentry(
    identifier: &'static str,
    crash_reports: bool,
) -> Option<(sentry::ClientInitGuard, tauri_plugin_sentry::Sentry)> {
    let dsn = SENTRY_DSN.filter(|d| !d.trim().is_empty())?;
    if !crash_reports {
        return None;
    }
    set_crash_reports(true);
    wwta_core::ensure_crypto_provider();
    let plugin = tauri_plugin_sentry::Sentry::new();
    let options = sentry::ClientOptions::new()
        .add_integration(plugin.clone())
        .dsn(dsn)
        .maybe_release(sentry::release_name!())
        .environment(CHANNEL)
        .auto_session_tracking(true)
        .transport(ScrubbingTransportFactory { identifier })
        .before_send(scrub_event)
        .before_breadcrumb(|mut b| {
            // The Tauri plugin records every web view's navigations with the full URL and the
            // window title. The sign-in window ("browser", "browser-ui", "browser-site") shows
            // the user's own sites, which never leave the machine: drop its crumbs entirely.
            if breadcrumb_from_sign_in_window(&b) {
                return None;
            }
            scrub_breadcrumb(&mut b);
            Some(b)
        });
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    let options =
        options.add_integration(sentry::integrations::minidump::MinidumpIntegration::new());
    // Everything before here also runs in the crash-reporter process.
    let guard = sentry::init(options);
    Some((guard, plugin))
}

/// Report a handled failure (already scrubbed of paths and tokens) with coarse tags.
pub fn report_error(what: &str, msg: &str, tags: &[(&str, &str)]) {
    if !CRASH_REPORTS.load(Ordering::Relaxed) || sentry::Hub::current().client().is_none() {
        return;
    }
    sentry::with_scope(
        |scope| {
            scope.set_tag("failure", what);
            for (k, v) in tags {
                scope.set_tag(k, v);
            }
        },
        || sentry::capture_message(&format!("{what}: {}", scrub(msg)), sentry::Level::Error),
    );
}

/// Whether a breadcrumb was recorded for the sign-in window or one of its web views.
fn breadcrumb_from_sign_in_window(b: &sentry::Breadcrumb) -> bool {
    use crate::browser::{SITE, UI, WINDOW};
    b.data
        .get("label")
        .and_then(|v| v.as_str())
        .is_some_and(|l| l == WINDOW || l == UI || l == SITE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_sign_in_window_breadcrumbs() {
        let crumb = |label: &str| {
            let mut b = sentry::Breadcrumb::default();
            b.data.insert("label".into(), label.into());
            b.data.insert(
                "url".into(),
                "https://moodle.example.edu/course/view.php?id=1".into(),
            );
            b
        };
        assert!(breadcrumb_from_sign_in_window(&crumb("browser-site")));
        assert!(breadcrumb_from_sign_in_window(&crumb("browser-ui")));
        assert!(breadcrumb_from_sign_in_window(&crumb("browser")));
        assert!(!breadcrumb_from_sign_in_window(&crumb("main")));
        assert!(!breadcrumb_from_sign_in_window(
            &sentry::Breadcrumb::default()
        ));
    }

    #[test]
    fn scrubs_paths_and_tokens() {
        let s = scrub(
            "failed to open /home/atrin/Music/جلسه.mp3 and C:\\Users\\Ali\\Desktop\\x.zip via \
             https://vc.example.ir/p1/?session=breezabc123&proto=true key sk-or-v1-abcdef123456",
        );
        assert!(!s.contains("atrin") && !s.contains("Ali") && !s.contains("breezabc123"));
        assert!(!s.contains("abcdef123456"));
        assert!(s.contains("<path>") && s.contains("session=<redacted>"));
    }

    /// Every (message, expected) pair must scrub exactly, and scrubbing twice (as `report_error`
    /// followed by `scrub_event` does) must change nothing more.
    fn check(cases: &[(&str, &str)]) {
        for (input, expected) in cases {
            let once = scrub(input);
            assert_eq!(&once, expected, "input: {input}");
            assert_eq!(scrub(&once), once, "not idempotent: {input}");
        }
    }

    const NOT_FOUND: &str = "No such file or directory (os error 2)";

    #[test]
    fn scrubs_paths_outside_the_home_folder() {
        for path in [
            "/Volumes/USB/Lecture.mp3",
            "/Volumes/My Passport/Lecture.mp3",
            "/private/var/folders/x/Lecture.mp3",
            "/data/audio/Lecture.mp3",
            "/srv/share/Lecture.mp3",
            "/run/user/1000/gvfs/smb-share:server=nas,share=ali/Lecture.mp3",
            "/mnt/c/Users/Ali/Lecture.mp3",
            "~/Music/Lecture.mp3",
            "file:///home/ali/My%20Lecture.mp3",
            r"D:\Lecture.mp3",
            "D:/Audio/Lecture.mp3",
            r"\\server\share\Lecture.mp3",
            r"\\192.168.1.5\My Share\Lecture.mp3",
            r"\\?\C:\Users\Ali\Lecture.mp3",
            r"\\?\UNC\server\share\Lecture.mp3",
        ] {
            assert_eq!(
                scrub(&format!("opening {path}: {NOT_FOUND}")),
                format!("opening <path>: {NOT_FOUND}"),
                "{path}"
            );
            assert_eq!(scrub(&format!("can't read {path}")), "can't read <path>");
        }
    }

    #[test]
    fn scrubs_names_with_spaces() {
        check(&[
            (
                "opening /home/ali/My Recording.mp3: No such file or directory (os error 2)",
                "opening <path>: No such file or directory (os error 2)",
            ),
            (
                r"opening C:\Users\Ali Rezaei\My Recording.mp3: The system cannot find the file specified. (os error 2)",
                "opening <path>: The system cannot find the file specified. (os error 2)",
            ),
            // a reason with a colon of its own survives on Windows, where names can't have one
            (
                r"parsing C:\My Models\model 1.safetensors: invalid header: expected value",
                "parsing <path>: invalid header: expected value",
            ),
            // the path ends the message
            (
                "the video file is missing: /home/ali/My Recording (1).mp4",
                "the video file is missing: <path>",
            ),
            // apostrophes, dots, and colons in a name
            (
                "opening /home/ali/Ali's story v1.2 final.mp3: Permission denied (os error 13)",
                "opening <path>: Permission denied (os error 13)",
            ),
            (
                "opening /home/ali/Lecture 3: Dr. Karimi.mp3: Input/output error (os error 5)",
                "opening <path>: Input/output error (os error 5)",
            ),
            (
                "the video file is missing: /home/ali/Lecture 3: Dr. Karimi.mp4",
                "the video file is missing: <path>",
            ),
            (
                "missing: /home/ali/Lecture: Karimi.verylongext",
                "missing: <path>",
            ),
            (
                "opening /notes.mp3: Input/output error (os error 5)",
                "opening <path>: Input/output error (os error 5)",
            ),
            (
                "opening /case: private/notes.mp3: Permission denied (os error 13)",
                "opening <path>: Permission denied (os error 13)",
            ),
            (
                "the database is missing: /home/ali/Lecture 3: Intro.sqlite",
                "the database is missing: <path>",
            ),
            (
                "the folder is missing: /home/ali/Therapy: Dr. Karimi/May 4",
                "the folder is missing: <path>",
            ),
            (
                "copying /home/ali/Lecture: Karimi.mp3 to /data/x/Lecture: Karimi.mp3: disk I/O error",
                "copying <path> <path>: disk I/O error",
            ),
            // several paths, and a reason that repeats the path (rusqlite)
            (
                "copying /home/ali/a b.mp3 to /Volumes/My Disk/c d.mp3: disk I/O error",
                "copying <path> <path>: disk I/O error",
            ),
            (
                "opening /home/ali/My Library/library.sqlite: unable to open database file: /home/ali/My Library/library.sqlite",
                "opening <path>: unable to open database file: <path>",
            ),
            // other lines are left alone
            (
                "reading /home/ali/a b.mp3\ncaused by: bad header",
                "reading <path>\ncaused by: bad header",
            ),
        ]);
    }

    #[test]
    fn scrubs_non_latin_names() {
        check(&[
            (
                "opening /home/علی/جلسه اول با دکتر کریمی.mp3: No such file or directory (os error 2)",
                "opening <path>: No such file or directory (os error 2)",
            ),
            (
                "opening /Volumes/فلش من/می‌خواهم ۱۲.m4a: Permission denied (os error 13)",
                "opening <path>: Permission denied (os error 13)",
            ),
            (
                r"opening C:\Users\علی\جلسه اول.mp3: سیستم فایل را پیدا نکرد (os error 2)",
                "opening <path>: سیستم فایل را پیدا نکرد (os error 2)",
            ),
            (
                r"copying \\سرور\اشتراک\会議 録音.wav: Zugriff verweigert (os error 5)",
                "copying <path>: Zugriff verweigert (os error 5)",
            ),
        ]);
    }

    #[test]
    fn scrubs_quoted_paths() {
        check(&[
            (
                "can't open \"/home/ali/My Recording.mp3\": not found",
                "can't open \"<path>\": not found",
            ),
            (
                "can't open '/home/ali/Ali's story.mp3': not found",
                "can't open '<path>': not found",
            ),
            (
                "can't open “/home/ali/جلسه اول.mp3”: not found",
                "can't open “…”: not found",
            ),
            (
                "moved '/home/ali/a b.mp3' to '/home/ali/c d.mp3'",
                "moved '<path>' to '<path>'",
            ),
            // Debug output escapes quotes and doubles backslashes
            (
                r#"Error { path: "/home/ali/the \"big\" talk.mp3", source: Os { code: 2, message: "No such file" } }"#,
                r#"Error { path: "<path>", source: Os { code: 2, message: "No such file" } }"#,
            ),
            (
                r#"Error { path: "C:\\Users\\Ali\\My Recording.mp3", code: 2 }"#,
                r#"Error { path: "<path>", code: 2 }"#,
            ),
            (
                r#"Error { path: "\\\\server\\My Share\\a b.mp3", code: 2 }"#,
                r#"Error { path: "<path>", code: 2 }"#,
            ),
            (
                r#"{"from":"/home/ali/a b.mp3","to":"/data/x/c d.mp3"}"#,
                r#"{"from":"<path>","to":"<path>"}"#,
            ),
            (
                "OpenRouter error 500: failed to fetch \"https://example.com/model.bin\"",
                "OpenRouter error 500: failed to fetch \"https://example.com/model.bin\"",
            ),
            (
                "\"My archive.7z\" and \"report.crdownload\" are missing",
                "\"<file>\" and \"<file>\" are missing",
            ),
            // the app's own messages quote names in curly quotes, also without an extension
            (
                "the attached file “Therapy notes with Dr Karimi about the move and the kids and wh” is missing (No such file or directory (os error 2))",
                "the attached file “…” is missing (No such file or directory (os error 2))",
            ),
            (
                "the attached file “notes”private.mp3” is missing (No such file or directory (os error 2))",
                "the attached file “…” is missing (No such file or directory (os error 2))",
            ),
            (
                "No matches for “TCP / IP / UDP” in what Speaker 2 said",
                "No matches for “…” in what Speaker 2 said",
            ),
            (
                "“Notes”: attach images (PNG, JPEG, WebP, GIF) or audio files",
                "“…”: attach images (PNG, JPEG, WebP, GIF) or audio files",
            ),
            // names without their folder, in straight quotes
            (
                "\"My whisper model.bin\" isn't ggml-small.bin (wrong size); select the file from the link below",
                "\"<file>\" isn't ggml-small.bin (wrong size); select the file from the link below",
            ),
            (
                "can't read \"Therapy notes.pdf\": No such file or directory (os error 2)",
                "can't read \"<file>\": No such file or directory (os error 2)",
            ),
            (
                "the attached file \"Therapy notes.pdf\" is missing (No such file or directory (os error 2))",
                "the attached file \"<file>\" is missing (No such file or directory (os error 2))",
            ),
        ]);
    }

    #[test]
    fn keeps_urls_and_ordinary_text() {
        for s in [
            "error sending request for url (https://openrouter.ai/api/v1/chat/completions): connection reset",
            "GET https://example.com/home/page/file.html?a=1: 404",
            "unsupported type image/png; use and/or audio/mp4 at 3/4",
            "tauri://localhost/index.html",
            "GET /models failed, see https://openrouter.ai/docs",
            "downloaded 3 / 10 MB from https://huggingface.co/x/ggml-small.bin",
            "cancelled",
        ] {
            assert_eq!(scrub(s), s);
        }
        check(&[
            // the real hint from wwta-core's adobe_connect.rs: its path-like link part stays
            (
                "couldn't download the recording. If it needs a login, open it in your browser and copy the \
                 link including \"?session=…\", or download the ZIP yourself (add /output/download.zip?download=zip \
                 to the recording link) and import that file: the server answered 403 Forbidden (text/plain)",
                "couldn't download the recording. If it needs a login, open it in your browser and copy the \
                 link including \"?session=<redacted>\", or download the ZIP yourself (add /output/download.zip?download=zip \
                 to the recording link) and import that file: the server answered 403 Forbidden (text/plain)",
            ),
            (
                "opening /home/ali/a b.zip https://vc.example.ir/p1/?session=abc&x=1 failed",
                "opening <path> https://vc.example.ir/p1/?session=<redacted>&x=1 failed",
            ),
            // the app's own file URLs hold a local path or name
            (
                "can't load asset://localhost/%2Fhome%2Fali%2FAli's%20talk.mp3 now",
                "can't load asset://localhost/<path> now",
            ),
            (
                "can't load http://asset.localhost/C%3A%5CUsers%5CAli%5Ca.mp3",
                "can't load http://asset.localhost/<path>",
            ),
            (
                "can't load http://127.0.0.1:4321/0f3a/Therapy.mp3",
                "can't load http://127.0.0.1:4321/<path>",
            ),
        ]);
    }

    #[test]
    fn keeps_quoted_text_that_is_not_a_file_name() {
        for s in [
            "model \"google/gemini-2.5\" returned \"v1.2\"",
            "bad value \"a.verylongextension\"",
            "OpenRouter: \"Therapy notes\" is not a model",
        ] {
            assert_eq!(scrub(s), s);
        }
    }

    #[test]
    fn removes_what_identifies_the_machine() {
        use sentry::protocol::{Context, DebugImage, DeviceContext, SymbolicDebugImage, User};
        let mut event = sentry::protocol::Event {
            server_name: Some("alis-laptop".into()),
            user: Some(User::default()),
            ..Default::default()
        };
        event.contexts.insert(
            "device".into(),
            Context::Device(Box::new(DeviceContext {
                name: Some("Ali's PC".into()),
                arch: Some("x86_64".into()),
                ..Default::default()
            })),
        );
        let exe = r"C:\Users\Ali Rezaei\AppData\Local\What Was That About\app.exe";
        event
            .debug_meta
            .to_mut()
            .images
            .push(DebugImage::Symbolic(SymbolicDebugImage {
                name: exe.into(),
                arch: None,
                image_addr: 0.into(),
                image_size: 1,
                image_vmaddr: 0.into(),
                id: Default::default(),
                code_id: None,
                debug_file: Some(exe.replace(".exe", ".pdb")),
            }));
        event.breadcrumbs.values.push(sentry::Breadcrumb {
            category: Some("ui.click".into()),
            message: Some(
                r#"div.task > button[aria-label="Mark “Call Dr Karimi” as done"]"#.into(),
            ),
            ..Default::default()
        });
        // the SDK doesn't escape quotes inside a value, so `"]` doesn't end it either
        event.breadcrumbs.values.push(sentry::Breadcrumb {
            category: Some("ui.click".into()),
            message: Some(
                r#"button[aria-label="Mark “Read "] confidential plan” as done"]"#.into(),
            ),
            ..Default::default()
        });
        event.breadcrumbs.values.push(sentry::Breadcrumb {
            category: Some("ui.click".into()),
            message: Some(
                r#"button[type="button"][aria-label="View task: Read "Deep Work" ch. 3"] > img[alt="My "final" notes.png"][title="جلسه "اول""]"#
                    .into(),
            ),
            ..Default::default()
        });
        clean_event(&mut event);
        assert!(event.server_name.is_none() && event.user.is_none());
        let Some(Context::Device(d)) = event.contexts.get("device") else {
            panic!("device context removed")
        };
        assert!(d.name.is_none() && d.arch.as_deref() == Some("x86_64"));
        let DebugImage::Symbolic(image) = &event.debug_meta.images[0] else {
            unreachable!()
        };
        assert_eq!(image.name, "app.exe");
        assert_eq!(image.debug_file.as_deref(), Some("app.pdb"));
        assert_eq!(
            event.breadcrumbs.values[0].message.as_deref(),
            Some(r#"div.task > button[aria-label="…"]"#)
        );
        assert_eq!(
            event.breadcrumbs.values[1].message.as_deref(),
            Some(r#"button[aria-label="…"]"#)
        );
        assert_eq!(
            event.breadcrumbs.values[2].message.as_deref(),
            Some(r#"button[type="button"][aria-label="…"]"#)
        );
    }

    #[test]
    fn scrubs_nested_event_data() {
        let path = "/Volumes/USB/My Recording.mp3";
        let mut event = sentry::protocol::Event {
            message: Some(format!("import: opening {path}: not found")),
            ..Default::default()
        };
        event.extra.insert("detail".into(), json!({ "p": [path] }));
        // the UI's console breadcrumbs carry their arguments as an array
        event.breadcrumbs.values.push(sentry::Breadcrumb {
            data: [("arguments".to_string(), json!(["failed", path, 3]))].into(),
            ..Default::default()
        });
        scrub_event_text(&mut event);
        assert_eq!(
            event.message.as_deref(),
            Some("import: opening <path>: not found")
        );
        assert_eq!(event.extra["detail"], json!({ "p": ["<path>"] }));
        assert_eq!(
            event.breadcrumbs.values[0].data["arguments"],
            json!(["failed", "<path>", 3])
        );
    }

    /// A UI event as the webview's Sentry SDK sends it: source-map `debug_meta` keeps Sentry
    /// from parsing it, so tauri-plugin-sentry forwards the bytes without `before_send`.
    fn ui_envelope() -> Vec<u8> {
        let event = json!({
            "event_id": "c0a8f0c000004000800000000000000a",
            "platform": "javascript",
            "server_name": "alis-laptop",
            "user": { "ip_address": "{{auto}}" },
            "message": "copying /Volumes/USB/My Recording.mp3: Permission denied",
            "exception": { "values": [{
                "type": "Error",
                "value": "can't load /home/ali/جلسه اول.mp3: not found",
                "stacktrace": { "frames": [{ "filename": "/assets/index-x.js", "lineno": 3 }] },
            }] },
            "breadcrumbs": [{ "category": "console", "message": "failed /home/ali/a b.mp3",
                              "data": { "arguments": ["failed", "/home/ali/a b.mp3"] } }],
            "contexts": { "device": { "name": "Ali's MacBook", "arch": "arm64" } },
            "debug_meta": { "images": [{ "type": "sourcemap", "code_file": "/assets/index-x.js",
                                         "debug_id": "c0a8f0c0-0000-4000-8000-000000000000" }] },
        })
        .to_string();
        // binary data can contain line breaks; its length says where it ends
        let attachment = "C:\\Users\n\\Ali";
        format!(
            "{{\"event_id\":\"c0a8f0c000004000800000000000000a\"}}\n{{\"type\":\"event\"}}\n{event}\n\
             {{\"type\":\"attachment\",\"length\":{}}}\n{attachment}\n",
            attachment.len()
        )
        .into_bytes()
    }

    #[test]
    fn scrubs_events_that_skip_before_send() {
        let raw = ui_envelope();
        assert!(
            sentry::Envelope::from_slice(&raw).is_err(),
            "Sentry parses it now"
        );
        let out = String::from_utf8(scrub_raw_envelope(&raw).unwrap()).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        let item: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(item["length"], json!(lines[2].len()));
        let event: Value = serde_json::from_str(lines[2]).unwrap();
        assert_eq!(
            event["message"], "copying <path>: Permission denied",
            "{event}"
        );
        assert_eq!(
            event["exception"]["values"][0]["value"],
            "can't load <path>: not found"
        );
        assert_eq!(
            event["breadcrumbs"][0]["data"]["arguments"],
            json!(["failed", "<path>"])
        );
        assert_eq!(event["breadcrumbs"][0]["message"], "failed <path>");
        assert!(event.get("server_name").is_none() && event.get("user").is_none());
        assert_eq!(event["contexts"]["device"], json!({ "arch": "arm64" }));
        // what Sentry needs to read the stack trace is unchanged
        let frames = &event["exception"]["values"][0]["stacktrace"]["frames"];
        assert_eq!(frames[0]["filename"], "/assets/index-x.js");
        assert_eq!(
            event["debug_meta"]["images"][0]["code_file"],
            "/assets/index-x.js"
        );
        // other items pass unchanged, with their length (the header's key order depends on
        // serde_json's `preserve_order`, which a dependency turns on)
        let attachment = "C:\\Users\n\\Ali";
        assert!(out.ends_with(&format!("\n{attachment}\n")), "{out}");
        let header = &out[..out.len() - attachment.len() - 2];
        let header: Value = serde_json::from_str(header.rsplit('\n').next().unwrap()).unwrap();
        assert_eq!(
            header,
            json!({ "type": "attachment", "length": attachment.len() })
        );
        assert!(scrub_raw_envelope(b"not an envelope").is_none());
        // the webview's SDK ends the last item without a line break
        let js = scrub_raw_envelope(raw.strip_suffix(b"\n").unwrap()).unwrap();
        assert_eq!(js, out.as_bytes());
    }

    #[test]
    fn transport_scrubs_raw_envelopes_and_respects_the_opt_out() {
        #[derive(Default)]
        struct Sent(Mutex<Vec<Vec<u8>>>);
        impl sentry::Transport for Sent {
            fn send_envelope(&self, envelope: sentry::Envelope) {
                let mut b = Vec::new();
                envelope.to_writer(&mut b).unwrap();
                self.0.lock().unwrap().push(b);
            }
        }
        let sent = Arc::new(Sent::default());
        let dir = std::env::temp_dir().join(format!("wwta-telemetry-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        let app = ScrubbingTransport {
            inner: sent.clone(),
            reporter_settings: None,
        };
        let reporter = ScrubbingTransport {
            inner: sent.clone(),
            reporter_settings: Some(settings.clone()),
        };
        let raw = || sentry::Envelope::from_bytes_raw(ui_envelope()).unwrap();
        // a parsed envelope, like a session update or a minidump
        let parsed = || {
            let mut e = sentry::Envelope::new();
            e.add_item(sentry::protocol::Attachment {
                buffer: b"dump".to_vec(),
                filename: "minidump.dmp".into(),
                ..Default::default()
            });
            e
        };
        let send = |t: &ScrubbingTransport, e| sentry::Transport::send_envelope(t, e);
        // the only test that changes this switch
        set_crash_reports(true);
        send(&app, raw());
        send(&app, parsed());
        send(
            &app,
            sentry::Envelope::from_bytes_raw(b"not an envelope".to_vec()).unwrap(),
        );
        send(&reporter, parsed()); // no settings.json yet: on by default
        std::fs::write(&settings, r#"{"crashReportsEnabled":false}"#).unwrap();
        send(&reporter, parsed());
        set_crash_reports(false);
        send(&app, raw());
        send(&app, parsed());
        std::fs::remove_dir_all(&dir).unwrap();
        let sent = sent.0.lock().unwrap();
        assert_eq!(sent.len(), 3);
        let text = String::from_utf8_lossy(&sent[0]);
        assert!(
            !text.contains("My Recording") && !text.contains("جلسه") && !text.contains("Ali's")
        );
        assert!(sent[1].ends_with(b"dump\n") && sent[2].ends_with(b"dump\n"));
    }

    #[test]
    fn buckets_and_kinds() {
        assert_eq!(duration_bucket(30.0), "<1m");
        assert_eq!(duration_bucket(3700.0), "1-2h");
        assert_eq!(size_bucket_mb(250_000_000), "100-500MB");
        assert_eq!(error_kind("OpenRouter rejected the API key (401)"), "auth");
        assert_eq!(error_kind("cancelled"), "cancelled");
        assert_eq!(format_of(Path::new("/x/y/Lecture.M4A")), "m4a");
        assert_eq!(format_of(Path::new("/x/y/noext")), "none");
    }

    #[test]
    fn agent_error_kinds() {
        use wwta_core::acp::AcpError;
        let kind = |e: AcpError| error_kind(&format!("{:#}", anyhow::Error::from(e)));
        let hint = "Install it with `npm i -g @agentclientprotocol/claude-agent-acp`".to_string();
        assert_eq!(kind(AcpError::Missing { hint }), "agent_missing");
        let hint = "run `claude` in a terminal and log in".to_string();
        let methods = vec![];
        assert_eq!(kind(AcpError::Auth { hint, methods }), "agent_auth");
        assert_eq!(kind(AcpError::Crashed), "agent_crashed");
        assert_eq!(kind(AcpError::Timeout("initialize")), "agent_timeout");
        assert_eq!(kind(AcpError::Cancelled), "cancelled");
        assert_eq!(kind(AcpError::Refused), "other");
        // with context in front, as `{e:#}` prints a chain
        let e = anyhow::Error::from(AcpError::Crashed).context("analysis failed");
        assert_eq!(error_kind(&format!("{e:#}")), "agent_crashed");
        // the speech-model wording keeps its kind
        assert_eq!(error_kind("the model is not installed"), "missing_model");
    }
}
