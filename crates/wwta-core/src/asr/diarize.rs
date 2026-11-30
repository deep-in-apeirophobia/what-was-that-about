//! Speaker detection with sherpa-onnx: pyannote segmentation-3.0 finds who speaks when
//! within a few seconds, a speaker-embedding model gives each voice a fingerprint, and
//! clustering groups the fingerprints into speakers.
//!
//! sherpa-onnx can't stop a running diarization (its progress callback's return value is
//! ignored), so long recordings are processed in windows of a few minutes: each window is
//! diarized on its own, every voice in it gets one embedding, and the voices of all windows
//! are then linked into speakers ([`crate::speakers::link_windows`]). Between windows the
//! job reports progress and can be cancelled.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{anyhow, bail, Result};
use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig,
};

use crate::audio::TARGET_RATE;
use crate::speakers::{self, RawTurn, WindowVoice};

#[derive(Debug, Clone)]
pub struct DiarizeOptions {
    /// 0 = automatic
    pub threads: i32,
    /// Known number of speakers; None estimates it.
    pub num_speakers: Option<u32>,
    /// Cosine-distance threshold for joining voices when the count is estimated.
    pub threshold: f32,
    /// Clustering threshold within one window (sherpa-onnx's complete linkage); low values
    /// split voices, which linking the windows joins again.
    pub window_threshold: f32,
    /// Length of one window in seconds; 0 runs sherpa-onnx's own pipeline on the whole
    /// recording at once (can't be cancelled midway).
    pub window_secs: f32,
    /// Step of pyannote's sliding 10 s window as a fraction of it. Larger is faster.
    pub step_ratio: f32,
}

impl Default for DiarizeOptions {
    fn default() -> Self {
        Self {
            threads: 0,
            num_speakers: None,
            threshold: 0.6,
            window_threshold: 0.3,
            window_secs: 300.0,
            step_ratio: 0.1,
        }
    }
}

pub struct Diarizer {
    sd: OfflineSpeakerDiarization,
    emb: SpeakerEmbeddingExtractor,
    config: OfflineSpeakerDiarizationConfig,
}

impl Diarizer {
    pub fn load(segmentation: &Path, embedding: &Path, opts: &DiarizeOptions) -> Result<Self> {
        if !segmentation.is_file() || !embedding.is_file() {
            bail!("speaker detection model files are missing; reinstall the model");
        }
        let threads = super::effective_threads(opts.threads);
        let embedding_config = SpeakerEmbeddingExtractorConfig {
            model: Some(embedding.to_string_lossy().into_owned()),
            num_threads: threads,
            debug: false,
            provider: Some("cpu".into()),
        };
        let config = OfflineSpeakerDiarizationConfig {
            segmentation: OfflineSpeakerSegmentationModelConfig {
                pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                    model: Some(segmentation.to_string_lossy().into_owned()),
                    window_shift_ratio: opts.step_ratio.clamp(0.05, 1.0),
                },
                num_threads: threads,
                debug: false,
                provider: Some("cpu".into()),
            },
            embedding: embedding_config.clone(),
            clustering: FastClusteringConfig {
                num_clusters: -1,
                threshold: opts.threshold,
                compute_confidence: false,
            },
            min_duration_on: 0.3,
            min_duration_off: 0.5,
        };
        let sd = OfflineSpeakerDiarization::create(&config)
            .ok_or_else(|| anyhow!("failed to load the speaker detection models"))?;
        if sd.sample_rate() != TARGET_RATE as i32 {
            bail!(
                "unexpected segmentation model sample rate {}",
                sd.sample_rate()
            );
        }
        let emb = SpeakerEmbeddingExtractor::create(&embedding_config)
            .ok_or_else(|| anyhow!("failed to load the speaker embedding model"))?;
        Ok(Self { sd, emb, config })
    }

    fn set_clusters(&mut self, num_clusters: i32, threshold: f32) {
        self.config.clustering.num_clusters = num_clusters;
        self.config.clustering.threshold = threshold;
        self.sd.set_config(&self.config);
    }

    /// One diarization pass over `samples`; turns in seconds from the start of `samples`.
    fn pass(&self, samples: &[f32]) -> Vec<RawTurn> {
        // pyannote needs at least a little audio; shorter windows have no turns
        if samples.len() < TARGET_RATE as usize {
            return vec![];
        }
        let Some(result) = self.sd.process(samples) else {
            return vec![];
        };
        result
            .sort_by_start_time()
            .into_iter()
            .map(|s| (s.start as f64, s.end as f64, s.speaker))
            .collect()
    }

    /// Voice fingerprint of `samples`, or None when it is too short.
    fn embed(&self, samples: &[f32]) -> Option<Vec<f32>> {
        let stream = self.emb.create_stream()?;
        stream.accept_waveform(TARGET_RATE as i32, samples);
        stream.input_finished();
        if !self.emb.is_ready(&stream) {
            return None;
        }
        self.emb
            .compute(&stream)
            .filter(|v| v.iter().all(|x| x.is_finite()))
    }

    /// Who speaks when in 16 kHz mono `samples`: `(start, end, speaker)` with speakers
    /// numbered from 0. `progress` gets the fraction done after each window.
    pub fn run(
        &mut self,
        samples: &[f32],
        opts: &DiarizeOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<RawTurn>> {
        if opts.window_secs <= 0.0 {
            // sherpa-onnx's own pipeline, including its clustering (for comparison)
            let n = opts.num_speakers.map_or(-1, |n| n as i32);
            self.set_clusters(n, opts.threshold);
            let turns = self.pass(samples);
            progress(1.0);
            return Ok(turns);
        }
        let voices = self.window_voices(samples, opts, cancel, progress)?;
        Ok(speakers::link_windows(
            &voices,
            opts.num_speakers,
            opts.threshold,
        ))
    }

    /// The voices of each window of `samples` with their fingerprints, before linking
    /// ([`speakers::link_windows`]).
    pub fn window_voices(
        &mut self,
        samples: &[f32],
        opts: &DiarizeOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<WindowVoice>> {
        let sr = TARGET_RATE as f64;
        let windows = speakers::windows(samples, opts.window_secs as f64);
        // Within a window the count isn't known (not everyone talks in every window), so
        // windows always estimate it; the known count applies when linking.
        self.set_clusters(-1, opts.window_threshold);
        let total = samples.len().max(1) as f32;
        let mut voices: Vec<WindowVoice> = Vec::new();
        for (w, &(a, b)) in windows.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let offset = a as f64 / sr;
            let turns = self.pass(&samples[a..b]);
            for local in speakers::local_ids(&turns) {
                let mine: Vec<(f64, f64)> = turns
                    .iter()
                    .filter(|t| t.2 == local)
                    .map(|t| (t.0, t.1))
                    .collect();
                let clip = speakers::embedding_clip(&mine, &turns, local, sr, b - a);
                let audio: Vec<f32> = clip
                    .iter()
                    .flat_map(|&(s, e)| &samples[a + s..a + e])
                    .copied()
                    .collect();
                voices.push(WindowVoice {
                    window: w,
                    turns: mine
                        .iter()
                        .map(|&(s, e)| (s + offset, e + offset))
                        .collect(),
                    embedding: self.embed(&audio),
                });
            }
            progress(b as f32 / total);
        }
        Ok(voices)
    }
}
