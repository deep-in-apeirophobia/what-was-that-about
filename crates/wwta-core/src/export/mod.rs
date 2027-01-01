//! Transcript exports.
//!
//! Plain text, subtitles, CSV and JSON are written straight from the segments. Markdown, Word
//! and PDF are rendered from one document model ([`Doc`]), which is also what the export dialog
//! previews for Word and PDF, so all three read the same. Those three can also show the slides
//! found in a video, each followed by what was said while it was on screen.

mod docx;
mod pdf;

use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::llm::{speaker_names, SpeakerNames};
use crate::slides::Slide;
use crate::text::fmt_time;
use crate::types::{Analysis, Note, Segment, Speaker};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Txt,
    Md,
    Srt,
    Vtt,
    Csv,
    Json,
    Docx,
    Pdf,
}

impl Format {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "txt" => Self::Txt,
            "md" => Self::Md,
            "srt" => Self::Srt,
            "vtt" => Self::Vtt,
            "csv" => Self::Csv,
            "json" => Self::Json,
            "docx" => Self::Docx,
            "pdf" => Self::Pdf,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Txt => "txt",
            Self::Md => "md",
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Csv => "csv",
            Self::Json => "json",
            Self::Docx => "docx",
            Self::Pdf => "pdf",
        }
    }
}

/// What goes into an export. Formats ignore options that don't apply to them: subtitles always
/// carry timings, and plain text, subtitles and CSV hold only the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", default)]
pub struct ExportOptions {
    pub timestamps: bool,
    /// Speaker names, when speakers were detected.
    pub speakers: bool,
    /// The AI summary, key points, action items and chapter headings.
    pub analysis: bool,
    /// The user's notes.
    pub notes: bool,
    /// Slides found in the video, each before what was said while it was shown (Markdown, Word
    /// and PDF).
    pub slides: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            timestamps: true,
            speakers: true,
            analysis: true,
            notes: true,
            slides: false,
        }
    }
}

/// Everything an export reads from one recording.
pub struct Source<'a> {
    pub title: &'a str,
    pub duration_sec: Option<f64>,
    /// RFC 3339; only the date is shown.
    pub created_at: &'a str,
    pub segments: &'a [Segment],
    /// Export only the first `limit` segments (the dialog's preview); citations still resolve
    /// against all of them.
    pub limit: usize,
    pub analysis: Option<&'a Analysis>,
    pub notes: &'a [Note],
    pub speakers: &'a [Speaker],
    /// The recording's slides; hidden ones are left out.
    pub slides: &'a [Slide],
}

impl Source<'_> {
    /// The segments that go into the export.
    pub fn shown(&self) -> &[Segment] {
        &self.segments[..self.limit.min(self.segments.len())]
    }

    /// Markdown from the user or the AI as runs, with citations of this transcript's sentences
    /// (`[12]`, `[12-15]`) shown as their times, which mean something outside the app.
    fn md_runs(&self, text: &str, o: &ExportOptions) -> Vec<Run> {
        use std::sync::LazyLock;
        static CITE: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\[(\d+)(?:\s*[-–]\s*(\d+))?\]").expect("valid regex")
        });
        let time = |id: &str| {
            let id: u32 = id.parse().ok()?;
            let s = self.segments.iter().find(|s| s.id == id)?;
            Some(fmt_time(s.start))
        };
        let text = if o.timestamps {
            CITE.replace_all(text, |c: &regex::Captures| {
                match (time(&c[1]), c.get(2).map(|m| time(m.as_str()))) {
                    (Some(a), None) => format!("[{a}]"),
                    (Some(a), Some(Some(b))) => format!("[{a}\u{200e}–\u{200e}{b}]"),
                    _ => c[0].to_string(),
                }
            })
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        inline_md(&text)
    }

    /// Speaker names to print, or none when they're switched off.
    fn names(&self, o: &ExportOptions) -> SpeakerNames {
        if o.speakers {
            speaker_names(self.speakers)
        } else {
            SpeakerNames::new()
        }
    }

    fn analysis(&self, o: &ExportOptions) -> Option<&Analysis> {
        self.analysis.filter(|_| o.analysis)
    }

    fn notes(&self, o: &ExportOptions) -> &[Note] {
        if o.notes {
            self.notes
        } else {
            &[]
        }
    }

    /// Every time a slide that isn't hidden was shown, in order: (start, slide).
    fn slide_showings(&self, o: &ExportOptions) -> Vec<(f64, &Slide)> {
        if !o.slides {
            return vec![];
        }
        let mut v: Vec<(f64, &Slide)> = self
            .slides
            .iter()
            .filter(|s| !s.hidden)
            .flat_map(|s| s.appearances.iter().map(move |a| (a.start, s)))
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    }
}

/// Folder of a Markdown export's slide images, next to the `.md` file: "<name> slides".
pub fn slide_dir_name(md_stem: &str) -> String {
    format!("{} slides", md_stem.trim())
}

/// A path segment as it goes in a Markdown link: characters that would end the link or start
/// a fragment or query (space, `#`, `?`, `%`, brackets…) percent-encoded. Other letters,
/// Persian included, stay as they are, which Markdown readers accept.
fn link_segment(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_control() || " \"#%<>?[\\]^`{|}()'".contains(c) {
            let _ = write!(o, "%{:02X}", c as u32);
        } else {
            o.push(c);
        }
    }
    o
}

/// A slide's image file inside that folder.
fn slide_file(number: u32) -> String {
    format!("slide-{number:02}.jpg")
}

