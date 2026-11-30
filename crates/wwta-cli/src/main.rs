//! `wwta` — headless access to the What Was That About engine.
//!
//! wwta info
//! wwta decode <audio|video|flv|adobe-connect.zip|folder> <out.wav>
//! wwta convert <hf-model-dir> <out.bin> [--f16]
//! wwta transcribe <audio> --model-file <path> --kind whisper|shenava [--cpu] [--json] [--no-dtw]
//! wwta install <model-id> --models-dir <dir> [--f16]
//! wwta diarize <audio> --segmentation <onnx> --embedding <onnx> [--speakers N] [--threshold T] [--window S] [--step R] [--transcript segs.json --assigned out.json]
//!                [--dump-voices voices.json | --voices voices.json (link saved voices, no models)]

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use wwta_core::{ggml, models};

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1).cloned())
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn usage() -> ! {
    eprintln!(
        "usage:\n  wwta info\n  wwta decode <input> <out.wav>\n  wwta convert <hf-model-dir> <out.bin> [--f16]\n  \
         wwta transcribe <audio> --model-file <path> --kind whisper|shenava [--cpu] [--json] [--no-dtw] [--no-digits]\n  \
         wwta install <model-id> --models-dir <dir> [--f16]\n  \
         wwta diarize <audio> --segmentation <onnx> --embedding <onnx> [--speakers N] [--threshold T] [--window S] [--step R]"
    );
    std::process::exit(2)
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("info") => info(),
        Some("convert") => {
            let (Some(src), Some(out)) = (args.get(1), args.get(2)) else {
                usage()
            };
            let ty = if has(&args, "--f16") {
                ggml::OutType::F16
            } else {
                ggml::OutType::Q8_0
            };
            let sources = ggml::SourceFiles::from_dir(&PathBuf::from(src))?;
            let cancel = AtomicBool::new(false);
            let t = std::time::Instant::now();
            let mut last = 0u64;
            ggml::convert(&sources, &PathBuf::from(out), ty, &cancel, &mut |p| {
                let pct = p.done_bytes * 100 / p.total_bytes.max(1);
                if pct >= last + 10 {
                    last = pct;
                    eprintln!("converting… {pct}%");
                }
            })?;
            eprintln!("done in {:.1}s", t.elapsed().as_secs_f32());
            Ok(())
        }
        Some("decode") => {
            let (Some(input), Some(out)) = (args.get(1), args.get(2)) else {
                usage()
            };
            let cancel = AtomicBool::new(false);
            let pcm =
                wwta_core::audio::decode_to_16k_mono(&PathBuf::from(input), &cancel, &mut |_| {})
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
            wwta_core::audio::write_wav_16k(&PathBuf::from(out), &pcm)?;
            eprintln!(
                "wrote {:.1}s of 16 kHz mono audio",
                wwta_core::audio::duration_secs(pcm.len())
            );
            Ok(())
        }
        Some("install") => {
            let Some(id) = args.get(1) else { usage() };
            let dir =
                PathBuf::from(arg_value(&args, "--models-dir").unwrap_or_else(|| "models".into()));
            let spec = models::spec(id).context("unknown model id")?;
            let ty = if has(&args, "--f16") {
                ggml::OutType::F16
            } else {
                ggml::OutType::Q8_0
            };
            let cancel = AtomicBool::new(false);
            models::install(&dir, &spec, ty, false, &cancel, &mut |p| {
                eprintln!(
                    "{:?} {:?} {}/{} {}",
                    p.stage,
                    p.file,
                    p.done_bytes,
                    p.total_bytes,
                    p.message.unwrap_or_default()
                );
            })
            .await?;
            println!("{}", models::model_file(&dir, id).unwrap().display());
            Ok(())
        }
        #[cfg(feature = "asr")]
        Some("transcribe") => transcribe(&args).await,
        #[cfg(feature = "asr")]
        Some("diarize") => diarize(&args),
        _ => usage(),
    }
}

fn info() -> Result<()> {
    println!("what-was-that-about {}", env!("CARGO_PKG_VERSION"));
    #[cfg(feature = "asr")]
    {
        use wwta_core::asr::whisper;
        println!("gpu backend: {}", whisper::GPU_BACKEND);
        println!("gpu runtime available: {}", whisper::runtime_available());
        for d in whisper::gpu_devices() {
            println!("gpu device: {} ({:?} bytes)", d.name, d.memory_bytes);
        }
    }
    Ok(())
}

