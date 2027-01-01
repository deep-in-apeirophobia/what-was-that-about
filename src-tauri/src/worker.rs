//! Background transcription queue. One job runs at a time (ASR saturates the CPU/GPU);
//! the loaded engine is cached between jobs so large models load once, and unloaded once it
//! has been idle for `UNLOAD_IDLE` (a loaded model holds hundreds of MB to a few GB). Speaker
//! detection runs in the same queue, after a transcription or on its own.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, LazyLock, Mutex, TryLockError};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use tauri::{AppHandle, Emitter, Manager};
use wwta_core::asr::{self, Engine, TranscribeOptions};
use wwta_core::audio::{self, DecodeError};
use wwta_core::hardware::Fit;
use wwta_core::models::{self, ModelSpec};
use wwta_core::speakers;
use wwta_core::types::{
    EngineKind, RecordingStatus, Segment, Settings, SpeakerProgress, SpeakerStage,
    TranscriptionProgress, TranscriptionStage,
};

use crate::events;
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    /// Transcribe (and detect speakers after, when enabled).
    Transcribe,
    /// Detect speakers of a transcribed recording.
    Speakers,
}

pub struct Job {
    pub recording_id: String,
    /// None: the default model when the job starts (so changing it applies to queued jobs).
    pub model_id: Option<String>,
    /// None: the transcription language from the settings when the job starts.
    pub language: Option<String>,
    pub kind: JobKind,
}

/// What the worker thread receives.
pub enum Msg {
    /// A job was added to the queue.
    Queued,
    /// The cached engine was just used outside a job (a voice message): restart its idle clock.
    EngineUsed,
}

pub struct Worker {
    tx: Mutex<Sender<Msg>>,
    /// The jobs themselves wait here, not in the channel: one that is cancelled is gone, and
    /// queueing the recording again runs the new job, with its model and language.
    queue: Mutex<VecDeque<Job>>,
    pub current: Mutex<Option<(String, Arc<AtomicBool>)>>,
}

impl Worker {
    pub fn new() -> (Self, Receiver<Msg>) {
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
        if q.iter().any(|j| j.recording_id == job.recording_id) {
            return Ok(());
        }
        q.push_back(job);
        self.tx
            .lock()
            .unwrap()
            .send(Msg::Queued)
            .map_err(|_| anyhow!("transcription worker stopped"))
    }

    /// Tell the worker the cached engine was used, so it unloads it after `UNLOAD_IDLE`.
    fn engine_used(&self) {
        let _ = self.tx.lock().unwrap().send(Msg::EngineUsed);
    }

