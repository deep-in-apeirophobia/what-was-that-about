//! Speaker detection ("who spoke when") from voice embeddings.
//!
//! Transcript segments are cut at pauses (speech regions from the VAD, so a turn that the
//! segmentation merged into its neighbor still gets its own piece), and every piece long
//! enough to carry a voice gets one embedding; long pieces also get overlapping sub-windows,
//! so a change of speaker without a pause shows up. The piece embeddings are clustered
//! (average-linkage agglomerative clustering on cosine distance: a distance threshold picks
//! the number of speakers, or the user gives it) and every window is labeled with the
//! nearest speaker. The embeddings are
//! stored, so changing the count, merging or splitting speakers and recognizing saved voices
//! never run the model again. Labels map to segments by time, so they survive text edits,
//! AI fixes and re-transcription.
//!
//! The embeddings come from `asr::speaker` (sherpa-onnx); everything here is plain math and
//! runs without the native engines.

use std::collections::{HashMap, HashSet};

use anyhow::{bail, Result};

use crate::db::Db;
use crate::types::{Segment, Speaker, SpeakerTurn};

/// Shorter stretches don't carry enough voice for a reliable embedding; their segments
/// take the speaker of their neighbors.
pub const MIN_EMBED_SECS: f64 = 1.0;
/// Pieces at least this long also get sub-windows, to notice a change without a pause.
pub const SPLIT_SEGMENT_SECS: f64 = 6.0;
/// Speech regions are split at pauses this long, and are at most this long.
pub const PAUSE_SECS: f32 = 0.2;
pub const MAX_REGION_SECS: f32 = 10.0;
pub const SUB_WINDOW_SECS: f64 = 3.0;
pub const SUB_HOP_SECS: f64 = 1.5;
/// A change inside a segment needs this many consecutive sub-windows of the other voice.
const MIN_CHANGE_WINDOWS: usize = 2;
/// Most segments clustered at once (the distance matrix is n²/2 floats); the rest are
/// labeled with the nearest speaker afterwards.
const MAX_CLUSTER_ITEMS: usize = 6000;
/// With an automatic count, a "speaker" with less speech than this is folded into the
/// closest real one (stray coughs, music, crosstalk).
const MIN_SPEAKER_SECS: f64 = 8.0;
const MIN_SPEAKER_SHARE: f64 = 0.02;
/// A segment shorter than this between two segments of one other speaker joins them,
/// unless its voice clearly says otherwise.
const SMOOTH_SECS: f64 = 2.0;
const SMOOTH_MARGIN: f32 = 0.08;
/// Unlabeled segments (too short to embed) take a neighbor's speaker within this gap.
const FILL_GAP_SECS: f64 = 8.0;

/// Tuning per embedding model; cosine distances differ between models.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    /// Average-linkage cosine distance at which clusters stop merging (automatic count).
    pub cluster: f32,
    /// Cosine similarity a speaker needs with a saved voice to be named after it.
    pub profile: f32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            cluster: 0.6,
            profile: 0.6,
        }
    }
}

/// A stretch of audio to embed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub start: f64,
    pub end: f64,
    /// A whole piece of speech (clustered); sub-windows only refine.
    pub whole: bool,
}

impl Window {
    pub fn secs(&self) -> f64 {
        self.end - self.start
    }
}

/// An embedded window as stored in the library.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerWindow {
    pub start: f64,
    pub end: f64,
    pub whole: bool,
    /// L2-normalized embedding.
    pub vector: Vec<f32>,
    pub speaker: Option<u32>,
}

impl SpeakerWindow {
    pub fn secs(&self) -> f64 {
        self.end - self.start
    }
}

/// A manual speaker assignment of a stretch of time (a segment the user reassigned).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeakerOverride {
    pub start: f64,
    pub end: f64,
    pub speaker: u32,
}

fn overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    (a1.min(b1) - a0.max(b0)).max(0.0)
}

// ------------------------------------------------------------------ windows

/// Pieces of a segment between pauses: the segment cut by the speech `regions` (seconds,
/// in order). Without regions (or none overlapping) the segment is one piece.
pub fn segment_pieces_by_pauses(s: &Segment, regions: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let from = regions.partition_point(|r| r.1 <= s.start);
    let mut out: Vec<(f64, f64)> = regions[from..]
        .iter()
        .take_while(|r| r.0 < s.end)
        .map(|r| (r.0.max(s.start), r.1.min(s.end)))
        .filter(|p| p.1 - p.0 > 0.05)
        .collect();
    if out.is_empty() {
        out.push((s.start, s.end));
    } else {
        // the segment's own edges count, so nothing at its ends is lost
        out[0].0 = s.start;
        out.last_mut().unwrap().1 = s.end;
    }
    out
}

