//! Slides shown in a video: find them (ffmpeg + [`detect`]), keep each distinct slide as one
//! image with every time it was on screen, and export them (PDF, images, Markdown).

pub mod detect;
pub mod export;
pub mod ffmpeg;
pub mod pdf;
pub mod store;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use detect::{DetectParams, Found, Frame, Signature, SCAN_H, SCAN_W};
use ffmpeg::Ffmpeg;

/// Part of the frame to look at, as fractions of its width and height.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Crop {
    pub fn clamped(&self) -> Crop {
        let x = self.x.clamp(0.0, 0.95);
        let y = self.y.clamp(0.0, 0.95);
        Crop {
            x,
            y,
            w: self.w.clamp(0.05, 1.0 - x),
            h: self.h.clamp(0.05, 1.0 - y),
        }
    }
    pub fn is_full(&self) -> bool {
        self.x <= 0.001 && self.y <= 0.001 && self.w >= 0.999 && self.h >= 0.999
    }
}

/// One time a slide was on screen (seconds on the recording's timeline).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct Appearance {
    pub start: f64,
    pub end: f64,
}

/// A distinct slide: one image, shown one or more times.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Slide {
    pub id: String,
    pub recording_id: String,
    /// Order of first appearance (0-based).
    pub idx: u32,
    pub image_path: String,
    pub width: u32,
    pub height: u32,
    /// 64-bit difference hash of the picture (hex).
    pub hash: String,
    /// "detected" | "manual" | "imported" (came with the recording, e.g. BigBlueButton's slides)
    pub origin: String,
    pub hidden: bool,
    pub appearances: Vec<Appearance>,
    pub created_at: String,
}

/// How a recording's slides were found.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SlideScan {
    pub recording_id: String,
    pub crop: Option<Crop>,
    /// "video" | "connect-screenshare" | "bbb-deskshare"
    pub source: String,
    pub frames: u32,
    pub created_at: String,
}

/// A video (or a Connect screen share) placed on the recording's timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoSource {
    pub file: PathBuf,
    /// Seconds to add to the video's own time to get recording time.
    pub offset: f64,
}

/// Progress of a scan: fraction done (0–1).
pub type ScanProgress<'a> = dyn FnMut(f32) + 'a;

/// A slide found by [`scan`], before its image is saved.
#[derive(Debug, Clone)]
pub struct Detected {
    /// Which source to capture the image from, and when (source time).
    pub source: usize,
    pub capture_time: f64,
    pub hash: u64,
    pub appearances: Vec<Appearance>,
}

/// Sample every source, detect slides and fold repeats across sources.
pub fn scan(
    ff: &Ffmpeg,
    sources: &[VideoSource],
    crop: Option<&Crop>,
    params: &DetectParams,
    total_secs: f64,
    cancel: &AtomicBool,
    progress: &mut ScanProgress<'_>,
) -> Result<(Vec<Detected>, u32)> {
    if sources.is_empty() {
        bail!("there is no video to look for slides in");
    }
    let mut found: Vec<Found> = Vec::new();
    let mut frames_seen = 0u32;
    let total = total_secs.max(1.0);
    let mut done_before = 0.0f64;
    for (si, src) in sources.iter().enumerate() {
        let mut frames: Vec<Frame> = Vec::new();
        let mut last_t = 0.0;
        let failed = ff.sample_gray(
            &src.file,
            params.interval,
            crop,
            SCAN_W,
            SCAN_H,
            cancel,
            |t, px| {
                frames.push(Frame {
                    time: t,
                    sig: Signature::from_gray(px),
                });
                last_t = t;
                progress((((done_before + t) / total) as f32).min(0.99));
            },
        )?;
        // stopping near the end is a damaged tail and fine; stopping well before the video's
        // length would pass a part of it off as the whole (and replace slides found before)
        if let Some(err) = failed {
            let length = ff.probe(&src.file).ok().and_then(|i| i.duration);
            if let Some(length) = length.filter(|&d| last_t + 2.0 * params.interval + 10.0 < d) {
                bail!(
                    "ffmpeg stopped reading the video at {} of {}: {err}",
                    crate::text::fmt_time(last_t),
                    crate::text::fmt_time(length)
                );
            }
        }
        done_before += last_t;
        frames_seen += frames.len() as u32;
        for mut f in detect::detect(&frames, params) {
            f.source = si;
            f.appearances = on_timeline(&f.appearances, src.offset);
            if !f.appearances.is_empty() {
                found.push(f);
            }
        }
    }
    // fold repeats across sources (Connect: one presenter sharing several times)
    let merged = detect::merge_sources(found, params);
    let mut out: Vec<Detected> = merged
        .into_iter()
        .map(|f| Detected {
            source: f.source,
            capture_time: f.capture_time,
            hash: f.sig.dhash(),
            appearances: f
                .appearances
                .iter()
                .map(|&(start, end)| Appearance { start, end })
                .collect(),
        })
        .collect();
    out.sort_by(|a, b| a.appearances[0].start.total_cmp(&b.appearances[0].start));
    progress(1.0);
    Ok((out, frames_seen))
}

