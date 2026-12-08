//! Slide detection over small grayscale frames sampled from a video.
//!
//! Each frame is reduced to a grid of blocks (mean and spread of each block). Two frames
//! show "the same picture" when only a few blocks differ, which absorbs a moving cursor
//! and compression noise. Blocks that keep changing for most of the video (a webcam tile,
//! a clock, a live chat) are masked out automatically. A slide is a stretch where the
//! picture holds still for at least `dwell` seconds; consecutive stretches merge when the
//! later one only adds content to empty areas (bullets appearing one by one). Finally,
//! slides that look alike are folded into one, so a slide the presenter returns to is one
//! image with several appearances.

/// Width of the frames the detector expects (pixels).
pub const SCAN_W: usize = 320;
/// Height of the frames the detector expects (pixels).
pub const SCAN_H: usize = 180;
const BLOCK: usize = 20;
const COLS: usize = SCAN_W / BLOCK;
const ROWS: usize = SCAN_H / BLOCK;
const BLOCKS: usize = COLS * ROWS;
/// Each block is also kept as a 5×5 grid of 4×4-pixel cell means, so two blocks with the
/// same overall brightness but different text still differ.
const CELL: usize = 4;
const CELLS_PER_SIDE: usize = BLOCK / CELL;
const CELLS: usize = CELLS_PER_SIDE * CELLS_PER_SIDE;
/// A cell whose brightness moves by more than this has really changed (not noise).
const CELL_CHANGE: u8 = 24;

#[derive(Debug, Clone, Copy)]
pub struct DetectParams {
    /// Seconds between sampled frames.
    pub interval: f64,
    /// How long a picture must hold still to count as a slide (seconds).
    pub dwell: f64,
    /// Share of blocks that may differ between "the same" picture (cursor, noise).
    pub noise: f64,
    /// A block counts as changed when its cells move by more than this on average (0–255).
    pub cell_delta: f32,
    /// …or its spread (standard deviation) moves by more than this.
    pub spread_delta: f32,
    /// Blocks with less spread than this are empty background.
    pub blank_spread: f32,
    /// Blocks that change between more than this share of consecutive frames are ignored.
    pub busy_rate: f64,
}

impl Default for DetectParams {
    fn default() -> Self {
        Self {
            interval: 1.0,
            dwell: 2.0,
            noise: 0.025,
            cell_delta: 7.0,
            spread_delta: 7.0,
            blank_spread: 5.0,
            busy_rate: 0.35,
        }
    }
}

/// Per-block statistics of one sampled frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    mean: [f32; BLOCKS],
    spread: [f32; BLOCKS],
    cells: Box<[[u8; CELLS]; BLOCKS]>,
    /// Most common cell brightness: the slide's background.
    background: u8,
}

impl Signature {
    /// Build from a `SCAN_W`×`SCAN_H` 8-bit grayscale frame.
    pub fn from_gray(px: &[u8]) -> Self {
        assert_eq!(
            px.len(),
            SCAN_W * SCAN_H,
            "frame must be {SCAN_W}x{SCAN_H} gray"
        );
        let mut mean = [0f32; BLOCKS];
        let mut spread = [0f32; BLOCKS];
        let mut cells = Box::new([[0u8; CELLS]; BLOCKS]);
        let n = (BLOCK * BLOCK) as f32;
        for by in 0..ROWS {
            for bx in 0..COLS {
                let i = by * COLS + bx;
                let (mut s, mut s2) = (0f32, 0f32);
                let mut cell_sum = [0u32; CELLS];
                for dy in 0..BLOCK {
                    let y = by * BLOCK + dy;
                    for dx in 0..BLOCK {
                        let p = px[y * SCAN_W + bx * BLOCK + dx];
                        let v = p as f32;
                        s += v;
                        s2 += v * v;
                        cell_sum[(dy / CELL) * CELLS_PER_SIDE + dx / CELL] += p as u32;
                    }
                }
                let m = s / n;
                mean[i] = m;
                spread[i] = (s2 / n - m * m).max(0.0).sqrt();
                for (c, sum) in cell_sum.iter().enumerate() {
                    cells[i][c] = (sum / (CELL * CELL) as u32) as u8;
                }
            }
        }
        let mut hist = [0u32; 256];
        for b in cells.iter() {
            for &c in b {
                hist[c as usize] += 1;
            }
        }
        // smooth a little so a background split across two neighbouring values still wins
        let background = (0..256)
            .max_by_key(|&v| {
                hist[v]
                    + if v > 0 { hist[v - 1] } else { 0 }
                    + if v < 255 { hist[v + 1] } else { 0 }
            })
            .unwrap_or(0) as u8;
        Self {
            mean,
            spread,
            cells,
            background,
        }
    }

