//! sherpa-onnx models (CPU): NeMo CTC (Shenava, Parakeet-ja), transducers (Parakeet TDT,
//! zipformer), FireRedASR, Qwen3-ASR and Cohere Transcribe.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use sherpa_onnx::{
    OfflineCohereTranscribeModelConfig, OfflineFireRedAsrModelConfig,
    OfflineNemoEncDecCtcModelConfig, OfflineQwen3ASRModelConfig, OfflineRecognizer,
    OfflineRecognizerConfig, OfflineTransducerModelConfig,
};

use super::{Engine, Progress, TranscribeOptions};
use crate::audio::TARGET_RATE;
use crate::chunking::{merge_regions, words_from_pieces};
use crate::models::{ModelKind, ModelSpec};
use crate::types::Segment;

pub struct Sherpa {
    rec: OfflineRecognizer,
    threads: i32,
    /// Longest window handed to the model at once, in seconds.
    window_secs: usize,
}

impl Sherpa {
    /// Load the model installed in `dir`, decoding in `language` where the model takes one.
    pub fn load(spec: &ModelSpec, dir: &Path, language: &str, threads: i32) -> Result<Self> {
        let file = |pat: &str| -> Result<String> {
            let name = spec
                .file_named(pat)
                .ok_or_else(|| anyhow!("{} has no {pat} file", spec.name))?;
            let p = dir.join(name);
            if !p.is_file() {
                bail!("{} model files are missing; reinstall the model", spec.name);
            }
            Ok(p.to_string_lossy().into_owned())
        };
        let mut config = OfflineRecognizerConfig::default();
        if spec.kind != ModelKind::SherpaQwen3 {
            config.model_config.tokens = Some(file("tokens")?);
        }
        let window_secs = match spec.kind {
            ModelKind::SherpaNemoCtc => {
                config.model_config.nemo_ctc = OfflineNemoEncDecCtcModelConfig {
                    model: Some(file(".onnx")?),
                };
                12
            }
            ModelKind::SherpaTransducer => {
                config.model_config.transducer = OfflineTransducerModelConfig {
                    encoder: Some(file("encoder")?),
                    decoder: Some(file("decoder")?),
                    joiner: Some(file("joiner")?),
                };
                20
            }
            ModelKind::SherpaFireRed => {
                config.model_config.fire_red_asr = OfflineFireRedAsrModelConfig {
                    encoder: Some(file("encoder")?),
                    decoder: Some(file("decoder")?),
                };
                // No word timings: shorter windows keep segments sentence-sized (and FireRedASR
                // hallucinates on inputs over ~60 s).
                10
            }
            ModelKind::SherpaQwen3 => {
                let tokenizer = file("tokenizer/")?;
                let tokenizer_dir = Path::new(&tokenizer)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned());
                config.model_config.qwen3_asr = OfflineQwen3ASRModelConfig {
                    conv_frontend: Some(file("conv_frontend")?),
                    encoder: Some(file("encoder")?),
                    decoder: Some(file("decoder")?),
                    tokenizer: tokenizer_dir,
                    max_total_len: 1024,
                    max_new_tokens: 512,
                    ..Default::default()
                };
                // no word timings: shorter windows keep segments sentence-sized
                12
            }
            ModelKind::SherpaCohere => {
                config.model_config.cohere_transcribe = OfflineCohereTranscribeModelConfig {
                    encoder: Some(file("encoder")?),
                    decoder: Some(file("decoder")?),
                    language: Some(language.into()),
                    use_punct: true,
                    use_itn: true,
                };
                // no word timings: shorter windows keep segments sentence-sized
                12
            }
            ModelKind::WhisperHf | ModelKind::WhisperGgml => {
                bail!("{} is a whisper.cpp model", spec.name)
            }
            ModelKind::TinyAsr => bail!("{} is a TinyASR model", spec.name),
            ModelKind::SpeakerEmbedding => {
                bail!("{} is a speaker model, not a speech recognizer", spec.name)
            }
        };
        config.model_config.num_threads = threads;
        config.model_config.provider = Some("cpu".into());
        config.feat_config.sample_rate = TARGET_RATE as i32;
        config.feat_config.feature_dim = 80;
        config.decoding_method = Some("greedy_search".into());
        let rec = OfflineRecognizer::create(&config)
            .ok_or_else(|| anyhow!("failed to load {} (are the model files valid?)", spec.name))?;
        Ok(Self {
            rec,
            threads,
            window_secs,
        })
    }
}

impl Engine for Sherpa {
    fn device(&self) -> String {
        format!("CPU · {} threads", self.threads)
    }

    fn transcribe(
        &mut self,
        samples: &[f32],
        regions: &[(usize, usize)],
        _opts: &TranscribeOptions,
        cancel: &Arc<AtomicBool>,
        progress: &mut Progress<'_>,
    ) -> Result<Vec<Segment>> {
        let sr = TARGET_RATE as f64;
        // Merge nearby speech into windows of up to `window_secs` (more context, fewer
        // fragments); sentence splitting at pauses happens afterwards using the word timings.
        let regions = merge_regions(
            regions,
            samples.len(),
            self.window_secs * TARGET_RATE as usize,
            TARGET_RATE as usize / 4,
        );
        let regions = regions.as_slice();
        // Trailing silence lets the limited-context conformer flush its last frames,
        // otherwise final syllables get dropped.
        let tail = vec![0f32; TARGET_RATE as usize / 2];
        let total: usize = regions.iter().map(|(s, e)| e - s).sum::<usize>().max(1);
        let mut done = 0usize;
        let mut out = Vec::new();
        for batch in regions.chunks(4) {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let streams: Vec<_> = batch
                .iter()
                .map(|&(s, e)| {
                    let st = self.rec.create_stream();
                    let mut buf = Vec::with_capacity(e - s + tail.len());
                    buf.extend_from_slice(&samples[s..e]);
                    buf.extend_from_slice(&tail);
                    st.accept_waveform(TARGET_RATE as i32, &buf);
                    st
                })
                .collect();
            let refs: Vec<_> = streams.iter().collect();
            self.rec.decode_multiple_streams(&refs);
            let mut new = Vec::new();
            for (st, &(s, e)) in streams.iter().zip(batch) {
                done += e - s;
                let Some(r) = st.get_result() else { continue };
                let text = r.text.trim().to_string();
                if text.is_empty() {
                    continue;
                }
                let start = s as f64 / sr;
                let end = e as f64 / sr;
                let words = match &r.timestamps {
                    Some(ts) if ts.len() == r.tokens.len() => {
                        words_from_pieces(&r.tokens, ts, start, end)
                    }
                    _ => vec![],
                };
                new.push(Segment {
                    id: 0,
                    start,
                    end,
                    text,
                    words,
                    original_text: None,
                    speaker: None,
                });
            }
            out.extend(new.iter().cloned());
            progress(done as f32 / total as f32, new);
        }
        Ok(out)
    }
}