/// The finished file.
pub fn render(format: Format, src: &Source, o: &ExportOptions) -> anyhow::Result<Vec<u8>> {
    Ok(match format {
        Format::Docx => docx::write(&build_doc(src, o))?,
        Format::Pdf => {
            if let Some(c) = pdf_unsupported(src, o) {
                anyhow::bail!(
                    "PDF export can't show some of this transcript's characters (such as “{c}”) \
                     yet. Export as Word or Markdown instead."
                );
            }
            pdf::write(&build_doc(src, o))?
        }
        Format::Csv => {
            // A byte-order mark so Excel reads the file as UTF-8, not the system code page.
            let mut b = "\u{feff}".as_bytes().to_vec();
            b.extend(csv(src, o).into_bytes());
            b
        }
        _ => render_text(format, src, o, &slide_dir_name(src.title))
            .expect("every other format is text")
            .into_bytes(),
    })
}

/// Render and save the export at `path`. A Markdown export with slides also writes their
/// images into a folder beside it (see [`slide_dir_name`]), which its links point to.
pub fn write(format: Format, src: &Source, o: &ExportOptions, path: &Path) -> anyhow::Result<()> {
    let body = if format == Format::Md {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| src.title.to_string());
        let dir_name = slide_dir_name(&stem);
        let doc = build_doc(src, o);
        let slides = doc_slides(&doc);
        if !slides.is_empty() {
            let dir = path.with_file_name(&dir_name);
            std::fs::create_dir_all(&dir)?;
            for (number, image) in slides {
                std::fs::copy(image, dir.join(slide_file(number)))?;
            }
        }
        markdown(&doc, &dir_name).into_bytes()
    } else {
        render(format, src, o)?
    };
    std::fs::write(path, body)?;
    Ok(())
}

/// The distinct slides a document shows: (number, image path).
fn doc_slides(doc: &Doc) -> Vec<(u32, &str)> {
    let mut v: Vec<(u32, &str)> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Slide { number, image, .. } => Some((*number, image.as_str())),
            _ => None,
        })
        .collect();
    v.sort_by_key(|x| x.0);
    v.dedup_by_key(|x| x.0);
    v
}

/// What the export dialog shows: the file itself for text formats, the document model for
/// Word and PDF.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Preview {
    Text { text: String },
    Document { doc: Doc },
}

pub fn preview(format: Format, src: &Source, o: &ExportOptions) -> Preview {
    match render_text(format, src, o, &slide_dir_name(src.title)) {
        Some(text) => Preview::Text { text },
        None => Preview::Document {
            doc: build_doc(src, o),
        },
    }
}

/// `slide_dir` is where a Markdown export's slide images go (relative to the file).
fn render_text(format: Format, src: &Source, o: &ExportOptions, slide_dir: &str) -> Option<String> {
    let names = src.names(o);
    Some(match format {
        Format::Txt => txt(src.shown(), &names, o.timestamps),
        Format::Srt => srt(src.shown(), &names),
        Format::Vtt => vtt(src.shown(), &names),
        Format::Csv => csv(src, o),
        Format::Json => json(src, o),
        Format::Md => markdown(&build_doc(src, o), slide_dir),
        Format::Docx | Format::Pdf => return None,
    })
}

fn ts(secs: f64, sep: char) -> String {
    let ms = (secs.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}{sep}{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}

fn who<'a>(s: &Segment, names: &'a SpeakerNames) -> Option<&'a str> {
    s.speaker.and_then(|sp| names.get(&sp)).map(String::as_str)
}

fn srt(segs: &[Segment], names: &SpeakerNames) -> String {
    let mut o = String::new();
    for (i, s) in segs.iter().enumerate() {
        let speaker = who(s, names).map(|n| format!("{n}: ")).unwrap_or_default();
        let _ = write!(
            o,
            "{}\n{} --> {}\n{speaker}{}\n\n",
            i + 1,
            ts(s.start, ','),
            ts(s.end, ','),
            s.text.trim()
        );
    }
    o
}

fn vtt(segs: &[Segment], names: &SpeakerNames) -> String {
    let mut o = String::from("WEBVTT\n\n");
    for s in segs {
        // WebVTT voice spans name the speaker
        let speaker = who(s, names)
            .map(|n| format!("<v {}>", n.replace(['<', '>', '&'], "")))
            .unwrap_or_default();
        let _ = write!(
            o,
            "{} --> {}\n{speaker}{}\n\n",
            ts(s.start, '.'),
            ts(s.end, '.'),
            s.text.trim()
        );
    }
    o
}

fn txt(segs: &[Segment], names: &SpeakerNames, timestamps: bool) -> String {
    let mut o = String::new();
    for s in segs {
        if timestamps {
            let _ = write!(o, "[{}] ", fmt_time(s.start));
        }
        if let Some(n) = who(s, names) {
            let _ = write!(o, "{n}: ");
        }
        o.push_str(s.text.trim());
        o.push('\n');
    }
    o
}

/// RFC 4180: CRLF rows, fields quoted when they hold a comma, quote or line break.
fn csv(src: &Source, o: &ExportOptions) -> String {
    fn field(s: &str) -> String {
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    }
    let names = src.names(o);
    let with_speakers = !names.is_empty();
    let mut header = vec![];
    if o.timestamps {
        header.extend(["start", "end"]);
    }
    if with_speakers {
        header.push("speaker");
    }
    header.push("text");
    let mut out = header.join(",") + "\r\n";
    for s in src.shown() {
        let mut row = vec![];
        if o.timestamps {
            row.push(ts(s.start, '.'));
            row.push(ts(s.end, '.'));
        }
        if with_speakers {
            row.push(field(who(s, &names).unwrap_or("")));
        }
        row.push(field(s.text.trim()));
        out.push_str(&row.join(","));
        out.push_str("\r\n");
    }
    out
}

