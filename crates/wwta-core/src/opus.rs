//! Opus decoding for the native path.
//!
//! Symphonia demuxes the container (Ogg, Matroska/WebM, MP4) but has no Opus codec. This module
//! decodes the packets with the pure-Rust `oxideav-opus` crate at 48 kHz, applies the header's
//! pre-skip and output gain, mixes to mono and places every packet on the timeline by its
//! timestamp, so a late start or a gap in the stream stays silent instead of pulling later speech
//! forward. The caller resamples the 48 kHz mono output to 16 kHz.

use anyhow::{bail, Result};
use oxideav_opus::{ChannelMapping, ChannelMappingTable, MultistreamDecoder, OpusDecoder};

/// Opus always decodes at 48 kHz here; timestamps below are in 48 kHz samples.
pub const OPUS_RATE: u32 = 48_000;

/// Missing audio shorter than this is timestamp rounding (Matroska stores milliseconds), not a gap.
const GAP_TOLERANCE: i64 = 48 * 5;
/// A jump forward longer than this is taken as a broken timestamp, not as silence to fill.
const MAX_GAP: i64 = OPUS_RATE as i64 * 3600;
/// Largest Opus packet: 120 ms at 48 kHz, per channel.
const MAX_PACKET_SAMPLES: usize = 5760;

/// The container the packets came from. Each states the pre-skip in its own way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    /// Ogg: timestamps are granule positions, which count the pre-skip samples.
    Ogg,
    /// Matroska/WebM: Symphonia has already subtracted `CodecDelay` (the pre-skip) from each
    /// timestamp, but rounded down to whole ticks of the track time base (`tick_ns`).
    Matroska { tick_ns: u64 },
    /// MP4: the header is the `dOps` box (big-endian) and sample times start at the first
    /// decoded sample.
    Mp4,
}

/// The Opus identification header (RFC 7845 section 5.1, or the MP4 `dOps` box).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpusHead {
    pub channels: u8,
    /// Samples (at 48 kHz) to drop from the start of the decoded stream.
    pub pre_skip: u16,
    /// Output gain in dB, Q7.8.
    pub output_gain: i16,
    pub mapping_family: u8,
    pub streams: u8,
    pub coupled: u8,
    pub mapping: Vec<u8>,
}

impl OpusHead {
    /// Parse an `OpusHead` packet. `big_endian` is for the MP4 `dOps` box, which Symphonia hands
    /// over with the `OpusHead` magic prepended.
    pub fn parse(b: &[u8], big_endian: bool) -> Result<Self> {
        if b.len() < 19 || &b[..8] != b"OpusHead" {
            bail!("not an Opus identification header");
        }
        let u16_at = |i: usize| {
            let v = [b[i], b[i + 1]];
            if big_endian {
                u16::from_be_bytes(v)
            } else {
                u16::from_le_bytes(v)
            }
        };
        if b[8] >> 4 != 0 {
            bail!("unsupported Opus header version {}", b[8]);
        }
        let channels = b[9];
        if channels == 0 {
            bail!("Opus header has no channels");
        }
        let pre_skip = u16_at(10);
        let output_gain = u16_at(16) as i16;
        let mapping_family = b[18];
        let (streams, coupled, mapping) = if mapping_family == 0 {
            if channels > 2 {
                bail!("Opus mapping family 0 with {channels} channels");
            }
            (1, channels - 1, (0..channels).collect())
        } else {
            let Some(table) = b.get(21..21 + channels as usize) else {
                bail!("Opus header channel mapping table is truncated");
            };
            let (streams, coupled) = (b[19], b[20]);
            if streams == 0 || coupled > streams {
                bail!("Opus header has {streams} streams, {coupled} coupled");
            }
            (streams, coupled, table.to_vec())
        };
        Ok(Self {
            channels,
            pre_skip,
            output_gain,
            mapping_family,
            streams,
            coupled,
            mapping,
        })
    }

