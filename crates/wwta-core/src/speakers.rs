//! Speaker turns from speaker detection and how they attach to the transcript.
//!
//! Who speaks when is stored as time ranges ([`SpeakerTurn`]), not per segment, so it
//! survives text edits, AI fixes and re-transcription: segments get their speaker by
//! overlap with the turns whenever the transcript or the turns change.

use std::collections::HashMap;

use crate::types::{Analysis, Chapter, Segment, SpeakerTurn, Word};

/// Diarizer output: `(start, end, cluster)` in seconds.
pub type RawTurn = (f64, f64, i32);

/// Turns of the same speaker closer than this are joined.
const JOIN_GAP_SECS: f64 = 0.5;
/// A segment or word outside every turn takes the nearest turn up to this far away.
const NEAREST_SECS: f64 = 1.0;
/// A speaker change inside a segment splits it only when both sides have at least this
/// much speech and [`MIN_PIECE_WORDS`] words; shorter runs are attributed to a neighbor.
const MIN_PIECE_SECS: f64 = 1.0;
const MIN_PIECE_WORDS: usize = 2;

/// Clean raw diarizer output `(start, end, cluster)`: drop empty turns, number speakers
/// 1, 2, 3… in order of first appearance and join a speaker's turns across short gaps.
pub fn normalize_turns(raw: &[RawTurn]) -> Vec<SpeakerTurn> {
    let mut raw: Vec<RawTurn> = raw
        .iter()
        .copied()
        .filter(|(s, e, _)| s.is_finite() && e.is_finite() && e > s)
        .collect();
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ids: HashMap<i32, u32> = HashMap::new();
    let mut out: Vec<SpeakerTurn> = Vec::new();
    for (start, end, cluster) in raw {
        let next = ids.len() as u32 + 1;
        let speaker = *ids.entry(cluster).or_insert(next);
        // the speaker's latest turn, if nobody else started talking since
        let last_own = out.iter().rposition(|t| t.speaker == speaker);
        let interrupted = last_own.is_some_and(|i| out[i + 1..].iter().any(|t| t.end > out[i].end));
        match last_own {
            Some(i) if !interrupted && start - out[i].end <= JOIN_GAP_SECS => {
                out[i].end = out[i].end.max(end);
            }
            _ => out.push(SpeakerTurn {
                start,
                end,
                speaker,
            }),
        }
    }
    out
}

/// Seconds of speech per speaker.
pub fn talk_time(turns: &[SpeakerTurn]) -> HashMap<u32, f64> {
    let mut m = HashMap::new();
    for t in turns {
        *m.entry(t.speaker).or_insert(0.0) += t.end - t.start;
    }
    m
}

fn overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    (a1.min(b1) - a0.max(b0)).max(0.0)
}

/// Map the speakers of a new detection run onto the previous run's ids, so names the user
/// gave survive running detection again. A new speaker takes the old id it shares the most
/// time with (each old id at most once, when they share at least a third of the new
/// speaker's time); the rest get fresh ids. Returns new id → final id.
pub fn match_previous(new: &[SpeakerTurn], old: &[SpeakerTurn]) -> HashMap<u32, u32> {
    let mut shared: HashMap<(u32, u32), f64> = HashMap::new();
    for a in new {
        for b in old {
            let o = overlap(a.start, a.end, b.start, b.end);
            if o > 0.0 {
                *shared.entry((a.speaker, b.speaker)).or_insert(0.0) += o;
            }
        }
    }
    let talk = talk_time(new);
    let mut pairs: Vec<((u32, u32), f64)> = shared.into_iter().collect();
    pairs.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut map: HashMap<u32, u32> = HashMap::new();
    let mut taken: Vec<u32> = Vec::new();
    for ((n, o), secs) in pairs {
        if map.contains_key(&n) || taken.contains(&o) || secs * 3.0 < talk[&n] {
            continue;
        }
        map.insert(n, o);
        taken.push(o);
    }
    let mut ids: Vec<u32> = talk.keys().copied().collect();
    ids.sort();
    let mut next = old
        .iter()
        .map(|t| t.speaker)
        .chain(taken.iter().copied())
        .max()
        .unwrap_or(0);
    for n in ids {
        map.entry(n).or_insert_with(|| {
            next += 1;
            next
        });
    }
    map
}

