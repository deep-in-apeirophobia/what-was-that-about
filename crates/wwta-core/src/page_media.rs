//! Recordings found on a web page in the sign-in window.
//!
//! A script in the window's site view collects media links, players and media requests and
//! reports them when the app asks. The page can change that script's results however it likes,
//! so everything here treats the report as hostile input: links are parsed again and must be
//! http(s), the kind of each link is decided here from the link alone, and counts and lengths
//! are capped. The page's own guess at a kind is only used to keep players that can't be
//! downloaded, and to pick a file type for a media request whose link has no extension.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::remote::{ext_for_content_type, media_ext, title_from_url};

/// At most this many items per page.
pub const MAX_ITEMS: usize = 200;
/// Longer links are dropped.
pub const MAX_URL_LEN: usize = 4096;
/// Names are cut to this many characters.
pub const MAX_NAME_CHARS: usize = 120;
/// A larger report is ignored as a whole.
pub const MAX_REPORT_BYTES: usize = 512 * 1024;

/// What a found item is, and so how (or whether) it can be imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FoundKind {
    /// A media file (`.mp4`, `.mp3`, or a request that answered with an audio/video type).
    Media,
    /// A BigBlueButton playback page.
    Bbb,
    /// An Adobe Connect recording.
    Connect,
    /// An HLS (`.m3u8`) or DASH (`.mpd`) stream. Not supported yet.
    Stream,
    /// A player that plays from `blob:` or MediaSource. Its media can't be downloaded from a link.
    Player,
}

impl FoundKind {
    pub fn importable(self) -> bool {
        matches!(self, Self::Media | Self::Bbb | Self::Connect)
    }

    /// Short name for telemetry property keys.
    pub fn tag(self) -> &'static str {
        match self {
            Self::Media => "media",
            Self::Bbb => "bbb",
            Self::Connect => "connect",
            Self::Stream => "stream",
            Self::Player => "player",
        }
    }

    pub const ALL: [FoundKind; 5] = [
        Self::Media,
        Self::Bbb,
        Self::Connect,
        Self::Stream,
        Self::Player,
    ];
}

/// One item found on a page, after checking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    /// The link to import. For [`FoundKind::Player`], the page the player is on.
    pub url: String,
    pub kind: FoundKind,
    /// A short name for the list (from the link text, the player or the page title).
    pub name: String,
    /// The link's host, to show next to the name.
    pub host: String,
    /// For media: the file type to save as (lowercase, no dot), when known.
    pub ext: Option<String>,
}

impl Found {
    /// Identifies the item within a page.
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind.tag(), self.url)
    }
}

/// A page's report, after checking.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// Random id the script picked when the page loaded; a new id means a new page.
    pub page: String,
    /// Grows each time the script's list changes.
    pub seq: u64,
    pub items: Vec<Found>,
}

#[derive(Deserialize)]
struct RawReport {
    #[serde(default)]
    page: String,
    #[serde(default)]
    seq: f64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    items: Option<Vec<serde_json::Value>>,
}

/// Parse what the page script returned. `None` when it isn't a report at all; `items` is
/// empty when the list didn't change since the `seq` the app passed in.
pub fn parse_report(raw: &str) -> Option<Report> {
    if raw.len() > MAX_REPORT_BYTES {
        return None;
    }
    let mut v: serde_json::Value = serde_json::from_str(raw).ok()?;
    // Some platforms hand back the value JSON-encoded twice.
    if let serde_json::Value::String(s) = &v {
        if s.len() > MAX_REPORT_BYTES {
            return None;
        }
        v = serde_json::from_str(s).ok()?;
    }
    let r: RawReport = serde_json::from_value(v).ok()?;
    let page: String = r
        .page
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(32)
        .collect();
    if page.is_empty() {
        return None;
    }
    let seq = if r.seq.is_finite() && r.seq >= 0.0 {
        r.seq.min(u32::MAX as f64) as u64
    } else {
        0
    };
    let title = clean_name(&r.title);
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for it in r.items.unwrap_or_default().iter().take(MAX_ITEMS * 4) {
        if items.len() >= MAX_ITEMS {
            break;
        }
        let field = |k: &str| it.get(k).and_then(|v| v.as_str()).unwrap_or("");
        let Some(found) = check_item(field("u"), field("k"), field("t"), field("n"), &title) else {
            continue;
        };
        if seen.insert(found.key()) {
            items.push(found);
        }
    }
    Some(Report { page, seq, items })
}