    /// The header to assume when a container has none: family 0 with `channels` channels.
    pub fn plain(channels: u8) -> Self {
        let channels = channels.clamp(1, 2);
        Self {
            channels,
            pre_skip: 0,
            output_gain: 0,
            mapping_family: 0,
            streams: 1,
            coupled: channels - 1,
            mapping: (0..channels).collect(),
        }
    }
}

/// Samples per channel at 48 kHz that an Opus packet decodes to, from its TOC byte (RFC 6716
/// section 3.1).
pub fn packet_samples(packet: &[u8]) -> Option<usize> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let frame = match config {
        0..=11 => [480, 960, 1920, 2880][config as usize % 4],
        12..=15 => [480, 960][config as usize % 2],
        _ => [120, 240, 480, 960][config as usize % 4],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => (*packet.get(1)? & 0x3f) as usize,
    };
    Some(frame * frames).filter(|n| *n <= MAX_PACKET_SAMPLES)
}

enum Decoder {
    Single(Box<OpusDecoder>),
    Multi(MultistreamDecoder),
}

impl Decoder {
    fn new(head: &OpusHead) -> Self {
        if head.mapping_family == 0 {
            // Fixed width: libopus encoders send mono packets in stereo streams at low bitrates.
            Decoder::Single(Box::new(OpusDecoder::with_channels(
                if head.channels == 1 {
                    ChannelMapping::Mono
                } else {
                    ChannelMapping::Stereo
                },
            )))
        } else {
            Decoder::Multi(MultistreamDecoder::new(ChannelMappingTable::new(
                head.streams,
                head.coupled,
                head.mapping.clone(),
            )))
        }
    }

    /// Decode one packet into interleaved f32 samples, returning them and the channel count. A
    /// panic inside the decoder (a damaged packet it doesn't guard against) counts as an error,
    /// so one bad packet can't end the import.
    fn decode(&mut self, packet: &[u8]) -> Result<(Vec<f32>, usize)> {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match self {
            Decoder::Single(d) => d
                .decode_packet_f32(packet)
                .map(|a| (a.pcm, a.channels as usize)),
            Decoder::Multi(d) => d
                .decode_packet_f32(packet)
                .map(|a| (a.pcm, a.channels as usize)),
        }));
        match r {
            Ok(r) => r.map_err(|e| anyhow::anyhow!("{e}")),
            Err(_) => bail!("opus: decoder panicked"),
        }
    }
}

/// Decodes one Opus track packet by packet into 48 kHz mono, keeping the timeline.
pub struct OpusStream {
    head: OpusHead,
    dec: Decoder,
    /// The header's output gain, as a factor.
    gain: f32,
    /// Pre-skip samples still to drop from the decoder's output.
    to_skip: usize,
    /// Added to a packet's 48 kHz timestamp to get the time of its first decoded sample.
    pts_offset: i64,
    /// Where the next decoded sample falls if the stream is continuous.
    next_t: Option<i64>,
    /// Samples written to the output so far: the time of the next output sample.
    written: i64,
    mono: Vec<f32>,
    /// The last packet decoded, written when the next one arrives: only the stream's last
    /// packet may be shortened to the container's duration (see [`Self::finish`]).
    held: Vec<f32>,
    held_t: i64,
    held_dur: Option<usize>,
}

impl OpusStream {
    pub fn new(head: &OpusHead, container: Container) -> Result<Self> {
        let pre_skip = head.pre_skip as i64;
        let pts_offset = match container {
            // A granule position counts decoded samples, pre-skip included.
            Container::Ogg | Container::Mp4 => -pre_skip,
            // The demuxer subtracted floor(CodecDelay / tick) ticks; muxers write CodecDelay as
            // the pre-skip, so put back what the rounding lost.
            Container::Matroska { tick_ns } => {
                let delay_ns = pre_skip as u64 * 1_000_000_000 / OPUS_RATE as u64;
                let ticks = delay_ns / tick_ns.max(1);
                (ticks * tick_ns * OPUS_RATE as u64 / 1_000_000_000) as i64 - pre_skip
            }
        };
        Ok(Self {
            head: head.clone(),
            dec: Decoder::new(head),
            gain: 10f32.powf(head.output_gain as f32 / (20.0 * 256.0)),
            to_skip: head.pre_skip as usize,
            pts_offset,
            next_t: None,
            written: 0,
            mono: Vec::with_capacity(MAX_PACKET_SAMPLES),
            held: Vec::with_capacity(MAX_PACKET_SAMPLES),
            held_t: 0,
            held_dur: None,
        })
    }

