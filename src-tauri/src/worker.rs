//! Background transcription queue. One job runs at a time (ASR and speaker detection
//! saturate the CPU/GPU); the loaded engine is cached between jobs so large models load once.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, TryLockError};

use anyhow::{anyhow, bail, Result};
use tauri::{AppHandle, Emitter, Manager};
use wwta_core::asr::diarize::{DiarizeOptions, Diarizer};
use wwta_core::asr::{self, Engine, TranscribeOptions};
use wwta_core::audio::{self, DecodeError};
use wwta_core::models::{self, ModelSpec};
use wwta_core::types::{
    EngineKind, RecordingStatus, Segment, Settings, SpeakerProgress, SpeakerStage,
    TranscriptionProgress, TranscriptionStage,
};

use crate::events;
use crate::state::AppState;

pub enum JobKind {
    Transcribe {
        model_id: String,
    },
    /// Speaker detection on an already transcribed recording.
    Speakers {
        num_speakers: Option<u32>,
    },
}

pub struct Job {
    pub recording_id: String,
    pub kind: JobKind,
}

/// Queue key of a recording's speaker detection (transcriptions use the recording id).
pub fn speakers_key(id: &str) -> String {
    format!("speakers:{id}")
}

impl Job {
    fn key(&self) -> String {
        match self.kind {
            JobKind::Transcribe { .. } => self.recording_id.clone(),
            JobKind::Speakers { .. } => speakers_key(&self.recording_id),
        }
    }
}

pub struct Worker {
    tx: Mutex<Sender<Job>>,
    pub queue: Mutex<VecDeque<String>>,
    pub current: Mutex<Option<(String, Arc<AtomicBool>)>>,
}

impl Worker {
    pub fn new() -> (Self, Receiver<Job>) {
        let (tx, rx) = channel();
        (
            Self {
                tx: Mutex::new(tx),
                queue: Mutex::new(VecDeque::new()),
                current: Mutex::new(None),
            },
            rx,
        )
    }

    pub fn enqueue(&self, job: Job) -> Result<()> {
        let mut q = self.queue.lock().unwrap();
        let key = job.key();
        if q.contains(&key) {
            return Ok(());
        }
        q.push_back(key);
        self.tx
            .lock()
            .unwrap()
            .send(job)
            .map_err(|_| anyhow!("transcription worker stopped"))
    }

    /// Returns true if the job was queued or running and is now being cancelled. `id` is a
    /// recording id (transcription) or a [`speakers_key`].
    pub fn cancel(&self, id: &str) -> bool {
        let mut q = self.queue.lock().unwrap();
        if let Some(pos) = q.iter().position(|x| x == id) {
            q.remove(pos);
            return true;
        }
        drop(q);
        if let Some((cur, flag)) = self.current.lock().unwrap().as_ref() {
            if cur == id {
                flag.store(true, Ordering::Relaxed);
                return true;
            }
        }
        false
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.queue.lock().unwrap().iter().any(|x| x == id)
            || self
                .current
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|(c, _)| c == id)
    }
}

pub fn progress(
    app: &AppHandle,
    id: &str,
    stage: TranscriptionStage,
    p: f32,
    message: Option<String>,
    new_segments: Vec<Segment>,
) {
    let _ = app.emit(
        events::TRANSCRIPTION_PROGRESS,
        TranscriptionProgress {
            recording_id: id.into(),
            stage,
            progress: p,
            message,
            new_segments,
        },
    );
}

pub enum Prepared {
    Samples(Vec<f32>),
    NeedsDecode,
}

/// Make sure the 16 kHz PCM cache, waveform peaks and duration exist for a recording.
pub fn prepare_audio(app: &AppHandle, id: &str, cancel: &AtomicBool) -> Result<Prepared> {
    let state = app.state::<AppState>();
    let pcm = state.paths.pcm_path(id);
    if pcm.is_file() {
        return Ok(Prepared::Samples(audio::read_wav_16k(&pcm)?));
    }
    let rec = state.db.lock().unwrap().recording(id)?;
    progress(app, id, TranscriptionStage::Decoding, 0.0, None, vec![]);
    let app2 = app.clone();
    let id2 = id.to_string();
    // Containers (Adobe Connect archives, FLV) play from the decoded cache, so audio_path
    // points at the not-yet-written PCM file; decode from the original instead.
    let input =
        if Path::new(&rec.audio_path) == pcm.as_path() || !Path::new(&rec.audio_path).exists() {
            rec.source_path.clone()
        } else {
            rec.audio_path.clone()
        };
    let decoded = audio::decode_to_16k_mono(Path::new(&input), cancel, &mut |p| {
        progress(&app2, &id2, TranscriptionStage::Decoding, p, None, vec![]);
    });
    let samples = match decoded {
        Ok(s) => s,
        Err(DecodeError::Unsupported(msg)) => {
            log::info!("native decoder can't read {}: {msg}", rec.audio_path);
            let db = state.db.lock().unwrap();
            db.set_status(id, RecordingStatus::NeedsDecode, None)?;
            events::recording_updated(app, &db, id);
            return Ok(Prepared::NeedsDecode);
        }
        Err(DecodeError::Cancelled) => return Err(anyhow!("cancelled")),
        Err(DecodeError::Other(e)) => return Err(e),
    };
    store_pcm(app, id, &samples)?;
    Ok(Prepared::Samples(samples))
}

