//! Recordings that come from a link: what kind of link it is, and a streaming download that
//! can carry the cookies of a site the user signed in to.
//!
//! Every link import goes through here (the `import_url` command): pasted links, the Moodle
//! connector and the sign-in window. Platform importers (Adobe Connect, [`crate::bbb`]) add a
//! [`LinkKind`] and their own download; plain media files use [`download_media`].

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Context, Result};

/// File extensions the decoder (or the web-view fallback) can read, for direct media links.
pub const MEDIA_EXTS: &[&str] = &[
    "mp3", "m4a", "aac", "wav", "flac", "ogg", "oga", "opus", "webm", "mp4", "m4v", "mkv", "mov",
    "flv", "f4a", "wma", "wmv", "avi", "3gp",
];

/// How a link is imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkKind {
    /// A media file served directly (`.mp4`, `.mp3`, …). `ext` is lowercase, without the dot.
    Media { ext: String },
    /// A BigBlueButton recording: a playback page, a file under `/presentation/<id>/`, or a
    /// Moodle play link that carries one (see [`crate::bbb::parse_link`]).
    Bbb,
    /// An Adobe Connect recording (`https://server/<id>/`). Also the fallback for links that
    /// match nothing else, as before link kinds existed.
    AdobeConnect,
}

/// Request extras for a download: cookies from the sign-in window, or a token header.
#[derive(Debug, Clone, Default)]
pub struct Auth {
    /// A `Cookie` header value (`name=value; name2=value2`).
    pub cookie: Option<String>,
}

impl Auth {
    pub fn apply(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.cookie {
            Some(c) if !c.is_empty() => req.header(reqwest::header::COOKIE, c),
            _ => req,
        }
    }

    /// The value of one cookie, if present.
    pub fn cookie_value(&self, name: &str) -> Option<String> {
        self.cookie.as_deref()?.split(';').find_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            (k == name && !v.is_empty()).then(|| v.to_string())
        })
    }
}

/// Parse and check a link: http(s) only.
pub fn parse_url(url: &str) -> Result<reqwest::Url> {
    let u = reqwest::Url::parse(url.trim()).context("not a valid link")?;
    if !matches!(u.scheme(), "http" | "https") {
        bail!("the link must start with http:// or https://");
    }
    Ok(u)
}

/// The media extension of a URL's last path segment, if it is one the app can read.
pub fn media_ext(u: &reqwest::Url) -> Option<String> {
    let last = u.path_segments()?.rev().find(|s| !s.is_empty())?;
    let (_, ext) = last.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    MEDIA_EXTS.contains(&ext.as_str()).then_some(ext)
}

/// Decide how to import a link from the URL alone (no network).
pub fn classify(url: &str) -> Result<LinkKind> {
    let u = parse_url(url)?;
    // before media: a BBB file link (`…/presentation/<id>/video/webcams.webm`) imports the
    // whole recording, slides included
    if crate::bbb::parse_link(url)?.is_some() {
        return Ok(LinkKind::Bbb);
    }
    if let Some(ext) = media_ext(&u) {
        return Ok(LinkKind::Media { ext });
    }
    Ok(LinkKind::AdobeConnect)
}

/// A file extension for a media `Content-Type`, when the URL didn't have one.
pub fn ext_for_content_type(ctype: &str) -> Option<&'static str> {
    let base = ctype.split(';').next()?.trim().to_ascii_lowercase();
    Some(match base.as_str() {
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" | "audio/aac" => "m4a",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/ogg" | "application/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/webm" | "video/webm" => "webm",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/x-matroska" => "mkv",
        "video/x-flv" => "flv",
        "video/x-msvideo" => "avi",
        "video/3gpp" | "audio/3gpp" => "3gp",
        _ => return None,
    })
}

/// What [`download_media`] wrote.
#[derive(Debug, Clone)]
pub struct Downloaded {
    /// Lowercase extension of the file written (`<dest_stem>.<ext>`).
    pub ext: String,
    pub path: std::path::PathBuf,
    pub bytes: u64,
}

