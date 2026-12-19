//! BigBlueButton recordings, from a link: find the recording's files on the server, download
//! the meeting audio, and turn the slides BigBlueButton published into the app's slides.
//!
//! A BBB "presentation" recording is a folder of plain files under
//! `https://<server>/presentation/<record id>/`:
//!
//! | File | Used for |
//! |---|---|
//! | `metadata.xml` | meeting name, duration (ms) |
//! | `video/webcams.webm` or `.mp4` | meeting audio (with the webcams) |
//! | `audio/audio.webm`, `.ogg` or `.opus` | audio of older recordings |
//! | `shapes.svg` | slide images and when each was shown (`<image in out xlink:href>`) |
//! | `deskshare.xml` + `deskshare/deskshare.webm` or `.mp4` | screen sharing |
//!
//! Every request carries the caller's [`Auth`] cookies. A server with "protected recordings"
//! answers with a login page or 401/403, and the import says so.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Context, Result};
use quick_xml::events::Event;
use reqwest::{StatusCode, Url};

use crate::remote::{self, Auth};
use crate::slides::{Appearance, Slide, IMAGE_MAX_WIDTH};

/// Audio candidates, in the order they are tried (relative to the recording's folder).
pub const AUDIO_FILES: &[&str] = &[
    "video/webcams.webm",
    "video/webcams.mp4",
    "audio/audio.webm",
    "audio/audio.ogg",
    "audio/audio.opus",
];

/// Screen-share video candidates.
pub const DESKSHARE_FILES: &[&str] = &["deskshare/deskshare.webm", "deskshare/deskshare.mp4"];

/// Slide appearances shorter than this (seconds) are the presenter paging past a slide.
const MIN_SHOWN: f64 = 1.0;

/// Where a BBB recording's files are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// `<40 hex>-<13 digit ms timestamp>`, lowercase.
    pub id: String,
    /// The recording's folder, ending in `/presentation/<id>/`.
    pub base: Url,
}

impl Location {
    /// URL of a file inside the recording's folder.
    pub fn file(&self, rel: &str) -> Result<Url> {
        self.base
            .join(rel)
            .context("bad file path in the recording")
    }
}

/// Find a record id (`<40 hex>-<13 digits>`) in `s`.
fn find_record_id(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 54 <= b.len() {
        let hex = b[i..i + 40].iter().all(u8::is_ascii_hexdigit);
        let tail = b[i + 40] == b'-' && b[i + 41..i + 54].iter().all(u8::is_ascii_digit);
        // whole tokens only: not part of a longer hex or digit run
        let before = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        let after = b.get(i + 54).is_none_or(|c| !c.is_ascii_digit());
        if hex && tail && before && after {
            return Some(s[i..i + 54].to_ascii_lowercase());
        }
        i += 1;
    }
    None
}

fn is_moodle_play(u: &Url) -> bool {
    u.path().ends_with("/mod/bigbluebuttonbn/bbb_view.php")
}

/// The recording a BBB link points at, if it is one. Understands playback pages
/// (`/playback/presentation/2.3/<id>`, `/playback/presentation/2.0/playback.html?meetingId=<id>`),
/// file URLs (`/presentation/<id>/…`) and Moodle's play links
/// (`/mod/bigbluebuttonbn/bbb_view.php?…&href=<playback url>`). A Moodle play link without a
/// usable `href` is an error, not "not BBB".
pub fn parse_link(url: &str) -> Result<Option<Location>> {
    let u = remote::parse_url(url)?;
    if is_moodle_play(&u) {
        let href = u
            .query_pairs()
            .find(|(k, _)| k == "href")
            .map(|(_, v)| v.into_owned())
            .filter(|v| !v.trim().is_empty());
        let found = href
            .as_deref()
            .and_then(|h| remote::parse_url(h).ok())
            .and_then(|h| locate(&h));
        return match found {
            Some(loc) => Ok(Some(loc)),
            None => bail!(
                "this Moodle link doesn't contain the address of the BigBlueButton recording. \
                 Open the recording from Moodle and copy the address of the playback page instead"
            ),
        };
    }
    Ok(locate(&u))
}

fn locate(u: &Url) -> Option<Location> {
    let path = u.path();
    let id = find_record_id(path).or_else(|| {
        // `playback.html?meetingId=<id>`: only trust the query on a playback page
        path.contains("playback")
            .then(|| find_record_id(u.query().unwrap_or("")))
            .flatten()
    })?;
    // a server mounted under a path keeps it (`https://host/bbb/playback/...`)
    let prefix = ["/playback/", "/presentation/"]
        .iter()
        .find_map(|m| path.find(m).map(|i| &path[..i]))
        .unwrap_or("");
    let mut base = u.clone();
    base.set_query(None);
    base.set_fragment(None);
    base.set_path(&format!("{prefix}/presentation/{id}/"));
    Some(Location { id, base })
}