/// Windows to embed for `segs` cut at the pauses in `regions`, skipping pieces that
/// `existing` windows already cover (most of their span), so detection after a
/// re-transcription only embeds what's new.
pub fn plan_windows(
    segs: &[Segment],
    regions: &[(f64, f64)],
    existing: &[SpeakerWindow],
) -> Vec<Window> {
    let mut out = Vec::new();
    for s in segs {
        for (start, end) in segment_pieces_by_pauses(s, regions) {
            let len = end - start;
            if len < MIN_EMBED_SECS {
                continue;
            }
            let covered: f64 = existing
                .iter()
                .filter(|w| w.whole)
                .map(|w| overlap(start, end, w.start, w.end))
                .sum();
            if covered >= 0.8 * len {
                continue;
            }
            out.push(Window {
                start,
                end,
                whole: true,
            });
            if len >= SPLIT_SEGMENT_SECS {
                let n = ((len - SUB_WINDOW_SECS) / SUB_HOP_SECS).ceil() as usize + 1;
                // spread evenly so the last window ends at the piece's end
                let hop = (len - SUB_WINDOW_SECS) / (n - 1) as f64;
                for i in 0..n {
                    let a = start + i as f64 * hop;
                    out.push(Window {
                        start: a,
                        end: a + SUB_WINDOW_SECS,
                        whole: false,
                    });
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ vectors

pub fn normalize(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
}

/// Dot product: the cosine similarity of normalized vectors.
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Weighted mean of normalized vectors, normalized again.
pub fn centroid<'a>(items: impl IntoIterator<Item = (&'a [f32], f64)>) -> Option<Vec<f32>> {
    let mut acc: Option<Vec<f32>> = None;
    for (v, w) in items {
        let a = acc.get_or_insert_with(|| vec![0.0; v.len()]);
        if a.len() != v.len() {
            continue;
        }
        for (x, y) in a.iter_mut().zip(v) {
            *x += y * w as f32;
        }
    }
    let mut c = acc?;
    normalize(&mut c);
    c.iter().any(|x| *x != 0.0).then_some(c)
}

// ------------------------------------------------------------------ clustering

/// Merges of an agglomerative clustering, `(a, b, distance)` with item indices standing for
/// their clusters, in the order of increasing distance.
fn average_linkage(vectors: &[&[f32]], weights: &[f64]) -> Vec<(usize, usize, f32)> {
    let n = vectors.len();
    if n < 2 {
        return vec![];
    }
    // condensed upper triangle of cosine distances
    let idx = |i: usize, j: usize| {
        let (i, j) = if i < j { (i, j) } else { (j, i) };
        i * n - i * (i + 1) / 2 + (j - i - 1)
    };
    let mut d = vec![0f32; n * (n - 1) / 2];
    for i in 0..n {
        for j in i + 1..n {
            d[idx(i, j)] = 1.0 - dot(vectors[i], vectors[j]);
        }
    }
    let mut size: Vec<f64> = weights.iter().map(|w| w.max(1e-3)).collect();
    let mut active = vec![true; n];
    let mut merges = Vec::with_capacity(n - 1);
    // Nearest-neighbor chain: average linkage is reducible, so merging reciprocal nearest
    // neighbors as they are found gives the same dendrogram in O(n²).
    let mut chain: Vec<usize> = Vec::new();
    for _ in 0..n - 1 {
        if chain.is_empty() {
            chain.push(active.iter().position(|a| *a).unwrap());
        }
        loop {
            let a = *chain.last().unwrap();
            let prev = chain.len().checked_sub(2).map(|i| chain[i]);
            let mut best = prev;
            let mut best_d = prev.map(|p| d[idx(a, p)]).unwrap_or(f32::INFINITY);
            for c in 0..n {
                if c != a && active[c] && d[idx(a, c)] < best_d {
                    best = Some(c);
                    best_d = d[idx(a, c)];
                }
            }
            let b = best.unwrap();
            if Some(b) == prev {
                break;
            }
            chain.push(b);
        }
        let a = chain.pop().unwrap();
        let b = chain.pop().unwrap();
        let dist = d[idx(a, b)];
        let (keep, gone) = (a.min(b), a.max(b));
        let (wk, wg) = (size[keep], size[gone]);
        for k in 0..n {
            if k != keep && k != gone && active[k] {
                let v = (wk * d[idx(keep, k)] as f64 + wg * d[idx(gone, k)] as f64) / (wk + wg);
                d[idx(keep, k)] = v as f32;
            }
        }
        active[gone] = false;
        size[keep] = wk + wg;
        merges.push((keep, gone, dist));
    }
    merges.sort_by(|x, y| x.2.total_cmp(&y.2));
    merges
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// Cut the dendrogram at `count` clusters, or where merges get farther than `threshold`.
fn cut(
    n: usize,
    merges: &[(usize, usize, f32)],
    count: Option<usize>,
    threshold: f32,
) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..n).collect();
    let mut clusters = n;
    for &(a, b, dist) in merges {
        let stop = match count {
            Some(k) => clusters <= k.max(1),
            None => dist > threshold,
        };
        if stop {
            break;
        }
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra != rb {
            parent[rb] = ra;
            clusters -= 1;
        }
    }
    (0..n).map(|i| find(&mut parent, i)).collect()
}

/// Number the labels 0, 1, 2… in order of first appearance.
fn renumber(labels: &[usize]) -> Vec<u32> {
    let mut map = HashMap::new();
    labels
        .iter()
        .map(|l| {
            let next = map.len() as u32;
            *map.entry(*l).or_insert(next)
        })
        .collect()
}

fn centroids(vectors: &[&[f32]], weights: &[f64], labels: &[u32]) -> HashMap<u32, Vec<f32>> {
    let mut groups: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, l) in labels.iter().enumerate() {
        groups.entry(*l).or_default().push(i);
    }
    groups
        .into_iter()
        .filter_map(|(l, items)| {
            centroid(items.iter().map(|&i| (vectors[i], weights[i]))).map(|c| (l, c))
        })
        .collect()
}

fn nearest(v: &[f32], cents: &HashMap<u32, Vec<f32>>) -> Option<(u32, f32)> {
    cents
        .iter()
        .map(|(l, c)| (*l, dot(v, c)))
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
}

/// Seconds of speech per label.
fn label_secs(labels: &[u32], weights: &[f64]) -> HashMap<u32, f64> {
    let mut secs: HashMap<u32, f64> = HashMap::new();
    for (l, w) in labels.iter().zip(weights) {
        *secs.entry(*l).or_default() += w;
    }
    secs
}

/// Fold speakers with less than `min` seconds of speech into the nearest real one (stray
/// coughs, music, a few words of crosstalk).
fn fold_small(vectors: &[&[f32]], weights: &[f64], labels: &mut [u32], min: f64) {
    let secs = label_secs(labels, weights);
    let small: HashSet<u32> = secs
        .iter()
        .filter(|(_, s)| **s < min)
        .map(|(l, _)| *l)
        .collect();
    if small.is_empty() || small.len() == secs.len() {
        return;
    }
    let mut cents = centroids(vectors, weights, labels);
    cents.retain(|l, _| !small.contains(l));
    for (i, l) in labels.iter_mut().enumerate() {
        if small.contains(l) {
            *l = nearest(vectors[i], &cents).map(|x| x.0).unwrap_or(*l);
        }
    }
}

/// `k` speakers that each have real speech: cut the dendrogram finer until `k` clusters
/// are big enough, fold the small ones into them, and merge the closest if there are more.
fn cut_to_count(
    vectors: &[&[f32]],
    weights: &[f64],
    merges: &[(usize, usize, f32)],
    k: usize,
    min: f64,
) -> Vec<u32> {
    let n = vectors.len();
    let mut labels = renumber(&cut(n, merges, Some(k), 0.0));
    for c in k..=n {
        labels = renumber(&cut(n, merges, Some(c), 0.0));
        let big = label_secs(&labels, weights)
            .values()
            .filter(|s| **s >= min)
            .count();
        if big >= k {
            break;
        }
    }
    fold_small(vectors, weights, &mut labels, min);
    loop {
        let cents = centroids(vectors, weights, &labels);
        if cents.len() <= k {
            break;
        }
        let mut ids: Vec<u32> = cents.keys().copied().collect();
        ids.sort_unstable();
        let mut best = (ids[0], ids[1], f32::MIN);
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                let sim = dot(&cents[a], &cents[b]);
                if sim > best.2 {
                    best = (*a, *b, sim);
                }
            }
        }
        for l in labels.iter_mut() {
            if *l == best.1 {
                *l = best.0;
            }
        }
    }
    labels
}

/// Cluster embeddings (in time order, weighted by seconds of speech) into speakers:
/// `count` of them, or as many as `threshold` gives. Labels are numbered by first appearance.
pub fn cluster(
    vectors: &[&[f32]],
    weights: &[f64],
    count: Option<usize>,
    threshold: f32,
) -> Vec<u32> {
    let n = vectors.len();
    if n == 0 {
        return vec![];
    }
    // very long recordings: cluster the longest segments, label the rest afterwards
    let picked: Vec<usize> = if n > MAX_CLUSTER_ITEMS {
        let mut by_len: Vec<usize> = (0..n).collect();
        by_len.sort_by(|a, b| weights[*b].total_cmp(&weights[*a]));
        by_len.truncate(MAX_CLUSTER_ITEMS);
        by_len.sort_unstable();
        by_len
    } else {
        (0..n).collect()
    };
    let pv: Vec<&[f32]> = picked.iter().map(|&i| vectors[i]).collect();
    let pw: Vec<f64> = picked.iter().map(|&i| weights[i]).collect();
    let merges = average_linkage(&pv, &pw);
    let total: f64 = pw.iter().sum();
    let min = MIN_SPEAKER_SECS.max(total * MIN_SPEAKER_SHARE);
    let mut labels = match count {
        None => {
            let mut labels = renumber(&cut(pv.len(), &merges, None, threshold));
            fold_small(&pv, &pw, &mut labels, min);
            labels
        }
        Some(k) => cut_to_count(&pv, &pw, &merges, k.max(1), min),
    };

    // a couple of k-means steps fix segments that average linkage attached by a chain
    for _ in 0..2 {
        let cents = centroids(&pv, &pw, &labels);
        let next: Vec<u32> = pv
            .iter()
            .zip(&labels)
            .map(|(v, l)| nearest(v, &cents).map(|x| x.0).unwrap_or(*l))
            .collect();
        if next == labels {
            break;
        }
        // a cluster must not vanish when the user asked for a count
        let kept: HashSet<u32> = next.iter().copied().collect();
        if count.is_some() && kept.len() < cents.len() {
            break;
        }
        labels = next;
    }

    let cents = centroids(&pv, &pw, &labels);
    let mut all = vec![0u32; n];
    let mut pi = 0;
    for (i, slot) in all.iter_mut().enumerate() {
        if pi < picked.len() && picked[pi] == i {
            *slot = labels[pi];
            pi += 1;
        } else {
            *slot = nearest(vectors[i], &cents).map(|x| x.0).unwrap_or(0);
        }
    }
    let usized: Vec<usize> = all.iter().map(|l| *l as usize).collect();
    renumber(&usized)
}