pub fn store_pcm(app: &AppHandle, id: &str, samples: &[f32]) -> Result<()> {
    let state = app.state::<AppState>();
    std::fs::create_dir_all(state.paths.recording_dir(id))?;
    audio::write_wav_16k(&state.paths.pcm_path(id), samples)?;
    audio::write_peaks(
        &state.paths.peaks_path(id),
        &audio::peaks(samples, audio::PEAKS_PER_SECOND),
    )?;
    let db = state.db.lock().unwrap();
    db.set_duration(id, audio::duration_secs(samples.len()))?;
    events::recording_updated(app, &db, id);
    Ok(())
}

/// A speech engine kept loaded between jobs (large models take seconds to load).
pub struct LoadedEngine {
    /// Model and the options it was loaded with; a different key means reload.
    key: String,
    model_id: &'static str,
    kind: EngineKind,
    engine: Box<dyn Engine>,
}

pub type CachedEngine = Option<LoadedEngine>;

fn transcribe_options(settings: &Settings) -> TranscribeOptions {
    TranscribeOptions {
        threads: settings.threads as i32,
        use_gpu: settings.use_gpu,
        persian_digits: settings.persian_digits,
        precise_word_timings: settings.precise_word_timings,
        language: "fa".into(),
    }
}

fn engine_key(spec: &ModelSpec, file: &Path, opts: &TranscribeOptions) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        spec.id,
        file.display(),
        opts.use_gpu,
        opts.precise_word_timings,
        opts.threads
    )
}

fn load(spec: &ModelSpec, file: &Path, opts: &TranscribeOptions) -> Result<LoadedEngine> {
    let engine = asr::load_engine(spec, file, opts)?;
    log::info!("loaded {} on {}", spec.name, engine.device());
    Ok(LoadedEngine {
        key: engine_key(spec, file, opts),
        model_id: spec.id,
        kind: spec.engine,
        engine,
    })
}

/// Longest speech region handed to the engine at once.
fn max_region_secs(kind: EngineKind) -> f32 {
    if kind == EngineKind::Whisper {
        25.0
    } else {
        20.0
    }
}

/// Transcribe a voice message (16 kHz mono) with an installed speech model and return the
/// text with the model id. Reuses the worker's loaded engine while it's idle; during a
/// recording's transcription it loads a separate one for the clip (Shenava when installed,
/// since it's small, CPU-only and quick to load).
pub fn transcribe_clip(
    app: &AppHandle,
    samples: &[f32],
    cancel: &Arc<AtomicBool>,
) -> Result<(String, &'static str)> {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let opts = transcribe_options(&settings);
    let installed: Vec<(ModelSpec, std::path::PathBuf)> = models::catalog()
        .into_iter()
        .filter(|m| m.is_speech())
        .filter_map(|m| models::model_file(&state.paths.models, m.id).map(|f| (m, f)))
        .collect();
    let pick = |prefer_light: bool| -> Option<&(ModelSpec, std::path::PathBuf)> {
        let light = installed
            .iter()
            .find(|(m, _)| prefer_light && m.engine == EngineKind::Shenava);
        light
            .or_else(|| {
                installed
                    .iter()
                    .find(|(m, _)| m.id == settings.default_model_id)
            })
            .or(installed.first())
    };
    let run = |loaded: &mut LoadedEngine| -> Result<(String, &'static str)> {
        let segs = asr::transcribe(
            loaded.engine.as_mut(),
            samples,
            &state.paths.vad_model,
            max_region_secs(loaded.kind),
            &opts,
            cancel,
            &mut |_, _| {},
        )?;
        let text = segs
            .iter()
            .map(|s| s.text.trim())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty() {
            bail!("no speech was recognized in the voice message");
        }
        Ok((text, loaded.model_id))
    };
    let no_model = || {
        anyhow!(
            "To send voice messages to this AI model, install a speech model on the Models page \
             (or choose an AI model that accepts audio)."
        )
    };
    let mut cache = match state.engine.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => {
            let (spec, file) = pick(true).ok_or_else(no_model)?;
            return run(&mut load(spec, file, &opts)?);
        }
    };
    if cache.is_none() {
        let (spec, file) = pick(false).ok_or_else(no_model)?;
        *cache = Some(load(spec, file, &opts)?);
    }
    run(cache.as_mut().unwrap())
}