/// Check one reported item. `hint` is where the page found it (`link`, `element` for a
/// `<video>`/`<audio>`/`<source>` source, `media` for a request, `player`), `ctype` the
/// Content-Type it saw for a request or the element's `type`, `name` its name for the item, `title` the page title.
pub fn check_item(url: &str, hint: &str, ctype: &str, name: &str, title: &str) -> Option<Found> {
    let (kind, url, ext) = classify_found(url, hint, ctype)?;
    let u = reqwest::Url::parse(&url).ok()?;
    let host = u.host_str().unwrap_or_default().to_string();
    let mut name = clean_name(name);
    if name.is_empty() {
        name = match kind {
            FoundKind::Media => clean_name(&title_from_url(&url)),
            _ => title.to_string(),
        };
    }
    if name.is_empty() {
        name = match kind {
            FoundKind::Media => "Media file",
            FoundKind::Bbb => "BigBlueButton recording",
            FoundKind::Connect => "Adobe Connect recording",
            FoundKind::Stream => "Stream",
            FoundKind::Player => "Player on this page",
        }
        .to_string();
    }
    Some(Found {
        url,
        kind,
        name,
        host,
        ext,
    })
}

/// Decide what a link is, from the link alone (plus, for requests without a file extension,
/// the Content-Type the page saw). Returns the kind, the cleaned link and a media extension.
pub fn classify_found(
    url: &str,
    hint: &str,
    ctype: &str,
) -> Option<(FoundKind, String, Option<String>)> {
    let mut u = parse_http(url)?;
    u.set_fragment(None);
    if hint == "player" {
        return Some((FoundKind::Player, u.to_string(), None));
    }
    // Moodle's BigBlueButton activity links to its own page with the playback link in `href`.
    if u.path().ends_with("/mod/bigbluebuttonbn/bbb_view.php") {
        let inner = u
            .query_pairs()
            .find(|(k, _)| k == "href")
            .map(|(_, v)| v.into_owned())?;
        let inner = parse_http(&inner)?;
        return is_bbb_playback(&inner).then(|| (FoundKind::Bbb, inner.to_string(), None));
    }
    let path = u.path().to_ascii_lowercase();
    if path.ends_with(".m3u8") || path.ends_with(".mpd") {
        return Some((FoundKind::Stream, u.to_string(), None));
    }
    if let Some(ext) = media_ext(&u) {
        return Some((FoundKind::Media, u.to_string(), Some(ext)));
    }
    if is_bbb_playback(&u) {
        return Some((FoundKind::Bbb, u.to_string(), None));
    }
    if is_connect_recording(&u) {
        return Some((FoundKind::Connect, u.to_string(), None));
    }
    if matches!(hint, "media" | "stream" | "element") {
        let base = ctype
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if matches!(
            base.as_str(),
            "application/vnd.apple.mpegurl"
                | "application/x-mpegurl"
                | "audio/mpegurl"
                | "audio/x-mpegurl"
                | "application/dash+xml"
        ) {
            return Some((FoundKind::Stream, u.to_string(), None));
        }
        if let Some(ext) = ext_for_content_type(&base) {
            return Some((FoundKind::Media, u.to_string(), Some(ext.to_string())));
        }
        // The source of a <video> or <audio> element is media even without a file type;
        // the import asks the server for it.
        if hint == "element" {
            return Some((FoundKind::Media, u.to_string(), None));
        }
    }
    None
}

/// A BigBlueButton playback page: `/playback/presentation/<version>/<id>` or
/// `/playback/video/<id>/`.
pub fn is_bbb_playback(u: &reqwest::Url) -> bool {
    let p = u.path();
    p.contains("/playback/presentation/") || p.contains("/playback/video/")
}