    /// Nothing on screen: every block is flat and they all have about the same brightness
    /// (a black frame before sharing starts, a blank white page).
    fn is_blank(&self, p: &DetectParams) -> bool {
        let lo = self.mean.iter().cloned().fold(f32::MAX, f32::min);
        let hi = self.mean.iter().cloned().fold(f32::MIN, f32::max);
        hi - lo < 12.0 && self.spread.iter().all(|&s| s < p.blank_spread)
    }

    fn content_blocks(&self, p: &DetectParams, mask: &[bool; BLOCKS]) -> usize {
        (0..BLOCKS)
            .filter(|&i| !mask[i] && self.spread[i] >= p.blank_spread)
            .count()
    }

    /// 64-bit difference hash over an 8×8 grid of block means (for display and quick
    /// matching outside the detector).
    pub fn dhash(&self) -> u64 {
        // resample the COLS×ROWS grid to 9×8 by nearest block
        let cell = |x: usize, y: usize| {
            let bx = (x * COLS) / 9;
            let by = (y * ROWS) / 8;
            self.mean[by * COLS + bx]
        };
        let mut h = 0u64;
        for y in 0..8 {
            for x in 0..8 {
                h = (h << 1) | (cell(x, y) < cell(x + 1, y)) as u64;
            }
        }
        h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Same,
    /// Only empty areas gained content.
    Added,
    Different,
}

struct Compare<'a> {
    p: &'a DetectParams,
    mask: &'a [bool; BLOCKS],
    live: usize,
}

impl<'a> Compare<'a> {
    fn new(p: &'a DetectParams, mask: &'a [bool; BLOCKS]) -> Self {
        let live = mask.iter().filter(|m| !**m).count().max(1);
        Self { p, mask, live }
    }

    fn changed(&self, a: &Signature, b: &Signature, i: usize) -> bool {
        let cell_diff: u32 = a.cells[i]
            .iter()
            .zip(b.cells[i].iter())
            .map(|(x, y)| x.abs_diff(*y) as u32)
            .sum();
        cell_diff as f32 / CELLS as f32 > self.p.cell_delta
            || (a.spread[i] - b.spread[i]).abs() > self.p.spread_delta
    }

    fn classify(&self, from: &Signature, to: &Signature) -> Change {
        let mut changed = 0usize;
        let mut rewritten = 0usize;
        for i in 0..BLOCKS {
            if self.mask[i] || !self.changed(from, to, i) {
                continue;
            }
            changed += 1;
            // content appeared only where there was background (a bullet being added),
            // or something that was there changed or went away
            let lost = from.cells[i]
                .iter()
                .zip(to.cells[i].iter())
                .filter(|(a, b)| {
                    a.abs_diff(**b) > CELL_CHANGE && a.abs_diff(from.background) > CELL_CHANGE / 2
                })
                .count();
            if lost > 1 {
                rewritten += 1;
            }
        }
        let noise = (self.p.noise * self.live as f64).ceil() as usize;
        if changed <= noise.max(1) {
            Change::Same
        } else if rewritten <= noise.max(1) {
            Change::Added
        } else {
            Change::Different
        }
    }

    fn same(&self, a: &Signature, b: &Signature) -> bool {
        self.classify(a, b) == Change::Same
    }

    /// One picture is the other with some content added (in either direction).
    fn same_slide(&self, a: &Signature, b: &Signature) -> bool {
        self.classify(a, b) != Change::Different || self.classify(b, a) != Change::Different
    }
}

/// A sampled frame: its time (seconds from the start of the source) and signature.
pub struct Frame {
    pub time: f64,
    pub sig: Signature,
}

/// One slide found in a source.
#[derive(Debug, Clone)]
pub struct Found {
    /// Which video source the capture comes from (set by the caller; 0 from [`detect`]).
    pub source: usize,
    /// Best moment to capture the slide: the last still frame, so builds are complete.
    pub capture_time: f64,
    pub sig: Signature,
    /// Content blocks in the captured picture (a fuller build wins when merging).
    pub content: usize,
    /// Appearances, in order (seconds from the start of the source).
    pub appearances: Vec<(f64, f64)>,
}

/// A run of near-identical consecutive frames.
struct Still {
    first: usize,
    last: usize,
}