    /// Decode one packet. `pts` is its timestamp in 48 kHz samples, `trim_end` the samples to
    /// drop from its end (Ogg's end trim), `dur` the container's packet duration. Mono 48 kHz
    /// output goes to `out`; call [`Self::finish`] after the last packet.
    pub fn packet(
        &mut self,
        pts: Option<i64>,
        data: &[u8],
        trim_end: usize,
        dur: Option<usize>,
        out: &mut dyn FnMut(&[f32]),
    ) {
        let start = pts.map(|p| p + self.pts_offset);
        let t = match (self.next_t, start) {
            (None, Some(s)) if s > MAX_GAP => {
                log::warn!(
                    "opus: stream starts at {}s; starting it at 0",
                    s / OPUS_RATE as i64
                );
                self.pts_offset -= s;
                0
            }
            (None, s) => s.unwrap_or(0),
            // Missing packets, a muted microphone: the gap stays silent (as ffmpeg does).
            (Some(n), Some(s)) if s > n + GAP_TOLERANCE && s - n <= MAX_GAP => s,
            (Some(n), Some(s)) => {
                if (s - n).abs() > GAP_TOLERANCE {
                    log::debug!("opus: timestamp jumps by {} samples; ignored", s - n);
                }
                n
            }
            (Some(n), None) => n,
        };
        let n = match self.dec.decode(data) {
            Ok((pcm, ch)) => {
                self.mixdown(&pcm, ch);
                self.mono.len()
            }
            Err(e) => {
                // A damaged packet becomes silence of its length, so later audio keeps its
                // place. The decoder starts over in case the error left it half-updated.
                log::debug!("{e}; packet replaced by silence");
                self.dec = Decoder::new(&self.head);
                let n = packet_samples(data).unwrap_or(0);
                self.mono.clear();
                self.mono.resize(n, 0.0);
                n
            }
        };
        self.flush_held(None, out);
        self.mono.truncate(n.saturating_sub(trim_end));
        std::mem::swap(&mut self.held, &mut self.mono);
        (self.held_t, self.held_dur) = (t, dur);
        self.next_t = Some(t + n as i64);
    }

    /// Write the last packet. Matroska drops the encoder's end padding by giving the last block
    /// a shorter `BlockDuration` (Symphonia doesn't pass on `DiscardPadding`), so it is cut to
    /// that duration.
    pub fn finish(&mut self, out: &mut dyn FnMut(&[f32])) {
        let dur = self.held_dur;
        self.flush_held(dur, out);
    }

    fn flush_held(&mut self, dur: Option<usize>, out: &mut dyn FnMut(&[f32])) {
        let mut held = std::mem::take(&mut self.held);
        if let Some(d) = dur.filter(|d| (*d as i64) + GAP_TOLERANCE < held.len() as i64) {
            held.truncate(d);
        }
        self.emit(self.held_t, &held, out);
        held.clear();
        self.held = held;
    }

    /// Average the decoded channels into `self.mono`, with the output gain.
    fn mixdown(&mut self, pcm: &[f32], ch: usize) {
        self.mono.clear();
        let ch = ch.max(1);
        let scale = self.gain / ch as f32;
        self.mono
            .extend(pcm.chunks_exact(ch).map(|f| f.iter().sum::<f32>() * scale));
    }