/// The speaker of a time span: the one with the most overlap, else the nearest turn
/// within [`NEAREST_SECS`].
pub fn speaker_at(turns: &[SpeakerTurn], start: f64, end: f64) -> Option<u32> {
    let mut by: Vec<(u32, f64)> = Vec::new();
    for t in turns {
        let o = overlap(start, end, t.start, t.end);
        if o > 0.0 {
            match by.iter_mut().find(|(s, _)| *s == t.speaker) {
                Some(e) => e.1 += o,
                None => by.push((t.speaker, o)),
            }
        }
    }
    if let Some((s, _)) = by
        .iter()
        .copied()
        .reduce(|a, b| if b.1 > a.1 { b } else { a })
    {
        return Some(s);
    }
    turns
        .iter()
        .map(|t| {
            let gap = if t.end <= start {
                start - t.end
            } else {
                t.start - end
            };
            (gap, t.speaker)
        })
        .filter(|(gap, _)| *gap <= NEAREST_SECS)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, s)| s)
}

/// Words of an unedited segment: its text is exactly the words joined by spaces (as
/// [`crate::text::split_segments`] produces), so it can be cut between words.
fn splittable(seg: &Segment) -> bool {
    seg.words.len() >= 2 * MIN_PIECE_WORDS
        && seg.original_text.is_none()
        && seg
            .words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            == seg.text
}

/// Runs of consecutive words with the same speaker, short runs folded into a neighbor.
fn speaker_runs(words: &[Word], turns: &[SpeakerTurn]) -> Vec<(Option<u32>, Vec<Word>)> {
    let mut runs: Vec<(Option<u32>, Vec<Word>)> = Vec::new();
    let spoken: Vec<Option<u32>> = words
        .iter()
        .map(|w| speaker_at(turns, w.start, w.end.max(w.start + 0.01)))
        .collect();
    // a word outside every turn belongs to whoever spoke before it (or after, at the start)
    let first = spoken.iter().flatten().next().copied();
    let mut prev = first;
    for (w, s) in words.iter().zip(spoken) {
        let s = s.or(prev);
        prev = s;
        match runs.last_mut() {
            Some((cur, ws)) if *cur == s => ws.push(w.clone()),
            _ => runs.push((s, vec![w.clone()])),
        }
    }
    let short = |ws: &[Word]| {
        ws.len() < MIN_PIECE_WORDS || ws.last().unwrap().end - ws[0].start < MIN_PIECE_SECS
    };
    // fold the shortest short run into its longer neighbor until none is left
    loop {
        if runs.len() < 2 {
            break;
        }
        let Some(i) = (0..runs.len())
            .filter(|&i| short(&runs[i].1))
            .min_by_key(|&i| runs[i].1.len())
        else {
            break;
        };
        let into = if i == 0 {
            1
        } else if i + 1 == runs.len() || runs[i - 1].1.len() >= runs[i + 1].1.len() {
            i - 1
        } else {
            i + 1
        };
        let (_, ws) = runs.remove(i);
        let target = if into > i { into - 1 } else { into };
        if into > i {
            let mut merged = ws;
            merged.append(&mut runs[target].1);
            runs[target].1 = merged;
        } else {
            runs[target].1.extend(ws);
        }
        // neighbors with the same speaker become one run
        let mut j = 1;
        while j < runs.len() {
            if runs[j].0 == runs[j - 1].0 {
                let (_, mut ws) = runs.remove(j);
                runs[j - 1].1.append(&mut ws);
            } else {
                j += 1;
            }
        }
    }
    runs
}