/// Relabel short segments sandwiched between two segments of one other speaker, unless
/// their own voice is clearly closer to their label. `spans` are (start, end) in time order.
pub fn smooth(vectors: &[&[f32]], spans: &[(f64, f64)], labels: &mut [u32]) {
    let weights: Vec<f64> = spans.iter().map(|(s, e)| e - s).collect();
    let cents = centroids(vectors, &weights, labels);
    for i in 1..labels.len().saturating_sub(1) {
        let (prev, next) = (labels[i - 1], labels[i + 1]);
        if prev != next || prev == labels[i] || weights[i] >= SMOOTH_SECS {
            continue;
        }
        if spans[i].0 - spans[i - 1].1 > SMOOTH_SECS || spans[i + 1].0 - spans[i].1 > SMOOTH_SECS {
            continue;
        }
        let (Some(own), Some(other)) = (cents.get(&labels[i]), cents.get(&prev)) else {
            continue;
        };
        if dot(vectors[i], own) - dot(vectors[i], other) < SMOOTH_MARGIN {
            labels[i] = prev;
        }
    }
}

/// Cluster the stored windows of a recording and label all of them: whole-segment windows
/// by clustering, sub-windows by the nearest speaker.
pub fn label_windows(windows: &mut [SpeakerWindow], count: Option<usize>, th: &Thresholds) {
    let whole: Vec<usize> = (0..windows.len()).filter(|&i| windows[i].whole).collect();
    let vectors: Vec<&[f32]> = whole
        .iter()
        .map(|&i| windows[i].vector.as_slice())
        .collect();
    let weights: Vec<f64> = whole.iter().map(|&i| windows[i].secs()).collect();
    let spans: Vec<(f64, f64)> = whole
        .iter()
        .map(|&i| (windows[i].start, windows[i].end))
        .collect();
    let mut labels = cluster(&vectors, &weights, count, th.cluster);
    if count.is_none() {
        smooth(&vectors, &spans, &mut labels);
    }
    let cents = centroids(&vectors, &weights, &labels);
    for (k, &i) in whole.iter().enumerate() {
        windows[i].speaker = Some(labels[k]);
    }
    for w in windows.iter_mut().filter(|w| !w.whole) {
        w.speaker = nearest(&w.vector, &cents).map(|x| x.0);
    }
}

/// Split one speaker's windows in two (the user says it's two people). Returns false when
/// it has too few segments to split.
pub fn split_windows(windows: &mut [SpeakerWindow], speaker: u32, new_id: u32) -> bool {
    let whole: Vec<usize> = (0..windows.len())
        .filter(|&i| windows[i].whole && windows[i].speaker == Some(speaker))
        .collect();
    if whole.len() < 2 {
        return false;
    }
    let vectors: Vec<&[f32]> = whole
        .iter()
        .map(|&i| windows[i].vector.as_slice())
        .collect();
    let weights: Vec<f64> = whole.iter().map(|&i| windows[i].secs()).collect();
    let labels = cluster(&vectors, &weights, Some(2), 0.0);
    // the part with more speech keeps the id (and the name)
    let mut secs = [0f64; 2];
    for (l, w) in labels.iter().zip(&weights) {
        secs[*l as usize % 2] += w;
    }
    let moved = if secs[1] > secs[0] { 0 } else { 1 };
    let cents = centroids(&vectors, &weights, &labels);
    for (k, &i) in whole.iter().enumerate() {
        if labels[k] == moved {
            windows[i].speaker = Some(new_id);
        }
    }
    let map = |l: u32| if l == moved { new_id } else { speaker };
    for w in windows
        .iter_mut()
        .filter(|w| !w.whole && w.speaker == Some(speaker))
    {
        if let Some((l, _)) = nearest(&w.vector, &cents) {
            w.speaker = Some(map(l));
        }
    }
    true
}

/// Which earlier speaker id each new cluster label continues (by shared time), so names
/// survive a re-clustering. `old` and `new` label the same windows. New labels with no
/// match get the lowest ids not in `taken` or in use.
pub fn carry_over(
    windows: &[SpeakerWindow],
    old: &[Option<u32>],
    new: &[u32],
    taken: &HashSet<u32>,
) -> HashMap<u32, u32> {
    let mut shared: HashMap<(u32, u32), f64> = HashMap::new();
    for ((w, o), n) in windows.iter().zip(old).zip(new) {
        if let (true, Some(o)) = (w.whole, o) {
            *shared.entry((*n, *o)).or_default() += w.secs();
        }
    }
    let mut pairs: Vec<((u32, u32), f64)> = shared.into_iter().collect();
    pairs.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut map = HashMap::new();
    let mut used: HashSet<u32> = HashSet::new();
    for ((n, o), _) in pairs {
        if !map.contains_key(&n) && !used.contains(&o) {
            map.insert(n, o);
            used.insert(o);
        }
    }
    let mut labels: Vec<u32> = new.to_vec();
    labels.sort_unstable();
    labels.dedup();
    let mut next = 0u32;
    for n in labels {
        if map.contains_key(&n) {
            continue;
        }
        while used.contains(&next) || taken.contains(&next) {
            next += 1;
        }
        map.insert(n, next);
        used.insert(next);
    }
    map
}

// ------------------------------------------------------------------ segments and turns

/// Turns inside one whole window from its sub-windows: runs of at least
/// [`MIN_CHANGE_WINDOWS`] sub-windows of another voice split it; shorter runs are noise.
fn window_turns(
    w: &SpeakerWindow,
    subs: &[&SpeakerWindow],
    (a, b): (f64, f64),
) -> Vec<SpeakerTurn> {
    let label = w.speaker.unwrap();
    let whole = vec![SpeakerTurn {
        start: a,
        end: b,
        speaker: label,
    }];
    if subs.len() < MIN_CHANGE_WINDOWS * 2 {
        return whole;
    }
    let mut runs: Vec<(u32, usize, usize)> = Vec::new();
    for (k, sw) in subs.iter().enumerate() {
        let l = sw.speaker.unwrap();
        match runs.last_mut() {
            Some(r) if r.0 == l => r.2 = k,
            _ => runs.push((l, k, k)),
        }
    }
    let long: Vec<(u32, usize, usize)> = runs
        .into_iter()
        .filter(|r| r.2 + 1 - r.1 >= MIN_CHANGE_WINDOWS)
        .collect();
    if long.iter().map(|r| r.0).collect::<HashSet<_>>().len() < 2 {
        return whole;
    }
    // each sub-window speaks for the middle of its span
    let mid = |k: usize| (subs[k].start + subs[k].end) / 2.0;
    let mut out: Vec<SpeakerTurn> = Vec::new();
    let mut t = a;
    for (j, r) in long.iter().enumerate() {
        let end = match long.get(j + 1) {
            Some(nx) => ((mid(r.2) + mid(nx.1)) / 2.0).clamp(a, b),
            None => b,
        };
        match out.last_mut() {
            Some(p) if p.speaker == r.0 => p.end = end,
            _ => out.push(SpeakerTurn {
                start: t,
                end,
                speaker: r.0,
            }),
        }
        t = end;
    }
    out
}

