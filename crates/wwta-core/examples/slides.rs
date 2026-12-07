//! Find the slides in a video with the ffmpeg on PATH and save them to a folder.
//!
//! cargo run -p wwta-core --example slides -- <video|connect.zip|folder> <out-dir> [--crop x,y,w,h]

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use anyhow::{bail, Context, Result};
use wwta_core::slides::{self, detect::DetectParams, Crop};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(input), Some(out)) = (args.first(), args.get(1)) else {
        bail!("usage: slides <video> <out-dir> [--crop x,y,w,h]");
    };
    let crop = args
        .iter()
        .position(|a| a == "--crop")
        .and_then(|i| args.get(i + 1))
        .map(|v| -> Result<Crop> {
            let n: Vec<f64> = v.split(',').map(|x| x.parse()).collect::<Result<_, _>>()?;
            let [x, y, w, h] = n[..] else {
                bail!("--crop takes x,y,w,h")
            };
            Ok(Crop { x, y, w, h })
        })
        .transpose()?;
    let ff = slides::ffmpeg::locate(None).context("ffmpeg not found")?;
    eprintln!("using {} ({})", ff.path.display(), ff.version);
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out)?;
    let (sources, kind) = slides::video_sources(&PathBuf::from(input), &out.join("streams"))?;
    let duration: f64 = sources
        .iter()
        .filter_map(|s| ff.probe(&s.file).ok()?.duration.map(|d| d + s.offset))
        .fold(0.0, f64::max);
    eprintln!("{kind}: {} source(s), {duration:.0}s", sources.len());
    let t = std::time::Instant::now();
    let cancel = AtomicBool::new(false);
    let mut last = 0;
    let (found, frames) = slides::extract(
        &ff,
        "cli",
        &out,
        &sources,
        crop.as_ref(),
        &DetectParams::default(),
        duration,
        &cancel,
        &mut |f| {
            let pct = (f * 100.0) as u32;
            if pct >= last + 10 {
                last = pct;
                eprintln!("{pct}%");
            }
        },
    )?;
    eprintln!("{frames} frames in {:.1}s", t.elapsed().as_secs_f32());
    for s in &found {
        let times: Vec<String> = s
            .appearances
            .iter()
            .map(|a| format!("{:.0}-{:.0}", a.start, a.end))
            .collect();
        println!(
            "slide {:>2}  [{}]  {}",
            s.idx + 1,
            times.join(", "),
            s.image_path
        );
    }
    Ok(())
}