#[cfg(feature = "asr")]
async fn transcribe(args: &[String]) -> Result<()> {
    use wwta_core::asr::{self, TranscribeOptions};
    let Some(audio) = args.get(1) else { usage() };
    let model_file = PathBuf::from(arg_value(args, "--model-file").unwrap_or_else(|| usage()));
    let kind = arg_value(args, "--kind").unwrap_or_else(|| usage());
    let spec = models::catalog()
        .into_iter()
        .find(|m| match kind.as_str() {
            "whisper" => m.kind == models::ModelKind::WhisperHf,
            "shenava" => m.kind == models::ModelKind::SherpaNemoCtc,
            _ => false,
        })
        .unwrap_or_else(|| usage());
    let opts = TranscribeOptions {
        use_gpu: !has(args, "--cpu"),
        precise_word_timings: !has(args, "--no-dtw"),
        persian_digits: !has(args, "--no-digits"),
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let t = std::time::Instant::now();
    let samples = wwta_core::audio::decode_to_16k_mono(&PathBuf::from(audio), &cancel, &mut |_| {})
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let secs = wwta_core::audio::duration_secs(samples.len());
    eprintln!(
        "decoded {secs:.1}s of audio in {:.2}s",
        t.elapsed().as_secs_f32()
    );
    let t = std::time::Instant::now();
    let mut engine = asr::load_engine(&spec, &model_file, &opts)?;
    eprintln!(
        "loaded {} on {} in {:.2}s",
        spec.name,
        engine.device(),
        t.elapsed().as_secs_f32()
    );
    let vad = asr::ensure_vad_model(&std::env::temp_dir().join("wwta-vad"))?;
    let t = std::time::Instant::now();
    let max_region = if kind == "whisper" { 25.0 } else { 20.0 };
    let segs = asr::transcribe(
        engine.as_mut(),
        &samples,
        &vad,
        max_region,
        &opts,
        &cancel,
        &mut |p, new| {
            for s in &new {
                eprintln!(
                    "  [{:.0}%] {:.2}-{:.2} {}",
                    p * 100.0,
                    s.start,
                    s.end,
                    s.text
                );
            }
        },
    )?;
    let el = t.elapsed().as_secs_f32();
    eprintln!(
        "transcribed in {el:.2}s ({:.1}x realtime), {} segments",
        secs as f32 / el.max(1e-3),
        segs.len()
    );
    if has(args, "--json") {
        println!("{}", serde_json::to_string_pretty(&segs)?);
    } else {
        for s in &segs {
            println!(
                "[{} - {}] {}",
                wwta_core::text::fmt_time(s.start),
                wwta_core::text::fmt_time(s.end),
                s.text
            );
        }
    }
    if segs.is_empty() {
        bail!("no speech recognized");
    }
    Ok(())
}

/// Prints who speaks when as JSON lines `{"start", "end", "speaker"}` (speakers from 1).
#[cfg(feature = "asr")]
fn diarize(args: &[String]) -> Result<()> {
    use wwta_core::asr::diarize::{DiarizeOptions, Diarizer};
    let Some(audio) = args.get(1) else { usage() };
    let seg = PathBuf::from(arg_value(args, "--segmentation").unwrap_or_else(|| usage()));
    let emb = PathBuf::from(arg_value(args, "--embedding").unwrap_or_else(|| usage()));
    let parse = |flag: &str| arg_value(args, flag).map(|v| v.parse::<f32>()).transpose();
    let mut opts = DiarizeOptions {
        num_speakers: arg_value(args, "--speakers")
            .map(|v| v.parse())
            .transpose()?,
        ..Default::default()
    };
    if let Some(t) = parse("--threshold")? {
        opts.threshold = t;
    }
    if let Some(t) = parse("--window-threshold")? {
        opts.window_threshold = t;
    }
    if let Some(w) = parse("--window")? {
        opts.window_secs = w;
    }
    if let Some(r) = parse("--step")? {
        opts.step_ratio = r;
    }
    if let Some(n) = arg_value(args, "--threads") {
        opts.threads = n.parse()?;
    }
    let cancel = AtomicBool::new(false);
    let samples = wwta_core::audio::decode_to_16k_mono(&PathBuf::from(audio), &cancel, &mut |_| {})
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let secs = wwta_core::audio::duration_secs(samples.len());
    let t = std::time::Instant::now();
    let raw = if let Some(saved) = arg_value(args, "--voices") {
        // re-link the voices of an earlier run (tuning the linking without the models)
        let voices: Vec<wwta_core::speakers::WindowVoice> =
            serde_json::from_slice(&std::fs::read(saved)?)?;
        wwta_core::speakers::link_windows(&voices, opts.num_speakers, opts.threshold)
    } else {
        let mut d = Diarizer::load(&seg, &emb, &opts)?;
        eprintln!("loaded in {:.2}s", t.elapsed().as_secs_f32());
        let t = std::time::Instant::now();
        let mut progress = |p: f32| eprintln!("  {:.0}%", p * 100.0);
        if let Some(dump) = arg_value(args, "--dump-voices") {
            let voices = d.window_voices(&samples, &opts, &cancel, &mut progress)?;
            std::fs::write(dump, serde_json::to_vec(&voices)?)?;
            eprintln!("voices in {:.2}s", t.elapsed().as_secs_f32());
            wwta_core::speakers::link_windows(&voices, opts.num_speakers, opts.threshold)
        } else {
            d.run(&samples, &opts, &cancel, &mut progress)?
        }
    };
    let el = t.elapsed().as_secs_f64();
    let turns = wwta_core::speakers::normalize_turns(&raw);
    let n = turns.iter().map(|t| t.speaker).max().unwrap_or(0);
    eprintln!(
        "diarized {secs:.1}s in {el:.2}s ({:.1}x realtime), {n} speakers, {} turns",
        secs / el.max(1e-3),
        turns.len()
    );
    for t in &turns {
        println!("{}", serde_json::to_string(t)?);
    }
    // segments from `wwta transcribe --json`, given their speakers (split where needed)
    if let (Some(input), Some(output)) = (
        arg_value(args, "--transcript"),
        arg_value(args, "--assigned"),
    ) {
        let segs: Vec<wwta_core::types::Segment> = serde_json::from_slice(&std::fs::read(input)?)?;
        let n = segs.len();
        let (segs, _) = wwta_core::speakers::assign(segs, &turns, true);
        eprintln!(
            "{n} segments, {} after splitting at speaker changes",
            segs.len()
        );
        std::fs::write(output, serde_json::to_vec_pretty(&segs)?)?;
    }
    Ok(())
}