/// What `metadata.xml` says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub name: Option<String>,
    /// Seconds (the file stores milliseconds).
    pub duration: Option<f64>,
}

/// Parse `metadata.xml`: `<meta><meetingName>` (or `<meeting name="…">`) and
/// `<playback><duration>` in milliseconds.
pub fn parse_metadata(xml: &str) -> Metadata {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut meta_name = None;
    let mut meeting_name = None;
    let mut duration = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.local_name().into_inner().to_string();
                if name == "meeting" {
                    meeting_name = meeting_name.or(attr(&e, &["name"]));
                }
                stack.push(name);
                text.clear();
            }
            Ok(Event::Empty(e)) => {
                if e.local_name().into_inner() == "meeting" {
                    meeting_name = meeting_name.or(attr(&e, &["name"]));
                }
            }
            Ok(Event::Text(t)) => text.push_str(AsRef::<str>::as_ref(&t)),
            Ok(Event::CData(t)) => text.push_str(&t),
            Ok(Event::GeneralRef(r)) => text.push_str(&resolve_ref(&r.into_inner())),
            Ok(Event::End(_)) => {
                let n = stack.len();
                let parent = n.checked_sub(2).map(|i| stack[i].as_str());
                let t = text.trim();
                match (parent, stack.last().map(String::as_str)) {
                    (Some("meta"), Some("meetingName" | "meeting-name")) if !t.is_empty() => {
                        meta_name = Some(t.to_string())
                    }
                    (Some("playback"), Some("duration")) => {
                        duration = t
                            .parse::<f64>()
                            .ok()
                            .filter(|d| *d > 0.0)
                            .map(|ms| ms / 1000.0)
                    }
                    _ => {}
                }
                stack.pop();
                text.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                log::warn!("metadata.xml parse error: {e}");
                break;
            }
            _ => {}
        }
    }
    Metadata {
        name: meta_name.or(meeting_name),
        duration,
    }
}

fn resolve_ref(name: &str) -> String {
    let raw = format!("&{name};");
    quick_xml::escape::unescape(&raw)
        .map(|c| c.into_owned())
        .unwrap_or(raw)
}

fn attr(e: &quick_xml::events::BytesStart, keys: &[&str]) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| keys.contains(&a.key.as_ref()))
        .and_then(|a| {
            a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned())
        })
}

fn attr_f64(e: &quick_xml::events::BytesStart, key: &str) -> Option<f64> {
    attr(e, &[key])?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

/// One `<image>` of `shapes.svg`: a picture on screen from `start` to `end` (seconds).
#[derive(Debug, Clone, PartialEq)]
pub struct ShownImage {
    /// Path relative to the recording's folder (`presentation/<id>/slide-1.png`).
    pub href: String,
    pub start: f64,
    pub end: f64,
}

/// The slide images of `shapes.svg`, in order. Screen-share placeholders
/// (`presentation/deskshare.png`) are left out: the share itself is in `deskshare/`.
pub fn parse_shapes(svg: &str) -> Vec<ShownImage> {
    let mut reader = quick_xml::Reader::from_str(svg);
    let mut out = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().into_inner() == "image" => {
                let (Some(href), Some(start), Some(end)) = (
                    attr(&e, &["xlink:href", "href"]),
                    attr_f64(&e, "in"),
                    attr_f64(&e, "out"),
                ) else {
                    continue;
                };
                if href.to_ascii_lowercase().contains("deskshare") || end <= start {
                    continue;
                }
                out.push(ShownImage { href, start, end });
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                log::warn!("shapes.svg parse error: {e}");
                break;
            }
            _ => {}
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// One slide: an image and every time it was on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideTimes {
    pub href: String,
    pub appearances: Vec<Appearance>,
}

/// Fold repeat showings of the same image into one slide, join showings that follow on
/// directly, and drop showings shorter than a second. Ordered by first appearance.
pub fn group_slides(images: &[ShownImage]) -> Vec<SlideTimes> {
    let mut out: Vec<SlideTimes> = Vec::new();
    let mut sorted = images.to_vec();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    for img in sorted {
        let i = match out.iter().position(|s| s.href == img.href) {
            Some(i) => i,
            None => {
                out.push(SlideTimes {
                    href: img.href.clone(),
                    appearances: vec![],
                });
                out.len() - 1
            }
        };
        let apps = &mut out[i].appearances;
        match apps.last_mut() {
            Some(last) if img.start <= last.end + 0.05 => last.end = last.end.max(img.end),
            _ => apps.push(Appearance {
                start: img.start,
                end: img.end,
            }),
        }
    }
    for s in &mut out {
        s.appearances.retain(|a| a.end - a.start >= MIN_SHOWN);
    }
    out.retain(|s| !s.appearances.is_empty());
    out.sort_by(|a, b| a.appearances[0].start.total_cmp(&b.appearances[0].start));
    out
}

/// Screen-share intervals of `deskshare.xml` (`<event start_timestamp stop_timestamp>`), in seconds.
pub fn parse_deskshare(xml: &str) -> Vec<(f64, f64)> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().into_inner() == "event" => {
                if let (Some(a), Some(b)) = (
                    attr_f64(&e, "start_timestamp"),
                    attr_f64(&e, "stop_timestamp"),
                ) {
                    if b > a {
                        out.push((a, b));
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                log::warn!("deskshare.xml parse error: {e}");
                break;
            }
            _ => {}
        }
    }
    out
}