/// An Adobe Connect recording: one path segment that looks like a Connect id
/// (`/p1a2b3c4d5/`): a `p`, then at least six letters and digits, at least one a digit.
pub fn is_connect_recording(u: &reqwest::Url) -> bool {
    let segs: Vec<&str> = match u.path_segments() {
        Some(s) => s.filter(|s| !s.is_empty()).collect(),
        None => return false,
    };
    let [id] = segs.as_slice() else {
        return false;
    };
    let id = id.to_ascii_lowercase();
    let Some(rest) = id.strip_prefix('p') else {
        return false;
    };
    rest.len() >= 6
        && rest.len() <= 40
        && rest.chars().all(|c| c.is_ascii_alphanumeric())
        && rest.chars().any(|c| c.is_ascii_digit())
}

fn parse_http(url: &str) -> Option<reqwest::Url> {
    if url.is_empty() || url.len() > MAX_URL_LEN {
        return None;
    }
    let u = reqwest::Url::parse(url.trim()).ok()?;
    (matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()))
        .then_some(u)
}

/// A name safe to show: no control or bidi-override characters, spaces collapsed, at most
/// [`MAX_NAME_CHARS`] characters.
pub fn clean_name(s: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in s.chars() {
        if is_bidi_control(c) || (c.is_control() && !c.is_whitespace()) {
            continue;
        }
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if count >= MAX_NAME_CHARS {
            out.push('…');
            break;
        }
        if space {
            out.push(' ');
            count += 1;
            space = false;
        }
        out.push(c);
        count += 1;
    }
    out
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{061C}')
}

/// A `Cookie` header from (name, value) pairs, skipping any a header can't carry.
/// `None` when nothing is left.
pub fn cookie_header<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Option<String> {
    let ok_name = |n: &str| {
        !n.is_empty()
            && n.bytes()
                .all(|b| b.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?={}".contains(&b))
    };
    let ok_value = |v: &str| {
        v.bytes()
            .all(|b| b.is_ascii_graphic() && b != b';' && b != b',')
    };
    let parts: Vec<String> = pairs
        .into_iter()
        .filter(|(n, v)| ok_name(n) && ok_value(v))
        .map(|(n, v)| format!("{n}={v}"))
        .collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Whether the site view may load `url`, in its main frame or a sub-frame. Only web pages:
/// http(s) on any host except `localhost` names, which on Windows and in development are
/// the app's own pages. `about:blank`, `about:srcdoc`, `data:` and `blob:` are allowed
/// because sites use them for frames; none of them is the app's origin.
pub fn navigation_allowed(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else {
        return false;
    };
    match u.scheme() {
        "http" | "https" => u.host_str().is_some_and(|h| !is_localhost_name(h)),
        "about" => matches!(u.path(), "blank" | "srcdoc"),
        "data" | "blob" => true,
        _ => false,
    }
}

/// Whether a link may be opened as a page from the address bar or a new-window request:
/// http(s) and not a `localhost` name.
pub fn page_allowed(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.host_str()
                .is_some_and(|h| !h.is_empty() && !is_localhost_name(h))
    })
}

/// How far a host reaches: this machine, the local network, or the internet (in that order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reach {
    Loopback,
    Local,
    Public,
}

/// [`Reach`] of a URL's host, from the address alone (no DNS lookup, so a public name that
/// resolves to a private address counts as public).
pub fn reach(u: &reqwest::Url) -> Reach {
    use std::net::IpAddr;
    let Some(host) = u.host_str() else {
        return Reach::Loopback;
    };
    if is_localhost_name(host) {
        return Reach::Loopback;
    }
    let ip: IpAddr = match host.trim_start_matches('[').trim_end_matches(']').parse() {
        Ok(ip) => ip,
        Err(_) => return Reach::Public,
    };
    let ip = match ip {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_loopback() || v4.is_unspecified() || v4.is_broadcast() {
                Reach::Loopback
            } else if v4.is_private()
                || v4.is_link_local()
                // 100.64.0.0/10, carrier-grade NAT; also used by some campus networks.
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
            {
                Reach::Local
            } else {
                Reach::Public
            }
        }
        IpAddr::V6(v6) => {
            let seg = v6.segments()[0];
            if v6.is_loopback() || v6.is_unspecified() {
                Reach::Loopback
            } else if (seg & 0xfe00) == 0xfc00 || (seg & 0xffc0) == 0xfe80 {
                // Unique local fc00::/7 and link-local fe80::/10.
                Reach::Local
            } else {
                Reach::Public
            }
        }
    }
}