/// Stream `url` to `<dir>/<stem>.<ext>`, writing to a `.part` file first. `ext_hint` (from the
/// URL or the caller) wins over the response's `Content-Type`. An HTML answer is a login page or
/// an error, not media, and fails. `progress(done, total)`; `total` is 0 when unknown.
pub async fn download_media(
    url: &str,
    auth: &Auth,
    dir: &Path,
    stem: &str,
    ext_hint: Option<&str>,
    cancel: &AtomicBool,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<Downloaded> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;

    let u = parse_url(url)?;
    let client = crate::models::http_client()?;
    // `without_url`: links can carry tokens (Moodle's `?token=`), and errors reach the UI
    let resp = auth
        .apply(client.get(u.clone()))
        .send()
        .await
        .map_err(|e| e.without_url())
        .with_context(|| format!("couldn't reach {}", u.host_str().unwrap_or("the server")))?;
    let ctype = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !resp.status().is_success() {
        bail!("the server answered {}", resp.status());
    }
    if ctype.contains("text/html") {
        bail!("the server sent a web page instead of a recording, probably a login page");
    }
    let ext = ext_hint
        .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
        .or_else(|| ext_for_content_type(&ctype).map(String::from))
        .or_else(|| media_ext(resp.url()))
        .with_context(|| format!("the link isn't a recording the app can read ({ctype})"))?;
    let total = resp.content_length().unwrap_or(0);
    let dest = dir.join(format!("{stem}.{ext}"));
    let tmp = dir.join(format!("{stem}.{ext}.part"));
    let mut out = tokio::fs::File::create(&tmp).await?;
    let mut stream = resp.bytes_stream();
    let mut done = 0u64;
    while let Some(chunk) = stream.next().await {
        if cancel.load(Ordering::Relaxed) {
            drop(out);
            let _ = tokio::fs::remove_file(&tmp).await;
            bail!("cancelled");
        }
        let chunk = chunk
            .map_err(|e| e.without_url())
            .context("the download was interrupted")?;
        out.write_all(&chunk).await?;
        done += chunk.len() as u64;
        progress(done, total);
    }
    out.flush().await?;
    drop(out);
    if done == 0 {
        let _ = tokio::fs::remove_file(&tmp).await;
        bail!("the server sent an empty file");
    }
    tokio::fs::rename(&tmp, &dest).await?;
    Ok(Downloaded {
        ext,
        path: dest,
        bytes: done,
    })
}

/// A recording title from a link: the file name without its extension, else the host.
pub fn title_from_url(url: &str) -> String {
    let Ok(u) = parse_url(url) else {
        return "Recording".into();
    };
    let last = u
        .path_segments()
        .and_then(|s| s.rev().find(|p| !p.is_empty()).map(String::from));
    if let Some(name) = last {
        let decoded = percent_decode(&name);
        let stem = decoded.rsplit_once('.').map(|(s, _)| s).unwrap_or(&decoded);
        if !stem.is_empty() {
            return stem.to_string();
        }
    }
    u.host_str().unwrap_or("Recording").to_string()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_media_and_connect() {
        assert_eq!(
            classify("https://x.org/pluginfile.php/12/mod_resource/content/1/Lecture%201.MP4")
                .unwrap(),
            LinkKind::Media { ext: "mp4".into() }
        );
        assert_eq!(
            classify("https://connect.example.edu/p1a2b3c4d5/?session=abc").unwrap(),
            LinkKind::AdobeConnect
        );
        let id = "183f0bf3a0982a127bdb8161e0c44eb696b3e75c-1700000000000";
        for bbb in [
            format!("https://bbb.x.org/playback/presentation/2.3/{id}"),
            format!("https://bbb.x.org/presentation/{id}/video/webcams.webm"),
            format!("https://m.x.org/mod/bigbluebuttonbn/bbb_view.php?action=play&href=https%3A%2F%2Fbbb.x.org%2Fplayback%2Fpresentation%2F2.3%2F{id}"),
        ] {
            assert_eq!(classify(&bbb).unwrap(), LinkKind::Bbb, "{bbb}");
        }
        assert!(
            classify("https://m.x.org/mod/bigbluebuttonbn/bbb_view.php?action=play&rid=3").is_err()
        );
        assert!(classify("ftp://x.org/a.mp3").is_err());
        assert!(classify("not a link").is_err());
    }

    #[test]
    fn content_types() {
        assert_eq!(
            ext_for_content_type("video/mp4; charset=binary"),
            Some("mp4")
        );
        assert_eq!(ext_for_content_type("audio/webm"), Some("webm"));
        assert_eq!(ext_for_content_type("text/html"), None);
    }

    #[test]
    fn cookie_lookup() {
        let a = Auth {
            cookie: Some("MoodleSession=abc; BREEZESESSION=na7xyz ; x=".into()),
        };
        assert_eq!(a.cookie_value("BREEZESESSION").as_deref(), Some("na7xyz"));
        assert_eq!(a.cookie_value("MoodleSession").as_deref(), Some("abc"));
        assert_eq!(a.cookie_value("x"), None);
        assert_eq!(a.cookie_value("missing"), None);
    }

    #[test]
    fn titles() {
        assert_eq!(
            title_from_url("https://x.org/content/1/Lecture%201.mp4?forcedownload=1"),
            "Lecture 1"
        );
        assert_eq!(title_from_url("https://x.org/"), "x.org");
        assert_eq!(title_from_url("https://x.org/a%2"), "a%2");
    }
}