// ------------------------------------------------------------------------------ network

/// What the server said about one file.
#[derive(Debug, Clone, PartialEq)]
enum Probe {
    Found,
    Missing,
    /// 401/403, or a web page (a login page) instead of the file.
    Refused(String),
}

fn is_html(resp: &reqwest::Response) -> bool {
    resp.headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.to_ascii_lowercase().contains("text/html"))
}

fn refused(resp: &reqwest::Response) -> Option<String> {
    let s = resp.status();
    if s == StatusCode::UNAUTHORIZED || s == StatusCode::FORBIDDEN {
        Some(format!("HTTP {s}"))
    } else if s.is_success() && is_html(resp) {
        Some("a login page".into())
    } else {
        None
    }
}

/// Does the file exist? HEAD first; some servers reject HEAD (405, 403, 501), so then a
/// one-byte ranged GET.
async fn probe(client: &reqwest::Client, auth: &Auth, url: &Url) -> Probe {
    if let Ok(head) = auth.apply(client.head(url.clone())).send().await {
        if head.status().is_success() {
            return match refused(&head) {
                Some(why) => Probe::Refused(why),
                None => Probe::Found,
            };
        }
        let s = head.status().as_u16();
        if !matches!(s, 401 | 403 | 405 | 501) {
            return Probe::Missing;
        }
    }
    let req = client
        .get(url.clone())
        .header(reqwest::header::RANGE, "bytes=0-0");
    match auth.apply(req).send().await {
        Ok(resp) => {
            if let Some(why) = refused(&resp) {
                Probe::Refused(why)
            } else if resp.status().is_success() {
                Probe::Found
            } else {
                Probe::Missing
            }
        }
        Err(_) => Probe::Missing,
    }
}

/// The first of `candidates` that exists, or why none could be read.
async fn first_existing(
    client: &reqwest::Client,
    auth: &Auth,
    loc: &Location,
    candidates: &[&str],
) -> Result<std::result::Result<(Url, String), Option<String>>> {
    let mut why = None;
    for rel in candidates {
        let url = loc.file(rel)?;
        match probe(client, auth, &url).await {
            Probe::Found => return Ok(Ok((url, rel.to_string()))),
            Probe::Refused(w) => why = why.or(Some(w)),
            Probe::Missing => {}
        }
    }
    Ok(Err(why))
}

fn protected(why: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "the BigBlueButton server didn't share this recording (it answered with {why}). \
         It protects its recordings and only shares them with someone who is signed in"
    )
}

/// Fetch a text file. `Ok(None)` when the server doesn't have it.
async fn fetch_text(
    client: &reqwest::Client,
    auth: &Auth,
    url: &Url,
) -> Result<std::result::Result<String, Option<String>>> {
    let resp = auth
        .apply(client.get(url.clone()))
        .send()
        .await
        // `without_url`: errors are shown and stored, and links can carry tokens.
        .map_err(|e| e.without_url())
        .context("couldn't reach the BigBlueButton server")?;
    if let Some(why) = refused(&resp) {
        return Ok(Err(Some(why)));
    }
    if !resp.status().is_success() {
        return Ok(Err(None));
    }
    Ok(Ok(resp
        .text()
        .await
        .map_err(|e| e.without_url())
        .context("the download was interrupted")?))
}

/// What [`find`] found on the server: enough to create the recording and download it.
#[derive(Debug, Clone)]
pub struct Found {
    pub location: Location,
    pub metadata: Metadata,
    /// The meeting audio, and its extension (`webm`, `mp4`, `ogg`, `opus`).
    pub audio: Url,
    pub audio_ext: String,
}

/// Read `metadata.xml` and find the audio file. Fails with a plain message when the server
/// refuses (protected recordings) or has no audio.
pub async fn find(loc: &Location, auth: &Auth) -> Result<Found> {
    let client = crate::models::http_client()?;
    let metadata = match fetch_text(&client, auth, &loc.file("metadata.xml")?).await? {
        Ok(xml) => parse_metadata(&xml),
        Err(Some(why)) => return Err(protected(&why)),
        Err(None) => Metadata::default(),
    };
    let (audio, rel) = match first_existing(&client, auth, loc, AUDIO_FILES).await? {
        Ok(found) => found,
        Err(Some(why)) => return Err(protected(&why)),
        Err(None) => bail!(
            "no audio found for this BigBlueButton recording (looked for {}). Only recordings in \
             BigBlueButton's \"presentation\" format can be imported",
            AUDIO_FILES.join(", ")
        ),
    };
    let audio_ext = rel.rsplit('.').next().unwrap_or("webm").to_string();
    Ok(Found {
        location: loc.clone(),
        metadata,
        audio,
        audio_ext,
    })
}