    /// Write the decoded samples of a packet that start at time `t`: drop what is left of the
    /// pre-skip and anything before time 0, and pad with silence up to `t`.
    fn emit(&mut self, mut t: i64, mut s: &[f32], out: &mut dyn FnMut(&[f32])) {
        if self.to_skip > 0 {
            let k = self.to_skip.min(s.len());
            self.to_skip -= k;
            s = &s[k..];
            t += k as i64;
        }
        if t < self.written {
            // Before the start of the timeline (pre-roll of a stream cut from a longer one).
            let k = ((self.written - t) as usize).min(s.len());
            s = &s[k..];
            t += k as i64;
        }
        if s.is_empty() {
            return;
        }
        self.pad_to(t, out);
        out(s);
        self.written += s.len() as i64;
    }

    fn pad_to(&mut self, t: i64, out: &mut dyn FnMut(&[f32])) {
        static ZEROS: [f32; 4800] = [0.0; 4800];
        while self.written < t {
            let n = ((t - self.written) as usize).min(ZEROS.len());
            out(&ZEROS[..n]);
            self.written += n as i64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head_bytes(channels: u8, pre_skip: u16, gain: i16, family: u8) -> Vec<u8> {
        let mut b = b"OpusHead".to_vec();
        b.push(1);
        b.push(channels);
        b.extend_from_slice(&pre_skip.to_le_bytes());
        b.extend_from_slice(&48_000u32.to_le_bytes());
        b.extend_from_slice(&gain.to_le_bytes());
        b.push(family);
        if family != 0 {
            b.extend_from_slice(&[4, 2]);
            b.extend((0..channels).map(|c| c.min(5)));
        }
        b
    }

    struct Match {
        len_diff_ms: f64,
        lag: i64,
        snr_db: f64,
    }

    /// Compare a decode with a reference: length difference, the lag that lines them up best
    /// (0 when the timeline is right) and the signal-to-noise ratio at that lag.
    fn compare(x: &[f32], reference: &[f32]) -> Match {
        let n = x.len().min(reference.len());
        let at = |lag: i64, i: usize| {
            let j = i as i64 + lag;
            (j >= 0 && (j as usize) < x.len()).then(|| x[j as usize] as f64)
        };
        let corr = |lag: i64| -> f64 {
            (0..n)
                .filter_map(|i| Some(at(lag, i)? * reference[i] as f64))
                .sum()
        };
        let lag = (-160..=160i64)
            .max_by(|a, b| corr(*a).total_cmp(&corr(*b)))
            .unwrap();
        let sig: f64 = reference[..n].iter().map(|v| (*v as f64).powi(2)).sum();
        let err: f64 = (0..n)
            .map(|i| (at(lag, i).unwrap_or(0.0) - reference[i] as f64).powi(2))
            .sum();
        Match {
            len_diff_ms: (x.len() as f64 - reference.len() as f64) / 16.0,
            lag,
            snr_db: 10.0 * (sig / err.max(1e-12)).log10(),
        }
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/opus")
            .join(name)
    }

    fn decode(path: &std::path::Path) -> Vec<f32> {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        crate::audio::decode_to_16k_mono(path, &cancel, &mut |_| {}).unwrap()
    }

    const MS: usize = 16; // samples per millisecond at 16 kHz

    #[test]
    fn fixtures_match_libopus() {
        // (file, libopus reference, length of the source audio in ms)
        for (file, reference, len_ms) in [
            ("stereo-vp8.webm", "stereo-vp8.ref.flac", 1000),
            ("mono-16k.opus", "mono-16k.ref.flac", 1000),
            ("stereo-44k.ogg", "stereo-44k.ref.flac", 1000),
            ("surround.opus", "surround.ref.flac", 500),
            // ffmpeg ignores where the MP4 edit list ends; its decode runs 13.5 ms long.
            ("mono.mp4", "mono.ref.flac", 500),
        ] {
            let x = decode(&fixture(file));
            let r = decode(&fixture(reference));
            let m = compare(&x, &r);
            eprintln!(
                "{file}: {} samples, {:+.1} ms vs the reference, lag {}, SNR {:.1} dB",
                x.len(),
                m.len_diff_ms,
                m.lag,
                m.snr_db
            );
            let len_err = x.len() as f64 / MS as f64 - len_ms as f64;
            assert!(len_err.abs() <= 2.0, "{file}: length off by {len_err} ms");
            assert_eq!(m.lag, 0, "{file}: timeline shifted (pre-skip)");
            assert!(m.snr_db > 45.0, "{file}: SNR {:.1} dB", m.snr_db);
        }
    }

    #[test]
    fn late_start_and_gap_keep_their_place() {
        // late-gap.webm is late-gap-source.opus placed at 0.4 s next to a video track, with the
        // packets from 0.5 s on (0.9 s on the timeline) moved 0.3 s later.
        let x = decode(&fixture("late-gap.webm"));
        let src = decode(&fixture("late-gap-source.opus"));
        let r = decode(&fixture("late-gap.ref.flac"));
        assert!(
            (x.len() as f64 / MS as f64 - 1700.0).abs() <= 2.0,
            "{}",
            x.len()
        );
        let silent = |a: usize, b: usize| x[a * MS..b * MS].iter().all(|v| *v == 0.0);
        assert!(silent(0, 399), "audio before the track starts");
        assert!(silent(925, 1175), "the hole is not silent");
        // Before the hole the audio is the source moved by 0.4 s, after it by 0.7 s (to within
        // a millisecond: WebM timestamps are whole milliseconds).
        for (at, from, len) in [(410, 10, 450), (1230, 530, 450)] {
            let m = compare(
                &x[at * MS..(at + len) * MS],
                &src[from * MS..(from + len) * MS],
            );
            assert!(m.lag.abs() <= MS as i64, "at {at} ms: lag {}", m.lag);
            let m = compare(&x[at * MS..(at + len) * MS], &r[at * MS..(at + len) * MS]);
            assert!(
                m.lag.abs() <= MS as i64,
                "at {at} ms vs ffmpeg: lag {}",
                m.lag
            );
        }
        let m = compare(&x[410 * MS..860 * MS], &src[10 * MS..460 * MS]);
        // Not bit-identical: whole-millisecond timestamps move the 48 kHz samples by up to one
        // sample against the 16 kHz grid.
        assert!(m.snr_db > 35.0, "SNR {:.1} dB", m.snr_db);
    }

    #[test]
    fn damaged_packets_keep_the_timeline() {
        // Every tenth packet garbled: the length stays, and the audio around it decodes.
        let head = OpusHead::plain(1);
        let mut stream = OpusStream::new(&head, Container::Ogg).unwrap();
        let mut out = Vec::new();
        let good = [0xf8, 0xff, 0xfe]; // CELT FB 20 ms, a few payload bytes
        for i in 0..50i64 {
            let data: &[u8] = if i % 10 == 3 { &[0xfb, 1, 2] } else { &good };
            stream.packet(Some(i * 960), data, 0, None, &mut |s| {
                out.extend_from_slice(s)
            });
        }
        stream.finish(&mut |s| out.extend_from_slice(s));
        assert_eq!(out.len(), 50 * 960);
    }

    /// Real speech through every Opus mode and several input rates, decoded natively and by
    /// libopus through ffmpeg. Needs ffmpeg with libopus and libvpx on PATH:
    /// `cargo test -p wwta-core opus -- --ignored`.
    #[test]
    #[ignore]
    fn speech_matches_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        let speech = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/radio-geek-002-excerpt.mp3");
        let ff = |args: &[&str]| {
            let ok = std::process::Command::new("ffmpeg")
                .args(["-nostdin", "-loglevel", "error", "-y"])
                .args(args)
                .status()
                .expect("ffmpeg on PATH")
                .success();
            assert!(ok, "ffmpeg {args:?}");
        };
        let speech = speech.to_str().unwrap();
        // libopus takes 8, 12, 16, 24 or 48 kHz; ffmpeg converts the other source rates for it.
        for (name, rate, ch, opts) in [
            ("silk8k.opus", "8000", "1", "-b:a 12k -application voip"),
            ("hybrid22k.ogg", "22050", "2", "-b:a 24k -application voip"),
            ("celt32k.webm", "32000", "2", "-b:a 64k -application audio"),
            (
                "lowdelay.opus",
                "48000",
                "1",
                "-b:a 48k -application lowdelay -frame_duration 5",
            ),
            (
                "long-frames.mka",
                "44100",
                "2",
                "-b:a 32k -frame_duration 120",
            ),
        ] {
            let f = dir.path().join(name);
            let f = f.to_str().unwrap();
            let resample = format!("aresample={rate}");
            let mut args = vec!["-i", speech, "-af", &resample, "-ac", ch, "-c:a", "libopus"];
            args.extend(opts.split(' '));
            args.push(f);
            ff(&args);
            let r = dir.path().join(format!("{name}.ref.flac"));
            let r = r.to_str().unwrap();
            ff(&[
                "-c:a",
                "libopus",
                "-i",
                f,
                "-ac",
                "1",
                "-ar",
                "16000",
                "-sample_fmt",
                "s16",
                r,
            ]);
            let x = decode(std::path::Path::new(f));
            let m = compare(&x, &decode(std::path::Path::new(r)));
            eprintln!(
                "{name}: {:+.1} ms vs ffmpeg, lag {}, SNR {:.1} dB",
                m.len_diff_ms, m.lag, m.snr_db
            );
            assert!(m.len_diff_ms.abs() <= 2.0, "{name}: length");
            assert_eq!(m.lag, 0, "{name}: lag");
            assert!(m.snr_db > 40.0, "{name}: SNR");
        }
    }

    #[test]
    fn parses_opus_head() {
        let h = OpusHead::parse(&head_bytes(2, 312, -256, 0), false).unwrap();
        assert_eq!(
            (h.channels, h.pre_skip, h.output_gain, h.streams, h.coupled),
            (2, 312, -256, 1, 1)
        );
        assert_eq!(h.mapping, vec![0, 1]);
        let h = OpusHead::parse(&head_bytes(6, 312, 0, 1), false).unwrap();
        assert_eq!((h.streams, h.coupled, h.mapping.len()), (4, 2, 6));
        assert!(OpusHead::parse(&head_bytes(3, 312, 0, 0), false).is_err());
        assert!(OpusHead::parse(b"OpusTags", false).is_err());
        let mut be = head_bytes(1, 0, 0, 0);
        be[10..12].copy_from_slice(&312u16.to_be_bytes());
        assert_eq!(OpusHead::parse(&be, true).unwrap().pre_skip, 312);
    }

    #[test]
    fn packet_durations_from_toc() {
        assert_eq!(packet_samples(&[1 << 3]), Some(960)); // SILK NB 20 ms
        assert_eq!(packet_samples(&[(31 << 3) | 1]), Some(1920)); // CELT 20 ms x2
        assert_eq!(packet_samples(&[(16 << 3) | 3, 3]), Some(360)); // CELT 2.5 ms x3
        assert_eq!(packet_samples(&[(3 << 3) | 3, 3]), None); // 3 x 60 ms is too long
        assert_eq!(packet_samples(&[]), None);
    }

    #[test]
    fn matroska_offset_restores_rounded_codec_delay() {
        let head = OpusHead {
            pre_skip: 312,
            ..OpusHead::plain(1)
        };
        // 6.5 ms of pre-skip; the demuxer subtracted 6 ms ticks.
        let s = OpusStream::new(&head, Container::Matroska { tick_ns: 1_000_000 }).unwrap();
        assert_eq!(s.pts_offset, 288 - 312);
        let s = OpusStream::new(&head, Container::Ogg).unwrap();
        assert_eq!(s.pts_offset, -312);
    }
}
