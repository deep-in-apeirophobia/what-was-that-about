//! Running an ffmpeg executable the user already has (or picked by hand) as a subprocess.
//! ffmpeg is not bundled: it is found on PATH, in common install folders, or at a path set
//! in Settings.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::Crop;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Ffmpeg {
    pub path: PathBuf,
    /// First line of `ffmpeg -version`, e.g. "ffmpeg version 7.1".
    pub version: String,
}

#[cfg(windows)]
const EXE: &str = "ffmpeg.exe";
#[cfg(not(windows))]
const EXE: &str = "ffmpeg";

/// Places ffmpeg is commonly installed that a GUI app's PATH may not include
/// (macOS apps don't see the shell's PATH; winget/scoop/choco shims on Windows).
fn common_locations() -> Vec<PathBuf> {
    let mut v = Vec::new();
    #[cfg(target_os = "macos")]
    {
        v.push(PathBuf::from("/opt/homebrew/bin/ffmpeg"));
        v.push(PathBuf::from("/usr/local/bin/ffmpeg"));
        v.push(PathBuf::from("/opt/local/bin/ffmpeg"));
    }
    #[cfg(target_os = "linux")]
    {
        v.push(PathBuf::from("/usr/bin/ffmpeg"));
        v.push(PathBuf::from("/usr/local/bin/ffmpeg"));
        v.push(PathBuf::from("/snap/bin/ffmpeg"));
        v.push(PathBuf::from("/var/lib/flatpak/exports/bin/ffmpeg"));
        if let Some(home) = std::env::var_os("HOME") {
            v.push(PathBuf::from(home).join(".nix-profile/bin/ffmpeg"));
        }
        v.push(PathBuf::from("/run/current-system/sw/bin/ffmpeg"));
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            v.push(PathBuf::from(&local).join("Microsoft\\WinGet\\Links\\ffmpeg.exe"));
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            v.push(PathBuf::from(home).join("scoop\\shims\\ffmpeg.exe"));
        }
        if let Some(pd) = std::env::var_os("ProgramData") {
            v.push(PathBuf::from(pd).join("chocolatey\\bin\\ffmpeg.exe"));
        }
        v.push(PathBuf::from("C:\\ffmpeg\\bin\\ffmpeg.exe"));
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            v.push(PathBuf::from(pf).join("ffmpeg\\bin\\ffmpeg.exe"));
        }
    }
    v
}

fn on_path() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).map(|d| d.join(EXE)).collect())
        .unwrap_or_default()
}

/// A `Command` that never opens a console window and never waits for stdin.
pub fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Run `<path> -version` and return its first line if it is ffmpeg.
pub fn check(path: &Path) -> Option<Ffmpeg> {
    if !path.is_file() {
        return None;
    }
    let out = command(path)
        .arg("-hide_banner")
        .arg("-version")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next()?.trim();
    if !out.status.success() || !first.starts_with("ffmpeg version") {
        return None;
    }
    let version = first
        .split(" Copyright")
        .next()
        .unwrap_or(first)
        .to_string();
    Some(Ffmpeg {
        path: path.to_path_buf(),
        version,
    })
}

/// Find a working ffmpeg: the path from Settings first, then PATH, then common folders.
pub fn locate(custom: Option<&Path>) -> Option<Ffmpeg> {
    if let Some(p) = custom.filter(|p| !p.as_os_str().is_empty()) {
        return check(p);
    }
    let mut seen = std::collections::HashSet::new();
    on_path()
        .into_iter()
        .chain(common_locations())
        .filter(|p| seen.insert(p.clone()))
        .find_map(|p| check(&p))
}

/// What ffmpeg reports about an input's first video stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaInfo {
    pub duration: Option<f64>,
    pub video: Option<(u32, u32)>,
    pub video_codec: Option<String>,
}

fn parse_hms(s: &str) -> Option<f64> {
    let mut parts = s.trim().split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let sec: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

/// Parse the stream summary ffmpeg prints for `-i <input>`.
pub fn parse_media_info(stderr: &str) -> MediaInfo {
    let mut info = MediaInfo::default();
    for line in stderr.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("Duration:") {
            info.duration = rest.split(',').next().and_then(parse_hms);
        } else if l.starts_with("Stream #") && info.video.is_none() {
            let Some(idx) = l.find(": Video: ") else {
                continue;
            };
            let desc = &l[idx + ": Video: ".len()..];
            // cover art in audio files is a still "video" stream; not what we want
            if l.contains("(attached pic)") {
                continue;
            }
            info.video_codec = desc.split([' ', ',']).next().map(|s| s.to_string());
            info.video = desc
                .split([',', ' '])
                .filter_map(|tok| {
                    let (w, h) = tok.split_once('x')?;
                    Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
                })
                .find(|(w, h)| *w >= 16 && *h >= 16);
        }
    }
    info
}