pub fn spawn(app: AppHandle, rx: Receiver<Job>) {
    std::thread::Builder::new()
        .name("transcriber".into())
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                let state = app.state::<AppState>();
                let key = job.key();
                {
                    let mut q = state.worker.queue.lock().unwrap();
                    match q.iter().position(|x| x == &key) {
                        Some(pos) => {
                            q.remove(pos);
                        }
                        None => continue, // cancelled while queued
                    }
                }
                let cancel = Arc::new(AtomicBool::new(false));
                *state.worker.current.lock().unwrap() = Some((key, cancel.clone()));
                let model_id = match &job.kind {
                    JobKind::Transcribe { model_id } => model_id.clone(),
                    JobKind::Speakers { num_speakers } => {
                        let r = detect_speakers(&app, &job.recording_id, *num_speakers, None, &cancel);
                        *state.worker.current.lock().unwrap() = None;
                        finish_speakers(&app, &job.recording_id, r, &cancel);
                        continue;
                    }
                };
                let format = state
                    .db
                    .lock()
                    .unwrap()
                    .recording(&job.recording_id)
                    .map(|r| crate::telemetry::format_of(Path::new(&r.source_path)))
                    .unwrap_or_default();
                let result = {
                    let mut cache = match state.engine.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    run_job(&app, &job.recording_id, &model_id, &cancel, &mut cache)
                };
                *state.worker.current.lock().unwrap() = None;
                let id = &job.recording_id;
                match result {
                    Ok(()) => {}
                    Err(e) if cancel.load(Ordering::Relaxed) || e.to_string() == "cancelled" => {
                        let db = state.db.lock().unwrap();
                        let has_segments = db
                            .recording(id)
                            .map(|r| r.segment_count > 0)
                            .unwrap_or(false);
                        let status = if has_segments {
                            RecordingStatus::Ready
                        } else {
                            RecordingStatus::New
                        };
                        let _ = db.set_status(id, status, None);
                        events::recording_updated(&app, &db, id);
                        progress(&app, id, TranscriptionStage::Cancelled, 0.0, None, vec![]);
                        state.analytics.capture(
                            "transcription cancelled",
                            serde_json::json!({ "model": model_id, "format": format }),
                        );
                    }
                    Err(e) => {
                        let msg = format!("{e:#}");
                        log::error!("transcription of {id} failed: {msg}");
                        let db = state.db.lock().unwrap();
                        let _ = db.set_status(id, RecordingStatus::Error, Some(&msg));
                        events::recording_updated(&app, &db, id);
                        let kind = crate::telemetry::error_kind(&msg);
                        state.analytics.capture(
                            "transcription failed",
                            serde_json::json!({ "model": model_id, "format": format, "error_kind": kind }),
                        );
                        crate::telemetry::report_error(
                            "transcription",
                            &msg,
                            &[("model", model_id.as_str()), ("format", format.as_str())],
                        );
                        progress(&app, id, TranscriptionStage::Error, 0.0, Some(msg), vec![]);
                    }
                }
            }
        })
        .expect("spawn transcriber thread");
}