/// Appearances in a source's own time moved onto the recording's timeline: shifted by the
/// source's offset, and cut at 0 (a Connect share can begin before the audio does).
fn on_timeline(apps: &[(f64, f64)], offset: f64) -> Vec<(f64, f64)> {
    apps.iter()
        .map(|&(a, b)| ((a + offset).max(0.0), b + offset))
        .filter(|&(a, b)| b > a)
        .collect()
}

/// Where a recording's video is: the file itself, or for an Adobe Connect archive its
/// screen-share streams (extracted to `scratch` when inside a ZIP). Returns the sources and
/// what kind they are ("video" | "connect-screenshare").
pub fn video_sources(source: &Path, scratch: &Path) -> Result<(Vec<VideoSource>, &'static str)> {
    use crate::adobe_connect;
    let is_zip = source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if (source.is_dir() && adobe_connect::is_connect_dir(source))
        || (is_zip && adobe_connect::is_connect_zip(source))
    {
        let shares = adobe_connect::screen_shares(source, scratch)?;
        if shares.is_empty() {
            bail!(
                "this Adobe Connect recording has no screen share (documents shared in a Share pod \
                 are not part of the downloaded archive)"
            );
        }
        let v = shares
            .into_iter()
            .map(|s| VideoSource {
                file: s.file,
                offset: s.offset,
            })
            .collect();
        return Ok((v, "connect-screenshare"));
    }
    if !source.is_file() {
        bail!("the video file is missing: {}", source.display());
    }
    Ok((
        vec![VideoSource {
            file: source.to_path_buf(),
            offset: 0.0,
        }],
        "video",
    ))
}

/// Largest width slide images are saved at.
pub const IMAGE_MAX_WIDTH: u32 = 1920;

/// Scan the sources and save one JPEG per distinct slide in `recording_dir/slides/`.
#[allow(clippy::too_many_arguments)]
pub fn extract(
    ff: &Ffmpeg,
    recording_id: &str,
    recording_dir: &Path,
    sources: &[VideoSource],
    crop: Option<&Crop>,
    params: &DetectParams,
    total_secs: f64,
    cancel: &AtomicBool,
    progress: &mut ScanProgress<'_>,
) -> Result<(Vec<Slide>, u32)> {
    let (found, frames) = scan(ff, sources, crop, params, total_secs, cancel, &mut |f| {
        progress(f * 0.9)
    })?;
    std::fs::create_dir_all(recording_dir.join("slides"))?;
    let now = crate::types::now_iso();
    let mut slides: Vec<Slide> = Vec::with_capacity(found.len());
    let cleanup = |slides: &[Slide]| {
        for s in slides {
            let _ = std::fs::remove_file(&s.image_path);
        }
    };
    for (i, d) in found.iter().enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            cleanup(&slides);
            bail!("cancelled");
        }
        let id = uuid::Uuid::new_v4().to_string();
        let path = image_path(recording_dir, &id);
        if let Err(e) = ff.grab(
            &sources[d.source].file,
            d.capture_time,
            crop,
            IMAGE_MAX_WIDTH,
            &path,
        ) {
            cleanup(&slides);
            return Err(e);
        }
        let (width, height) = std::fs::read(&path)
            .ok()
            .and_then(|b| jpeg_size(&b))
            .unwrap_or((0, 0));
        slides.push(Slide {
            id,
            recording_id: recording_id.to_string(),
            idx: i as u32,
            image_path: path.to_string_lossy().into_owned(),
            width,
            height,
            hash: format!("{:016x}", d.hash),
            origin: "detected".into(),
            hidden: false,
            appearances: d.appearances.clone(),
            created_at: now.clone(),
        });
        progress(0.9 + 0.1 * (i + 1) as f32 / found.len() as f32);
    }
    // cancelled during the last capture: the slides already saved stay as they were
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        cleanup(&slides);
        bail!("cancelled");
    }
    Ok((slides, frames))
}

/// Slide image file for a slide id inside a recording's folder.
pub fn image_path(recording_dir: &Path, slide_id: &str) -> PathBuf {
    recording_dir.join("slides").join(format!("{slide_id}.jpg"))
}