    /// Returns true if the job was queued or running and is now being cancelled.
    pub fn cancel(&self, id: &str) -> bool {
        let mut q = self.queue.lock().unwrap();
        if let Some(pos) = q.iter().position(|j| j.recording_id == id) {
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

    /// Start the next job, if it wasn't cancelled: it leaves the queue and becomes the current
    /// one in one step, so a cancel always finds it.
    fn next(&self) -> Option<(Job, Arc<AtomicBool>)> {
        let mut queue = self.queue.lock().unwrap();
        let job = queue.pop_front()?;
        let cancel = Arc::new(AtomicBool::new(false));
        *self.current.lock().unwrap() = Some((job.recording_id.clone(), cancel.clone()));
        Some((job, cancel))
    }

    pub fn is_queued(&self, id: &str) -> bool {
        self.queue
            .lock()
            .unwrap()
            .iter()
            .any(|j| j.recording_id == id)
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.is_queued(id)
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

/// The installed speaker model the settings pick (or any installed one).
pub fn speaker_model(app: &AppHandle) -> Option<(ModelSpec, std::path::PathBuf)> {
    let state = app.state::<AppState>();
    let want = state.settings().speaker_model_id;
    let mut all = models::speaker_catalog();
    all.sort_by_key(|m| m.id != want);
    all.into_iter()
        .find_map(|m| models::model_file(&state.paths.models, m.id).map(|f| (m, f)))
}

/// Embed the segments of a recording that have no voice embedding yet and cluster all of
/// them into speakers. `samples` is the 16 kHz PCM when the caller has it.
pub fn detect_speakers(
    app: &AppHandle,
    id: &str,
    samples: Option<Vec<f32>>,
    cancel: &Arc<AtomicBool>,
) -> Result<()> {
    let state = app.state::<AppState>();
    let (spec, file) = speaker_model(app).ok_or_else(|| {
        anyhow!("Install a speaker model from Settings → Speech models to detect speakers.")
    })?;
    let samples = match samples {
        Some(s) => s,
        None => match prepare_audio(app, id, cancel)? {
            Prepared::Samples(s) => s,
            Prepared::NeedsDecode => bail!("the audio has to be decoded first"),
        },
    };
    speaker_progress(
        app,
        id,
        SpeakerStage::LoadingModel,
        0.0,
        Some(format!("Loading {}…", spec.name)),
    );
    let threads = asr::effective_threads(state.settings().threads as i32);
    let embedder = asr::speaker::SpeakerEmbedder::load(&file, threads)?;
    let (segs, mut existing) = {
        let db = state.db.lock().unwrap();
        let segs = db.segments(id)?;
        // embeddings of another model can't be clustered with the new ones
        let same = db.speaker_window_model(id)?.is_none_or(|m| m == spec.id);
        (
            segs,
            if same {
                db.speaker_windows(id)?
            } else {
                vec![]
            },
        )
    };
    if segs.is_empty() {
        bail!("transcribe the recording before detecting speakers");
    }
    speaker_progress(app, id, SpeakerStage::Embedding, 0.0, None);
    let regions =
        asr::speaker::pause_regions(&samples, &state.paths.vad_model, threads as usize, cancel)?;
    let windows = speakers::plan_windows(&segs, &regions, &existing);
    let t0 = std::time::Instant::now();
    let app2 = app.clone();
    let new = embedder.embed_windows(&samples, &windows, cancel, &mut |p| {
        speaker_progress(&app2, id, SpeakerStage::Embedding, p, None);
    })?;
    let embed_sec = t0.elapsed().as_secs_f64();
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    speaker_progress(app, id, SpeakerStage::Clustering, 1.0, None);
    existing.extend(new);
    existing.sort_by(|a, b| a.start.total_cmp(&b.start));
    let count = {
        let mut db = state.db.lock().unwrap();
        db.replace_speaker_windows(id, spec.id, &existing)?;
        speakers::recluster(&mut db, id, None, &models::speaker_thresholds(spec.id))?;
        events::recording_updated(app, &db, id);
        db.speakers(id)?.len()
    };
    let secs = audio::duration_secs(samples.len());
    log::info!(
        "found {count} speakers in {secs:.0}s of audio ({} windows embedded in {embed_sec:.1}s)",
        windows.len()
    );
    state.analytics.capture(
        "speakers detected",
        serde_json::json!({
            "model": spec.id,
            "speakers": count,
            "audio_duration_sec": secs.round(),
            "duration_bucket": crate::telemetry::duration_bucket(secs),
            "processing_sec": (embed_sec * 10.0).round() / 10.0,
        }),
    );
    speaker_progress(app, id, SpeakerStage::Done, 1.0, None);
    Ok(())
}

pub enum Prepared {
    Samples(Vec<f32>),
    NeedsDecode,
}

/// Recordings being decoded now.
static DECODING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// Held while a recording is decoded, so the import, the player and the transcription don't
/// decode it at the same time and write the same files.
struct DecodeGuard<'a>(&'a str);

impl<'a> DecodeGuard<'a> {
    /// Wait for another decode of this recording to end.
    fn wait(id: &'a str, cancel: &AtomicBool) -> Result<Self> {
        while !DECODING.lock().unwrap().insert(id.to_string()) {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(Self(id))
    }
}

impl Drop for DecodeGuard<'_> {
    fn drop(&mut self) {
        DECODING.lock().unwrap().remove(self.0);
    }
}

/// Make sure the 16 kHz PCM cache, waveform peaks and duration exist for a recording.
pub fn prepare_audio(app: &AppHandle, id: &str, cancel: &AtomicBool) -> Result<Prepared> {
    let _decoding = DecodeGuard::wait(id, cancel)?;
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
    // Not "unsupported": a failed download must keep its own error, not ask for a browser decode.
    if !Path::new(&input).exists() {
        bail!("this recording's file is missing");
    }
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
    if db.get_recording(id)?.is_none() {
        // deleted while this was written: don't leave its folder behind
        state.paths.remove_recording_dir(id);
        bail!("cancelled");
    }
    db.set_duration(id, audio::duration_secs(samples.len()))?;
    events::recording_updated(app, &db, id);
    Ok(())
}

/// A speech engine kept loaded between jobs (large models take seconds to load).
/// Bumped whenever the default model or transcription language changes, so an engine loaded
/// before (e.g. by a transcription that was running then) isn't reused as if it were current.
static DEFAULTS_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn defaults_changed() {
    DEFAULTS_REV.fetch_add(1, Ordering::Relaxed);
}

/// Free a model's loaded engine (before deleting its files) when no job is using it. Returns
/// false if a job holds the engine.
pub fn unload(state: &AppState, model_id: &str) -> bool {
    match state.engine.try_lock() {
        Ok(mut cache) => {
            if cache.as_ref().is_some_and(|c| c.model_id == model_id) {
                *cache = None;
                drop(cache);
                crate::sysinfo::release_free_memory();
            }
            true
        }
        Err(TryLockError::Poisoned(p)) => {
            let mut cache = p.into_inner();
            if cache.as_ref().is_some_and(|c| c.model_id == model_id) {
                *cache = None;
            }
            true
        }
        Err(TryLockError::WouldBlock) => false,
    }
}

/// How long a loaded engine stays in memory without being used. Long enough for queued jobs
/// and a few voice messages in a row to share it; reloading costs a second (CPU models) to a few
/// seconds (large Whisper models), next to minutes of transcription.
const UNLOAD_IDLE: Duration = Duration::from_secs(60);

/// When the cached engine was last used (None: nothing to unload).
static ENGINE_LAST_USED: Mutex<Option<Instant>> = Mutex::new(None);

fn engine_touched() {
    *ENGINE_LAST_USED.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
}

/// When the idle engine is due to be unloaded, if one is loaded.
fn engine_unload_due() -> Option<Instant> {
    ENGINE_LAST_USED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .map(|t| t + UNLOAD_IDLE)
}

/// Unload the cached engine if it has been idle for `UNLOAD_IDLE` and nothing is using it.
fn unload_idle_engine(state: &AppState) {
    let mut last = ENGINE_LAST_USED.lock().unwrap_or_else(|p| p.into_inner());
    if last.is_none_or(|t| t.elapsed() < UNLOAD_IDLE) {
        return;
    }
    let mut cache = match state.engine.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        // In use (a voice message): it's anything but idle. Wait a full period again rather
        // than retrying until it's done (the clip touches the clock when it finishes too).
        Err(TryLockError::WouldBlock) => {
            *last = Some(Instant::now());
            return;
        }
    };
    *last = None;
    drop(last);
    if let Some(engine) = cache.take() {
        drop(engine);
        drop(cache);
        crate::sysinfo::release_free_memory();
        log::info!("unloaded the idle speech model");
    }
}

pub struct LoadedEngine {
    /// Model and the options it was loaded with; a different key means reload.
    key: String,
    /// `DEFAULTS_REV` when it was loaded.
    defaults_rev: u64,
    model_id: &'static str,
    kind: EngineKind,
    engine: Box<dyn Engine>,
}

pub type CachedEngine = Option<LoadedEngine>;

/// Options for transcribing with `spec` in `language` (as requested; the model may only
/// support its own language).
fn transcribe_options(settings: &Settings, spec: &ModelSpec, language: &str) -> TranscribeOptions {
    TranscribeOptions {
        threads: settings.threads as i32,
        use_gpu: settings.use_gpu,
        persian_digits: settings.persian_digits,
        precise_word_timings: settings.precise_word_timings,
        language: spec.decode_language(language).to_string(),
    }
}

fn engine_key(spec: &ModelSpec, file: &Path, opts: &TranscribeOptions) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        spec.id,
        file.display(),
        opts.use_gpu,
        opts.precise_word_timings,
        opts.threads,
        if asr::language_bound(spec) {
            opts.language.as_str()
        } else {
            ""
        }
    )
}