/// Download the audio [`find`] found to `<dir>/<stem>.<ext>`.
pub async fn download_audio(
    found: &Found,
    auth: &Auth,
    dir: &Path,
    stem: &str,
    cancel: &AtomicBool,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<remote::Downloaded> {
    remote::download_media(
        found.audio.as_str(),
        auth,
        dir,
        stem,
        Some(&found.audio_ext),
        cancel,
        progress,
    )
    .await
    .map_err(|e| {
        let msg = format!("{e:#}");
        if msg.contains("login page") {
            protected("a login page")
        } else if msg.contains(" 401") || msg.contains(" 403") {
            protected(&msg.replace("the server answered ", "HTTP "))
        } else {
            e
        }
    })
}

/// Download the slides of `shapes.svg` into `<recording_dir>/slides/` as JPEGs, one per
/// distinct image, with every time it was shown. Images that fail to download are skipped.
/// `progress(done, total)` counts images.
pub async fn download_slides(
    loc: &Location,
    auth: &Auth,
    recording_id: &str,
    recording_dir: &Path,
    cancel: &AtomicBool,
    progress: &mut (dyn FnMut(usize, usize) + Send),
) -> Result<Vec<Slide>> {
    let client = crate::models::http_client()?;
    let svg = match fetch_text(&client, auth, &loc.file("shapes.svg")?).await? {
        Ok(svg) => svg,
        Err(Some(why)) => return Err(protected(&why)),
        Err(None) => return Ok(vec![]),
    };
    let groups = group_slides(&parse_shapes(&svg));
    if groups.is_empty() {
        return Ok(vec![]);
    }
    let folder = recording_dir.join("slides");
    std::fs::create_dir_all(&folder)?;
    let now = crate::types::now_iso();
    let mut slides = Vec::with_capacity(groups.len());
    for (i, g) in groups.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            for s in &slides {
                let s: &Slide = s;
                let _ = std::fs::remove_file(&s.image_path);
            }
            bail!("cancelled");
        }
        progress(i, groups.len());
        let image = match fetch_image(&client, auth, &loc.file(&g.href)?).await {
            Ok(b) => b,
            Err(e) => {
                log::warn!("BBB slide {} not imported: {e:#}", i + 1);
                continue;
            }
        };
        let jpeg = match to_jpeg(&image) {
            Ok(j) => j,
            Err(e) => {
                log::warn!("BBB slide {} not imported: {e:#}", i + 1);
                continue;
            }
        };
        let (width, height) = crate::slides::jpeg_size(&jpeg).unwrap_or((0, 0));
        let id = uuid::Uuid::new_v4().to_string();
        let path = crate::slides::image_path(recording_dir, &id);
        std::fs::write(&path, &jpeg)?;
        slides.push(Slide {
            id,
            recording_id: recording_id.to_string(),
            idx: slides.len() as u32,
            image_path: path.to_string_lossy().into_owned(),
            width,
            height,
            hash: String::new(),
            origin: "imported".into(),
            hidden: false,
            appearances: g.appearances.clone(),
            created_at: now.clone(),
        });
    }
    progress(groups.len(), groups.len());
    Ok(slides)
}

async fn fetch_image(client: &reqwest::Client, auth: &Auth, url: &Url) -> Result<Vec<u8>> {
    let resp = auth
        .apply(client.get(url.clone()))
        .send()
        .await
        .map_err(|e| e.without_url())?;
    if let Some(why) = refused(&resp) {
        return Err(protected(&why));
    }
    if !resp.status().is_success() {
        bail!("the server answered {}", resp.status());
    }
    Ok(resp.bytes().await.map_err(|e| e.without_url())?.to_vec())
}

/// Slide images are stored as JPEG (the PDF export embeds them as they are). A JPEG is kept;
/// a PNG is flattened onto white, scaled down to [`IMAGE_MAX_WIDTH`] if wider, and encoded.
pub fn to_jpeg(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        return Ok(bytes.to_vec());
    }
    if !bytes.starts_with(b"\x89PNG") {
        bail!("not a PNG or JPEG image");
    }
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info()?;
    let mut buf = vec![0u8; reader.output_buffer_size().context("PNG too large")?];
    let info = reader.next_frame(&mut buf)?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => bail!("unexpected indexed PNG after expansion"),
    };
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let row = &buf[y * info.line_size..][..w * channels];
        for px in row.chunks_exact(channels) {
            let (c, a) = match channels {
                1 => ([px[0]; 3], 255),
                2 => ([px[0]; 3], px[1]),
                3 => ([px[0], px[1], px[2]], 255),
                _ => ([px[0], px[1], px[2]], px[3]),
            };
            for v in c {
                // over white: v·a + 255·(1−a)
                let a = a as u32;
                rgb.push(((v as u32 * a + 255 * (255 - a) + 127) / 255) as u8);
            }
        }
    }
    let (rgb, w, h) = if w > IMAGE_MAX_WIDTH as usize {
        let nw = IMAGE_MAX_WIDTH as usize;
        let nh = (h * nw / w).max(1);
        (downscale(&rgb, w, h, nw, nh), nw, nh)
    } else {
        (rgb, w, h)
    };
    if w > u16::MAX as usize || h > u16::MAX as usize {
        bail!("image too large");
    }
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 90).encode(
        &rgb,
        w as u16,
        h as u16,
        jpeg_encoder::ColorType::Rgb,
    )?;
    Ok(out)
}