/// Width and height of a baseline or progressive JPEG.
pub fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    if bytes.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    while i + 9 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = bytes[i + 1];
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) || marker == 0xFF {
            i += if marker == 0xFF { 1 } else { 2 };
            continue;
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC)
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u32;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// Number of colour components of a JPEG (1 = gray, 3 = colour).
pub fn jpeg_components(bytes: &[u8]) -> u8 {
    let mut i = 2usize;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = bytes[i + 1];
        if marker == 0xFF || marker == 0xD8 || (0xD0..=0xD7).contains(&marker) {
            i += if marker == 0xFF { 1 } else { 2 };
            continue;
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            return bytes[i + 9];
        }
        i += 2 + len;
    }
    3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearances_before_the_audio_are_cut() {
        // a share that began 30 s before the audio
        assert_eq!(
            on_timeline(&[(0.0, 20.0), (25.0, 40.0), (50.0, 70.0)], -30.0),
            [(0.0, 10.0), (20.0, 40.0)]
        );
        assert_eq!(on_timeline(&[(0.0, 5.0)], 12.0), [(12.0, 17.0)]);
    }

    #[test]
    fn crop_is_kept_inside_the_frame() {
        let c = Crop {
            x: 0.9,
            y: -1.0,
            w: 0.5,
            h: 2.0,
        }
        .clamped();
        assert_eq!(c.x, 0.9);
        assert_eq!(c.y, 0.0);
        assert!((c.w - 0.1).abs() < 1e-9);
        assert_eq!(c.h, 1.0);
        assert!(Crop {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0
        }
        .is_full());
    }

    /// End to end with the ffmpeg on PATH: render a short "deck" (three slides, the first
    /// shown again at the end), find the slides, and check their images and times.
    #[test]
    fn extracts_slides_with_ffmpeg() {
        let Some(ff) = ffmpeg::locate(None) else {
            eprintln!("ffmpeg not found; skipping");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("deck.mp4");
        // slides: plain backgrounds with a box in different places (no fonts needed)
        let slide = |color: &str, x: u32, dur: u32, label: &str| {
            format!(
                "color=c={color}:s=640x360:r=10:d={dur},\
                 drawbox=x={x}:y=120:w=160:h=90:color=black:t=fill,\
                 drawbox=x=40:y=20:w={}:h=30:color=navy:t=fill[{label}]",
                200 + x / 2
            )
        };
        let graph = format!(
            "{};{};{};{};[a][b][c][d]concat=n=4:v=1:a=0,format=yuv420p[v]",
            slide("white", 40, 6, "a"),
            slide("white", 400, 7, "b"),
            slide("lightblue", 220, 5, "c"),
            slide("white", 40, 4, "d"),
        );
        let ok = ffmpeg::command(&ff.path)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-filter_complex",
                &graph,
            ])
            .args(["-map", "[v]", "-c:v", "mpeg4", "-q:v", "3"])
            .arg(&video)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "couldn't render the test video");
        let info = ff.probe(&video).unwrap();
        assert_eq!(info.video, Some((640, 360)));
        let (sources, kind) = video_sources(&video, &dir.path().join("x")).unwrap();
        assert_eq!(kind, "video");
        let cancel = AtomicBool::new(false);
        let (slides, frames) = extract(
            &ff,
            "r",
            dir.path(),
            &sources,
            None,
            &DetectParams::default(),
            22.0,
            &cancel,
            &mut |_| {},
        )
        .unwrap();
        assert!(frames >= 20, "{frames}");
        assert_eq!(slides.len(), 3, "{slides:#?}");
        assert_eq!(slides[0].appearances.len(), 2, "{slides:#?}");
        assert!(
            (slides[0].appearances[1].start - 18.0).abs() <= 1.0,
            "{slides:#?}"
        );
        assert!((slides[1].appearances[0].start - 6.0).abs() <= 1.0);
        assert!((slides[2].appearances[0].start - 13.0).abs() <= 1.0);
        for s in &slides {
            assert_eq!((s.width, s.height), (640, 360));
            assert!(Path::new(&s.image_path).is_file());
        }
    }

    #[test]
    fn reads_jpeg_dimensions() {
        // SOI, APP0 (len 16), SOF0 for 640x360 with 3 components
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        b.extend_from_slice(&[0u8; 14]);
        b.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0x68, 0x02, 0x80, 0x03]);
        b.extend_from_slice(&[0u8; 12]);
        assert_eq!(jpeg_size(&b), Some((640, 360)));
        assert_eq!(jpeg_components(&b), 3);
        assert_eq!(jpeg_size(b"not a jpeg"), None);
    }
}