/// Give every segment its speaker from `turns`. With `split`, an unedited segment with
/// word timings that clearly spans a speaker change is cut there; ids are then renumbered,
/// so only split while nothing refers to segment ids yet. Returns the segments and
/// whether any were split.
pub fn assign(segs: Vec<Segment>, turns: &[SpeakerTurn], split: bool) -> (Vec<Segment>, bool) {
    let mut turns = turns.to_vec();
    turns.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out = Vec::with_capacity(segs.len());
    let mut was_split = false;
    for mut seg in segs {
        if turns.is_empty() {
            seg.speaker = None;
            out.push(seg);
            continue;
        }
        if split && splittable(&seg) {
            let runs = speaker_runs(&seg.words, &turns);
            if runs.len() > 1 {
                was_split = true;
                let n = runs.len();
                for (k, (speaker, words)) in runs.into_iter().enumerate() {
                    out.push(Segment {
                        id: 0,
                        start: if k == 0 { seg.start } else { words[0].start },
                        end: if k + 1 == n {
                            seg.end
                        } else {
                            words.last().unwrap().end
                        },
                        text: words
                            .iter()
                            .map(|w| w.text.as_str())
                            .collect::<Vec<_>>()
                            .join(" "),
                        words,
                        original_text: None,
                        speaker,
                    });
                }
                continue;
            }
        }
        seg.speaker = speaker_at(&turns, seg.start, seg.end);
        out.push(seg);
    }
    if was_split {
        for (i, s) in out.iter_mut().enumerate() {
            s.id = i as u32;
        }
    }
    (out, was_split)
}

/// Join consecutive turns of the same speaker that touch or overlap (after a merge or a
/// reassignment), sorted by start.
pub fn join_turns(mut turns: Vec<SpeakerTurn>) -> Vec<SpeakerTurn> {
    turns.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out: Vec<SpeakerTurn> = Vec::with_capacity(turns.len());
    for t in turns {
        match out.last_mut() {
            Some(p) if p.speaker == t.speaker && t.start <= p.end + 1e-6 => {
                p.end = p.end.max(t.end)
            }
            _ => out.push(t),
        }
    }
    out
}

