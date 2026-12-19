//! `wwta` — headless access to the What Was That About engine.
//!
//! wwta info
//! wwta decode <audio|video|flv|adobe-connect.zip|folder> <out.wav>
//! wwta convert <hf-model-dir> <out.bin> [--f16]
//! wwta transcribe <audio> --model <id> --model-file <path> [--language xx|auto] [--cpu] [--json] [--no-dtw]
//! wwta bench                 CPU benchmark score and the speed estimates for this computer
//! wwta install <model-id> --models-dir <dir> [--f16]
//! wwta speakers <audio> --speaker-model <onnx> (--segments <json> | --model <id> --model-file <path>)
//!      [--speakers N] [--thresholds 0.5,0.6] [--segments-out <json>]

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

/// `--model <id>`; the older `--kind whisper|shenava` still works and means the Persian models.
fn model_arg(args: &[String]) -> String {
    arg_value(args, "--model")
        .or_else(|| {
            arg_value(args, "--kind").and_then(|k| match k.as_str() {
                "whisper" => Some("taraneh-wlarge".to_string()),
                "shenava" => Some("shenava-koochik".to_string()),
                _ => None,
            })
        })
        .unwrap_or_else(|| usage())
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn usage() -> ! {
    eprintln!(
        "usage:\n  wwta info\n  wwta decode <input> <out.wav>\n  wwta convert <hf-model-dir> <out.bin> [--f16]\n  \
         wwta transcribe <audio> --model <id> --model-file <path> [--language xx|auto] [--cpu] [--json] [--no-dtw] [--no-digits]\n  \
         wwta bench\n  \
         wwta install <model-id> --models-dir <dir> [--f16]\n  \
         wwta speakers <audio> --speaker-model <onnx> (--segments <json> | --model <id> --model-file <path>) \
         [--speakers N] [--thresholds 0.5,0.6] [--segments-out <json>]"
    );
    std::process::exit(2)
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("info") => info(),
        Some("bench") => bench(),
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
        // Hidden: the stdio MCP server a local agent starts for the tool bridge (acp::relay).
        Some("tool-relay") => tool_relay(&args).await,
        #[cfg(feature = "asr")]
        Some("transcribe") => transcribe(&args).await,
        #[cfg(feature = "asr")]
        Some("speakers") => speakers(&args),
        _ => usage(),
    }
}

/// `wwta tool-relay <port>`, token in `WWTA_RELAY_TOKEN`: pipe stdin/stdout to the tool
/// bridge on 127.0.0.1:<port>.
async fn tool_relay(args: &[String]) -> Result<()> {
    let Some(port) = args.get(1).and_then(|p| p.parse::<u16>().ok()) else {
        usage()
    };
    let token = std::env::var(wwta_core::acp::relay::TOKEN_ENV).unwrap_or_default();
    tokio::task::spawn_blocking(move || wwta_core::acp::relay::run_relay(port, &token))
        .await?
        .context("tool relay")
}

/// How an agent started by `agent probe` reaches the tool bridge: this binary's
/// `tool-relay` subcommand (the app uses its own `--wwta-tool-relay` flag instead). Goes in
/// `AgentConfig::relay`.
#[allow(dead_code)] // used by the `agent probe` arm (chunk A1)
fn relay_command() -> Result<(PathBuf, Vec<String>)> {
    Ok((std::env::current_exe()?, vec!["tool-relay".into()]))
}