/// Pieces of one segment by speaker: its labeled windows (split where their sub-windows
/// show a change), stretched over the gaps between them; manual overrides win.
fn segment_pieces(
    s: &Segment,
    windows: &[&SpeakerWindow],
    overrides: &[SpeakerOverride],
) -> Vec<SpeakerTurn> {
    let mut pieces: Vec<SpeakerTurn> = Vec::new();
    let wholes = windows.iter().filter(|w| {
        w.whole && w.speaker.is_some() && overlap(s.start, s.end, w.start, w.end) > 0.05
    });
    for w in wholes {
        let span = (w.start.max(s.start), w.end.min(s.end));
        let subs: Vec<&SpeakerWindow> = windows
            .iter()
            .filter(|x| {
                !x.whole
                    && x.speaker.is_some()
                    && x.start >= w.start - 0.01
                    && x.end <= w.end + 0.01
            })
            .copied()
            .collect();
        pieces.extend(window_turns(w, &subs, span));
    }
    pieces.sort_by(|a, b| a.start.total_cmp(&b.start));
    // windows of an older transcript may overlap: later ones start where earlier ones end
    for i in 1..pieces.len() {
        if pieces[i].start < pieces[i - 1].end {
            pieces[i].start = pieces[i - 1].end.min(pieces[i].end);
        }
    }
    pieces.retain(|p| p.end - p.start > 0.01);
    // cover the whole segment: edges stretch, gaps split in the middle
    if let Some(first) = pieces.first_mut() {
        first.start = s.start;
    }
    if let Some(last) = pieces.last_mut() {
        last.end = s.end;
    }
    for i in 1..pieces.len() {
        let mid = (pieces[i - 1].end + pieces[i].start) / 2.0;
        pieces[i - 1].end = mid;
        pieces[i].start = mid;
    }
    let mut merged: Vec<SpeakerTurn> = Vec::with_capacity(pieces.len());
    for p in pieces {
        match merged.last_mut() {
            Some(m) if m.speaker == p.speaker => m.end = p.end,
            _ => merged.push(p),
        }
    }
    let mut pieces = merged;
    for o in overrides {
        if overlap(s.start, s.end, o.start, o.end) <= 0.0 {
            continue;
        }
        let (a, b) = (o.start.max(s.start), o.end.min(s.end));
        let mut next = Vec::new();
        for p in pieces.drain(..) {
            if p.start < a {
                next.push(SpeakerTurn {
                    end: p.end.min(a),
                    ..p
                });
            }
            if p.end > b {
                next.push(SpeakerTurn {
                    start: p.start.max(b),
                    ..p
                });
            }
        }
        next.push(SpeakerTurn {
            start: a,
            end: b,
            speaker: o.speaker,
        });
        next.sort_by(|x, y| x.start.total_cmp(&y.start));
        pieces = next;
    }
    pieces
}

/// The speaker of every segment (the one with most of its time) and the speaker turns.
/// Segments too short to embed take a neighbor's speaker.
pub fn assign(
    segs: &[Segment],
    windows: &[SpeakerWindow],
    overrides: &[SpeakerOverride],
) -> (Vec<Option<u32>>, Vec<SpeakerTurn>) {
    let mut sorted: Vec<&SpeakerWindow> = windows.iter().collect();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut speakers = Vec::with_capacity(segs.len());
    let mut turns: Vec<SpeakerTurn> = Vec::new();
    let mut from = 0usize;
    for s in segs {
        // windows are short, so anything overlapping starts within a minute before
        while from < sorted.len() && sorted[from].end < s.start - 60.0 {
            from += 1;
        }
        let near: Vec<&SpeakerWindow> = sorted[from..]
            .iter()
            .take_while(|w| w.start < s.end)
            .filter(|w| w.end > s.start)
            .copied()
            .collect();
        let pieces = segment_pieces(s, &near, overrides);
        let mut secs: HashMap<u32, f64> = HashMap::new();
        for p in &pieces {
            *secs.entry(p.speaker).or_default() += p.end - p.start;
        }
        speakers.push(
            secs.into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
                .map(|x| x.0),
        );
        turns.extend(pieces);
    }
    if !windows.is_empty() || !overrides.is_empty() {
        fill_gaps(segs, &mut speakers);
    }
    for (s, l) in segs.iter().zip(&speakers) {
        if let Some(l) = l {
            if !turns.iter().any(|t| t.start < s.end && t.end > s.start) {
                turns.push(SpeakerTurn {
                    start: s.start,
                    end: s.end,
                    speaker: *l,
                });
            }
        }
    }
    turns.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut merged: Vec<SpeakerTurn> = Vec::with_capacity(turns.len());
    for t in turns {
        match merged.last_mut() {
            Some(m) if m.speaker == t.speaker && t.start - m.end < 1.5 => m.end = m.end.max(t.end),
            _ => merged.push(t),
        }
    }
    (speakers, merged)
}

/// Give unlabeled segments the speaker around them: the same one on both sides, else the
/// nearer one in time.
fn fill_gaps(segs: &[Segment], speakers: &mut [Option<u32>]) {
    let known = speakers.to_vec();
    for i in 0..segs.len() {
        if known[i].is_some() {
            continue;
        }
        let prev = (0..i).rev().find(|&j| known[j].is_some());
        let next = (i + 1..segs.len()).find(|&j| known[j].is_some());
        let gap_prev = prev.map(|j| segs[i].start - segs[j].end);
        let gap_next = next.map(|j| segs[j].start - segs[i].end);
        speakers[i] = match (prev, next) {
            (Some(p), Some(n)) if known[p] == known[n] => known[p],
            (Some(p), Some(n)) => {
                if gap_prev.unwrap() <= gap_next.unwrap() {
                    known[p]
                } else {
                    known[n]
                }
            }
            (Some(p), None) => known[p],
            (None, Some(n)) => known[n],
            (None, None) => None,
        };
        let gap = match (speakers[i], prev, next) {
            (Some(l), Some(p), _) if known[p] == Some(l) => gap_prev.unwrap(),
            (Some(_), _, Some(_)) => gap_next.unwrap(),
            _ => 0.0,
        };
        if gap > FILL_GAP_SECS {
            speakers[i] = None;
        }
    }
}

// ------------------------------------------------------------------ voice profiles

/// Pair speakers with saved voices: each voice names at most one speaker of a recording,
/// best matches first. Returns (speaker, profile index, similarity).
pub fn match_profiles(
    speakers: &[(u32, Vec<f32>)],
    profiles: &[Vec<f32>],
    threshold: f32,
) -> Vec<(u32, usize, f32)> {
    let mut cands: Vec<(u32, usize, f32)> = Vec::new();
    for (sid, c) in speakers {
        for (pi, p) in profiles.iter().enumerate() {
            let sim = dot(c, p);
            if sim >= threshold {
                cands.push((*sid, pi, sim));
            }
        }
    }
    cands.sort_by(|a, b| b.2.total_cmp(&a.2));
    let (mut s_used, mut p_used) = (HashSet::new(), HashSet::new());
    cands
        .into_iter()
        .filter(|(s, p, _)| {
            let free = !s_used.contains(s) && !p_used.contains(p);
            if free {
                s_used.insert(*s);
                p_used.insert(*p);
            }
            free
        })
        .collect()
}

/// Voice print of each speaker: the centroid of its whole-segment windows.
pub fn speaker_centroids(windows: &[SpeakerWindow]) -> Vec<(u32, Vec<f32>, f64)> {
    let mut groups: HashMap<u32, Vec<&SpeakerWindow>> = HashMap::new();
    for w in windows.iter().filter(|w| w.whole) {
        if let Some(l) = w.speaker {
            groups.entry(l).or_default().push(w);
        }
    }
    let mut out: Vec<(u32, Vec<f32>, f64)> = groups
        .into_iter()
        .filter_map(|(l, ws)| {
            let secs = ws.iter().map(|w| w.secs()).sum();
            centroid(ws.iter().map(|w| (w.vector.as_slice(), w.secs()))).map(|c| (l, c, secs))
        })
        .collect();
    out.sort_by_key(|x| x.0);
    out
}