/// Give `[start, end]` to `speaker`: other turns are cut back around it.
pub fn reassign_span(
    turns: &[SpeakerTurn],
    start: f64,
    end: f64,
    speaker: u32,
) -> Vec<SpeakerTurn> {
    let mut out = Vec::with_capacity(turns.len() + 2);
    for t in turns {
        if t.end <= start || t.start >= end {
            out.push(*t);
            continue;
        }
        if t.start < start {
            out.push(SpeakerTurn { end: start, ..*t });
        }
        if t.end > end {
            out.push(SpeakerTurn { start: end, ..*t });
        }
    }
    out.push(SpeakerTurn {
        start,
        end,
        speaker,
    });
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

// ------------------------------------------------------------------ speaker scope

/// Whether a reader limited to `scope` (speaker ids; empty = everyone) may see `seg`.
/// Segments without a speaker are outside every scope.
pub fn in_scope(scope: &[u32], seg: &Segment) -> bool {
    scope.is_empty() || seg.speaker.is_some_and(|s| scope.contains(&s))
}

/// Whether a scoped reader may see a note on `[start, end]`: it must cover at least one
/// segment the reader may see.
pub fn note_in_scope(scope: &[u32], segs: &[Segment], start: f64, end: f64) -> bool {
    scope.is_empty()
        || segs
            .iter()
            .any(|s| in_scope(scope, s) && s.end > start + 0.05 && s.start < end - 0.05)
}

/// What of an AI analysis a scoped reader may see: chapter titles and ranges. The
/// summary, key points, chapter summaries, topics and action items draw on everyone's
/// words.
pub fn scoped_analysis(a: &Analysis) -> Analysis {
    Analysis {
        title: a.title.clone(),
        chapters: a
            .chapters
            .iter()
            .map(|c| Chapter {
                title: c.title.clone(),
                start_segment: c.start_segment,
                end_segment: c.end_segment,
                start: c.start,
                end: c.end,
                ..Default::default()
            })
            .collect(),
        model: a.model.clone(),
        language: a.language.clone(),
        created_at: a.created_at.clone(),
        ..Default::default()
    }
}

// ------------------------------------------------------------------ long recordings

/// Speech per voice used for its embedding when linking windows.
const CLIP_SECS: f64 = 30.0;
/// Window boundaries move up to this far to land in the quietest moment nearby.
const CUT_SEARCH_SECS: f64 = 15.0;

/// Split `samples` (16 kHz) into windows of about `window_secs`, cut at the quietest
/// 100 ms near each boundary so a cut rarely falls inside a word. One window when the
/// recording is short or `window_secs` is 0.
pub fn windows(samples: &[f32], window_secs: f64) -> Vec<(usize, usize)> {
    let sr = crate::audio::TARGET_RATE as f64;
    let n = samples.len();
    if window_secs <= 0.0 || (n as f64) < window_secs * 1.5 * sr {
        return vec![(0, n)];
    }
    let frame = (sr / 10.0) as usize;
    let energy = |i: usize| -> f32 {
        samples[i * frame..((i + 1) * frame).min(n)]
            .iter()
            .map(|x| x * x)
            .sum()
    };
    let mut cuts = vec![0usize];
    let step = (window_secs * sr) as usize;
    // at most a quarter window, so the search never reaches back past the previous cut
    let search = (CUT_SEARCH_SECS.min(window_secs / 4.0) * sr) as usize / frame;
    let mut nominal = step;
    while nominal + step / 2 < n {
        let center = nominal / frame;
        let best = (center.saturating_sub(search)..=(center + search).min(n / frame - 1))
            .min_by(|&a, &b| energy(a).total_cmp(&energy(b)))
            .unwrap_or(center);
        cuts.push(best * frame + frame / 2);
        nominal = best * frame + step;
    }
    cuts.push(n);
    cuts.windows(2).map(|w| (w[0], w[1])).collect()
}

/// The cluster ids in `turns`, in order of first appearance.
pub fn local_ids(turns: &[RawTurn]) -> Vec<i32> {
    let mut ids = Vec::new();
    for t in turns {
        if !ids.contains(&t.2) {
            ids.push(t.2);
        }
    }
    ids
}

/// Sample ranges (within a window of `len` samples) to compute one voice's embedding
/// from: its turns minus the times someone else talks too, longest first, up to
/// [`CLIP_SECS`].
pub fn embedding_clip(
    mine: &[(f64, f64)],
    all: &[RawTurn],
    me: i32,
    sr: f64,
    len: usize,
) -> Vec<(usize, usize)> {
    let mut solo: Vec<(f64, f64)> = Vec::new();
    for &(s, e) in mine {
        let mut pieces = vec![(s, e)];
        for o in all.iter().filter(|t| t.2 != me && t.0 < e && t.1 > s) {
            pieces = pieces
                .into_iter()
                .flat_map(|(a, b)| {
                    [(a, b.min(o.0)), (a.max(o.1), b)]
                        .into_iter()
                        .filter(|(x, y)| y - x > 0.3)
                        .collect::<Vec<_>>()
                })
                .collect();
        }
        solo.extend(pieces);
    }
    if solo.is_empty() {
        solo = mine.to_vec();
    }
    solo.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
    let mut out = Vec::new();
    let mut have = 0.0;
    for (s, e) in solo {
        if have >= CLIP_SECS {
            break;
        }
        let e = e.min(s + CLIP_SECS - have);
        have += e - s;
        let a = ((s * sr) as usize).min(len);
        let b = ((e * sr) as usize).min(len);
        if b > a {
            out.push((a, b));
        }
    }
    out.sort();
    out
}

/// One voice found in one window of a long recording.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WindowVoice {
    pub window: usize,
    /// In seconds from the start of the recording.
    pub turns: Vec<(f64, f64)>,
    /// None when the voice had too little speech for a fingerprint.
    pub embedding: Option<Vec<f32>>,
}

fn cosine_distance(a: &[f32], b: &[f32]) -> f64 {
    1.0 - crate::search::cosine(a, b) as f64
}