/// `agent probe … --tool-roundtrip`: one tool-using turn through the bridge and the real
/// relay process. Fails when the agent never calls the tool.
#[allow(dead_code)] // used by the `agent probe` arm (chunk A1)
async fn tool_roundtrip(client: &wwta_core::acp::AgentClient) -> Result<()> {
    let t = std::time::Instant::now();
    let probe = wwta_core::acp::turn::probe_tools(client).await?;
    println!(
        "tool roundtrip: ok · {} call(s) · answer {} the tool's word · {} permission request(s) refused · {} ms",
        probe.calls,
        if probe.echoed { "repeats" } else { "doesn't repeat" },
        probe.rejected_permissions,
        t.elapsed().as_millis()
    );
    Ok(())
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

fn bench() -> Result<()> {
    use wwta_core::hardware;
    let threads = {
        #[cfg(feature = "asr")]
        {
            wwta_core::asr::effective_threads(0) as usize
        }
        #[cfg(not(feature = "asr"))]
        {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
        }
    };
    println!(
        "cpu: {}",
        hardware::cpu_name().unwrap_or_else(|| "unknown".into())
    );
    for _ in 0..3 {
        let s = hardware::cpu_benchmark(threads, std::time::Duration::from_millis(400));
        println!(
            "score: {s:.1} GFLOP/s with {threads} threads (reference {})",
            hardware::REFERENCE_CPU_SCORE
        );
    }
    Ok(())
}

/// Transcribe 16 kHz samples with the model given by `--model` and `--model-file`.
#[cfg(feature = "asr")]
fn transcribe_samples(args: &[String], samples: &[f32]) -> Result<Vec<wwta_core::types::Segment>> {
    use wwta_core::asr::{self, TranscribeOptions};
    let model_file = PathBuf::from(arg_value(args, "--model-file").unwrap_or_else(|| usage()));
    let id = model_arg(args);
    let spec = models::spec(&id).with_context(|| format!("unknown model {id}"))?;
    let requested = arg_value(args, "--language").unwrap_or_else(|| spec.main_language().into());
    let opts = TranscribeOptions {
        use_gpu: !has(args, "--cpu"),
        language: spec.decode_language(&requested).to_string(),
        ..Default::default()
    };
    let mut engine = asr::load_engine(&spec, &model_file, &opts)?;
    let vad = asr::ensure_vad_model(&std::env::temp_dir().join("wwta-vad"))?;
    let cancel = Arc::new(AtomicBool::new(false));
    let max_region = if spec.kind.is_whisper() { 25.0 } else { 20.0 };
    asr::transcribe(
        engine.as_mut(),
        samples,
        &vad,
        max_region,
        &opts,
        &cancel,
        &mut |_, _| {},
    )
}

/// Speaker detection on a file: segments from `--segments` (JSON from `transcribe --json`)
/// or a fresh transcription, then one clustering per threshold (or the given count).
/// Prints JSON: timings and, per run, each segment's speaker and the turns.
#[cfg(feature = "asr")]
fn speakers(args: &[String]) -> Result<()> {
    use wwta_core::asr::speaker::SpeakerEmbedder;
    use wwta_core::speakers;
    let Some(audio) = args.get(1) else { usage() };
    let model = PathBuf::from(arg_value(args, "--speaker-model").unwrap_or_else(|| usage()));
    let cancel = AtomicBool::new(false);
    let samples = wwta_core::audio::decode_to_16k_mono(&PathBuf::from(audio), &cancel, &mut |_| {})
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let secs = wwta_core::audio::duration_secs(samples.len());
    let segs: Vec<wwta_core::types::Segment> = match arg_value(args, "--segments") {
        Some(p) => serde_json::from_slice(&std::fs::read(&p).with_context(|| p.clone())?)?,
        None => {
            let t = std::time::Instant::now();
            let segs = transcribe_samples(args, &samples)?;
            eprintln!(
                "transcribed {secs:.0}s in {:.1}s, {} segments",
                t.elapsed().as_secs_f32(),
                segs.len()
            );
            if let Some(out) = arg_value(args, "--segments-out") {
                std::fs::write(out, serde_json::to_vec_pretty(&segs)?)?;
            }
            segs
        }
    };
    let threads = arg_value(args, "--threads")
        .and_then(|t| t.parse().ok())
        .unwrap_or(wwta_core::asr::effective_threads(0));
    let t = std::time::Instant::now();
    let embedder = SpeakerEmbedder::load(&model, threads)?;
    let load_sec = t.elapsed().as_secs_f64();
    let vad = wwta_core::asr::ensure_vad_model(&std::env::temp_dir().join("wwta-vad"))?;
    let t = std::time::Instant::now();
    let regions = if has(args, "--no-pauses") {
        vec![]
    } else {
        wwta_core::asr::speaker::pause_regions(
            &samples,
            &vad,
            threads as usize,
            &Arc::new(AtomicBool::new(false)),
        )?
    };
    let vad_sec = t.elapsed().as_secs_f64();
    let windows = speakers::plan_windows(&segs, &regions, &[]);
    let t = std::time::Instant::now();
    let embedded = embedder.embed_windows(&samples, &windows, &cancel, &mut |_| {})?;
    let embed_sec = t.elapsed().as_secs_f64();
    let window_sec: f64 = windows.iter().map(|w| w.secs()).sum();
    eprintln!(
        "embedded {} windows ({window_sec:.0}s of audio, dim {}) in {embed_sec:.1}s: {:.0}x real time for the recording",
        embedded.len(),
        embedder.dim(),
        secs / embed_sec.max(1e-6)
    );
    let count: Option<usize> = arg_value(args, "--speakers").and_then(|n| n.parse().ok());
    let thresholds: Vec<f32> = arg_value(args, "--thresholds")
        .map(|t| t.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![speakers::Thresholds::default().cluster]);
    let mut runs = Vec::new();
    for th in &thresholds {
        let mut ws = embedded.clone();
        let t = std::time::Instant::now();
        speakers::label_windows(
            &mut ws,
            count,
            &speakers::Thresholds {
                cluster: *th,
                ..Default::default()
            },
        );
        let (labels, turns) = speakers::assign(&segs, &ws, &[]);
        let cluster_ms = t.elapsed().as_secs_f64() * 1000.0;
        let n = labels
            .iter()
            .flatten()
            .collect::<std::collections::HashSet<_>>()
            .len();
        eprintln!("threshold {th}: {n} speakers ({cluster_ms:.0} ms)");
        runs.push(serde_json::json!({
            "threshold": th,
            "speakers": n,
            "cluster_ms": cluster_ms,
            "segments": segs.iter().zip(&labels).map(|(s, l)| serde_json::json!({
                "id": s.id, "start": s.start, "end": s.end, "speaker": l,
            })).collect::<Vec<_>>(),
            "turns": turns.iter().map(|t| serde_json::json!({
                "start": t.start, "end": t.end, "speaker": t.speaker,
            })).collect::<Vec<_>>(),
            "centroids": speakers::speaker_centroids(&ws).into_iter().map(|(l, c, s)| serde_json::json!({
                "speaker": l, "secs": s, "vector": c,
            })).collect::<Vec<_>>(),
        }));
    }
    println!(
        "{}",
        serde_json::to_string(&serde_json::json!({
            "audio_sec": secs,
            "threads": threads,
            "load_sec": load_sec,
            "vad_sec": vad_sec,
            "embed_sec": embed_sec,
            "windows": embedded.len(),
            "window_sec": window_sec,
            "runs": runs,
        }))?
    );
    Ok(())
}

#[cfg(feature = "asr")]
async fn transcribe(args: &[String]) -> Result<()> {
    use wwta_core::asr::{self, TranscribeOptions};
    let Some(audio) = args.get(1) else { usage() };
    let model_file = PathBuf::from(arg_value(args, "--model-file").unwrap_or_else(|| usage()));
    let id = model_arg(args);
    let spec = models::spec(&id).with_context(|| format!("unknown model {id}"))?;
    let requested = arg_value(args, "--language").unwrap_or_else(|| spec.main_language().into());
    let opts = TranscribeOptions {
        use_gpu: !has(args, "--cpu"),
        precise_word_timings: !has(args, "--no-dtw"),
        persian_digits: !has(args, "--no-digits"),
        language: spec.decode_language(&requested).to_string(),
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
    let max_region = if spec.kind.is_whisper() { 25.0 } else { 20.0 };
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
        "transcribed in {el:.2}s ({:.1}x realtime), {} segments{}",
        secs as f32 / el.max(1e-3),
        segs.len(),
        engine
            .detected_language()
            .map(|l| format!(", detected language {l}"))
            .unwrap_or_default()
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
