//! Voice embeddings for speaker detection through sherpa-onnx's speaker embedding
//! extractor (clustering and the rest live in [`crate::speakers`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig};

use crate::audio::TARGET_RATE;
use crate::speakers::{normalize, SpeakerWindow, Window, MAX_REGION_SECS, PAUSE_SECS};

/// Speech between pauses (seconds), where speaker turns usually change. Long audio is cut
/// into chunks that run on `threads` threads (a cut only adds one more piece boundary).
pub fn pause_regions(
    samples: &[f32],
    vad_model: &Path,
    threads: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<(f64, f64)>> {
    let sr = TARGET_RATE as usize;
    let chunk = samples.len().div_ceil(threads.max(1)).max(120 * sr);
    let parts: Vec<Result<Vec<(usize, usize)>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = samples
            .chunks(chunk)
            .enumerate()
            .map(|(k, part)| {
                scope.spawn(move || {
                    let regions = super::vad::speech_regions_split(
                        part,
                        vad_model,
                        MAX_REGION_SECS,
                        PAUSE_SECS,
                        cancel,
                    )?;
                    Ok(regions
                        .into_iter()
                        .map(|(a, b)| (a + k * chunk, b + k * chunk))
                        .collect())
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err(anyhow!("speech detection crashed")))
            })
            .collect()
    });
    let mut out = Vec::new();
    for p in parts {
        out.extend(
            p?.into_iter()
                .map(|(a, b)| (a as f64 / sr as f64, b as f64 / sr as f64)),
        );
    }
    Ok(out)
}

/// Embeddings by window index.
type Embedded = Vec<(usize, Vec<f32>)>;

/// Voice embedding model; [`SpeakerEmbedder::embed_windows`] runs one extractor per thread
/// (short inputs parallelize far better across windows than inside one model call).
pub struct SpeakerEmbedder {
    model: PathBuf,
    threads: usize,
    extractor: SpeakerEmbeddingExtractor,
}

fn create(model: &Path, threads: i32) -> Result<SpeakerEmbeddingExtractor> {
    let config = SpeakerEmbeddingExtractorConfig {
        model: Some(model.to_string_lossy().into_owned()),
        num_threads: threads,
        debug: false,
        provider: Some("cpu".into()),
    };
    SpeakerEmbeddingExtractor::create(&config)
        .ok_or_else(|| anyhow!("failed to load the speaker model (is the .onnx file valid?)"))
}

/// Normalized embedding of 16 kHz mono audio; None when it's too short.
fn embed_with(extractor: &SpeakerEmbeddingExtractor, samples: &[f32]) -> Option<Vec<f32>> {
    let stream = extractor.create_stream()?;
    stream.accept_waveform(TARGET_RATE as i32, samples);
    stream.input_finished();
    if !extractor.is_ready(&stream) {
        return None;
    }
    let mut v = extractor.compute(&stream)?;
    normalize(&mut v);
    Some(v)
}

impl SpeakerEmbedder {
    pub fn load(model: &Path, threads: i32) -> Result<Self> {
        if !model.is_file() {
            bail!("the speaker model file is missing; reinstall it from the Models page");
        }
        Ok(Self {
            model: model.to_path_buf(),
            threads: threads.max(1) as usize,
            extractor: create(model, 1)?,
        })
    }

    pub fn dim(&self) -> usize {
        self.extractor.dim() as usize
    }

    pub fn embed(&self, samples: &[f32]) -> Option<Vec<f32>> {
        embed_with(&self.extractor, samples)
    }

    /// Embed `windows` of `samples`; windows that yield nothing are left out.
    pub fn embed_windows(
        &self,
        samples: &[f32],
        windows: &[Window],
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<SpeakerWindow>> {
        let sr = TARGET_RATE as f64;
        let total: f64 = windows.iter().map(|w| w.secs()).sum::<f64>().max(1e-6);
        let next = AtomicUsize::new(0);
        let done_ms = AtomicUsize::new(0);
        let workers = self.threads.min(windows.len()).max(1);
        let results: Vec<Result<Embedded>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|k| {
                    let (next, done_ms) = (&next, &done_ms);
                    scope.spawn(move || -> Result<Embedded> {
                        let extractor = if k == 0 {
                            None
                        } else {
                            Some(create(&self.model, 1)?)
                        };
                        let extractor = extractor.as_ref().unwrap_or(&self.extractor);
                        let mut out = Vec::new();
                        loop {
                            if cancel.load(Ordering::Relaxed) {
                                bail!("cancelled");
                            }
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            let Some(w) = windows.get(i) else { break };
                            let a = ((w.start * sr) as usize).min(samples.len());
                            let b = ((w.end * sr) as usize).min(samples.len());
                            if let Some(v) = embed_with(extractor, &samples[a..b]) {
                                out.push((i, v));
                            }
                            done_ms.fetch_add((w.secs() * 1000.0) as usize, Ordering::Relaxed);
                        }
                        Ok(out)
                    })
                })
                .collect();
            // report progress from this thread while the workers run
            while handles.iter().any(|h| !h.is_finished()) {
                progress((done_ms.load(Ordering::Relaxed) as f64 / 1000.0 / total).min(1.0) as f32);
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(anyhow!("speaker embedding crashed")))
                })
                .collect()
        });
        let mut vectors: Vec<Option<Vec<f32>>> = vec![None; windows.len()];
        for r in results {
            for (i, v) in r? {
                vectors[i] = Some(v);
            }
        }
        progress(1.0);
        Ok(windows
            .iter()
            .zip(vectors)
            .filter_map(|(w, v)| {
                Some(SpeakerWindow {
                    start: w.start,
                    end: w.end,
                    whole: w.whole,
                    vector: v?,
                    speaker: None,
                })
            })
            .collect())
    }
}