/// A group of voices with less speech than this (or than [`MIN_SPEAKER_SHARE`] of all
/// speech) is a fragment, not a speaker of its own: it doesn't count towards a known
/// speaker count and finally joins the nearest speaker.
const MIN_SPEAKER_SECS: f64 = 8.0;
const MIN_SPEAKER_SHARE: f64 = 0.04;

/// Group the voices of all windows into speakers: average-linkage clustering on cosine
/// distance, joining while the closest groups are nearer than `threshold`. Each window's
/// clustering errs on the side of splitting one voice in two, so voices of the same window
/// may join too. Small fragments then join the nearest speaker. Voices without an embedding
/// are dropped (their stretches take the nearest speaker when segments are assigned).
///
/// With a known count `num_speakers` = K, groups join until K are left. Once K groups have
/// real speech, two of them never join: only fragments do, so the result has exactly K
/// speakers (fewer only when there are fewer voices).
pub fn link_windows(
    voices: &[WindowVoice],
    num_speakers: Option<u32>,
    threshold: f32,
) -> Vec<RawTurn> {
    let usable: Vec<&WindowVoice> = voices.iter().filter(|v| v.embedding.is_some()).collect();
    let talk: Vec<f64> = usable
        .iter()
        .map(|v| v.turns.iter().map(|(s, e)| e - s).sum())
        .collect();
    let dist: Vec<Vec<f64>> = usable
        .iter()
        .map(|a| {
            usable
                .iter()
                .map(|b| {
                    cosine_distance(a.embedding.as_ref().unwrap(), b.embedding.as_ref().unwrap())
                })
                .collect()
        })
        .collect();
    let linkage = |a: &[usize], b: &[usize]| -> f64 {
        let sum: f64 = a
            .iter()
            .flat_map(|&i| b.iter().map(move |&j| (i, j)))
            .map(|(i, j)| dist[i][j])
            .sum();
        sum / (a.len() * b.len()) as f64
    };
    let secs = |c: &[usize]| -> f64 { c.iter().map(|&i| talk[i]).sum() };
    let min_secs = MIN_SPEAKER_SECS.max(talk.iter().sum::<f64>() * MIN_SPEAKER_SHARE);
    // clusters as lists of indexes into `usable`
    let mut clusters: Vec<Vec<usize>> = (0..usable.len()).map(|i| vec![i]).collect();
    let target = num_speakers.map(|n| n.max(1) as usize);
    loop {
        if clusters.len() < 2 || target.is_some_and(|t| clusters.len() <= t) {
            break;
        }
        let big: Vec<bool> = clusters.iter().map(|c| secs(c) >= min_secs).collect();
        // with K known and K real speakers found, only fragments may still join
        let keep_big = target.is_some_and(|t| big.iter().filter(|&&b| b).count() <= t);
        let mut best = (f64::MAX, 0, 0);
        for i in 0..clusters.len() {
            for j in i + 1..clusters.len() {
                if keep_big && big[i] && big[j] {
                    continue;
                }
                let d = linkage(&clusters[i], &clusters[j]);
                if d < best.0 {
                    best = (d, i, j);
                }
            }
        }
        let (d, i, j) = best;
        if d == f64::MAX || (target.is_none() && d > threshold as f64) {
            break;
        }
        let merged = clusters.remove(j);
        clusters[i].extend(merged);
    }
    // fragments join the nearest speaker; with K known the K groups left are the speakers
    let (big, small): (Vec<Vec<usize>>, Vec<Vec<usize>>) = clusters
        .into_iter()
        .partition(|c| target.is_some() || secs(c) >= min_secs);
    let mut clusters = big;
    if clusters.is_empty() {
        clusters = small;
    } else {
        for f in small {
            let nearest = (0..clusters.len())
                .min_by(|&a, &b| linkage(&f, &clusters[a]).total_cmp(&linkage(&f, &clusters[b])))
                .unwrap();
            clusters[nearest].extend(f);
        }
    }
    let mut out: Vec<RawTurn> = Vec::new();
    for (c, members) in clusters.iter().enumerate() {
        for &m in members {
            out.extend(usable[m].turns.iter().map(|&(s, e)| (s, e, c as i32)));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(start: f64, end: f64, speaker: u32) -> SpeakerTurn {
        SpeakerTurn {
            start,
            end,
            speaker,
        }
    }

    fn words(spec: &[(f64, f64, &str)]) -> Vec<Word> {
        spec.iter()
            .map(|&(start, end, text)| Word {
                start,
                end,
                text: text.into(),
            })
            .collect()
    }

    fn seg(id: u32, start: f64, end: f64, text: &str, w: Vec<Word>) -> Segment {
        Segment {
            id,
            start,
            end,
            text: text.into(),
            words: w,
            original_text: None,
            speaker: None,
        }
    }

    #[test]
    fn normalizes_numbering_and_joins_short_gaps() {
        let turns = normalize_turns(&[
            (5.0, 8.0, 0),
            (0.0, 2.0, 3),
            (2.3, 4.0, 3), // same speaker after a short pause: joined
            (8.2, 9.0, 3), // after speaker 0 talked: a new turn
            (9.0, 9.0, 1), // empty
        ]);
        assert_eq!(
            turns,
            vec![turn(0.0, 4.0, 1), turn(5.0, 8.0, 2), turn(8.2, 9.0, 1)]
        );
    }

    #[test]
    fn segments_take_the_speaker_they_overlap_most() {
        let turns = vec![turn(0.0, 4.0, 1), turn(4.0, 10.0, 2)];
        assert_eq!(speaker_at(&turns, 3.0, 6.0), Some(2));
        assert_eq!(speaker_at(&turns, 0.5, 4.5), Some(1));
        // just outside every turn: the nearest one, up to a second away
        assert_eq!(speaker_at(&turns, 10.5, 12.0), Some(2));
        assert_eq!(speaker_at(&turns, 12.0, 13.0), None);
        assert_eq!(speaker_at(&[], 0.0, 1.0), None);
    }

    #[test]
    fn splits_a_segment_at_a_clear_speaker_change() {
        let w = words(&[
            (0.0, 0.5, "سلام"),
            (0.6, 1.0, "خوبی"),
            (1.1, 1.6, "چه"),
            (2.0, 2.5, "ممنون"),
            (2.6, 3.0, "خوبم"),
            (3.1, 3.6, "تو"),
        ]);
        let s = seg(0, 0.0, 3.7, "سلام خوبی چه ممنون خوبم تو", w);
        let next = seg(1, 4.0, 5.0, "بعدی", vec![]);
        let turns = vec![turn(0.0, 1.7, 1), turn(1.9, 3.8, 2), turn(3.9, 5.0, 1)];
        let (out, split) = assign(vec![s.clone(), next.clone()], &turns, true);
        assert!(split);
        assert_eq!(out.len(), 3);
        assert_eq!(
            out.iter()
                .map(|s| (s.id, s.text.as_str(), s.speaker))
                .collect::<Vec<_>>(),
            vec![
                (0, "سلام خوبی چه", Some(1)),
                (1, "ممنون خوبم تو", Some(2)),
                (2, "بعدی", Some(1))
            ]
        );
        assert_eq!((out[0].start, out[0].end), (0.0, 1.6));
        assert_eq!((out[1].start, out[1].end), (2.0, 3.7));

        // without splitting (ids in use), the majority speaker wins
        let (kept, split) = assign(vec![s.clone(), next.clone()], &turns, false);
        assert!(!split);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].speaker, Some(2));

        // an edited segment can't be cut between words
        let mut edited = s;
        edited.text = "سلام، خوبی؟ ممنون".into();
        let (out, split) = assign(vec![edited], &turns, true);
        assert!(!split);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn a_short_interjection_does_not_split() {
        let w = words(&[
            (0.0, 0.5, "a"),
            (0.6, 1.0, "b"),
            (1.1, 1.5, "c"), // speaker 2 says one word
            (1.6, 2.0, "d"),
            (2.1, 2.6, "e"),
        ]);
        let s = seg(0, 0.0, 2.6, "a b c d e", w);
        let turns = vec![turn(0.0, 1.05, 1), turn(1.05, 1.55, 2), turn(1.55, 3.0, 1)];
        let (out, split) = assign(vec![s], &turns, true);
        assert!(!split);
        assert_eq!(out[0].speaker, Some(1));
    }

    #[test]
    fn reruns_keep_old_ids_where_voices_match() {
        let old = vec![turn(0.0, 10.0, 1), turn(10.0, 20.0, 2), turn(20.0, 30.0, 3)];
        // the new run found the same voices in another order, merged two and found a new one
        let new = vec![turn(0.0, 10.0, 2), turn(10.0, 30.0, 1), turn(30.0, 40.0, 3)];
        let m = match_previous(&new, &old);
        assert_eq!(m[&2], 1);
        assert_eq!(m[&1], 2); // shares 10 s with old 2 and 10 s with old 3; 2 sorts first
        assert_eq!(m[&3], 4); // new voice: a fresh id after the old ones
        assert!(match_previous(&new, &[]).iter().all(|(a, b)| a == b));
    }

    #[test]
    fn reassigning_a_span_cuts_other_turns() {
        let turns = vec![turn(0.0, 10.0, 1), turn(10.0, 20.0, 2)];
        let out = reassign_span(&turns, 8.0, 12.0, 3);
        assert_eq!(
            out,
            vec![turn(0.0, 8.0, 1), turn(8.0, 12.0, 3), turn(12.0, 20.0, 2)]
        );
        assert_eq!(speaker_at(&out, 8.0, 12.0), Some(3));
        assert_eq!(talk_time(&out)[&3], 4.0);
    }

    #[test]
    fn joins_touching_turns_of_one_speaker() {
        let joined = join_turns(vec![
            turn(4.0, 6.0, 1),
            turn(0.0, 4.0, 1),
            turn(6.0, 8.0, 2),
            turn(8.5, 9.0, 2),
        ]);
        assert_eq!(
            joined,
            vec![turn(0.0, 6.0, 1), turn(6.0, 8.0, 2), turn(8.5, 9.0, 2)]
        );
    }

    #[test]
    fn long_recordings_are_cut_in_quiet_moments() {
        let sr = crate::audio::TARGET_RATE as usize;
        assert_eq!(windows(&vec![0.1; 60 * sr], 300.0), vec![(0, 60 * sr)]);
        assert_eq!(windows(&vec![0.1; 60 * sr], 0.0).len(), 1);
        // 22 s of "speech" with a silent second at 9.5 s; windows of 10 s look ±2.5 s around
        let mut x = vec![0.1f32; 22 * sr];
        x[9 * sr + sr / 2..10 * sr + sr / 2].fill(0.0);
        let w = windows(&x, 10.0);
        assert_eq!(w.len(), 2, "{w:?}");
        let cut = w[0].1;
        assert!(cut > 9 * sr + sr / 2 && cut < 10 * sr + sr / 2, "{cut}");
        assert_eq!((w[0].0, w[1].0, w[1].1), (0, cut, 22 * sr));
    }

    #[test]
    fn embedding_clips_skip_overlapped_speech() {
        let all = vec![(0.0, 4.0, 0), (3.0, 5.0, 1), (6.0, 7.0, 0)];
        let clip = embedding_clip(&[(0.0, 4.0), (6.0, 7.0)], &all, 0, 10.0, 100);
        // 0-3 s alone (3.0-4.0 overlaps speaker 1), then 6-7 s
        assert_eq!(clip, vec![(0, 30), (60, 70)]);
        // a voice that only ever overlaps uses its turns as they are
        let clip = embedding_clip(&[(3.0, 4.0)], &[(0.0, 5.0, 1), (3.0, 4.0, 0)], 0, 10.0, 100);
        assert_eq!(clip, vec![(30, 40)]);
    }

    fn voice(window: usize, at: f64, emb: Option<Vec<f32>>) -> WindowVoice {
        WindowVoice {
            window,
            turns: vec![(at, at + 10.0)],
            embedding: emb,
        }
    }

    #[test]
    fn links_voices_across_windows() {
        let a = || Some(vec![1.0, 0.0, 0.1]);
        let b = || Some(vec![0.0, 1.0, 0.1]);
        let a2 = || Some(vec![0.9, 0.1, 0.0]);
        let voices = vec![
            voice(0, 0.0, a()),
            voice(0, 20.0, b()),
            voice(1, 100.0, b()),
            voice(1, 120.0, a2()),
            voice(1, 140.0, None),
        ];
        let turns = link_windows(&voices, None, 0.5);
        let ids: Vec<i32> = turns.iter().map(|t| t.2).collect();
        assert_eq!(turns.len(), 4); // the voice without a fingerprint is dropped
        assert_eq!(ids[0], ids[3]);
        assert_eq!(ids[1], ids[2]);
        assert_ne!(ids[0], ids[1]);
        // a strict threshold keeps all but identical voices apart…
        let strict = link_windows(&voices, None, 0.001);
        assert_eq!(local_ids(&strict).len(), 3);
        // …but a known count joins down to it
        let one = link_windows(&voices, Some(1), 0.001);
        assert_eq!(local_ids(&one).len(), 1);
        let two = link_windows(&voices, Some(2), 0.001);
        assert_eq!(local_ids(&two), local_ids(&turns));
        // a fragment with little speech doesn't count as a speaker and joins the nearest one
        let mut with_blip = voices.clone();
        with_blip.push(WindowVoice {
            window: 1,
            turns: vec![(200.0, 202.0)],
            embedding: Some(vec![0.0, 0.0, 1.0]),
        });
        let two = link_windows(&with_blip, Some(2), 0.001);
        assert_eq!(local_ids(&two).len(), 2);
        let auto = link_windows(&with_blip, None, 0.5);
        assert_eq!(local_ids(&auto).len(), 2);
    }

    #[test]
    fn a_known_count_gives_exactly_that_many_speakers() {
        // four voices heard in three windows, every piece shorter than a speaker needs
        // (each voice is only a fragment until pieces from several windows join)
        let mut voices = Vec::new();
        for w in 0..3 {
            for k in 0..4 {
                let mut emb = vec![0.05; 4];
                emb[k] = 1.0;
                emb[(k + w) % 4] += 0.1;
                voices.push(WindowVoice {
                    window: w,
                    turns: vec![(
                        w as f64 * 100.0 + k as f64 * 10.0,
                        w as f64 * 100.0 + k as f64 * 10.0 + 5.0,
                    )],
                    embedding: Some(emb),
                });
            }
        }
        for k in 1..=4u32 {
            let turns = link_windows(&voices, Some(k), 0.5);
            assert_eq!(local_ids(&turns).len(), k as usize, "K = {k}");
        }
        let four = link_windows(&voices, Some(4), 0.5);
        for t in &four {
            // every piece of voice k landed with the other pieces of voice k
            let k = ((t.0 % 100.0) / 10.0) as usize;
            let first = four
                .iter()
                .find(|u| ((u.0 % 100.0) / 10.0) as usize == k)
                .unwrap();
            assert_eq!(t.2, first.2);
        }
        // a stray blip doesn't take one of the K places
        let mut with_blip = voices.clone();
        with_blip.push(WindowVoice {
            window: 2,
            turns: vec![(290.0, 290.5)],
            embedding: Some(vec![-1.0, 0.0, 0.0, 0.0]),
        });
        let four = link_windows(&with_blip, Some(4), 0.5);
        assert_eq!(local_ids(&four).len(), 4);
        let blip = four.iter().find(|t| t.0 == 290.0).unwrap().2;
        assert!(four.iter().filter(|t| t.2 == blip).count() > 1);
        // more speakers asked for than voices found: one per voice
        assert_eq!(
            local_ids(&link_windows(&voices[..2], Some(4), 0.5)).len(),
            2
        );
    }
}