/// The model a job without an explicit one uses (see `models::resolve_default`): None when
/// no installed model handles the transcription language. Speed estimates count once the
/// hardware has been analyzed.
pub fn default_model(state: &AppState) -> Option<&'static str> {
    let s = state.settings();
    default_model_for(state, &s, &s.transcription_language)
}

/// `default_model` for a settings snapshot and a language (a request may name its own), so
/// one decision never mixes two versions of the settings.
pub fn default_model_for(state: &AppState, s: &Settings, language: &str) -> Option<&'static str> {
    let hw = crate::sysinfo::hardware_if_ready();
    models::resolve_default(
        &s.default_model_id,
        language,
        |id| models::read_manifest(&state.paths.models, id).is_some(),
        |id| {
            let hw = hw.as_ref()?;
            let spec = models::spec(id)?;
            let e = wwta_core::hardware::estimate(
                &spec,
                hw,
                crate::sysinfo::setup(s),
                crate::sysinfo::installed_size(&state.paths.models, id),
                |key| crate::sysinfo::measured_speed(&state.paths.data, id, key),
            );
            matches!(e.fit, Fit::Fast | Fit::Good | Fit::Slow).then_some((e.speed, e.measured))
        },
    )
}

/// `defaults_rev`: `DEFAULTS_REV` read before the model was chosen, so a default change while
/// the audio decodes or the model loads leaves this engine stale.
fn load(
    spec: &ModelSpec,
    file: &Path,
    opts: &TranscribeOptions,
    defaults_rev: u64,
) -> Result<LoadedEngine> {
    let engine = asr::load_engine(spec, file, opts)?;
    log::info!("loaded {} on {}", spec.name, engine.device());
    Ok(LoadedEngine {
        key: engine_key(spec, file, opts),
        defaults_rev,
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

/// Key for measured speeds: "gpu" or "cpu".
fn device_kind(device: &str) -> &'static str {
    if device.starts_with("CPU") {
        "cpu"
    } else {
        "gpu"
    }
}

/// Transcribe a voice message (16 kHz mono) with an installed speech model and return the
/// text with the model id. Reuses the worker's loaded engine while it's idle; during a
/// recording's transcription it loads a separate one for the clip (a small CPU model when one
/// is installed, since it's quick to load).
pub fn transcribe_clip(
    app: &AppHandle,
    samples: &[f32],
    cancel: &Arc<AtomicBool>,
) -> Result<(String, &'static str)> {
    let state = app.state::<AppState>();
    // before reading the settings the model is chosen from
    let defaults_rev = DEFAULTS_REV.load(Ordering::Relaxed);
    let settings = state.settings();
    let language = settings.transcription_language.clone();
    let installed: Vec<(ModelSpec, std::path::PathBuf)> = models::catalog()
        .into_iter()
        .filter_map(|m| models::model_file(&state.paths.models, m.id).map(|f| (m, f)))
        .collect();
    let default_id = default_model_for(&state, &settings, &language);
    // While a recording is being transcribed, a separate engine is loaded for the clip:
    // prefer a small CPU model for the language then.
    let pick = |prefer_light: bool| -> Option<&(ModelSpec, std::path::PathBuf)> {
        let light = installed.iter().find(|(m, _)| {
            prefer_light
                && m.engine != EngineKind::Whisper
                && m.supports(&language)
                && m.perf.mem_bytes < 2_000_000_000
        });
        // never a model for another language: its transcript would be gibberish
        light.or_else(|| installed.iter().find(|(m, _)| Some(m.id) == default_id))
    };
    let run =
        |loaded: &mut LoadedEngine, opts: &TranscribeOptions| -> Result<(String, &'static str)> {
            let segs = asr::transcribe(
                loaded.engine.as_mut(),
                samples,
                &state.paths.vad_model,
                max_region_secs(loaded.kind),
                opts,
                cancel,
                &mut |_, _| {},
            )?;
            let text = wwta_core::text::join_words(segs.iter().map(|s| s.text.as_str()));
            if text.is_empty() {
                bail!("no speech was recognized in the voice message");
            }
            Ok((text, loaded.model_id))
        };
    let no_model = || {
        anyhow!(
            "To send voice messages to this AI model, install a speech model for your language from \
             Settings → Speech models (or choose an AI model that accepts audio)."
        )
    };
    let mut cache = match state.engine.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => {
            let (spec, file) = pick(true).ok_or_else(no_model)?;
            let opts = transcribe_options(&settings, spec, &language);
            let result = run(&mut load(spec, file, &opts, defaults_rev)?, &opts);
            crate::sysinfo::release_free_memory();
            return result;
        }
    };
    // however it ends, the cached engine (if any) starts its idle clock again
    struct Touch<'a>(&'a AppState);
    impl Drop for Touch<'_> {
        fn drop(&mut self) {
            engine_touched();
            self.0.worker.engine_used();
        }
    }
    // A loaded model that handles the language is reused (it may be one picked from the
    // Transcribe menu), unless the default changed since it was loaded.
    let loaded = cache.as_ref().and_then(|c| {
        if c.defaults_rev != DEFAULTS_REV.load(Ordering::Relaxed) {
            return None;
        }
        let (spec, file) = installed.iter().find(|(m, _)| m.id == c.model_id)?;
        let opts = transcribe_options(&settings, spec, &language);
        (spec.supports(&language) && c.key == engine_key(spec, file, &opts)).then_some(opts)
    });
    let _touch = Touch(&state);
    if let Some(opts) = loaded {
        return run(cache.as_mut().unwrap(), &opts);
    }
    // Otherwise the current default model.
    let (spec, file) = pick(false).ok_or_else(no_model)?;
    let opts = transcribe_options(&settings, spec, &language);
    let key = engine_key(spec, file, &opts);
    if cache.as_ref().map(|c| c.key != key).unwrap_or(true) {
        *cache = None;
        *cache = Some(load(spec, file, &opts, defaults_rev)?);
    }
    run(cache.as_mut().unwrap(), &opts)
}