/// Box-filter an RGB image down to `nw`×`nh`.
fn downscale(rgb: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(nw * nh * 3);
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let mut sum = [0u32; 3];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let p = (yy * w + xx) * 3;
                    for c in 0..3 {
                        sum[c] += rgb[p + c] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            out.extend(sum.iter().map(|s| (s / n) as u8));
        }
    }
    out
}

/// Download the screen-share video to `<recording_dir>/deskshare.<ext>` when the recording
/// has one (`deskshare.xml` lists at least one share). `Ok(None)` when there is none.
pub async fn download_deskshare(
    loc: &Location,
    auth: &Auth,
    recording_dir: &Path,
    cancel: &AtomicBool,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<Option<PathBuf>> {
    let client = crate::models::http_client()?;
    let xml = match fetch_text(&client, auth, &loc.file("deskshare.xml")?).await? {
        Ok(xml) => xml,
        Err(Some(why)) => return Err(protected(&why)),
        Err(None) => return Ok(None),
    };
    if parse_deskshare(&xml).is_empty() {
        return Ok(None);
    }
    let (url, rel) = match first_existing(&client, auth, loc, DESKSHARE_FILES).await? {
        Ok(found) => found,
        Err(Some(why)) => return Err(protected(&why)),
        Err(None) => return Ok(None),
    };
    let ext = rel.rsplit('.').next().unwrap_or("webm");
    let got = remote::download_media(
        url.as_str(),
        auth,
        recording_dir,
        "deskshare",
        Some(ext),
        cancel,
        progress,
    )
    .await?;
    Ok(Some(got.path))
}

/// The screen-share video downloaded with a BBB recording, if any.
pub fn deskshare_file(recording_dir: &Path) -> Option<PathBuf> {
    DESKSHARE_FILES
        .iter()
        .filter_map(|f| f.rsplit('.').next())
        .map(|ext| recording_dir.join(format!("deskshare.{ext}")))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "183f0bf3a0982a127bdb8161e0c44eb696b3e75c-1700000000000";

    fn base(url: &str) -> Option<String> {
        parse_link(url).unwrap().map(|l| l.base.to_string())
    }

    #[test]
    fn playback_and_file_links() {
        let want = Some(format!("https://bbb.example.org/presentation/{ID}/"));
        assert_eq!(
            base(&format!(
                "https://bbb.example.org/playback/presentation/2.3/{ID}"
            )),
            want
        );
        assert_eq!(
            base(&format!(
                "https://bbb.example.org/playback/presentation/2.3/{ID}?meetingId={ID}#t=10"
            )),
            want
        );
        assert_eq!(
            base(&format!(
                "https://bbb.example.org/playback/presentation/2.0/playback.html?meetingId={ID}"
            )),
            want
        );
        assert_eq!(
            base(&format!(
                "https://bbb.example.org/presentation/{ID}/video/webcams.webm"
            )),
            want
        );
        // upper-case ids are folded, a port and a mount path are kept
        assert_eq!(
            base(&format!(
                "http://h:8080/bbb/playback/presentation/2.3/{}",
                ID.to_uppercase()
            )),
            Some(format!("http://h:8080/bbb/presentation/{ID}/"))
        );
        let loc = parse_link(&format!("https://h/playback/presentation/2.3/{ID}"))
            .unwrap()
            .unwrap();
        assert_eq!(loc.id, ID);
        assert_eq!(
            loc.file("presentation/abc/slide-1.png").unwrap().as_str(),
            format!("https://h/presentation/{ID}/presentation/abc/slide-1.png")
        );
    }

    #[test]
    fn other_links_are_not_bbb() {
        assert_eq!(base("https://connect.example.edu/p1a2b3c4d5/"), None);
        assert_eq!(base("https://x.org/lecture.mp4"), None);
        // an id in the query of a page that isn't a playback page
        assert_eq!(base(&format!("https://x.org/view.php?id={ID}")), None);
        // too short / too long
        assert_eq!(
            base(&format!("https://x.org/presentation/{}/", &ID[1..])),
            None
        );
        assert_eq!(base(&format!("https://x.org/presentation/{ID}9/")), None);
    }

    #[test]
    fn moodle_play_links() {
        let playback = format!("https://bbb.example.org/playback/presentation/2.3/{ID}");
        let enc: String = playback
            .bytes()
            .map(|b| match b {
                b':' => "%3A".to_string(),
                b'/' => "%2F".to_string(),
                _ => (b as char).to_string(),
            })
            .collect();
        let moodle = format!(
            "https://moodle.example.edu/mod/bigbluebuttonbn/bbb_view.php?action=play&bn=12&mid=34&rid=56&href={enc}"
        );
        assert_eq!(
            base(&moodle),
            Some(format!("https://bbb.example.org/presentation/{ID}/"))
        );
        // no href, or one that isn't a BBB recording: a clear error
        for bad in [
            "https://moodle.example.edu/mod/bigbluebuttonbn/bbb_view.php?action=play&bn=12&rid=56",
            "https://moodle.example.edu/mod/bigbluebuttonbn/bbb_view.php?href=",
            "https://moodle.example.edu/mod/bigbluebuttonbn/bbb_view.php?href=https%3A%2F%2Fx.org%2F",
        ] {
            let e = parse_link(bad).unwrap_err().to_string();
            assert!(e.contains("Moodle"), "{e}");
        }
    }

    #[test]
    fn metadata() {
        let xml = format!(
            r#"<?xml version="1.0"?><recording><id>{ID}</id>
            <meeting id="{ID}" externalId="x" name="Fallback name" breakout="false"/>
            <meta><isBreakout>false</isBreakout><meetingName>Linear Algebra &amp; Co &#233;</meetingName></meta>
            <playback><format>presentation</format><link>https://h/playback/presentation/2.3/{ID}</link>
            <processing_time>1234</processing_time><duration>30000</duration></playback></recording>"#
        );
        let m = parse_metadata(&xml);
        assert_eq!(m.name.as_deref(), Some("Linear Algebra & Co é"));
        assert_eq!(m.duration, Some(30.0));
        let m = parse_metadata(r#"<recording><meeting name="Only here"/></recording>"#);
        assert_eq!(m.name.as_deref(), Some("Only here"));
        assert_eq!(m.duration, None);
        assert_eq!(parse_metadata("not xml <<<"), Metadata::default());
    }

    const SHAPES: &str = r#"<?xml version="1.0"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" version="1.1" viewBox="0 0 1600 900">
  <image id="image1" class="slide" in="0.0" out="12.0" xlink:href="presentation/pres1/slide-1.png" width="1600" height="900" x="0" y="0" style="visibility:hidden"/>
  <g class="canvas" id="canvas1" image="image1" display="none">
    <g id="d1" class="shape" timestamp="3.0" undo="-1"><path d="M200 700 L 600 760"/></g>
  </g>
  <image id="image2" class="slide" in="12.0" out="18.0" xlink:href="presentation/deskshare.png" width="1280" height="720"/>
  <image id="image3" class="slide" in="18.0" out="30.0" xlink:href="presentation/pres1/slide-2.png"></image>
  <image id="image4" class="slide" in="30.0" out="30.4" xlink:href="presentation/pres1/slide-3.png"/>
  <image id="image5" class="slide" in="30.4" out="40.0" xlink:href="presentation/pres1/slide-1.png"/>
  <image id="image6" class="slide" in="40.0" out="45.0" xlink:href="presentation/pres1/slide-1.png"/>
  <image id="image7" class="slide" in="45.0" out="45.0" xlink:href="presentation/pres1/slide-4.png"/>
</svg>"#;

    #[test]
    fn shapes_images() {
        let imgs = parse_shapes(SHAPES);
        assert_eq!(
            imgs.iter().map(|i| i.href.as_str()).collect::<Vec<_>>(),
            [
                "presentation/pres1/slide-1.png",
                "presentation/pres1/slide-2.png",
                "presentation/pres1/slide-3.png",
                "presentation/pres1/slide-1.png",
                "presentation/pres1/slide-1.png",
            ]
        );
        assert_eq!((imgs[1].start, imgs[1].end), (18.0, 30.0));
    }

    #[test]
    fn repeats_are_merged() {
        let slides = group_slides(&parse_shapes(SHAPES));
        let got: Vec<(&str, Vec<(f64, f64)>)> = slides
            .iter()
            .map(|s| {
                (
                    s.href.as_str(),
                    s.appearances.iter().map(|a| (a.start, a.end)).collect(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                // shown twice; the second showing's two images join into one
                (
                    "presentation/pres1/slide-1.png",
                    vec![(0.0, 12.0), (30.4, 45.0)]
                ),
                ("presentation/pres1/slide-2.png", vec![(18.0, 30.0)]),
                // slide-3 was on screen for 0.4 s: paged past, left out
            ]
        );
    }

    #[test]
    fn deskshare_events() {
        let xml = r#"<recording><event start_timestamp="12.0" stop_timestamp="18.0" video_width="1280" video_height="720"/><event start_timestamp="5" stop_timestamp="5"/></recording>"#;
        assert_eq!(parse_deskshare(xml), [(12.0, 18.0)]);
        assert!(parse_deskshare("<recording/>").is_empty());
    }

    #[test]
    fn png_becomes_jpeg() {
        // a 2500×10 RGBA PNG, half transparent
        let (w, h) = (2500u32, 10u32);
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            let data: Vec<u8> = (0..w * h).flat_map(|_| [0u8, 0, 0, 128]).collect();
            wr.write_image_data(&data).unwrap();
        }
        let jpeg = to_jpeg(&png_bytes).unwrap();
        assert_eq!(
            crate::slides::jpeg_size(&jpeg),
            Some((IMAGE_MAX_WIDTH, 10 * IMAGE_MAX_WIDTH / 2500))
        );
        // a JPEG is kept as it is
        assert_eq!(to_jpeg(&jpeg).unwrap(), jpeg);
        assert!(to_jpeg(b"<html>").is_err());
    }

    /// A tiny HTTP server for the network tests: serves `files`, answers HEAD with `head`
    /// when set (to imitate servers that reject HEAD), and logs every request line.
    mod server {
        use std::collections::HashMap;
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        use std::sync::{Arc, Mutex};

        pub struct Server {
            pub origin: String,
            pub log: Arc<Mutex<Vec<String>>>,
        }

        pub struct Reply {
            pub status: u16,
            pub ctype: &'static str,
            pub body: Vec<u8>,
        }

        pub fn file(ctype: &'static str, body: &[u8]) -> Reply {
            Reply {
                status: 200,
                ctype,
                body: body.to_vec(),
            }
        }

        pub fn start(files: HashMap<String, Reply>, head_status: Option<u16>) -> Server {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let log = Arc::new(Mutex::new(Vec::new()));
            let log2 = log.clone();
            let files = Arc::new(files);
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    let files = files.clone();
                    let log = log2.clone();
                    std::thread::spawn(move || {
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                return;
                            }
                            let mut cookie = String::new();
                            loop {
                                let mut h = String::new();
                                reader.read_line(&mut h).unwrap();
                                if h.trim().is_empty() {
                                    break;
                                }
                                if let Some(v) = h.strip_prefix("cookie: ") {
                                    cookie = v.trim().to_string();
                                }
                            }
                            let mut parts = line.split_whitespace();
                            let method = parts.next().unwrap_or("").to_string();
                            let path = parts.next().unwrap_or("").to_string();
                            log.lock()
                                .unwrap()
                                .push(format!("{method} {path} {cookie}"));
                            let (status, ctype, body): (u16, &str, &[u8]) =
                                match (files.get(&path), method.as_str(), head_status) {
                                    (_, "HEAD", Some(s)) => (s, "text/plain", b""),
                                    (Some(r), _, _) => (r.status, r.ctype, &r.body),
                                    (None, _, _) => (404, "text/plain", b"not found"),
                                };
                            let len = body.len();
                            let head = format!(
                                "HTTP/1.1 {status} X\r\ncontent-type: {ctype}\r\ncontent-length: {len}\r\n\r\n"
                            );
                            let _ = stream.write_all(head.as_bytes());
                            if method != "HEAD" {
                                let _ = stream.write_all(body);
                            }
                        }
                    });
                }
            });
            Server { origin, log }
        }
    }

    fn rec_path(rel: &str) -> String {
        format!("/presentation/{ID}/{rel}")
    }

    #[tokio::test]
    async fn audio_is_found_in_order_and_cookies_are_sent() {
        use server::*;
        let meta = "<recording><meta><meetingName>Week 3</meetingName></meta><playback><duration>5000</duration></playback></recording>";
        // only the old-style audio: webcams are missing, HEAD is rejected with 405
        let mut files = std::collections::HashMap::new();
        files.insert(rec_path("metadata.xml"), file("text/xml", meta.as_bytes()));
        files.insert(
            rec_path("audio/audio.ogg"),
            file("audio/ogg", b"OggS-audio"),
        );
        let srv = start(files, Some(405));
        let loc = parse_link(&format!("{}/playback/presentation/2.3/{ID}", srv.origin))
            .unwrap()
            .unwrap();
        let auth = Auth {
            cookie: Some("bbb_session=abc".into()),
        };
        let found = find(&loc, &auth).await.unwrap();
        assert_eq!(found.metadata.name.as_deref(), Some("Week 3"));
        assert_eq!(found.metadata.duration, Some(5.0));
        assert_eq!(found.audio_ext, "ogg");
        let tried: Vec<String> = srv
            .log
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with("GET") && !l.contains("metadata"))
            .map(|l| {
                l.split(' ')
                    .nth(1)
                    .unwrap()
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(
            tried,
            ["webcams.webm", "webcams.mp4", "audio.webm", "audio.ogg"]
        );
        assert!(srv
            .log
            .lock()
            .unwrap()
            .iter()
            .all(|l| l.ends_with("bbb_session=abc")));

        let dir = tempfile::tempdir().unwrap();
        let got = download_audio(
            &found,
            &auth,
            dir.path(),
            "source",
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
        .await
        .unwrap();
        assert_eq!(got.path, dir.path().join("source.ogg"));
        assert_eq!(std::fs::read(&got.path).unwrap(), b"OggS-audio");
    }

    #[tokio::test]
    async fn webcams_win_over_audio() {
        use server::*;
        let mut files = std::collections::HashMap::new();
        files.insert(rec_path("video/webcams.mp4"), file("video/mp4", b"mp4"));
        files.insert(rec_path("audio/audio.webm"), file("audio/webm", b"webm"));
        let srv = start(files, None);
        let loc = parse_link(&format!("{}/presentation/{ID}/", srv.origin))
            .unwrap()
            .unwrap();
        let found = find(&loc, &Auth::default()).await.unwrap();
        assert_eq!(found.audio_ext, "mp4");
        // no metadata.xml: no name, not an error
        assert_eq!(found.metadata, Metadata::default());
    }

    #[tokio::test]
    async fn protected_recordings_say_so() {
        use server::*;
        // a login page for everything
        let mut files = std::collections::HashMap::new();
        for f in ["metadata.xml", "video/webcams.webm"] {
            files.insert(
                rec_path(f),
                file("text/html; charset=utf-8", b"<html>Sign in</html>"),
            );
        }
        let srv = start(files, None);
        let loc = parse_link(&format!("{}/presentation/{ID}/", srv.origin))
            .unwrap()
            .unwrap();
        let e = format!("{:#}", find(&loc, &Auth::default()).await.unwrap_err());
        assert!(e.contains("protects its recordings"), "{e}");
        assert!(e.contains("login page"), "{e}");

        // 403 on the files, no metadata
        let mut files = std::collections::HashMap::new();
        for f in AUDIO_FILES {
            files.insert(
                rec_path(f),
                Reply {
                    status: 403,
                    ctype: "text/plain",
                    body: b"no".to_vec(),
                },
            );
        }
        let srv = start(files, None);
        let loc = parse_link(&format!("{}/presentation/{ID}/", srv.origin))
            .unwrap()
            .unwrap();
        let e = format!("{:#}", find(&loc, &Auth::default()).await.unwrap_err());
        assert!(e.contains("403"), "{e}");

        // nothing at all
        let srv = start(Default::default(), None);
        let loc = parse_link(&format!("{}/presentation/{ID}/", srv.origin))
            .unwrap()
            .unwrap();
        let e = format!("{:#}", find(&loc, &Auth::default()).await.unwrap_err());
        assert!(e.contains("no audio found"), "{e}");
    }

    #[tokio::test]
    async fn slides_and_deskshare_download() {
        use server::*;
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 16, 9);
            enc.set_color(png::ColorType::Rgb);
            let mut wr = enc.write_header().unwrap();
            wr.write_image_data(&[200u8; 16 * 9 * 3]).unwrap();
        }
        let mut files = std::collections::HashMap::new();
        files.insert(
            rec_path("shapes.svg"),
            file("image/svg+xml", SHAPES.as_bytes()),
        );
        files.insert(
            rec_path("presentation/pres1/slide-1.png"),
            file("image/png", &png_bytes),
        );
        files.insert(
            rec_path("presentation/pres1/slide-2.png"),
            file("image/png", &png_bytes),
        );
        files.insert(
            rec_path("deskshare.xml"),
            file(
                "text/xml",
                br#"<recording><event start_timestamp="12.0" stop_timestamp="18.0"/></recording>"#,
            ),
        );
        files.insert(
            rec_path("deskshare/deskshare.mp4"),
            file("video/mp4", b"share"),
        );
        let srv = start(files, None);
        let loc = parse_link(&format!("{}/presentation/{ID}/", srv.origin))
            .unwrap()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let slides = download_slides(
            &loc,
            &Auth::default(),
            "r",
            dir.path(),
            &cancel,
            &mut |_, _| {},
        )
        .await
        .unwrap();
        assert_eq!(slides.len(), 2);
        assert_eq!((slides[0].width, slides[0].height), (16, 9));
        assert_eq!(slides[0].appearances.len(), 2);
        assert_eq!(slides[1].idx, 1);
        assert!(slides.iter().all(|s| Path::new(&s.image_path).is_file()));

        assert_eq!(deskshare_file(dir.path()), None);
        let share = download_deskshare(&loc, &Auth::default(), dir.path(), &cancel, &mut |_, _| {})
            .await
            .unwrap();
        assert_eq!(share, Some(dir.path().join("deskshare.mp4")));
        assert_eq!(deskshare_file(dir.path()), share);
    }
}