fn run_job(
    app: &AppHandle,
    id: &str,
    model_id: &str,
    cancel: &Arc<AtomicBool>,
    cache: &mut CachedEngine,
) -> Result<()> {
    let state = app.state::<AppState>();
    {
        let db = state.db.lock().unwrap();
        db.set_status(id, RecordingStatus::Transcribing, None)?;
        events::recording_updated(app, &db, id);
    }
    let samples = match prepare_audio(app, id, cancel)? {
        Prepared::Samples(s) => s,
        Prepared::NeedsDecode => return Ok(()),
    };

    let spec = models::spec(model_id).ok_or_else(|| anyhow!("unknown model {model_id}"))?;
    let model_file = models::model_file(&state.paths.models, spec.id).ok_or_else(|| {
        anyhow!(
            "{} is not installed. Install it from the Models page.",
            spec.name
        )
    })?;
    let settings = state.settings();
    let opts = transcribe_options(&settings);
    let key = engine_key(&spec, &model_file, &opts);
    let mut model_load_ms: Option<u64> = None;
    if cache.as_ref().map(|c| c.key != key).unwrap_or(true) {
        let load_started = std::time::Instant::now();
        *cache = None; // free the previous model (RAM/VRAM) first
        progress(
            app,
            id,
            TranscriptionStage::LoadingModel,
            0.0,
            Some(format!("Loading {}…", spec.name)),
            vec![],
        );
        *cache = Some(load(&spec, &model_file, &opts)?);
        model_load_ms = Some(load_started.elapsed().as_millis() as u64);
    }
    let engine = &mut cache.as_mut().unwrap().engine;
    let device = engine.device();
    progress(
        app,
        id,
        TranscriptionStage::Transcribing,
        0.0,
        Some(format!("{} · {device}", spec.name)),
        vec![],
    );

    let max_region = max_region_secs(spec.engine);
    let mut preview_id = 0u32;
    let app2 = app.clone();
    let t0 = std::time::Instant::now();
    let segments = asr::transcribe(
        engine.as_mut(),
        &samples,
        &state.paths.vad_model,
        max_region,
        &opts,
        cancel,
        &mut |p, mut new| {
            for s in &mut new {
                s.id = preview_id;
                preview_id += 1;
            }
            progress(&app2, id, TranscriptionStage::Transcribing, p, None, new);
        },
    )?;
    log::info!(
        "transcribed {:.0}s of audio in {:.1}s with {}",
        audio::duration_secs(samples.len()),
        t0.elapsed().as_secs_f32(),
        spec.name
    );
    {
        let secs = audio::duration_secs(samples.len());
        let took = t0.elapsed().as_secs_f64();
        let on_gpu = !device.starts_with("CPU");
        let source = state
            .db
            .lock()
            .unwrap()
            .recording(id)
            .map(|r| r.source_path)
            .unwrap_or_default();
        state.analytics.capture(
            "transcription completed",
            serde_json::json!({
                "model": spec.id,
                "engine": format!("{:?}", spec.engine).to_lowercase(),
                "device": if on_gpu { "gpu" } else { "cpu" },
                "gpu_backend": if on_gpu { wwta_core::asr::whisper::GPU_BACKEND } else { "none" },
                "audio_duration_sec": secs.round(),
                "duration_bucket": crate::telemetry::duration_bucket(secs),
                "processing_sec": (took * 10.0).round() / 10.0,
                "realtime_factor": if took > 0.0 { (secs / took * 10.0).round() / 10.0 } else { 0.0 },
                "segments": segments.len(),
                "format": crate::telemetry::format_of(Path::new(&source)),
                "model_load_ms": model_load_ms,
                "precise_word_timings": opts.precise_word_timings,
                "persian_digits": opts.persian_digits,
            }),
        );
    }
    progress(app, id, TranscriptionStage::Saving, 1.0, None, vec![]);
    {
        let mut db = state.db.lock().unwrap();
        db.replace_segments(id, spec.id, &segments)?;
        events::recording_updated(app, &db, id);
    }
    progress(
        app,
        id,
        TranscriptionStage::Done,
        1.0,
        if segments.is_empty() {
            Some("No speech was detected in this recording.".into())
        } else {
            None
        },
        vec![],
    );
    // Speakers before the analysis, so it can attribute what was said and segments can
    // still be split at speaker changes.
    if settings.detect_speakers
        && !segments.is_empty()
        && models::speaker_model_files(&state.paths.models).is_some()
    {
        // its own cancel flag: cancelling it keeps the transcript
        let cancel = Arc::new(AtomicBool::new(false));
        *state.worker.current.lock().unwrap() = Some((speakers_key(id), cancel.clone()));
        let r = detect_speakers(app, id, None, Some(&samples), &cancel);
        *state.worker.current.lock().unwrap() = None;
        finish_speakers(app, id, r, &cancel);
    }
    if settings.auto_analyze
        && !settings.openrouter_api_key.trim().is_empty()
        && !segments.is_empty()
    {
        let app3 = app.clone();
        let id3 = id.to_string();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = crate::ai::analyze(&app3, &id3).await {
                log::warn!("auto analysis failed: {e:#}");
            }
        });
    }
    Ok(())
}