pub fn spawn(app: AppHandle, rx: Receiver<Msg>) {
    std::thread::Builder::new()
        .name("transcriber".into())
        .spawn(move || {
            loop {
                let state = app.state::<AppState>();
                // Sleep until a job comes, or until the loaded engine has been idle long enough.
                let msg = match engine_unload_due() {
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    Some(due) => rx.recv_timeout(due.saturating_duration_since(Instant::now())),
                };
                let (job, cancel) = match msg {
                    Ok(Msg::Queued) => match state.worker.next() {
                        Some(next) => next,
                        None => continue, // cancelled while queued
                    },
                    Ok(Msg::EngineUsed) => continue,
                    Err(RecvTimeoutError::Timeout) => {
                        unload_idle_engine(&state);
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                let format = state
                    .db
                    .lock()
                    .unwrap()
                    .recording(&job.recording_id)
                    .map(|r| crate::telemetry::format_of(Path::new(&r.source_path)))
                    .unwrap_or_default();
                if job.kind == JobKind::Speakers {
                    let result = detect_speakers(&app, &job.recording_id, None, &cancel);
                    *state.worker.current.lock().unwrap() = None;
                    crate::sysinfo::release_free_memory();
                    speakers_finished(&app, &job.recording_id, &cancel, result);
                    continue;
                }
                // before choosing: a default change from here on makes this job's engine stale
                let defaults_rev = DEFAULTS_REV.load(Ordering::Relaxed);
                // the default for the language this job asked for (or the settings' language)
                let settings = state.settings();
                let language = job
                    .language
                    .clone()
                    .unwrap_or_else(|| settings.transcription_language.clone());
                let model_id = job
                    .model_id
                    .clone()
                    .or_else(|| default_model_for(&state, &settings, &language).map(String::from))
                    .unwrap_or_default();
                let result = {
                    let mut cache = match state.engine.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    let result =
                        run_job(&app, &job, &model_id, defaults_rev, &cancel, &mut cache);
                    if cache.is_some() {
                        engine_touched();
                    }
                    result
                };
                *state.worker.current.lock().unwrap() = None;
                // the job's audio buffers are gone; the engine stays until it idles out
                crate::sysinfo::release_free_memory();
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
                        // deleted while it decoded: a late step may have made its folder again
                        if matches!(db.get_recording(id), Ok(None)) {
                            state.paths.remove_recording_dir(id);
                        }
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

/// Report how speaker detection ended (it never changes the recording's status).
fn speakers_finished(app: &AppHandle, id: &str, cancel: &AtomicBool, result: Result<()>) {
    match result {
        Ok(()) => {}
        Err(e) if cancel.load(Ordering::Relaxed) || e.to_string() == "cancelled" => {
            speaker_progress(app, id, SpeakerStage::Cancelled, 0.0, None);
        }
        Err(e) => {
            let msg = format!("{e:#}");
            log::error!("speaker detection of {id} failed: {msg}");
            crate::telemetry::report_error("speakers", &msg, &[]);
            speaker_progress(app, id, SpeakerStage::Error, 0.0, Some(msg));
        }
    }
}

fn run_job(
    app: &AppHandle,
    job: &Job,
    model_id: &str,
    defaults_rev: u64,
    cancel: &Arc<AtomicBool>,
    cache: &mut CachedEngine,
) -> Result<()> {
    let state = app.state::<AppState>();
    let id = job.recording_id.as_str();
    {
        let db = state.db.lock().unwrap();
        db.set_status(id, RecordingStatus::Transcribing, None)?;
        events::recording_updated(app, &db, id);
    }
    let samples = match prepare_audio(app, id, cancel)? {
        Prepared::Samples(s) => s,
        Prepared::NeedsDecode => return Ok(()),
    };

    if model_id.is_empty() {
        bail!(
            "None of the installed speech models handles the language set in Settings. Install \
             one from Settings → Speech models, or pick a model from the menu next to Transcribe."
        );
    }
    // a job queued with a model that has been replaced since
    let model_id = models::current_id(&state.paths.models, model_id);
    let spec = models::spec(model_id).ok_or_else(|| anyhow!("unknown model {model_id}"))?;
    let model_file = models::model_file(&state.paths.models, spec.id).ok_or_else(|| {
        anyhow!(
            "{} is not installed. Install it from Settings → Speech models.",
            spec.name
        )
    })?;
    let settings = state.settings();
    let requested = job
        .language
        .clone()
        .unwrap_or_else(|| settings.transcription_language.clone());
    let opts = transcribe_options(&settings, &spec, &requested);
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
        *cache = Some(load(&spec, &model_file, &opts, defaults_rev)?);
        model_load_ms = Some(load_started.elapsed().as_millis() as u64);
    } else if let Some(c) = cache.as_mut() {
        // reused for this job, which chose it under the current defaults (as the default or a
        // pick from the Transcribe menu), so it's current for voice messages again
        c.defaults_rev = defaults_rev;
    }
    let engine = &mut cache.as_mut().unwrap().engine;
    let device = engine.device();
    // estimate (for telemetry) only if the hardware was analyzed: never benchmark mid-job
    let estimate = crate::sysinfo::hardware_if_ready().map(|hw| {
        wwta_core::hardware::estimate(
            &spec,
            &hw,
            crate::sysinfo::setup(&settings),
            crate::sysinfo::installed_size(&state.paths.models, spec.id),
            |key| crate::sysinfo::measured_speed(&state.paths.data, spec.id, key),
        )
    });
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
    let detected = engine.detected_language();
    // The language the transcript is in: what the model decoded, or what it detected.
    let language = match opts.language.as_str() {
        "auto" => detected.clone(),
        l => Some(l.to_string()),
    };
    log::info!(
        "transcribed {:.0}s of audio in {:.1}s with {} ({}, detected {:?})",
        audio::duration_secs(samples.len()),
        t0.elapsed().as_secs_f32(),
        spec.name,
        opts.language,
        detected
    );
    {
        let secs = audio::duration_secs(samples.len());
        let took = t0.elapsed().as_secs_f64();
        let on_gpu = !device.starts_with("CPU");
        // Short clips are dominated by fixed costs; only longer ones say how fast a model is.
        if secs >= 60.0 && took > 0.0 {
            crate::sysinfo::record_speed(
                &state.paths.data,
                spec.id,
                &crate::sysinfo::setup(&settings).speed_key(&spec, device_kind(&device)),
                (secs / took) as f32,
            );
        }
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
                "language": opts.language,
                "requested_language": requested,
                "detected_language": detected,
                "estimated_realtime_factor": estimate.as_ref().map(|e| (e.speed * 10.0).round() / 10.0),
                "estimate_was_measured": estimate.as_ref().map(|e| e.measured),
            }),
        );
    }
    progress(app, id, TranscriptionStage::Saving, 1.0, None, vec![]);
    {
        let mut db = state.db.lock().unwrap();
        db.replace_segments(id, spec.id, language.as_deref(), &segments)?;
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
    // it works here: models it replaces aren't needed anymore
    if !segments.is_empty() {
        crate::commands::delete_replaced(app, &spec);
    }
    // speakers first, so the analysis can name them
    if settings.detect_speakers && !segments.is_empty() && speaker_model(app).is_some() {
        let result = detect_speakers(app, id, Some(samples), cancel);
        speakers_finished(app, id, cancel, result);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, model: &str) -> Job {
        Job {
            recording_id: id.into(),
            model_id: Some(model.into()),
            language: None,
            kind: JobKind::Transcribe,
        }
    }

    #[test]
    fn a_job_queued_again_after_a_cancel_uses_its_own_model() {
        let (w, rx) = Worker::new();
        w.enqueue(job("a", "first")).unwrap();
        w.enqueue(job("b", "other")).unwrap();
        w.enqueue(job("a", "ignored: already queued")).unwrap();
        assert!(w.cancel("a") && !w.is_queued("a") && !w.cancel("a"));
        w.enqueue(job("a", "second")).unwrap();

        let ran: Vec<(String, String)> = rx
            .try_iter()
            .filter_map(|_| w.next())
            .map(|(j, _)| (j.recording_id, j.model_id.unwrap()))
            .collect();
        let want = [("b", "other"), ("a", "second")];
        assert_eq!(ran, want.map(|(id, m)| (id.to_string(), m.to_string())));

        // a job that was taken off the queue can be cancelled at once
        w.enqueue(job("c", "m")).unwrap();
        let (_, cancel) = w.next().unwrap();
        assert!(w.is_active("c") && !w.is_queued("c"));
        assert!(w.cancel("c") && cancel.load(Ordering::Relaxed));
    }
}