/// Blocks that change between most consecutive frames.
fn busy_mask(frames: &[Frame], p: &DetectParams) -> [bool; BLOCKS] {
    let mut mask = [false; BLOCKS];
    if frames.len() < 4 {
        return mask;
    }
    let none = [false; BLOCKS];
    let cmp = Compare::new(p, &none);
    let mut counts = [0usize; BLOCKS];
    for w in frames.windows(2) {
        for (i, c) in counts.iter_mut().enumerate() {
            if cmp.changed(&w[0].sig, &w[1].sig, i) {
                *c += 1;
            }
        }
    }
    let pairs = (frames.len() - 1) as f64;
    for i in 0..BLOCKS {
        mask[i] = counts[i] as f64 / pairs > p.busy_rate;
    }
    // Masking almost everything means the whole video is moving (not a slide deck); keep
    // the full frame so stills are judged honestly.
    if mask.iter().filter(|m| **m).count() * 10 > BLOCKS * 7 {
        return [false; BLOCKS];
    }
    mask
}

/// Find slides in one source's frames (sorted by time).
pub fn detect(frames: &[Frame], p: &DetectParams) -> Vec<Found> {
    if frames.is_empty() {
        return vec![];
    }
    let mask = busy_mask(frames, p);
    let cmp = Compare::new(p, &mask);

    // 1. still runs: consecutive frames that match each other and the run's first frame
    let mut runs: Vec<Still> = Vec::new();
    let mut start = 0usize;
    for i in 1..=frames.len() {
        let breaks = i == frames.len()
            || !cmp.same(&frames[i - 1].sig, &frames[i].sig)
            || !cmp.same(&frames[start].sig, &frames[i].sig);
        if breaks {
            // the picture was seen unchanged for (about) `dwell` seconds
            let span = frames[i - 1].time - frames[start].time;
            if i - start >= 2 && span + 1e-6 >= p.dwell - p.interval / 2.0 {
                runs.push(Still {
                    first: start,
                    last: i - 1,
                });
            }
            start = i;
        }
    }
    runs.retain(|r| !frames[r.last].sig.is_blank(p));

    // 2. merge consecutive runs into slides (builds, brief interruptions such as a menu)
    struct Open {
        last_frame: usize,
        capture: usize,
        appearance_start: f64,
    }
    let mut slides: Vec<Found> = Vec::new();
    let mut cur: Option<Open> = None;
    let gap_limit = (p.dwell * 2.0).max(4.0);
    let close = |o: &Open, end: f64, slides: &mut Vec<Found>| {
        let sig = frames[o.capture].sig.clone();
        slides.push(Found {
            source: 0,
            capture_time: frames[o.capture].time,
            content: sig.content_blocks(p, &mask),
            sig,
            appearances: vec![(o.appearance_start, end)],
        });
    };
    for r in &runs {
        let run_start = frames[r.first].time;
        match cur.as_mut() {
            Some(o)
                if cmp.classify(&frames[o.capture].sig, &frames[r.first].sig)
                    != Change::Different
                    && run_start - frames[o.last_frame].time <= gap_limit =>
            {
                o.last_frame = r.last;
                o.capture = r.last;
            }
            _ => {
                if let Some(o) = cur.take() {
                    let last = frames[o.last_frame].time;
                    // the slide stays up until the next still picture if the gap is short
                    let end = if run_start - last <= gap_limit {
                        run_start
                    } else {
                        last + p.interval
                    };
                    close(&o, end, &mut slides);
                }
                cur = Some(Open {
                    last_frame: r.last,
                    capture: r.last,
                    appearance_start: run_start,
                });
            }
        }
    }
    if let Some(o) = cur.take() {
        let end = frames[o.last_frame].time + p.interval;
        close(&o, end, &mut slides);
    }
    fold_repeats(slides, &cmp)
}

/// Fold slides that show the same picture (or one is a build of the other) into the first
/// one, keeping every appearance. The fuller picture becomes the capture.
fn fold_repeats(found: Vec<Found>, cmp: &Compare) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for f in found {
        match out.iter_mut().find(|o| cmp.same_slide(&o.sig, &f.sig)) {
            Some(o) => {
                if f.content > o.content {
                    o.source = f.source;
                    o.capture_time = f.capture_time;
                    o.sig = f.sig.clone();
                    o.content = f.content;
                }
                o.appearances.extend(f.appearances);
                o.appearances.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            None => out.push(f),
        }
    }
    out
}