// ------------------------------------------------------------------ library operations

/// Apply the stored windows and overrides to the segments, and update speaker stats.
pub fn refresh(db: &mut Db, rid: &str) -> Result<()> {
    let segs = db.segments(rid)?;
    let windows = db.speaker_windows(rid)?;
    let overrides = db.speaker_overrides(rid)?;
    let (labels, _) = assign(&segs, &windows, &overrides);
    db.set_segment_speakers(rid, &segs, &labels)
}

/// Speaker turns of a recording, for the waveform and changes inside segments.
pub fn turns(db: &Db, rid: &str) -> Result<Vec<SpeakerTurn>> {
    let windows = db.speaker_windows(rid)?;
    let overrides = db.speaker_overrides(rid)?;
    if windows.is_empty() && overrides.is_empty() {
        return Ok(vec![]);
    }
    Ok(assign(&db.segments(rid)?, &windows, &overrides).1)
}

/// (Re)cluster a recording's stored embeddings into `count` speakers (None = automatic),
/// keeping the names of speakers that continue, then name speakers from saved voices.
pub fn recluster(db: &mut Db, rid: &str, count: Option<usize>, th: &Thresholds) -> Result<()> {
    let mut windows = db.speaker_windows(rid)?;
    if !windows.iter().any(|w| w.whole) {
        bail!("no speaker embeddings for this recording; detect speakers first");
    }
    let old: Vec<Option<u32>> = windows.iter().map(|w| w.speaker).collect();
    label_windows(&mut windows, count, th);
    let new: Vec<u32> = windows.iter().map(|w| w.speaker.unwrap_or(0)).collect();
    // manual reassignments keep their speakers; named speakers without segments now keep
    // their ids for when their voice comes back
    let overrides = db.speaker_overrides(rid)?;
    let idle = db.idle_named_voices(rid)?;
    let mut taken: HashSet<u32> = overrides.iter().map(|o| o.speaker).collect();
    taken.extend(idle.iter().map(|x| x.0));
    let mut map = carry_over(&windows, &old, &new, &taken);
    // a new cluster that nothing continues may be a named speaker coming back
    let continued: HashSet<u32> = old.iter().flatten().copied().collect();
    let mut fresh: Vec<(u32, Vec<f32>)> = Vec::new();
    for (l, c, _) in speaker_centroids(
        &windows
            .iter()
            .zip(&new)
            .map(|(w, n)| SpeakerWindow {
                speaker: Some(*n),
                ..w.clone()
            })
            .collect::<Vec<_>>(),
    ) {
        if !continued.contains(&map[&l]) {
            fresh.push((l, c));
        }
    }
    let idle_voices: Vec<Vec<f32>> = idle.iter().map(|x| x.1.clone()).collect();
    for (l, pi, _) in match_profiles(&fresh, &idle_voices, th.profile) {
        map.insert(l, idle[pi].0);
    }
    for (w, n) in windows.iter_mut().zip(&new) {
        w.speaker = Some(map[n]);
    }
    db.set_window_speakers(rid, &windows)?;
    let mut keep: HashSet<u32> = map.values().copied().collect();
    keep.extend(overrides.iter().map(|o| o.speaker));
    db.sync_speakers(rid, &keep)?;
    let voices: Vec<(u32, Vec<f32>)> = speaker_centroids(&windows)
        .into_iter()
        .map(|(l, c, _)| (l, c))
        .collect();
    db.set_speaker_voices(rid, &voices)?;
    refresh(db, rid)?;
    name_from_profiles(db, rid, th)?;
    Ok(())
}

/// Move everything of speaker `from` to `into`.
pub fn merge(db: &mut Db, rid: &str, from: u32, into: u32) -> Result<()> {
    if from == into {
        return Ok(());
    }
    let ids: HashSet<u32> = db.speakers(rid)?.iter().map(|s| s.id).collect();
    if !ids.contains(&from) || !ids.contains(&into) {
        bail!("unknown speaker");
    }
    db.relabel_speaker(rid, from, into)?;
    refresh(db, rid)
}

/// Split a speaker in two; returns the new speaker's id.
pub fn split(db: &mut Db, rid: &str, speaker: u32) -> Result<u32> {
    let mut windows = db.speaker_windows(rid)?;
    let new_id = db.next_speaker_id(rid)?;
    if !split_windows(&mut windows, speaker, new_id) {
        bail!("this speaker has too little speech to split");
    }
    db.set_window_speakers(rid, &windows)?;
    db.add_speaker(rid, new_id)?;
    refresh(db, rid)?;
    Ok(new_id)
}

/// Assign a segment to a speaker by hand (`None` = a new speaker); returns the speaker id.
pub fn assign_segment(db: &mut Db, rid: &str, seg_id: u32, speaker: Option<u32>) -> Result<u32> {
    let seg = db
        .segments(rid)?
        .into_iter()
        .find(|s| s.id == seg_id)
        .ok_or_else(|| anyhow::anyhow!("segment not found"))?;
    let speaker = match speaker {
        Some(s) => {
            if !db.speakers(rid)?.iter().any(|x| x.id == s) {
                bail!("unknown speaker");
            }
            s
        }
        None => {
            let id = db.next_speaker_id(rid)?;
            db.add_speaker(rid, id)?;
            id
        }
    };
    db.add_speaker_override(
        rid,
        &SpeakerOverride {
            start: seg.start,
            end: seg.end,
            speaker,
        },
    )?;
    refresh(db, rid)?;
    Ok(speaker)
}

/// Name a speaker. With `remember`, its voice is saved under the name (or added to the
/// saved voice of that name) and speakers with that voice in other recordings get named.
pub fn rename(
    db: &mut Db,
    rid: &str,
    speaker: u32,
    name: &str,
    remember: bool,
    th: &Thresholds,
) -> Result<()> {
    let name = name.trim();
    let name: String = name.chars().take(80).collect();
    let model = db.speaker_window_model(rid)?;
    let profile = match (remember && !name.is_empty(), &model) {
        (true, Some(model)) => {
            let windows = db.speaker_windows(rid)?;
            match speaker_centroids(&windows)
                .into_iter()
                .find(|c| c.0 == speaker)
            {
                Some((_, voice, secs)) => {
                    Some(db.upsert_profile(&name, model, &voice, secs, rid, speaker)?)
                }
                None => None,
            }
        }
        _ => None,
    };
    db.name_speaker(rid, speaker, &name, profile.as_deref(), false)?;
    if let Some(p) = profile {
        name_library_from_profile(db, &p, th)?;
    }
    Ok(())
}

/// Name the unnamed speakers of a recording after the saved voices they match.
pub fn name_from_profiles(db: &mut Db, rid: &str, th: &Thresholds) -> Result<()> {
    let Some(model) = db.speaker_window_model(rid)? else {
        return Ok(());
    };
    let profiles = db.profile_voices(&model)?;
    if profiles.is_empty() {
        return Ok(());
    }
    let named: Vec<Speaker> = db.speakers(rid)?;
    // a saved voice that already names a speaker here isn't used again
    let linked: HashSet<&str> = named
        .iter()
        .filter_map(|s| s.profile_id.as_deref())
        .collect();
    let open: HashSet<u32> = db.unnamed_speakers(rid)?.into_iter().collect();
    let windows = db.speaker_windows(rid)?;
    let cands: Vec<(u32, Vec<f32>)> = speaker_centroids(&windows)
        .into_iter()
        .filter(|c| open.contains(&c.0))
        .map(|c| (c.0, c.1))
        .collect();
    let avail: Vec<&(String, String, Vec<f32>)> = profiles
        .iter()
        .filter(|p| !linked.contains(p.0.as_str()))
        .collect();
    let voices: Vec<Vec<f32>> = avail.iter().map(|p| p.2.clone()).collect();
    for (sid, pi, sim) in match_profiles(&cands, &voices, th.profile) {
        let (pid, pname, _) = avail[pi];
        log::info!("speaker {sid} of {rid} sounds like “{pname}” ({sim:.2})");
        db.name_speaker(rid, sid, pname, Some(pid), true)?;
    }
    Ok(())
}