/// Whether the app may download `item`, found on the page at `page`: never closer to this
/// machine than the page itself. A page on the internet can't aim the app (and the cookies
/// it sends) at this computer or at the local network, such as a router or printer; an
/// intranet portal can still list files on the local network. Without a usable page
/// address, only internet addresses.
pub fn item_allowed_from(item: &str, page: &str) -> bool {
    let Ok(item) = reqwest::Url::parse(item) else {
        return false;
    };
    let page = reqwest::Url::parse(page).map_or(Reach::Public, |p| reach(&p));
    reach(&item) >= page
}

fn is_localhost_name(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h == "localhost" || h.ends_with(".localhost")
}

/// What the user typed in the address bar, as a link: `https://` is added when there is no
/// scheme. `None` unless it is a page the window may open (see [`page_allowed`]).
pub fn address_to_url(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() || s.len() > MAX_URL_LEN || s.chars().any(char::is_whitespace) {
        return None;
    }
    let with_scheme = if s.contains("://") {
        s.to_string()
    } else {
        format!("https://{s}")
    };
    let u = reqwest::Url::parse(&with_scheme).ok()?;
    page_allowed(u.as_str()).then(|| u.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(url: &str) -> Option<FoundKind> {
        classify_found(url, "link", "").map(|(k, _, _)| k)
    }

    #[test]
    fn classifies_links() {
        assert_eq!(
            kind("https://x.edu/pluginfile.php/1/a/Lecture%201.MP4?forcedownload=1"),
            Some(FoundKind::Media)
        );
        assert_eq!(
            classify_found("https://x.edu/a.mp3#t=3", "link", "").unwrap(),
            (
                FoundKind::Media,
                "https://x.edu/a.mp3".into(),
                Some("mp3".into())
            )
        );
        assert_eq!(
            kind("https://bbb.x.edu/playback/presentation/2.3/abc-123"),
            Some(FoundKind::Bbb)
        );
        assert_eq!(
            kind("https://bbb.x.edu/playback/video/abc-123/"),
            Some(FoundKind::Bbb)
        );
        assert_eq!(
            kind("https://connect.x.edu/p1a2b3c4d5/?session=x"),
            Some(FoundKind::Connect)
        );
        assert_eq!(kind("https://x.edu/courses/"), None);
        assert_eq!(
            kind("https://x.edu/program/"),
            None,
            "no digit: not a Connect id"
        );
        assert_eq!(kind("https://x.edu/p1a2b3c4d5/other"), None);
        assert_eq!(
            kind("https://cdn.x.edu/live/index.m3u8?t=1"),
            Some(FoundKind::Stream)
        );
        assert_eq!(
            kind("https://cdn.x.edu/v/manifest.mpd"),
            Some(FoundKind::Stream)
        );
        assert_eq!(kind("https://x.edu/page.html"), None);
        assert_eq!(kind("javascript:alert(1)"), None);
        assert_eq!(kind("file:///etc/passwd.mp3"), None);
        assert_eq!(kind("blob:https://x.edu/1234"), None);
        assert_eq!(
            kind(&format!("https://x.edu/{}.mp3", "a".repeat(MAX_URL_LEN))),
            None
        );
    }

    #[test]
    fn moodle_bbb_view_uses_href() {
        let link = "https://moodle.x.edu/mod/bigbluebuttonbn/bbb_view.php?action=play&bn=3&href=https%3A%2F%2Fbbb.x.edu%2Fplayback%2Fpresentation%2F2.3%2Fm-1";
        assert_eq!(
            classify_found(link, "link", "").unwrap(),
            (
                FoundKind::Bbb,
                "https://bbb.x.edu/playback/presentation/2.3/m-1".into(),
                None
            )
        );
        // An href that isn't a playback page is not reported.
        let other = "https://moodle.x.edu/mod/bigbluebuttonbn/bbb_view.php?href=https%3A%2F%2Fevil.example%2Fx";
        assert_eq!(kind(other), None);
        let js = "https://moodle.x.edu/mod/bigbluebuttonbn/bbb_view.php?href=javascript%3Aalert(1)";
        assert_eq!(kind(js), None);
    }

    #[test]
    fn content_type_only_for_requests() {
        assert_eq!(
            classify_found("https://x.edu/stream?id=3", "media", "video/mp4")
                .unwrap()
                .2,
            Some("mp4".into())
        );
        assert_eq!(
            classify_found(
                "https://x.edu/s?id=3",
                "media",
                "application/vnd.apple.mpegurl"
            )
            .unwrap()
            .0,
            FoundKind::Stream
        );
        assert_eq!(
            classify_found("https://x.edu/stream?id=3", "media", "text/html"),
            None
        );
        // A link's hint is ignored: the page can't make any link "media".
        assert_eq!(
            classify_found("https://x.edu/stream?id=3", "link", "video/mp4"),
            None
        );
        assert_eq!(
            classify_found("https://x.edu/stream?id=3", "element", "")
                .unwrap()
                .2,
            None
        );
        assert_eq!(
            classify_found("https://x.edu/stream?id=3", "element", "audio/mpeg")
                .unwrap()
                .2,
            Some("mp3".into())
        );
        assert_eq!(
            classify_found("https://x.edu/lecture#x", "player", "").unwrap(),
            (FoundKind::Player, "https://x.edu/lecture".into(), None)
        );
    }

    #[test]
    fn reports_are_checked_and_capped() {
        let mut items: Vec<serde_json::Value> = (0..MAX_ITEMS + 50)
            .map(|i| serde_json::json!({"u": format!("https://x.edu/{i}.mp4"), "k": "link", "n": format!("Lecture {i}")}))
            .collect();
        items.insert(
            0,
            serde_json::json!({"u": "https://x.edu/0.mp4", "k": "link", "n": "dup"}),
        );
        items.insert(
            0,
            serde_json::json!({"u": "ftp://x.edu/a.mp4", "k": "link"}),
        );
        items.insert(0, serde_json::json!({"u": 5, "k": []}));
        let raw = serde_json::json!({"page": "abc123<script>", "seq": 7, "title": "Week 3", "items": items}).to_string();
        let r = parse_report(&raw).unwrap();
        assert_eq!(r.page, "abc123script");
        assert_eq!(r.seq, 7);
        assert_eq!(r.items.len(), MAX_ITEMS);
        assert_eq!(r.items[0].name, "dup");
        assert_eq!(r.items[1].name, "Lecture 1");
        assert_eq!(r.items[0].host, "x.edu");

        // Double-encoded, as some platforms return it.
        let twice = serde_json::to_string(&raw).unwrap();
        assert_eq!(parse_report(&twice).unwrap().items.len(), MAX_ITEMS);

        assert!(parse_report("null").is_none());
        assert!(parse_report("{\"seq\":1}").is_none(), "no page id");
        assert!(parse_report(&"x".repeat(MAX_REPORT_BYTES + 1)).is_none());
        let unchanged = parse_report("{\"page\":\"p1\",\"seq\":3,\"items\":null}").unwrap();
        assert!(unchanged.items.is_empty());
    }

    #[test]
    fn names() {
        assert_eq!(
            clean_name("  Week\n 3 \u{202E}gpj.exe\t "),
            "Week 3 gpj.exe"
        );
        assert_eq!(
            clean_name(&"a".repeat(500)).chars().count(),
            MAX_NAME_CHARS + 1
        );
        assert_eq!(clean_name("جلسه ۳"), "جلسه ۳");
        let f = check_item(
            "https://x.edu/files/Lecture%202.mp3",
            "link",
            "",
            "",
            "Course",
        )
        .unwrap();
        assert_eq!(f.name, "Lecture 2");
        let f = check_item(
            "https://bbb.x.edu/playback/presentation/2.3/m",
            "link",
            "",
            " ",
            "Course page",
        )
        .unwrap();
        assert_eq!(f.name, "Course page");
    }

    #[test]
    fn cookie_headers() {
        assert_eq!(
            cookie_header([
                ("MoodleSession", "abc"),
                ("bad name", "x"),
                ("x", "a;b"),
                ("y", "\r\nEvil: 1"),
                ("z", "")
            ]),
            Some("MoodleSession=abc; z=".into())
        );
        assert_eq!(cookie_header([("a b", "1")]), None);
    }

    #[test]
    fn navigation_rules() {
        assert!(navigation_allowed("https://moodle.x.edu/login"));
        assert!(navigation_allowed("http://127.0.0.1:8000/"));
        assert!(navigation_allowed("about:blank"));
        assert!(navigation_allowed("about:srcdoc"));
        assert!(navigation_allowed("data:text/html,hi"));
        assert!(navigation_allowed("blob:https://x.edu/1"));
        for bad in [
            "tauri://localhost/",
            "http://tauri.localhost/",
            "https://tauri.localhost/index.html",
            "http://localhost:1420/",
            "http://LOCALHOST./",
            "http://ipc.localhost/get_settings",
            "asset://localhost/x",
            "http://asset.localhost/x",
            "wwta-doc://localhost/1",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "about:config",
            "mailto:a@b.c",
        ] {
            assert!(!navigation_allowed(bad), "{bad}");
        }
        assert!(!page_allowed("data:text/html,hi"));
        assert!(!page_allowed("about:blank"));
        assert!(page_allowed("https://x.edu/"));
    }

    #[test]
    fn address_bar() {
        assert_eq!(
            address_to_url("moodle.x.edu").as_deref(),
            Some("https://moodle.x.edu/")
        );
        assert_eq!(address_to_url(" http://x.edu/a b ").as_deref(), None);
        assert_eq!(
            address_to_url("http://127.0.0.1:8000/").as_deref(),
            Some("http://127.0.0.1:8000/")
        );
        assert_eq!(address_to_url("localhost:1420"), None);
        assert_eq!(address_to_url("tauri://localhost"), None);
        assert_eq!(address_to_url("javascript:alert(1)"), None);
        assert_eq!(address_to_url(""), None);
    }

    #[test]
    fn items_never_closer_to_this_machine_than_their_page() {
        let public = "https://moodle.example.edu/course/view.php?id=1";
        let lan = "http://192.168.1.10/moodle/course/view.php?id=1";
        let this_machine = "http://127.0.0.1:8000/course";
        for item in [
            "http://127.0.0.1:8080/x.mp4",
            "http://[::1]/x.mp4",
            "http://0.0.0.0/x.mp4",
            "http://localhost/x.mp4",
            "http://app.localhost/x.mp4",
            "http://[::ffff:127.0.0.1]/x.mp4",
        ] {
            assert!(!item_allowed_from(item, public), "{item}");
            assert!(!item_allowed_from(item, lan), "{item}");
            assert!(item_allowed_from(item, this_machine), "{item}");
        }
        for item in [
            "http://192.168.1.1/x.mp4",
            "http://10.0.0.5/x.mp4",
            "http://172.16.3.4/x.mp4",
            "http://169.254.1.1/x.mp4",
            "http://100.64.0.1/x.mp4",
            "http://[fd00::1]/x.mp4",
            "http://[fe80::1]/x.mp4",
        ] {
            assert!(!item_allowed_from(item, public), "{item}");
            assert!(item_allowed_from(item, lan), "{item}");
        }
        assert!(item_allowed_from("https://cdn.example.org/x.mp4", public));
        assert!(item_allowed_from("https://cdn.example.org/x.mp4", lan));
        assert!(!item_allowed_from("http://10.0.0.5/x.mp4", ""));
        assert!(item_allowed_from("https://cdn.example.org/x.mp4", ""));
    }
}
