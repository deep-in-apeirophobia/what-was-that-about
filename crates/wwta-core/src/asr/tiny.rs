//! TinyASR models (CPU, pure Rust): small int4 Zipformers with punctuation and word times.

use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};

use super::{Engine, Progress, TranscribeOptions};
use crate::audio::TARGET_RATE;
use crate::models::ModelSpec;
use crate::types::{Segment, Word};

const RATE: usize = TARGET_RATE as usize;
/// More threads than this don't make it faster (measured: 4 beat 8 and 15 on 8 cores).
const MAX_THREADS: i32 = 4;
/// TinyASR copies the audio it is given, so long recordings go in blocks of up to this length.
const BLOCK: usize = 10 * 60 * RATE;
/// How far before a block's limit to look for a quiet moment to end it.
const CUT_SEARCH: usize = 30 * RATE;

pub struct Tiny {
    models: tinyasr::Models,
    threads: i32,
}

/// The files are installed as downloaded (.gz) and unpacked in memory.
fn gunzip(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(std::io::BufReader::new(file))
        .read_to_end(&mut out)
        .with_context(|| format!("unpacking {}", path.display()))?;
    Ok(out)
}

impl Tiny {
    pub fn load(spec: &ModelSpec, dir: &Path, threads: i32) -> Result<Self> {
        let read = |pat: &str| {
            let name = spec
                .file_named(pat)
                .ok_or_else(|| anyhow!("{} has no {pat} file", spec.name))?;
            gunzip(&dir.join(name))
        };
        let (asr, vad) = (read(".tzf")?, read("silero_vad")?);
        let mut models = tinyasr::Models::load(tinyasr::Files {
            asr: &asr,
            vad: &vad,
        })
        .map_err(|e| anyhow!("failed to load {}: {e}", spec.name))?;
        let threads = threads.clamp(1, MAX_THREADS);
        models.set_threads(threads as usize);
        Ok(Self { models, threads })
    }
}

/// End of the block starting at `from`: the end of the audio, or the middle of the quietest
/// half second shortly before `max` samples, so no word is cut in two.
fn block_end(samples: &[f32], from: usize, max: usize, search: usize) -> usize {
    if samples.len() - from <= max {
        return samples.len();
    }
    let window = RATE / 2;
    let limit = from + max;
    let energy = |s: usize| samples[s..s + window].iter().map(|x| x * x).sum::<f32>();
    (limit - search..=limit - window)
        .step_by(RATE / 10)
        .min_by(|&a, &b| energy(a).total_cmp(&energy(b)))
        .map_or(limit, |s| s + window / 2)
}

/// One recognized piece as a segment, `offset` seconds into the recording.
fn segment(piece: Vec<tinyasr::Word>, offset: f64) -> Option<Segment> {
    let mut words: Vec<Word> = Vec::with_capacity(piece.len());
    for w in piece {
        let text = w.text.trim();
        if text.is_empty() {
            continue;
        }
        let end = offset + w.end as f64;
        match words.last_mut() {
            // written without a space before it: part of the previous word
            Some(prev) if w.join => {
                prev.text.push_str(text);
                prev.end = end;
            }
            _ => words.push(Word {
                start: offset + w.start as f64,
                end,
                text: text.to_string(),
            }),
        }
    }
    Some(Segment {
        id: 0,
        start: words.first()?.start,
        end: words.last()?.end,
        text: crate::text::join_words(words.iter().map(|w| w.text.as_str())),
        words,
        original_text: None,
        speaker: None,
    })
}

impl Engine for Tiny {
    fn device(&self) -> String {
        format!("CPU · {} threads", self.threads)
    }

    fn finds_speech(&self) -> bool {
        true
    }

    /// Ignores `regions`: TinyASR finds speech and sentence ends with its own VAD.
    fn transcribe(
        &mut self,
        samples: &[f32],
        _regions: &[(usize, usize)],
        opts: &TranscribeOptions,
        cancel: &Arc<AtomicBool>,
        progress: &mut Progress<'_>,
    ) -> Result<Vec<Segment>> {
        let mut out = Vec::new();
        let mut from = 0;
        while from < samples.len() {
            let to = block_end(samples, from, BLOCK, CUT_SEARCH);
            let offset = from as f64 / RATE as f64;
            let mut pieces = tinyasr::Transcription::new(
                &self.models,
                &samples[from..to],
                &[opts.language.as_str()],
                tinyasr::DEFAULT_BEAM,
            );
            loop {
                let piece = pieces.next();
                // checked after the search for more speech, which can take a while in silence
                if cancel.load(Ordering::Relaxed) {
                    bail!("cancelled");
                }
                let Some(piece) = piece else { break };
                let done = from + (pieces.position() as f64 * RATE as f64) as usize;
                let new: Vec<Segment> = segment(piece, offset).into_iter().collect();
                out.extend(new.iter().cloned());
                progress(done.min(to) as f32 / samples.len() as f32, new);
            }
            from = to;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_end_in_a_quiet_moment() {
        // 10 s of tone with silence from 6.0 to 7.0 s
        let mut x: Vec<f32> = (0..10 * RATE).map(|i| (i as f32 * 0.3).sin()).collect();
        x[6 * RATE..7 * RATE].fill(0.0);
        let end = block_end(&x, 0, 8 * RATE, 4 * RATE);
        assert!((6 * RATE..7 * RATE).contains(&end), "{end}");
        // the rest fits in one block
        assert_eq!(block_end(&x, end, 8 * RATE, 4 * RATE), x.len());
    }

    #[test]
    fn pieces_become_segments_in_recording_time() {
        let w = |text: &str, start, end, join| tinyasr::Word {
            text: text.into(),
            start,
            end,
            join,
        };
        let s = segment(
            vec![
                w("سلام", 0.5, 1.0, false),
                w("دنیا", 1.0, 1.5, false),
                w(".", 1.5, 1.5, true),
            ],
            600.0,
        )
        .unwrap();
        assert_eq!(s.text, "سلام دنیا.");
        assert_eq!((s.start, s.end, s.words.len()), (600.5, 601.5, 2));
        assert!(segment(vec![w(" ", 0.0, 0.1, false)], 0.0).is_none());
    }
}