fn crop_filter(crop: Option<&Crop>) -> Option<String> {
    let c = crop?.clamped();
    if c.is_full() {
        return None;
    }
    Some(format!(
        "crop=w=iw*{:.4}:h=ih*{:.4}:x=iw*{:.4}:y=ih*{:.4}",
        c.w, c.h, c.x, c.y
    ))
}

/// Keep the last lines of a child's stderr for error messages. They arrive once it is closed.
fn drain_stderr(child: &mut Child) -> Receiver<String> {
    let err = child.stderr.take();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut tail: Vec<String> = Vec::new();
        if let Some(e) = err {
            for line in BufReader::new(e).lines().map_while(Result::ok) {
                tail.push(line);
                if tail.len() > 12 {
                    tail.remove(0);
                }
            }
        }
        let _ = tx.send(tail.join("\n"));
    });
    rx
}

/// How often a slide scan looks for a cancel.
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// A process that is ended when this goes out of scope, however that happens.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Ffmpeg {
    pub fn probe(&self, input: &Path) -> Result<MediaInfo> {
        let out = command(&self.path)
            .args(["-hide_banner", "-nostdin", "-i"])
            .arg(input)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .context("running ffmpeg")?;
        // `ffmpeg -i x` without an output always exits with an error; the summary is what counts
        let text = String::from_utf8_lossy(&out.stderr);
        let info = parse_media_info(&text);
        if info.duration.is_none() && info.video.is_none() {
            let last = text.lines().last().unwrap_or("").trim().to_string();
            bail!("ffmpeg couldn't read {}: {last}", input.display());
        }
        Ok(info)
    }

    /// Decode the first video stream and hand every sampled frame (scaled to `w`×`h`
    /// grayscale) to `on_frame` with its time in seconds from the start of the input.
    #[allow(clippy::too_many_arguments)]
    pub fn sample_gray(
        &self,
        input: &Path,
        every: f64,
        crop: Option<&Crop>,
        w: usize,
        h: usize,
        cancel: &AtomicBool,
        mut on_frame: impl FnMut(f64, &[u8]),
    ) -> Result<Option<String>> {
        let mut vf = Vec::new();
        if let Some(c) = crop_filter(crop) {
            vf.push(c);
        }
        vf.push(format!("fps=1/{every}"));
        vf.push(format!("scale={w}:{h}:flags=area"));
        vf.push("format=gray".into());
        let mut child = command(&self.path)
            .args(["-hide_banner", "-nostdin", "-loglevel", "error"])
            // decode only what we need, as fast as possible
            .args(["-skip_frame", "noref", "-threads", "0"])
            .arg("-i")
            .arg(input)
            // 0:V: video streams that aren't attached pictures (an MP4's cover art)
            .args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf", &vf.join(",")])
            .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("starting ffmpeg")?;
        let errors = drain_stderr(&mut child);
        let mut child = Running(child);
        let mut out = child
            .0
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no ffmpeg output"))?;
        // Another thread reads, because a frame can take long and the wait for it couldn't be
        // cancelled. It isn't joined: when `path` is a launcher (Windows package managers
        // install those), ending it leaves ffmpeg itself running, with the pipe open. The
        // thread then stops at the next frame, which closes the pipe and ends ffmpeg.
        let (tx, frames) = sync_channel::<std::io::Result<Vec<u8>>>(4);
        std::thread::spawn(move || loop {
            let mut buf = vec![0u8; w * h];
            let frame = match out.read_exact(&mut buf) {
                Ok(()) => Ok(buf),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return,
                Err(e) => Err(e),
            };
            let failed = frame.is_err();
            if tx.send(frame).is_err() || failed {
                return;
            }
        });
        let check = || -> Result<()> {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            Ok(())
        };
        let mut n = 0u64;
        loop {
            check()?;
            match frames.recv_timeout(CANCEL_POLL) {
                Ok(frame) => {
                    on_frame(n as f64 * every, &frame?);
                    n += 1;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let status = loop {
            check()?;
            if let Some(status) = child.0.try_wait()? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        // a program that outlives a launcher can keep it open
        let tail = errors
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or_default();
        if !status.success() && n == 0 {
            bail!("ffmpeg failed: {}", tail.trim());
        }
        // ffmpeg gave up after some frames (often the damaged end of an interrupted recording):
        // the caller decides whether that's the end of the video
        Ok((!status.success()).then(|| tail.trim().to_string()))
    }

    /// Save the frame at `time` (seconds) as a JPEG at most `max_width` wide.
    pub fn grab(
        &self,
        input: &Path,
        time: f64,
        crop: Option<&Crop>,
        max_width: u32,
        out: &Path,
    ) -> Result<()> {
        let mut vf = Vec::new();
        if let Some(c) = crop_filter(crop) {
            vf.push(c);
        }
        vf.push(format!(
            "scale='trunc(min(iw,{max_width})/2)*2':'trunc(ow/a/2)*2':flags=lanczos"
        ));
        vf.push("format=yuvj420p".into());
        let tmp = out.with_extension("tmp.jpg");
        let output = command(&self.path)
            .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
            .args(["-ss", &format!("{:.3}", time.max(0.0))])
            .arg("-i")
            .arg(input)
            .args(["-map", "0:V:0", "-frames:v", "1", "-vf", &vf.join(",")])
            .args(["-q:v", "2", "-f", "image2", "-c:v", "mjpeg"])
            .arg(&tmp)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .context("running ffmpeg")?;
        if !output.status.success() || !tmp.is_file() {
            let _ = std::fs::remove_file(&tmp);
            bail!(
                "ffmpeg couldn't capture a frame at {time:.1}s: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        std::fs::rename(&tmp, out)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ffmpeg that runs `script` instead.
    #[cfg(unix)]
    fn fake(dir: &Path, script: &str) -> Ffmpeg {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("ffmpeg");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        // another test starting a program can briefly keep the new file busy
        while let Err(e) = Command::new("/bin/sh").arg("-n").arg(&path).status() {
            assert_eq!(e.kind(), std::io::ErrorKind::ExecutableFileBusy);
        }
        Ffmpeg {
            path,
            version: String::new(),
        }
    }

    #[cfg(unix)]
    fn sample(
        ff: &Ffmpeg,
        cancel: &AtomicBool,
        on_frame: impl Fn(f64, &[u8]),
    ) -> Result<Option<String>> {
        loop {
            let r = ff.sample_gray(Path::new("x"), 1.0, None, 4, 4, cancel, &on_frame);
            match r {
                Err(e) if format!("{e:#}").contains("busy") => continue,
                r => return r,
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn cancel_ends_a_scan_whatever_ffmpeg_is_doing() {
        let silent = "exec sleep 20";
        let launcher = "sleep 20\nexit 0";
        let closed_its_output = "exec >&-\nexec sleep 20";
        for script in [silent, launcher, closed_its_output] {
            let dir = tempfile::tempdir().unwrap();
            let ff = fake(dir.path(), script);
            let cancel = AtomicBool::new(false);
            let started = std::time::Instant::now();
            let err = std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(Duration::from_millis(200));
                    cancel.store(true, Ordering::Relaxed);
                });
                sample(&ff, &cancel, |_, _| {}).unwrap_err()
            });
            assert_eq!(err.to_string(), "cancelled", "{script}");
            assert!(started.elapsed() < Duration::from_secs(5), "{script}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_left_behind_does_not_hold_the_scan() {
        let dir = tempfile::tempdir().unwrap();
        let ff = fake(dir.path(), "sleep 20 >/dev/null &\nexit 0");
        let started = std::time::Instant::now();
        sample(&ff, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn frames_arrive_in_order_and_a_failure_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let script = "printf aaaaaaaaaaaaaaaabbbbbbbbbbbbbbbbcc\necho damaged >&2\nexit 1";
        let ff = fake(dir.path(), script);
        let seen = std::sync::Mutex::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let failed = sample(&ff, &cancel, |t, f| seen.lock().unwrap().push((t, f[0]))).unwrap();
        assert_eq!(failed.as_deref(), Some("damaged"));
        assert_eq!(*seen.lock().unwrap(), [(0.0, b'a'), (1.0, b'b')]);
    }

    #[test]
    fn parses_stream_summary() {
        let s = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'a.mp4':\n  Duration: 00:02:30.04, start: 0.000000, bitrate: 134 kb/s\n  \
                 Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(progressive), 1280x720 [SAR 1:1 DAR 16:9], 101 kb/s, 30 fps\n  \
                 Stream #0:1[0x2](und): Audio: aac (LC), 16000 Hz, mono\n";
        let i = parse_media_info(s);
        assert_eq!(i.video, Some((1280, 720)));
        assert_eq!(i.video_codec.as_deref(), Some("h264"));
        assert!((i.duration.unwrap() - 150.04).abs() < 1e-6);
    }

    #[test]
    fn audio_with_cover_art_has_no_video() {
        let s = "  Duration: 00:00:10.00, start: 0.0\n  Stream #0:0: Audio: mp3, 44100 Hz\n  \
                 Stream #0:1: Video: mjpeg (Baseline), yuvj420p, 600x600 [SAR 1:1 DAR 1:1], 90k tbr (attached pic)\n";
        assert_eq!(parse_media_info(s).video, None);
    }

    #[test]
    fn crop_expression() {
        assert_eq!(crop_filter(None), None);
        assert_eq!(
            crop_filter(Some(&Crop {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0
            })),
            None
        );
        assert_eq!(
            crop_filter(Some(&Crop {
                x: 0.1,
                y: 0.2,
                w: 0.5,
                h: 0.5
            }))
            .unwrap(),
            "crop=w=iw*0.5000:h=ih*0.5000:x=iw*0.1000:y=ih*0.2000"
        );
    }
}