pub fn speaker_progress(
    app: &AppHandle,
    id: &str,
    stage: SpeakerStage,
    p: f32,
    message: Option<String>,
) {
    let _ = app.emit(
        events::SPEAKER_PROGRESS,
        SpeakerProgress {
            recording_id: id.into(),
            stage,
            progress: p,
            message,
        },
    );
}

/// Find who speaks when in a recording and store it. `samples` is the recording's 16 kHz
/// audio when the caller has it (right after transcribing), otherwise it is read from the
/// cache. Returns the number of speakers found.
fn detect_speakers(
    app: &AppHandle,
    id: &str,
    num_speakers: Option<u32>,
    samples: Option<&[f32]>,
    cancel: &Arc<AtomicBool>,
) -> Result<usize> {
    let state = app.state::<AppState>();
    let (seg_model, emb_model) =
        models::speaker_model_files(&state.paths.models).ok_or_else(|| {
            anyhow!("Speaker detection isn't installed. Install it from the Models page.")
        })?;
    // right after transcribing nothing refers to segment ids yet
    let fresh_transcript = samples.is_some();
    let owned;
    let samples = match samples {
        Some(s) => s,
        None => {
            let pcm = state.paths.pcm_path(id);
            if !pcm.is_file() {
                speaker_progress(app, id, SpeakerStage::Decoding, 0.0, None);
            }
            owned = match prepare_audio(app, id, cancel)? {
                Prepared::Samples(s) => s,
                Prepared::NeedsDecode => {
                    bail!("the audio has to be decoded first; transcribe the recording again")
                }
            };
            &owned
        }
    };
    let settings = state.settings();
    let opts = DiarizeOptions {
        threads: settings.threads as i32,
        num_speakers,
        ..Default::default()
    };
    speaker_progress(app, id, SpeakerStage::Loading, 0.0, None);
    let mut diarizer = Diarizer::load(&seg_model, &emb_model, &opts)?;
    speaker_progress(app, id, SpeakerStage::Detecting, 0.0, None);
    let t0 = std::time::Instant::now();
    let raw = diarizer.run(samples, &opts, cancel, &mut |p| {
        speaker_progress(app, id, SpeakerStage::Detecting, p, None);
    })?;
    // a window that was running when cancel was pressed can't be stopped; drop its result
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    let turns = wwta_core::speakers::normalize_turns(&raw);
    let found = wwta_core::speakers::talk_time(&turns).len();
    let secs = audio::duration_secs(samples.len());
    let took = t0.elapsed().as_secs_f64();
    log::info!("found {found} speakers in {secs:.0}s of audio in {took:.1}s");
    state.analytics.capture(
        "speakers detected",
        serde_json::json!({
            "speakers": found,
            "count_given": num_speakers.is_some(),
            "audio_duration_sec": secs.round(),
            "duration_bucket": crate::telemetry::duration_bucket(secs),
            "processing_sec": (took * 10.0).round() / 10.0,
            "realtime_factor": if took > 0.0 { (secs / took * 10.0).round() / 10.0 } else { 0.0 },
        }),
    );
    speaker_progress(app, id, SpeakerStage::Saving, 1.0, None);
    let mut db = state.db.lock().unwrap();
    db.set_detected_speakers(id, &turns, fresh_transcript)?;
    events::recording_updated(app, &db, id);
    Ok(found)
}

/// Report how speaker detection ended.
fn finish_speakers(app: &AppHandle, id: &str, result: Result<usize>, cancel: &AtomicBool) {
    let state = app.state::<AppState>();
    match result {
        Ok(n) => speaker_progress(
            app,
            id,
            SpeakerStage::Done,
            1.0,
            Some(match n {
                0 => "No speech was found.".into(),
                1 => "Found 1 speaker.".into(),
                n => format!("Found {n} speakers."),
            }),
        ),
        Err(e) if cancel.load(Ordering::Relaxed) || e.to_string() == "cancelled" => {
            speaker_progress(app, id, SpeakerStage::Cancelled, 0.0, None);
            state
                .analytics
                .capture("speaker detection cancelled", serde_json::json!({}));
        }
        Err(e) => {
            let msg = format!("{e:#}");
            log::error!("speaker detection of {id} failed: {msg}");
            let kind = crate::telemetry::error_kind(&msg);
            state.analytics.capture(
                "speaker detection failed",
                serde_json::json!({ "error_kind": kind }),
            );
            crate::telemetry::report_error("speakers", &msg, &[]);
            speaker_progress(app, id, SpeakerStage::Error, 0.0, Some(msg));
        }
    }
}