/// Look for a saved voice in every recording made with its model.
pub fn name_library_from_profile(db: &mut Db, _profile_id: &str, th: &Thresholds) -> Result<()> {
    for rid in db.recordings_with_speakers()? {
        name_from_profiles(db, &rid, th)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(v: &[f32]) -> Vec<f32> {
        let mut v = v.to_vec();
        normalize(&mut v);
        v
    }

    /// Deterministic pseudo-random voices: `speakers` base directions plus noise.
    fn voices(speakers: usize, per: usize, noise: f32, dim: usize) -> (Vec<Vec<f32>>, Vec<usize>) {
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as f32 / (1u64 << 31) as f32) - 0.5
        };
        let bases: Vec<Vec<f32>> = (0..speakers)
            .map(|_| unit(&(0..dim).map(|_| rnd()).collect::<Vec<_>>()))
            .collect();
        let mut out = Vec::new();
        let mut truth = Vec::new();
        // interleaved turns: 0 1 2 0 1 2…
        for k in 0..per {
            for (s, b) in bases.iter().enumerate() {
                let _ = k;
                let v: Vec<f32> = b.iter().map(|x| x + noise * rnd()).collect();
                out.push(unit(&v));
                truth.push(s);
            }
        }
        (out, truth)
    }

    fn same_partition(a: &[u32], b: &[usize]) -> bool {
        let mut m: HashMap<u32, usize> = HashMap::new();
        let mut r: HashMap<usize, u32> = HashMap::new();
        a.iter()
            .zip(b)
            .all(|(x, y)| *m.entry(*x).or_insert(*y) == *y && *r.entry(*y).or_insert(*x) == *x)
    }

    #[test]
    fn clusters_with_automatic_and_given_counts() {
        let (vs, truth) = voices(3, 12, 0.08, 32);
        let refs: Vec<&[f32]> = vs.iter().map(|v| v.as_slice()).collect();
        let w = vec![3.0; vs.len()];
        let auto = cluster(&refs, &w, None, 0.5);
        assert!(same_partition(&auto, &truth), "{auto:?}");
        assert_eq!(auto[..3], [0, 1, 2], "numbered by first appearance");
        let two = cluster(&refs, &w, Some(2), 0.5);
        assert_eq!(two.iter().collect::<HashSet<_>>().len(), 2);
        let five = cluster(&refs, &w, Some(5), 0.5);
        assert_eq!(five.iter().collect::<HashSet<_>>().len(), 5);
        assert!(cluster(&[], &[], None, 0.5).is_empty());
        assert_eq!(cluster(&refs[..1], &w[..1], None, 0.5), [0]);
    }

    #[test]
    fn average_linkage_matches_brute_force() {
        let (vs, _) = voices(4, 5, 0.3, 8);
        let refs: Vec<&[f32]> = vs.iter().map(|v| v.as_slice()).collect();
        let w: Vec<f64> = (0..vs.len()).map(|i| 1.0 + (i % 3) as f64).collect();
        let merges = average_linkage(&refs, &w);
        // naive O(n³) weighted average linkage
        let mut clusters: Vec<Vec<usize>> = (0..vs.len()).map(|i| vec![i]).collect();
        let mut heights = Vec::new();
        while clusters.len() > 1 {
            let mut best = (0, 1, f64::INFINITY);
            for a in 0..clusters.len() {
                for b in a + 1..clusters.len() {
                    let mut s = 0.0;
                    let mut ws = 0.0;
                    for &i in &clusters[a] {
                        for &j in &clusters[b] {
                            s += w[i] * w[j] * (1.0 - dot(refs[i], refs[j])) as f64;
                            ws += w[i] * w[j];
                        }
                    }
                    if s / ws < best.2 {
                        best = (a, b, s / ws);
                    }
                }
            }
            let gone = clusters.remove(best.1);
            clusters[best.0].extend(gone);
            heights.push(best.2);
        }
        let got: Vec<f64> = merges.iter().map(|m| m.2 as f64).collect();
        for (a, b) in got.iter().zip(&heights) {
            assert!((a - b).abs() < 1e-4, "{got:?} vs {heights:?}");
        }
    }

    #[test]
    fn a_given_count_means_that_many_real_speakers() {
        let (mut vs, mut truth) = voices(3, 8, 0.05, 16);
        // two odd one-second blips that would otherwise count as speakers
        vs.push(unit(&[1.0; 16]));
        vs.push(unit(&[-1.0; 16]));
        truth.extend([0, 0]);
        let refs: Vec<&[f32]> = vs.iter().map(|v| v.as_slice()).collect();
        let mut w = vec![5.0; vs.len()];
        let n = vs.len();
        w[n - 2..].fill(1.0);
        let labels = cluster(&refs, &w, Some(3), 0.5);
        assert_eq!(labels.iter().collect::<HashSet<_>>().len(), 3, "{labels:?}");
        assert!(same_partition(&labels[..24], &truth[..24]), "{labels:?}");
        let two = cluster(&refs, &w, Some(2), 0.5);
        assert_eq!(two.iter().collect::<HashSet<_>>().len(), 2, "{two:?}");
    }

    #[test]
    fn small_clusters_fold_into_real_speakers() {
        let (mut vs, mut truth) = voices(2, 10, 0.05, 16);
        // one odd short segment far from both
        vs.push(unit(&[1.0; 16]));
        truth.push(0);
        let refs: Vec<&[f32]> = vs.iter().map(|v| v.as_slice()).collect();
        let mut w = vec![5.0; vs.len()];
        *w.last_mut().unwrap() = 1.0;
        let labels = cluster(&refs, &w, None, 0.3);
        assert_eq!(labels.iter().collect::<HashSet<_>>().len(), 2, "{labels:?}");
    }

    #[test]
    fn plans_whole_and_sub_windows_and_skips_covered() {
        let segs = vec![seg(0, 0.0, 0.6), seg(1, 1.0, 4.0), seg(2, 5.0, 14.0)];
        let w = plan_windows(&segs, &[], &[]);
        assert_eq!(
            w.iter().filter(|w| w.whole).count(),
            2,
            "too-short segment skipped"
        );
        let subs: Vec<&Window> = w.iter().filter(|w| !w.whole).collect();
        assert!(subs.len() >= 5);
        assert_eq!(subs[0].start, 5.0);
        assert!((subs.last().unwrap().end - 14.0).abs() < 1e-9);
        assert!(subs
            .iter()
            .all(|s| (s.secs() - SUB_WINDOW_SECS).abs() < 1e-9));
        let stored: Vec<SpeakerWindow> = w
            .iter()
            .filter(|w| w.whole)
            .map(|w| SpeakerWindow {
                start: w.start,
                end: w.end,
                whole: true,
                vector: vec![1.0],
                speaker: None,
            })
            .collect();
        let again = plan_windows(&segs, &[], &stored);
        assert!(again.is_empty(), "{again:?}");
        // pauses cut segments into pieces; a piece too short to embed is skipped
        let regions = [(1.0, 2.2), (2.6, 2.9), (3.1, 4.0), (5.0, 8.0), (8.3, 14.0)];
        let w = plan_windows(&segs, &regions, &[]);
        let wholes: Vec<(f64, f64)> = w
            .iter()
            .filter(|w| w.whole)
            .map(|w| (w.start, w.end))
            .collect();
        assert_eq!(wholes, [(1.0, 2.2), (5.0, 8.0), (8.3, 14.0)]);
        assert_eq!(
            segment_pieces_by_pauses(&segs[1], &regions),
            [(1.0, 2.2), (2.6, 2.9), (3.1, 4.0)]
        );
        assert_eq!(segment_pieces_by_pauses(&segs[0], &regions), [(0.0, 0.6)]);
    }

    #[test]
    fn a_turn_inside_a_segment_shows_from_its_pieces() {
        // one segment, two pieces split at a pause, two voices
        let s = seg(0, 0.0, 9.0);
        let windows = vec![win(0.0, 3.9, true, 0), win(4.3, 9.0, true, 1)];
        let (labels, turns) = assign(&[s], &windows, &[]);
        assert_eq!(labels, [Some(1)], "speaker 1 has more of it");
        assert_eq!(turns.len(), 2);
        assert!((turns[0].end - 4.1).abs() < 1e-9, "{turns:?}");
        assert_eq!((turns[0].start, turns[1].end), (0.0, 9.0));
    }

    fn seg(id: u32, start: f64, end: f64) -> Segment {
        Segment {
            id,
            start,
            end,
            text: "x".into(),
            words: vec![],
            original_text: None,
            speaker: None,
        }
    }

    fn win(start: f64, end: f64, whole: bool, speaker: u32) -> SpeakerWindow {
        SpeakerWindow {
            start,
            end,
            whole,
            vector: vec![1.0, 0.0],
            speaker: Some(speaker),
        }
    }

    #[test]
    fn assigns_segments_by_time_and_survives_retranscription() {
        let windows = vec![
            win(0.0, 3.0, true, 0),
            win(3.5, 6.0, true, 1),
            win(7.0, 9.0, true, 0),
        ];
        let segs = vec![
            seg(0, 0.0, 3.0),
            seg(1, 3.5, 6.0),
            seg(2, 6.2, 6.6),
            seg(3, 7.0, 9.0),
        ];
        let (labels, turns) = assign(&segs, &windows, &[]);
        // the 0.4 s segment between speakers 1 and 0 takes the nearer one
        assert_eq!(labels, [Some(0), Some(1), Some(1), Some(0)]);
        assert_eq!(turns.len(), 3, "{turns:?}");
        // a new transcript with other boundaries maps by overlap
        let re = vec![seg(0, 0.2, 4.0), seg(1, 4.1, 8.5)];
        let (labels, _) = assign(&re, &windows, &[]);
        assert_eq!(labels, [Some(0), Some(1)]);
        // a manual override wins
        let o = [SpeakerOverride {
            start: 3.5,
            end: 6.0,
            speaker: 2,
        }];
        let (labels, _) = assign(&segs, &windows, &o);
        assert_eq!(labels[1], Some(2));
        // nothing detected: nothing assigned
        assert_eq!(assign(&segs, &[], &[]).0, [None, None, None, None]);
    }

    #[test]
    fn sub_windows_reveal_a_change_inside_a_segment() {
        let s = seg(0, 10.0, 22.0);
        let mut windows = vec![win(10.0, 22.0, true, 0)];
        // seven 3 s windows: speaker 0, 0, 0, then 1, 1, 1, 1
        for (k, l) in [0, 0, 0, 1, 1, 1, 1].iter().enumerate() {
            let start = 10.0 + k as f64 * 1.5;
            windows.push(win(start, start + 3.0, false, *l));
        }
        let (labels, turns) = assign(std::slice::from_ref(&s), &windows, &[]);
        assert_eq!(turns.len(), 2, "{turns:?}");
        assert_eq!((turns[0].speaker, turns[1].speaker), (0, 1));
        assert!(turns[0].end > 13.0 && turns[0].end < 17.0, "{turns:?}");
        assert_eq!(labels[0], Some(1), "speaker 1 has more of the segment");
        // a single odd sub-window is noise, not a turn
        let mut noisy = vec![win(10.0, 22.0, true, 0)];
        for (k, l) in [0, 0, 1, 0, 0, 0, 0].iter().enumerate() {
            let start = 10.0 + k as f64 * 1.5;
            noisy.push(win(start, start + 3.0, false, *l));
        }
        let (labels, turns) = assign(&[s], &noisy, &[]);
        assert_eq!((labels[0], turns.len()), (Some(0), 1));
    }

    #[test]
    fn smoothing_flips_short_isolated_segments_only_when_unsure() {
        let a = unit(&[1.0, 0.0, 0.0]);
        let b = unit(&[0.0, 1.0, 0.0]);
        let unsure = unit(&[0.55, 0.5, 0.0]);
        let vs = [
            a.as_slice(),
            unsure.as_slice(),
            a.as_slice(),
            b.as_slice(),
            b.as_slice(),
        ];
        let spans = [
            (0.0, 3.0),
            (3.2, 4.0),
            (4.1, 7.0),
            (8.0, 11.0),
            (11.5, 14.0),
        ];
        let mut labels = vec![0, 1, 0, 1, 1];
        smooth(&vs, &spans, &mut labels);
        assert_eq!(labels, [0, 0, 0, 1, 1]);
        let vs = [a.as_slice(), b.as_slice(), a.as_slice(), b.as_slice()];
        let mut labels = vec![0, 1, 0, 1];
        smooth(&vs, &spans[..4], &mut labels);
        assert_eq!(labels, [0, 1, 0, 1], "a clear voice keeps its label");
    }

    #[test]
    fn carries_names_over_to_new_clusters() {
        let ws = vec![
            win(0.0, 5.0, true, 0),
            win(5.0, 10.0, true, 1),
            win(10.0, 15.0, true, 2),
        ];
        let old = [Some(4), Some(7), Some(7)];
        // the new clustering splits old speaker 7 in two
        let new = [1, 0, 2];
        let map = carry_over(&ws, &old, &new, &HashSet::from([0]));
        assert_eq!(map[&1], 4);
        assert_eq!(map[&0], 7);
        assert_eq!(
            map[&2], 1,
            "lowest id that is neither in use nor taken by an override"
        );
    }

    #[test]
    fn splits_a_speaker_in_two() {
        let (vs, truth) = voices(2, 6, 0.05, 16);
        let mut ws: Vec<SpeakerWindow> = vs
            .iter()
            .enumerate()
            .map(|(i, v)| SpeakerWindow {
                start: i as f64 * 4.0,
                end: i as f64 * 4.0 + 3.0,
                whole: true,
                vector: v.clone(),
                speaker: Some(3),
            })
            .collect();
        assert!(split_windows(&mut ws, 3, 9));
        let labels: Vec<u32> = ws.iter().map(|w| w.speaker.unwrap()).collect();
        assert!(same_partition(&labels, &truth), "{labels:?}");
        assert!(labels.contains(&3) && labels.contains(&9));
        assert!(!split_windows(&mut ws[..1], 3, 10));
    }

    #[test]
    fn matches_profiles_one_to_one() {
        let a = unit(&[1.0, 0.1, 0.0]);
        let b = unit(&[0.0, 1.0, 0.1]);
        let speakers = vec![
            (0, a.clone()),
            (1, unit(&[0.9, 0.2, 0.0])),
            (2, unit(&[0.0, 0.0, 1.0])),
        ];
        let m = match_profiles(&speakers, &[a, b], 0.6);
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(
            (m[0].0, m[0].1),
            (0, 0),
            "the closer speaker gets the voice"
        );
    }

    /// A library with two recordings: "a" has voices 0,1,0,1…, "b" has voice 1 then a new voice.
    fn library() -> (Db, Vec<Vec<f32>>) {
        let mut db = Db::open_in_memory().unwrap();
        let (vs, _) = voices(3, 1, 0.0, 16);
        let noisy = |v: &[f32], k: usize| -> Vec<f32> {
            let mut x: Vec<f32> = v
                .iter()
                .enumerate()
                .map(|(i, y)| y + 0.03 * (((i * 7 + k * 13) % 11) as f32 - 5.0) / 5.0)
                .collect();
            normalize(&mut x);
            x
        };
        for (rid, plan) in [
            ("a", vec![0usize, 1, 0, 1, 0, 1, 0, 1]),
            ("b", vec![1usize, 1, 2, 2, 1, 2]),
        ] {
            db.insert_recording(&crate::db::tests::sample_recording(rid))
                .unwrap();
            let segs: Vec<Segment> = (0..plan.len())
                .map(|i| seg(i as u32, i as f64 * 4.0, i as f64 * 4.0 + 3.5))
                .collect();
            db.replace_segments(rid, "m", None, &segs).unwrap();
            let ws: Vec<SpeakerWindow> = plan
                .iter()
                .enumerate()
                .map(|(i, v)| SpeakerWindow {
                    start: i as f64 * 4.0,
                    end: i as f64 * 4.0 + 3.5,
                    whole: true,
                    vector: noisy(&vs[*v], i),
                    speaker: None,
                })
                .collect();
            db.replace_speaker_windows(rid, "voice-model", &ws).unwrap();
        }
        (db, vs)
    }

    fn th() -> Thresholds {
        Thresholds {
            cluster: 0.5,
            profile: 0.7,
        }
    }

    fn labels(db: &Db, rid: &str) -> Vec<Option<u32>> {
        db.segments(rid)
            .unwrap()
            .iter()
            .map(|s| s.speaker)
            .collect()
    }

    #[test]
    fn library_recluster_rename_merge_split_assign() {
        let (mut db, _) = library();
        recluster(&mut db, "a", None, &th()).unwrap();
        assert_eq!(labels(&db, "a"), [0, 1, 0, 1, 0, 1, 0, 1].map(Some));
        let sp = db.speakers("a").unwrap();
        assert_eq!(sp.len(), 2);
        assert_eq!((sp[0].segment_count, sp[0].speech_sec), (4, 14.0));
        // a name survives a change of count
        rename(&mut db, "a", 1, "سارا", false, &th()).unwrap();
        recluster(&mut db, "a", Some(1), &th()).unwrap();
        recluster(&mut db, "a", None, &th()).unwrap();
        let sp = db.speakers("a").unwrap();
        assert_eq!(sp.iter().find(|s| s.id == 1).unwrap().name, "سارا");
        assert!(sp.iter().all(|s| s.profile_id.is_none()), "not remembered");
        // merge keeps the target, takes the name when the target has none
        merge(&mut db, "a", 1, 0).unwrap();
        assert_eq!(labels(&db, "a"), vec![Some(0); 8]);
        let sp = db.speakers("a").unwrap();
        assert_eq!((sp.len(), sp[0].name.as_str()), (1, "سارا"));
        // split brings the two voices back apart
        let new_id = split(&mut db, "a", 0).unwrap();
        let l = labels(&db, "a");
        assert_eq!(l.iter().flatten().collect::<HashSet<_>>().len(), 2);
        assert_ne!(l[0], l[1]);
        assert!(new_id >= 1);
        // a manual reassignment wins over the clustering, also after re-clustering
        let to = assign_segment(&mut db, "a", 2, None).unwrap();
        assert_eq!(labels(&db, "a")[2], Some(to));
        recluster(&mut db, "a", None, &th()).unwrap();
        assert_eq!(labels(&db, "a")[2], Some(to));
        assert!(db.speakers("a").unwrap().iter().any(|s| s.id == to));
        assert!(merge(&mut db, "a", 0, 99).is_err());
        // edits and AI fixes keep speakers; clearing removes them
        db.update_segment_text("a", 3, "ویرایش").unwrap();
        assert!(labels(&db, "a")[3].is_some());
        db.clear_speakers("a").unwrap();
        assert_eq!(labels(&db, "a"), vec![None; 8]);
        assert!(db.speakers("a").unwrap().is_empty());
    }

    #[test]
    fn remembered_voices_name_speakers_in_other_recordings() {
        let (mut db, _) = library();
        recluster(&mut db, "a", None, &th()).unwrap();
        recluster(&mut db, "b", None, &th()).unwrap();
        // the speaker with voice 1 in "a" (id 1) is named and remembered
        rename(&mut db, "a", 1, "Dr. Ahmadi", true, &th()).unwrap();
        let b = db.speakers("b").unwrap();
        let named: Vec<&Speaker> = b.iter().filter(|s| !s.name.is_empty()).collect();
        assert_eq!(named.len(), 1, "{b:?}");
        assert_eq!(named[0].name, "Dr. Ahmadi");
        assert!(named[0].auto_named);
        // that's the speaker of segments 0, 1 and 4 in "b"
        let l = labels(&db, "b");
        assert_eq!(l[0], Some(named[0].id));
        assert_eq!(l[4], Some(named[0].id));
        let profiles = db.profiles().unwrap();
        assert_eq!((profiles.len(), profiles[0].recording_count), (1, 2));
        let pid = profiles[0].id.clone();
        assert_eq!(
            db.profile_speakers(std::slice::from_ref(&pid))
                .unwrap()
                .len(),
            2
        );
        // naming again with the same name doesn't add a second voice
        rename(&mut db, "a", 1, "dr. ahmadi", true, &th()).unwrap();
        assert_eq!(db.profiles().unwrap().len(), 1);
        // a speaker the user un-named isn't named again automatically
        let bid = named[0].id;
        rename(&mut db, "b", bid, "", false, &th()).unwrap();
        name_from_profiles(&mut db, "b", &th()).unwrap();
        assert_eq!(
            db.speakers("b")
                .unwrap()
                .iter()
                .find(|s| s.id == bid)
                .unwrap()
                .name,
            ""
        );
        // renaming the voice renames its speakers; forgetting it keeps typed names only
        db.rename_profile(&pid, "Ahmadi").unwrap();
        assert_eq!(
            db.speakers("a")
                .unwrap()
                .iter()
                .find(|s| s.id == 1)
                .unwrap()
                .name,
            "Ahmadi"
        );
        db.delete_profile(&pid).unwrap();
        assert!(db.profiles().unwrap().is_empty());
        let a1 = db
            .speakers("a")
            .unwrap()
            .into_iter()
            .find(|s| s.id == 1)
            .unwrap();
        assert_eq!((a1.name.as_str(), a1.profile_id), ("Ahmadi", None));
    }

    #[test]
    fn speakers_follow_a_new_transcript_by_time() {
        let (mut db, _) = library();
        recluster(&mut db, "a", None, &th()).unwrap();
        // re-transcription: other boundaries, other ids
        let segs = vec![
            seg(0, 0.0, 3.4),
            seg(1, 3.9, 7.6),
            seg(2, 8.0, 15.4),
            seg(3, 16.0, 19.0),
        ];
        db.replace_segments("a", "m2", None, &segs).unwrap();
        assert_eq!(labels(&db, "a"), [Some(0), Some(1), Some(0), Some(0)]);
        // only the uncovered parts are embedded again
        let stored = db.speaker_windows("a").unwrap();
        let more = vec![seg(9, 40.0, 44.0)];
        let plan = plan_windows(&[segs, more].concat(), &[], &stored);
        assert_eq!(plan.iter().map(|w| w.start).collect::<Vec<_>>(), [40.0]);
        assert!(!turns(&db, "a").unwrap().is_empty());
    }

    #[test]
    fn centroids_are_weighted_and_normalized() {
        let c = centroid([
            ([1.0f32, 0.0].as_slice(), 3.0),
            ([0.0f32, 1.0].as_slice(), 1.0),
        ])
        .unwrap();
        assert!((dot(&c, &c) - 1.0).abs() < 1e-6);
        assert!(c[0] > c[1] * 2.5);
        assert!(centroid(std::iter::empty()).is_none());
    }
}