/// Fold slides from several sources (already shifted to the recording's clock).
pub fn merge_sources(mut all: Vec<Found>, p: &DetectParams) -> Vec<Found> {
    all.sort_by(|a, b| {
        let a0 = a.appearances.first().map(|x| x.0).unwrap_or(0.0);
        let b0 = b.appearances.first().map(|x| x.0).unwrap_or(0.0);
        a0.total_cmp(&b0)
    });
    let none = [false; BLOCKS];
    fold_repeats(all, &Compare::new(p, &none))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic slide: light background, a dark title bar and `lines` text-like stripes,
    /// plus an optional label in the corner and a cursor.
    fn frame(title: u8, lines: usize, cursor: Option<(usize, usize)>, cam: Option<u8>) -> Vec<u8> {
        let mut px = vec![245u8; SCAN_W * SCAN_H];
        let mut fill = |x0: usize, y0: usize, w: usize, h: usize, v: u8| {
            for y in y0..(y0 + h).min(SCAN_H) {
                for x in x0..(x0 + w).min(SCAN_W) {
                    px[y * SCAN_W + x] = v;
                }
            }
        };
        // title bar with "words" whose lengths depend on the title
        fill(0, 0, SCAN_W, 26, 40);
        let mut x = 16;
        for w in 0..4usize {
            let len = 12 + (title as usize * 7 + w * 13) % 34;
            fill(x, 8, len, 10, 230);
            x += len + 8;
        }
        // body lines of "words"
        for l in 0..lines {
            let y0 = 44 + l * 26;
            let mut x = 30;
            for w in 0..(5 - l % 2) {
                let len = 14 + (l * 11 + w * 17) % 30;
                fill(x, y0, len, 9, 30);
                x += len + 7;
            }
        }
        if let Some((cx, cy)) = cursor {
            fill(cx, cy, 3, 5, 0);
        }
        if let Some(seed) = cam {
            for y in 140..180 {
                for x in 260..320 {
                    px[y * SCAN_W + x] = ((x * 31 + y * 17) * (seed as usize + 3) % 251) as u8;
                }
            }
        }
        px
    }

    fn frames(spec: &[(u32, Vec<u8>)]) -> Vec<Frame> {
        let mut out = Vec::new();
        let mut t = 0.0;
        for (secs, px) in spec {
            for _ in 0..*secs {
                out.push(Frame {
                    time: t,
                    sig: Signature::from_gray(px),
                });
                t += 1.0;
            }
        }
        out
    }

    fn noise(seed: u32) -> Vec<u8> {
        let mut x = seed.wrapping_mul(0x9E37_79B9) | 1;
        (0..SCAN_W * SCAN_H)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn finds_slides_builds_and_repeats() {
        let mut spec = vec![(10, frame(1, 2, None, None))];
        // a build: 1, 2, then 3 lines on the same slide
        spec.push((6, frame(2, 1, None, None)));
        spec.push((6, frame(2, 2, Some((60, 50)), None)));
        spec.push((6, frame(2, 3, Some((90, 60)), None)));
        // a video clip: every second differs
        for s in 0..6 {
            spec.push((1, noise(s)));
        }
        // back to the first slide, then a new one
        spec.push((8, frame(1, 2, None, None)));
        spec.push((8, frame(3, 4, None, None)));
        let f = frames(&spec);
        let found = detect(&f, &DetectParams::default());
        assert_eq!(found.len(), 3, "{found:#?}");
        // first slide appears twice
        assert_eq!(
            found[0].appearances.len(),
            2,
            "{:?}",
            found
                .iter()
                .map(|f| (f.capture_time, f.appearances.clone()))
                .collect::<Vec<_>>()
        );
        assert_eq!(found[0].appearances[0].0, 0.0);
        assert_eq!(found[0].appearances[1].0, 34.0);
        // the build is one slide captured at its fullest
        assert_eq!(found[1].appearances, vec![(10.0, 28.0)]);
        assert!(found[1].capture_time >= 22.0);
        assert_eq!(found[2].appearances[0].0, 42.0);
    }

    #[test]
    fn cursor_moves_do_not_split_a_slide() {
        let spec: Vec<_> = (0..20)
            .map(|i| (1, frame(5, 3, Some((10 + i * 8, 40 + i * 2)), None)))
            .collect();
        let found = detect(&frames(&spec), &DetectParams::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].appearances, vec![(0.0, 20.0)]);
    }

    #[test]
    fn webcam_tile_is_masked() {
        let mut spec = Vec::new();
        for i in 0..15u8 {
            spec.push((1, frame(1, 2, None, Some(i))));
        }
        for i in 0..15u8 {
            spec.push((1, frame(7, 3, None, Some(100 + i))));
        }
        let found = detect(&frames(&spec), &DetectParams::default());
        assert_eq!(found.len(), 2, "{found:#?}");
    }

    #[test]
    fn short_flashes_and_blank_frames_are_skipped() {
        let spec = vec![
            (5, vec![0u8; SCAN_W * SCAN_H]),
            (1, frame(8, 3, None, None)),
            (5, frame(4, 2, None, None)),
        ];
        let found = detect(&frames(&spec), &DetectParams::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].appearances[0].0, 6.0);
    }

    #[test]
    fn all_motion_yields_nothing() {
        let spec: Vec<_> = (0..30).map(|s| (1, noise(s))).collect();
        assert!(detect(&frames(&spec), &DetectParams::default()).is_empty());
    }
}