fn json(src: &Source, o: &ExportOptions) -> String {
    let segments: Vec<serde_json::Value> = src
        .shown()
        .iter()
        .map(|s| {
            let mut v = serde_json::to_value(s).unwrap_or_default();
            if let Some(m) = v.as_object_mut() {
                if !o.timestamps {
                    for k in ["start", "end", "words"] {
                        m.remove(k);
                    }
                }
                if !o.speakers {
                    m.remove("speaker");
                }
            }
            v
        })
        .collect();
    // without timestamps, notes and chapters lose their times too (as in the documents)
    let untimed = |v: &mut serde_json::Value| {
        if let Some(items) = v.as_array_mut() {
            for item in items.iter_mut().filter_map(|i| i.as_object_mut()) {
                item.remove("start");
                item.remove("end");
            }
        }
    };
    let mut v = serde_json::json!({ "title": src.title, "segments": segments });
    if let Some(a) = src.analysis(o) {
        let mut a = serde_json::to_value(a).unwrap_or_default();
        if !o.timestamps {
            untimed(&mut a["chapters"]);
        }
        v["analysis"] = a;
    }
    if !src.notes(o).is_empty() {
        let mut notes = serde_json::to_value(src.notes(o)).unwrap_or_default();
        if !o.timestamps {
            untimed(&mut notes);
        }
        v["notes"] = notes;
    }
    if o.speakers && !src.speakers.is_empty() {
        // segments refer to these by `speaker` id
        v["speakers"] = src
            .speakers
            .iter()
            .filter(|s| s.segment_count > 0)
            .map(|s| serde_json::json!({ "id": s.id, "name": s.label() }))
            .collect();
    }
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

// ------------------------------------------------------------------ document model

/// A formatted transcript, rendered as Markdown, Word or PDF.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Doc {
    pub title: String,
    /// "1:02:05 · 2026-11-30"
    pub meta: String,
    /// Most of the transcript reads right to left. Headings and speaker names follow it;
    /// paragraphs follow their own text.
    pub rtl: bool,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Block {
    Heading {
        level: u8,
        text: String,
    },
    /// Starts a speaker's turn in the transcript.
    Speaker {
        name: String,
    },
    Para {
        runs: Vec<Run>,
    },
    /// A bullet; `task` for action items.
    Item {
        runs: Vec<Run>,
        task: bool,
    },
    /// A slide from the video, shown before what was said while it was on screen.
    Slide {
        /// 1-based, in order of first appearance.
        number: u32,
        /// The JPEG on disk.
        image: String,
        width: u32,
        height: u32,
        /// "Slide 3 · 1:34"
        caption: String,
    },
}

/// A stretch of text in one style. Runs join without anything in between.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub text: String,
    pub style: Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Style {
    Plain,
    /// Timestamps.
    Muted,
    Bold,
}

impl Run {
    fn plain(t: impl Into<String>) -> Self {
        Self {
            text: t.into(),
            style: Style::Plain,
        }
    }
    fn muted(t: impl Into<String>) -> Self {
        Self {
            text: t.into(),
            style: Style::Muted,
        }
    }
}

/// Runs of Markdown text (AI summaries and notes are Markdown): `**bold**` and `__bold__`
/// become bold runs; anything else stays as written.
fn inline_md(text: &str) -> Vec<Run> {
    let mut runs = vec![];
    let mut rest = text;
    loop {
        let open = ["**", "__"]
            .iter()
            .filter_map(|m| rest.find(m).map(|i| (i, *m)))
            .min();
        let Some((i, marker)) = open else { break };
        let inner = &rest[i + 2..];
        // the closing marker, with text in between that doesn't start or end in a space
        let close = inner
            .find(marker)
            .filter(|&j| j > 0 && !inner[..j].starts_with(' ') && !inner[..j].ends_with(' '));
        let Some(j) = close else {
            runs.push(Run::plain(&rest[..i + 2]));
            rest = inner;
            continue;
        };
        if i > 0 {
            runs.push(Run::plain(&rest[..i]));
        }
        runs.push(Run {
            text: inner[..j].to_string(),
            style: Style::Bold,
        });
        rest = &inner[j + 2..];
    }
    if !rest.is_empty() {
        runs.push(Run::plain(rest));
    }
    // merge neighbouring plain runs left by unmatched markers
    let mut out: Vec<Run> = vec![];
    for r in runs {
        match out.last_mut() {
            Some(last) if last.style == Style::Plain && r.style == Style::Plain => {
                last.text.push_str(&r.text)
            }
            _ => out.push(r),
        }
    }
    out
}

/// A list item's text when `line` is one (`- x`, `* x`, `• x`, `1. x`, `1) x`).
fn list_item(line: &str) -> Option<&str> {
    if let Some(rest) = ["- ", "* ", "• "].iter().find_map(|m| line.strip_prefix(m)) {
        return Some(rest);
    }
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let rest = &line[digits..];
    (digits > 0)
        .then(|| rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")))
        .flatten()
}

impl Source<'_> {
    /// Blocks of multi-line Markdown (the AI summary asks for a paragraph, then bullets):
    /// list lines become items, `#` headings bold paragraphs, other lines join into paragraphs.
    fn md_blocks(&self, text: &str, o: &ExportOptions) -> Vec<Block> {
        let mut blocks = vec![];
        let mut para: Vec<&str> = vec![];
        let flush = |para: &mut Vec<&str>, blocks: &mut Vec<Block>| {
            if !para.is_empty() {
                blocks.push(Block::Para {
                    runs: self.md_runs(&para.join(" "), o),
                });
                para.clear();
            }
        };
        for line in text.lines().map(str::trim) {
            if line.is_empty() {
                flush(&mut para, &mut blocks);
            } else if let Some(item) = list_item(line) {
                flush(&mut para, &mut blocks);
                blocks.push(Block::Item {
                    runs: self.md_runs(item.trim(), o),
                    task: false,
                });
            } else if line.starts_with('#') {
                flush(&mut para, &mut blocks);
                let heading = line.trim_start_matches('#').trim();
                blocks.push(Block::Para {
                    runs: vec![Run {
                        text: heading.to_string(),
                        style: Style::Bold,
                    }],
                });
            } else {
                para.push(line);
            }
        }
        flush(&mut para, &mut blocks);
        blocks
    }
}

/// A character in a script the PDF's font can't show, when the PDF for these options would be
/// mostly unreadable (see `pdf::unsupported_char`): the whole document, or the transcript on
/// its own (a short Chinese transcript must not pass because the notes are long and English).
/// The PDF export refuses then.
pub fn pdf_unsupported(src: &Source, o: &ExportOptions) -> Option<char> {
    pdf::unsupported_in(src.shown().iter().map(|s| s.text.as_str()))
        .or_else(|| pdf::unsupported_char(&build_doc(src, o)))
}

pub fn build_doc(src: &Source, o: &ExportOptions) -> Doc {
    let mut meta = vec![];
    if let Some(d) = src.duration_sec.filter(|d| *d > 0.0) {
        meta.push(fmt_time(d));
    }
    if let Some(date) = src.created_at.get(..10) {
        meta.push(date.to_string());
    }
    let mut blocks = vec![];
    let h2 = |text: &str| Block::Heading {
        level: 2,
        text: text.into(),
    };

    let analysis = src.analysis(o);
    if let Some(a) = analysis {
        if !a.summary.trim().is_empty() {
            blocks.push(h2("Summary"));
            blocks.extend(src.md_blocks(&a.summary, o));
        }
        let action_items: Vec<String> = a.action_items.iter().map(|i| i.line()).collect();
        for (title, items, task) in [
            ("Key points", &a.key_points, false),
            ("Action items", &action_items, true),
        ] {
            if items.is_empty() {
                continue;
            }
            blocks.push(h2(title));
            blocks.extend(items.iter().map(|k| Block::Item {
                runs: src.md_runs(k.trim(), o),
                task,
            }));
        }
    }

    let notes = src.notes(o);
    if !notes.is_empty() {
        blocks.push(h2("Notes"));
        for n in notes {
            let mut runs = vec![];
            if o.timestamps {
                // left-to-right marks keep "0:01–1:05" in order inside Persian text
                runs.push(Run::muted(format!(
                    "{}\u{200e}–\u{200e}{}",
                    fmt_time(n.start),
                    fmt_time(n.end)
                )));
                runs.push(Run::plain(" "));
            }
            runs.extend(src.md_runs(n.body.trim(), o));
            blocks.push(Block::Item { runs, task: false });
        }
    }

    if !blocks.is_empty() {
        blocks.push(h2("Transcript"));
    }
    let names = src.names(o);
    let chapters = analysis.map(|a| a.chapters.as_slice()).unwrap_or(&[]);
    let showings = src.slide_showings(o);
    let mut next_slide = 0;
    let slide_block = |(start, s): (f64, &Slide)| {
        let number = s.idx + 1;
        Block::Slide {
            number,
            image: s.image_path.clone(),
            width: s.width,
            height: s.height,
            caption: if o.timestamps {
                format!("Slide {number} · {}", fmt_time(start))
            } else {
                format!("Slide {number}")
            },
        }
    };
    let mut last_speaker = None;
    for s in src.shown() {
        if let Some(c) = chapters.iter().find(|c| c.start_segment == s.id) {
            let text = if o.timestamps {
                format!("{} ({})", c.title.trim(), fmt_time(c.start))
            } else {
                c.title.trim().to_string()
            };
            blocks.push(Block::Heading { level: 3, text });
            last_speaker = None; // name the speaker again under a new heading
        }
        // slides that came up before this sentence started, or within half a second after:
        // slides are sampled once a second, so one found at 10.25 s changed somewhere in the
        // second before, and a sentence starting at 10.0 s is about it. A sentence well under
        // way when a slide changes stays with the slide before.
        while let Some(&sh) = showings.get(next_slide).filter(|sh| sh.0 < s.start + 0.5) {
            blocks.push(slide_block(sh));
            next_slide += 1;
            last_speaker = None;
        }
        match who(s, &names) {
            Some(name) if last_speaker != s.speaker => {
                blocks.push(Block::Speaker { name: name.into() });
                last_speaker = s.speaker;
            }
            Some(_) => {}
            // a sentence nobody was assigned to doesn't belong to the speaker above it
            None if last_speaker.is_some() => {
                blocks.push(Block::Speaker {
                    name: "Unknown speaker".into(),
                });
                last_speaker = None;
            }
            None => {}
        }
        let mut runs = vec![];
        if o.timestamps {
            runs.push(Run::muted(fmt_time(s.start)));
            runs.push(Run::plain(" "));
        }
        runs.push(Run::plain(s.text.trim()));
        blocks.push(Block::Para { runs });
    }
    // slides after the last sentence, unless the transcript was cut short (the preview)
    if src.shown().len() == src.segments.len() {
        blocks.extend(showings[next_slide..].iter().copied().map(slide_block));
    }

    let shown = src.shown();
    let rtl_segments = shown.iter().filter(|s| is_rtl(&s.text)).count();
    Doc {
        title: src.title.to_string(),
        meta: meta.join(" · "),
        rtl: if shown.is_empty() {
            is_rtl(src.title)
        } else {
            rtl_segments * 2 > shown.len()
        },
        blocks,
    }
}

/// `slide_dir`: the folder the slide images are in, relative to the Markdown file.
fn markdown(doc: &Doc, slide_dir: &str) -> String {
    fn runs(rs: &[Run]) -> String {
        rs.iter()
            .map(|r| match r.style {
                Style::Plain => r.text.replace('\n', "\n  "),
                Style::Muted => format!("[{}]", r.text),
                Style::Bold => format!("**{}**", r.text),
            })
            .collect()
    }
    let mut o = format!("# {}\n\n", doc.title);
    if !doc.meta.is_empty() {
        let _ = write!(o, "*{}*\n\n", doc.meta);
    }
    for b in &doc.blocks {
        match b {
            Block::Heading { level, text } => {
                let _ = write!(o, "{} {text}\n\n", "#".repeat(*level as usize));
            }
            Block::Speaker { name } => {
                let _ = write!(o, "**{name}:**\n\n");
            }
            Block::Para { runs: r } => {
                let _ = write!(o, "{}\n\n", runs(r));
            }
            Block::Item { runs: r, task } => {
                let _ = writeln!(o, "- {}{}", if *task { "[ ] " } else { "" }, runs(r));
            }
            Block::Slide {
                number, caption, ..
            } => {
                let link = format!("{}/{}", link_segment(slide_dir), slide_file(*number));
                let _ = write!(
                    o,
                    "![{caption}]({link})

*{caption}*

"
                );
            }
        }
    }
    // a blank line after each list
    let mut out = String::with_capacity(o.len());
    let mut lines = o.lines().peekable();
    while let Some(l) = lines.next() {
        out.push_str(l);
        out.push('\n');
        if l.starts_with("- ")
            && lines
                .peek()
                .is_some_and(|n| !n.starts_with("- ") && !n.starts_with("  "))
        {
            out.push('\n');
        }
    }
    out
}

/// True when `text` reads right to left (its first strong character is RTL).
/// Which way text mostly reads: `Some(true)` when most of its words are right to left (ties go
/// to the first word), `None` when it has no letters. Counting words, not taking the first,
/// keeps a Persian sentence that starts with an English word right to left. Words, not
/// letters, because Persian words are short (vowels aren't written).
pub(crate) fn direction(text: &str) -> Option<bool> {
    use unicode_bidi::BidiClass::{AL, L, R};
    let word_dir = |w: &str| {
        w.chars().find_map(|c| match unicode_bidi::bidi_class(c) {
            R | AL => Some(true),
            L => Some(false),
            _ => None,
        })
    };
    let dirs: Vec<bool> = text.split_whitespace().filter_map(word_dir).collect();
    let rtl = dirs.iter().filter(|d| **d).count();
    let ltr = dirs.len() - rtl;
    let first = *dirs.first()?;
    Some(if rtl == ltr { first } else { rtl > ltr })
}

/// True when `text` mostly reads right to left.
pub(crate) fn is_rtl(text: &str) -> bool {
    direction(text) == Some(true)
}

/// Direction of a run list: its plain text decides, so a leading timestamp doesn't.
pub(crate) fn runs_rtl(runs: &[Run]) -> bool {
    let text: String = runs
        .iter()
        .filter(|r| r.style != Style::Muted)
        .map(|r| r.text.as_str())
        .collect();
    is_rtl(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Chapter;

    fn seg(id: u32, speaker: Option<u32>, text: &str) -> Segment {
        Segment {
            id,
            start: id as f64 * 2.0 + 1.5,
            end: id as f64 * 2.0 + 3.0,
            text: text.into(),
            words: vec![],
            original_text: None,
            speaker,
        }
    }

    fn speakers() -> Vec<Speaker> {
        let sp = |id, name: &str| Speaker {
            id,
            name: name.into(),
            profile_id: None,
            auto_named: false,
            ai_named: false,
            name_reason: None,
            speech_sec: 1.5,
            segment_count: 1,
        };
        vec![sp(0, "دکتر احمدی"), sp(1, "")]
    }

    fn note() -> Note {
        Note {
            id: "n".into(),
            recording_id: "r".into(),
            start: 1.0,
            end: 65.0,
            body: "پیگیری".into(),
            color: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn analysis() -> Analysis {
        Analysis {
            summary: "خلاصه".into(),
            key_points: vec!["نکته".into()],
            action_items: vec!["کار".into()],
            chapters: vec![Chapter {
                title: "بخش اول".into(),
                start_segment: 0,
                start: 1.5,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn src<'a>(
        segs: &'a [Segment],
        a: Option<&'a Analysis>,
        notes: &'a [Note],
        sp: &'a [Speaker],
    ) -> Source<'a> {
        Source {
            title: "t",
            duration_sec: Some(3725.0),
            created_at: "2026-11-30T10:00:00Z",
            segments: segs,
            limit: usize::MAX,
            analysis: a,
            notes,
            speakers: sp,
            slides: &[],
        }
    }

    fn text(f: &str, s: &Source, o: ExportOptions) -> String {
        String::from_utf8(render(Format::parse(f).unwrap(), s, &o).unwrap()).unwrap()
    }

    #[test]
    fn pdf_refuses_a_transcript_its_font_cant_show() {
        let o = ExportOptions::default();
        // a short Chinese transcript isn't saved by long English notes
        let zh = vec![seg(0, None, "今天天气很好。")];
        let long = Note {
            body: "A long English note about the weather and the plans for the day. ".repeat(20),
            ..note()
        };
        let notes = [long];
        let s = src(&zh, None, &notes, &[]);
        assert_eq!(pdf_unsupported(&s, &o), Some('今'));
        assert!(render(Format::Pdf, &s, &o).is_err());
        // a Persian transcript with a Chinese note left out works
        let fa = vec![seg(0, None, "سلام به همه، امروز درباره هوا صحبت می‌کنیم.")];
        let zh_note = [Note {
            body: "你好".into(),
            ..note()
        }];
        let s = src(&fa, None, &zh_note, &[]);
        let without_notes = ExportOptions {
            notes: false,
            ..ExportOptions::default()
        };
        assert_eq!(pdf_unsupported(&s, &without_notes), None);
        assert!(render(Format::Pdf, &s, &without_notes).is_ok());
    }

    #[test]
    fn subtitle_formats() {
        let mut segs = vec![seg(0, None, "سلام")];
        segs[0].end = 3725.25;
        let s = src(&segs, None, &[], &[]);
        let o = ExportOptions::default();
        assert_eq!(
            text("srt", &s, o),
            "1\n00:00:01,500 --> 01:02:05,250\nسلام\n\n"
        );
        assert!(text("vtt", &s, o).starts_with("WEBVTT\n\n00:00:01.500 --> 01:02:05.250"));
        assert_eq!(text("txt", &s, o), "[0:01] سلام\n");
        assert!(Format::parse("rtf").is_none());
    }

    #[test]
    fn speaker_names_in_every_format() {
        let segs = vec![
            seg(0, Some(0), "سلام"),
            seg(1, Some(1), "سلام"),
            seg(2, None, "سلام"),
        ];
        let sp = speakers();
        let s = src(&segs, None, &[], &sp);
        let o = ExportOptions::default();
        assert_eq!(
            text("txt", &s, o),
            "[0:01] دکتر احمدی: سلام\n[0:03] Speaker 2: سلام\n[0:05] سلام\n"
        );
        assert!(text("srt", &s, o).contains("00:00:01,500 --> 00:00:03,000\nدکتر احمدی: سلام"));
        assert!(text("vtt", &s, o).contains("<v Speaker 2>سلام"));
        assert!(text("md", &s, o).contains("**دکتر احمدی:**\n\n[0:01] سلام"));
        let json: serde_json::Value = serde_json::from_str(&text("json", &s, o)).unwrap();
        assert_eq!(json["speakers"][0]["name"], "دکتر احمدی");
        assert_eq!(json["segments"][1]["speaker"], 1);
    }

    #[test]
    fn options_drop_timestamps_and_speakers() {
        let segs = vec![seg(0, Some(0), "سلام"), seg(1, Some(1), "خوبی")];
        let sp = speakers();
        let s = src(&segs, None, &[], &sp);
        let o = ExportOptions {
            timestamps: false,
            ..Default::default()
        };
        assert_eq!(text("txt", &s, o), "دکتر احمدی: سلام\nSpeaker 2: خوبی\n");
        let o = ExportOptions {
            speakers: false,
            ..Default::default()
        };
        assert_eq!(text("txt", &s, o), "[0:01] سلام\n[0:03] خوبی\n");
        assert!(!text("srt", &s, o).contains("احمدی"));
        let json: serde_json::Value = serde_json::from_str(&text("json", &s, o)).unwrap();
        assert!(json.get("speakers").is_none() && json["segments"][0].get("speaker").is_none());
        let o = ExportOptions {
            speakers: false,
            timestamps: false,
            ..Default::default()
        };
        assert_eq!(text("txt", &s, o), "سلام\nخوبی\n");
        let json: serde_json::Value = serde_json::from_str(&text("json", &s, o)).unwrap();
        assert!(json["segments"][0].get("start").is_none());
    }

    #[test]
    fn csv_quotes_and_bom() {
        let segs = vec![seg(0, Some(0), "یک، دو, \"سه\""), seg(1, Some(1), "چهار")];
        let sp = speakers();
        let s = src(&segs, None, &[], &sp);
        let out = text("csv", &s, ExportOptions::default());
        assert_eq!(
            out,
            "\u{feff}start,end,speaker,text\r\n\
             00:00:01.500,00:00:03.000,دکتر احمدی,\"یک، دو, \"\"سه\"\"\"\r\n\
             00:00:03.500,00:00:05.000,Speaker 2,چهار\r\n"
        );
        let o = ExportOptions {
            timestamps: false,
            speakers: false,
            ..Default::default()
        };
        assert_eq!(
            text("csv", &s, o),
            "\u{feff}text\r\n\"یک، دو, \"\"سه\"\"\"\r\nچهار\r\n"
        );
        // no speaker column before speakers were detected
        let s = src(&segs, None, &[], &[]);
        assert!(text("csv", &s, ExportOptions::default()).starts_with("\u{feff}start,end,text\r\n"));
    }

    #[test]
    fn markdown_sections_follow_options() {
        let segs = vec![seg(0, Some(0), "سلام")];
        let sp = speakers();
        let a = analysis();
        let notes = [note()];
        let s = src(&segs, Some(&a), &notes, &sp);
        let md = text("md", &s, ExportOptions::default());
        assert!(md.starts_with("# t\n\n*1:02:05 · 2026-11-30*\n\n## Summary\n\nخلاصه\n\n"));
        assert!(md.contains("## Key points\n\n- نکته\n\n## Action items\n\n- [ ] کار\n\n"));
        assert!(md.contains("## Notes\n\n- [0:01\u{200e}–\u{200e}1:05] پیگیری\n\n## Transcript"));
        assert!(md.contains("### بخش اول (0:01)\n\n**دکتر احمدی:**\n\n[0:01] سلام"));
        let o = ExportOptions {
            analysis: false,
            notes: false,
            ..Default::default()
        };
        let md = text("md", &s, o);
        assert!(!md.contains("## Summary") && !md.contains("## Notes") && !md.contains("###"));
        // just a transcript: no "Transcript" heading over nothing else
        assert!(!md.contains("## Transcript"));
        assert!(text("json", &s, o).find("\"analysis\"").is_none());
    }

    #[test]
    fn citations_become_times_and_limit_cuts_the_transcript() {
        let segs = vec![seg(0, None, "یک"), seg(1, None, "دو"), seg(2, None, "سه")];
        let mut n = note();
        n.body = "see [2] and [0-1], not [rec:x#2] or [9]".into();
        let notes = [n];
        let mut s = src(&segs, None, &notes, &[]);
        s.limit = 1;
        let md = text("md", &s, ExportOptions::default());
        assert!(md.contains("see [0:05] and [0:01\u{200e}–\u{200e}0:03], not [rec:x#2] or [9]"));
        assert!(md.contains("[0:01] یک") && !md.contains("دو"));
        assert_eq!(text("txt", &s, ExportOptions::default()), "[0:01] یک\n");
        let o = ExportOptions {
            timestamps: false,
            ..Default::default()
        };
        assert!(text("md", &s, o).contains("see [2] and [0-1]"));
    }

    #[test]
    fn summary_lists_stay_lists() {
        let segs = vec![seg(0, None, "یک")];
        let mut a = analysis();
        a.summary = "Intro with **bold**\nand a second line.\n\n- First\n- Second [0]\n2) Third\n## Next\nAfter".into();
        a.key_points.clear();
        a.action_items.clear();
        let s = src(&segs, Some(&a), &[], &[]);
        let doc = build_doc(&s, &ExportOptions::default());
        let kinds: Vec<String> = doc.blocks[1..7]
            .iter()
            .map(|b| match b {
                Block::Para { runs } => format!(
                    "p:{}",
                    runs.iter().map(|r| r.text.as_str()).collect::<String>()
                ),
                Block::Item { runs, .. } => format!(
                    "i:{}",
                    runs.iter().map(|r| r.text.as_str()).collect::<String>()
                ),
                b => format!("{b:?}"),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "p:Intro with bold and a second line.",
                "i:First",
                "i:Second [0:01]",
                "i:Third",
                "p:Next",
                "p:After",
            ]
        );
        let md = text("md", &s, ExportOptions::default());
        assert!(md.contains("Intro with **bold** and a second line.\n\n- First\n- Second [0:01]\n- Third\n\n**Next**\n\nAfter"), "{md}");
    }

    #[test]
    fn unassigned_sentence_is_not_given_to_the_speaker_above() {
        let segs = vec![
            seg(0, Some(0), "یک"),
            seg(1, None, "دو"),
            seg(2, Some(0), "سه"),
        ];
        let sp = speakers();
        let doc = build_doc(&src(&segs, None, &[], &sp), &ExportOptions::default());
        let names: Vec<&str> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Speaker { name } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["دکتر احمدی", "Unknown speaker", "دکتر احمدی"]);
        // with speaker names off there are no labels at all
        let o = ExportOptions {
            speakers: false,
            ..Default::default()
        };
        let doc = build_doc(&src(&segs, None, &[], &sp), &o);
        assert!(!doc
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Speaker { .. })));
    }

    #[test]
    fn json_without_timestamps_has_no_times_anywhere() {
        let segs = vec![seg(0, None, "یک")];
        let a = analysis();
        let notes = [note()];
        let s = src(&segs, Some(&a), &notes, &[]);
        let o = ExportOptions {
            timestamps: false,
            ..Default::default()
        };
        let json: serde_json::Value = serde_json::from_str(&text("json", &s, o)).unwrap();
        assert!(json["notes"][0].get("start").is_none() && json["notes"][0].get("end").is_none());
        let ch = &json["analysis"]["chapters"][0];
        assert!(ch.get("start").is_none() && ch.get("end").is_none());
        assert_eq!(ch["startSegment"], 0); // still tied to its sentence
        let json: serde_json::Value =
            serde_json::from_str(&text("json", &s, ExportOptions::default())).unwrap();
        assert_eq!(json["notes"][0]["start"], 1.0);
    }

    #[test]
    fn speaker_named_once_per_turn() {
        let segs = vec![
            seg(0, Some(0), "یک"),
            seg(1, Some(0), "دو"),
            seg(2, Some(1), "سه"),
            seg(3, Some(0), "چهار"),
        ];
        let sp = speakers();
        let doc = build_doc(&src(&segs, None, &[], &sp), &ExportOptions::default());
        let names: Vec<&str> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Speaker { name } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["دکتر احمدی", "Speaker 2", "دکتر احمدی"]);
    }

    #[test]
    fn preview_kinds() {
        let segs = vec![seg(0, None, "سلام")];
        let s = src(&segs, None, &[], &[]);
        let o = ExportOptions::default();
        assert!(matches!(preview(Format::Txt, &s, &o), Preview::Text { .. }));
        assert!(matches!(preview(Format::Md, &s, &o), Preview::Text { .. }));
        assert!(matches!(
            preview(Format::Pdf, &s, &o),
            Preview::Document { .. }
        ));
        let v = serde_json::to_value(preview(Format::Docx, &s, &o)).unwrap();
        assert_eq!(v["kind"], "document");
        assert_eq!(v["doc"]["blocks"][0]["kind"], "para");
        assert_eq!(v["doc"]["blocks"][0]["runs"][0]["style"], "muted");
        assert_eq!(v["doc"]["rtl"], true);
    }

    #[test]
    fn text_direction() {
        assert!(is_rtl("سلام hello"));
        assert!(!is_rtl("hello there سلام"));
        // a Persian sentence that opens with an English word
        assert!(is_rtl(
            "Transformer با توجه، وابستگی‌های دور را مستقیم می‌بیند."
        ));
        assert_eq!(direction("12:30 · 2026"), None);
        assert!(runs_rtl(&[
            Run::muted("0:01"),
            Run::plain(" "),
            Run::plain("سلام")
        ]));
        assert!(!runs_rtl(&[
            Run::muted("0:01"),
            Run::plain(" "),
            Run::plain("hi")
        ]));
    }

    #[test]
    fn bold_markdown_becomes_bold_runs() {
        let r = inline_md("we agreed on **20 interviews** and __فارسی__, not ** this** or a*b**c");
        let got: Vec<(&str, Style)> = r.iter().map(|r| (r.text.as_str(), r.style)).collect();
        assert_eq!(
            got,
            [
                ("we agreed on ", Style::Plain),
                ("20 interviews", Style::Bold),
                (" and ", Style::Plain),
                ("فارسی", Style::Bold),
                (", not ** this** or a*b**c", Style::Plain),
            ]
        );
        // Markdown export keeps the markup
        let doc = Doc {
            title: "t".into(),
            meta: String::new(),
            rtl: false,
            blocks: vec![Block::Para { runs: r }],
        };
        assert!(markdown(&doc, "t slides")
            .contains("we agreed on **20 interviews** and **فارسی**, not"));
    }

    // ---- slides

    const JPEG: &[u8] = include_bytes!("testdata/slide.jpg");

    fn slide(idx: u32, image: &Path, hidden: bool, shown: &[(f64, f64)]) -> Slide {
        Slide {
            id: format!("s{idx}"),
            recording_id: "r".into(),
            idx,
            image_path: image.to_string_lossy().into_owned(),
            width: 16,
            height: 9,
            hash: String::new(),
            origin: "detected".into(),
            hidden,
            appearances: shown
                .iter()
                .map(|&(start, end)| crate::slides::Appearance { start, end })
                .collect(),
            created_at: String::new(),
        }
    }

    /// Sentences at 1.5, 3.5, 5.5, 7.5 and 9.5 s; slide 1 at 0 s and again at 8 s, slide 2 at
    /// 4.2 s, and a hidden slide 3 at 6 s.
    fn with_slides(dir: &Path) -> (Vec<Segment>, Vec<Slide>) {
        let image = dir.join("a.jpg");
        std::fs::write(&image, JPEG).unwrap();
        let segs = (0..5).map(|i| seg(i, None, &format!("s{i}"))).collect();
        let slides = vec![
            slide(0, &image, false, &[(0.0, 4.0), (8.0, 10.0)]),
            slide(1, &image, false, &[(4.2, 8.0)]),
            slide(2, &image, true, &[(6.0, 7.0)]),
        ];
        (segs, slides)
    }

    fn outline(doc: &Doc) -> Vec<String> {
        doc.blocks
            .iter()
            .map(|b| match b {
                Block::Slide { caption, .. } => caption.clone(),
                Block::Para { runs } => runs.last().map(|r| r.text.clone()).unwrap_or_default(),
                _ => "-".into(),
            })
            .collect()
    }

    #[test]
    fn slides_come_before_what_was_said_while_they_were_shown() {
        let dir = tempfile::tempdir().unwrap();
        let (segs, slides) = with_slides(dir.path());
        let mut s = src(&segs, None, &[], &[]);
        s.slides = &slides;
        let on = ExportOptions {
            slides: true,
            ..Default::default()
        };
        assert_eq!(
            outline(&build_doc(&s, &on)),
            [
                "Slide 1 · 0:00",
                "s0",
                "s1",
                "Slide 2 · 0:04",
                "s2",
                "s3",
                "Slide 1 · 0:08",
                "s4"
            ]
        );
        // off by default, and without timestamps the caption has no time
        assert_eq!(
            outline(&build_doc(&s, &ExportOptions::default())),
            ["s0", "s1", "s2", "s3", "s4"]
        );
        let no_times = ExportOptions {
            timestamps: false,
            ..on
        };
        assert_eq!(outline(&build_doc(&s, &no_times))[0], "Slide 1");
        // the preview (a cut transcript) leaves out slides after the last sentence it shows
        s.limit = 2;
        assert_eq!(outline(&build_doc(&s, &on)), ["Slide 1 · 0:00", "s0", "s1"]);
    }

    #[test]
    fn markdown_links_survive_any_file_name() {
        assert_eq!(
            link_segment("Lecture #1 (draft) 100%? slides"),
            "Lecture%20%231%20%28draft%29%20100%25%3F%20slides"
        );
        assert_eq!(link_segment("جلسه slides"), "جلسه%20slides");
    }

    #[test]
    fn markdown_with_slides_writes_their_images_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let (segs, slides) = with_slides(dir.path());
        let mut s = src(&segs, None, &[], &[]);
        s.slides = &slides;
        let o = ExportOptions {
            slides: true,
            ..Default::default()
        };
        let out = dir.path().join("Team call.md");
        write(Format::Md, &s, &o, &out).unwrap();
        let md = std::fs::read_to_string(&out).unwrap();
        assert!(md.contains("![Slide 2 · 0:04](Team%20call%20slides/slide-02.jpg)"));
        assert_eq!(md.matches("slide-01.jpg").count(), 2);
        let images = dir.path().join("Team call slides");
        assert_eq!(std::fs::read(images.join("slide-01.jpg")).unwrap(), JPEG);
        assert!(images.join("slide-02.jpg").is_file());
        // the hidden slide isn't written
        assert!(!images.join("slide-03.jpg").exists());
    }

    #[test]
    fn word_and_pdf_embed_the_slides() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let (segs, slides) = with_slides(dir.path());
        let mut s = src(&segs, None, &[], &[]);
        s.slides = &slides;
        let o = ExportOptions {
            slides: true,
            ..Default::default()
        };

        let docx = render(Format::Docx, &s, &o).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(docx)).unwrap();
        let mut part = |name: &str| {
            let mut v = vec![];
            z.by_name(name).unwrap().read_to_end(&mut v).unwrap();
            v
        };
        assert_eq!(part("word/media/slide-1.jpeg"), JPEG);
        let rels = String::from_utf8(part("word/_rels/document.xml.rels")).unwrap();
        assert!(rels.contains(r#"Id="rIdSlide2""#));
        let d = String::from_utf8(part("word/document.xml")).unwrap();
        let mut r = quick_xml::Reader::from_str(&d);
        loop {
            match r.read_event() {
                Ok(quick_xml::events::Event::Eof) => break,
                Ok(_) => {}
                Err(e) => panic!("document.xml: {e}"),
            }
        }
        // three pictures (slide 1 twice), each drawing with its own id
        assert_eq!(d.matches("<wp:inline").count(), 3);
        for id in 1..=3 {
            assert!(d.contains(&format!(r#"<wp:docPr id="{id}""#)));
        }

        let pdf = render(Format::Pdf, &s, &o).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let without = render(Format::Pdf, &s, &ExportOptions::default()).unwrap();
        assert!(pdf.len() > without.len() + JPEG.len() / 2);

        // a slide whose image is gone is left out rather than failing the export
        std::fs::remove_file(dir.path().join("a.jpg")).unwrap();
        assert!(render(Format::Pdf, &s, &o).is_ok());
        assert!(render(Format::Docx, &s, &o).is_ok());
    }
}
