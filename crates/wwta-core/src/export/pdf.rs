//! PDF export: lays the document model out on A4 pages with the bundled Vazirmatn font.
//!
//! Text is shaped with rustybuzz (Persian letters join), split into lines at spaces, and each
//! line is reordered with the Unicode bidi algorithm so mixed Persian and English reads right.
//! Persian paragraphs are right-aligned. The glyphs keep their source text, so the PDF's text
//! can be selected, copied and searched.

use std::cell::RefCell;
use std::ops::Range;

use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Rect, Size, Transform};
use krilla::image::Image;
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{Fill, Stroke};
use krilla::text::{Font, GlyphId, KrillaGlyph};
use krilla::Document;
use rustybuzz::{Direction, Face, GlyphBuffer, Script, ShapePlan, UnicodeBuffer};
use unicode_bidi::{BidiInfo, Level};

use super::{runs_rtl, Block, Doc, Run, Style};

static REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/Vazirmatn-Regular.ttf");
static BOLD: &[u8] = include_bytes!("../../../../assets/fonts/Vazirmatn-Bold.ttf");

const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MARGIN_X: f32 = 60.0;
const MARGIN_TOP: f32 = 56.0;
const MARGIN_BOTTOM: f32 = 64.0;
const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN_X;
/// Bullet column of list items.
const INDENT: f32 = 16.0;

type Color = (u8, u8, u8);
const INK: Color = (0x1f, 0x1f, 0x1f);
const MUTED: Color = (0x80, 0x80, 0x80);
const ACCENT: Color = (0x2f, 0x6f, 0xc4);

struct Fonts {
    regular: (Font, Face<'static>),
    bold: (Font, Face<'static>),
    /// What the shaper works out about a font, a direction and a script before it shapes. That
    /// takes longer than shaping a word, and a document needs only a few.
    plans: RefCell<Vec<Plan>>,
}

struct Plan {
    /// Bold, right to left, script.
    key: (bool, bool, Script),
    plan: ShapePlan,
}

impl Fonts {
    fn load() -> anyhow::Result<Self> {
        let load = |data: &'static [u8]| -> anyhow::Result<(Font, Face<'static>)> {
            let font = Font::new(data.into(), 0).ok_or_else(|| anyhow::anyhow!("bad font"))?;
            let face = Face::from_slice(data, 0).ok_or_else(|| anyhow::anyhow!("bad font"))?;
            Ok((font, face))
        };
        Ok(Self {
            regular: load(REGULAR)?,
            bold: load(BOLD)?,
            plans: RefCell::default(),
        })
    }

    /// Shape `text` in one direction. Advances come back in em units.
    fn shape(&self, bold: bool, text: &str, rtl: bool) -> (Vec<KrillaGlyph>, f32) {
        let face = &self.get(bold).1;
        let mut buf = UnicodeBuffer::new();
        buf.push_str(text);
        buf.guess_segment_properties();
        let direction = if rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        };
        buf.set_direction(direction);
        let script = buf.script();
        let key = (bold, rtl, script);
        let mut plans = self.plans.borrow_mut();
        let known = plans.iter().position(|p| p.key == key);
        let n = known.unwrap_or_else(|| {
            let plan = ShapePlan::new(face, direction, Some(script), buf.language().as_ref(), &[]);
            plans.push(Plan { key, plan });
            plans.len() - 1
        });
        let out = rustybuzz::shape_with_plan(face, &plans[n].plan, buf);
        placed(face, text, &out)
    }

    fn get(&self, bold: bool) -> &(Font, Face<'static>) {
        if bold {
            &self.bold
        } else {
            &self.regular
        }
    }
}

/// Typography of one kind of paragraph.
#[derive(Clone, Copy)]
struct Look {
    size: f32,
    leading: f32,
    before: f32,
    after: f32,
    bold: bool,
    color: Color,
}

const TITLE: Look = Look {
    size: 20.0,
    leading: 1.35,
    before: 0.0,
    after: 4.0,
    bold: true,
    color: INK,
};
const META: Look = Look {
    size: 9.5,
    leading: 1.4,
    before: 0.0,
    after: 18.0,
    bold: false,
    color: MUTED,
};
const H2: Look = Look {
    size: 14.0,
    leading: 1.4,
    before: 14.0,
    after: 6.0,
    bold: true,
    color: INK,
};
const H3: Look = Look {
    size: 11.5,
    leading: 1.4,
    before: 10.0,
    after: 4.0,
    bold: true,
    color: INK,
};
const SPEAKER: Look = Look {
    size: 10.0,
    leading: 1.4,
    before: 8.0,
    after: 1.0,
    bold: true,
    color: ACCENT,
};
const BODY: Look = Look {
    size: 10.5,
    leading: 1.65,
    before: 0.0,
    after: 3.0,
    bold: false,
    color: INK,
};

/// A shaped piece of one line, ready to draw.
struct Piece {
    /// What the glyphs stand for when copied (see `copy_text`).
    text: String,
    glyphs: Vec<KrillaGlyph>,
    bold: bool,
    color: Color,
    size: f32,
    width: f32,
}

struct Line {
    x: f32,
    /// Baseline.
    y: f32,
    pieces: Vec<Piece>,
}

/// A slide image placed on a page (top-left corner and size, in points).
struct Pic {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    jpeg: std::sync::Arc<Vec<u8>>,
}

/// Space above a slide and between it and its caption.
const SLIDE_BEFORE: f32 = 12.0;
const SLIDE_GAP: f32 = 4.0;
/// A slide is at most this share of the page's text height, so tall ones leave room.
const SLIDE_MAX_H: f32 = 0.55;
const CAPTION: Look = Look {
    size: 8.5,
    leading: 1.4,
    before: 0.0,
    after: 10.0,
    bold: false,
    color: MUTED,
};

/// The glyphs of shaped `text` for the PDF, and their width, in em units.
fn placed(face: &Face, text: &str, out: &GlyphBuffer) -> (Vec<KrillaGlyph>, f32) {
    let upem = face.units_per_em() as f32;
    let (infos, pos) = (out.glyph_infos(), out.glyph_positions());
    // a cluster's text runs to the next cluster in logical order
    let mut clusters: Vec<usize> = infos.iter().map(|g| g.cluster as usize).collect();
    clusters.sort_unstable();
    clusters.dedup();
    let mut glyphs = Vec::with_capacity(infos.len());
    let mut width = 0.0;
    for i in 0..infos.len() {
        let start = infos[i].cluster as usize;
        let next = clusters.partition_point(|c| *c <= start);
        let end = clusters.get(next).copied().unwrap_or(text.len());
        let adv = pos[i].x_advance as f32 / upem;
        width += adv;
        glyphs.push(KrillaGlyph::new(
            GlyphId::new(infos[i].glyph_id),
            adv,
            pos[i].x_offset as f32 / upem,
            pos[i].y_offset as f32 / upem,
            pos[i].y_advance as f32 / upem,
            start..end,
            None,
        ));
    }
    (glyphs, width)
}

/// An empty glyph of the bundled fonts (U+200A, hair space) that stands for the half-space.
/// It needs a width of its own: PDFium (Chrome, Edge) drops characters without one.
const HALF_SPACE_GLYPH: u32 = 1029;

/// The text a right-to-left piece's glyphs stand for when it is copied or searched.
///
/// PDF readers (PDFium, poppler, MuPDF and pdf.js were tried) turn a right-to-left line around
/// one character at a time. A glyph that stands for several letters, like the lam-alef of
/// "سلام", has to give them in visual order, or it comes out as "سالم", another word.
/// A letter with a mark is no exception: as typed, PDFium copies "واقعاً" as "اعقاو".
/// The shaper also draws the half-space as an invisible space; a glyph of its own keeps it a
/// half-space in readers that ignore `ActualText`.
fn copy_text(text: &str, glyphs: &mut [KrillaGlyph]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last: Option<(Range<usize>, Range<usize>)> = None;
    for g in glyphs {
        let range = match &last {
            Some((from, to)) if *from == g.text_range => to.clone(),
            _ => {
                let start = out.len();
                out.extend(text[g.text_range.clone()].chars().rev());
                start..out.len()
            }
        };
        if &out[range.clone()] == "\u{200c}" {
            g.glyph_id = GlyphId::new(HALF_SPACE_GLYPH);
        }
        last = Some((g.text_range.clone(), range.clone()));
        g.text_range = range;
    }
    out
}

struct Layout<'a> {
    fonts: &'a Fonts,
    pages: Vec<Vec<Line>>,
    /// Images of each page (same length as `pages`).
    pics: Vec<Vec<Pic>>,
    /// Slide images read so far, by path (a slide shown twice is read once).
    jpegs: std::collections::HashMap<String, Option<std::sync::Arc<Vec<u8>>>>,
    /// Top of the free space on the current page.
    y: f32,
}

impl<'a> Layout<'a> {
    fn new(fonts: &'a Fonts) -> Self {
        Self {
            fonts,
            pages: vec![vec![]],
            pics: vec![vec![]],
            jpegs: Default::default(),
            y: MARGIN_TOP,
        }
    }

    fn new_page(&mut self) {
        self.pages.push(vec![]);
        self.pics.push(vec![]);
        self.y = MARGIN_TOP;
    }

    fn page_empty(&self) -> bool {
        self.pages.last().is_none_or(|p| p.is_empty())
            && self.pics.last().is_none_or(|p| p.is_empty())
    }

    /// A slide across the text width (shorter when tall), with its caption under it; both
    /// move to the next page together when they don't fit. A missing image is left out.
    fn slide(&mut self, image: &str, width: u32, height: u32, caption: &str) {
        let jpeg = self
            .jpegs
            .entry(image.to_string())
            .or_insert_with(|| std::fs::read(image).ok().map(std::sync::Arc::new))
            .clone();
        let Some(jpeg) = jpeg else { return };
        let max_h = (PAGE_H - MARGIN_TOP - MARGIN_BOTTOM) * SLIDE_MAX_H;
        let ratio = if width > 0 && height > 0 {
            height as f32 / width as f32
        } else {
            9.0 / 16.0
        };
        let (mut w, mut h) = (CONTENT_W, CONTENT_W * ratio);
        if h > max_h {
            (w, h) = (max_h / ratio, max_h);
        }
        let caption_h = CAPTION.size * CAPTION.leading;
        if !self.page_empty() {
            self.y += SLIDE_BEFORE;
        }
        if h + SLIDE_GAP + caption_h > self.room() && !self.page_empty() {
            self.new_page();
        }
        self.pics.last_mut().expect("a page").push(Pic {
            x: MARGIN_X + (CONTENT_W - w) / 2.0,
            y: self.y,
            w,
            h,
            jpeg,
        });
        self.y += h + SLIDE_GAP;
        // the caption stays on the slide's page, centred under it
        let caption = [Run::plain(caption)];
        self.paragraph(&caption, CAPTION, None, 0, Some(false));
        if let Some(line) = self.pages.last_mut().and_then(|p| p.last_mut()) {
            let w: f32 = line.pieces.iter().map(|p| p.width).sum();
            line.x = MARGIN_X + (CONTENT_W - w) / 2.0;
        }
    }

    fn room(&self) -> f32 {
        PAGE_H - MARGIN_BOTTOM - self.y
    }

    /// Lay out one paragraph. `keep` asks for that many lines of room after it, so a heading
    /// isn't left alone at the bottom of a page.
    /// `rtl` sets the direction; by default it follows the text.
    fn paragraph(
        &mut self,
        runs: &[Run],
        look: Look,
        bullet: Option<&str>,
        keep: usize,
        rtl: Option<bool>,
    ) {
        let mut text = String::new();
        let mut spans: Vec<(Range<usize>, Style)> = vec![];
        for r in runs {
            let start = text.len();
            text.push_str(&r.text.replace(['\n', '\r', '\t'], " "));
            spans.push((start..text.len(), r.style));
        }
        if text.trim().is_empty() {
            return;
        }
        let rtl = rtl.unwrap_or_else(|| runs_rtl(runs));
        let indent = if bullet.is_some() { INDENT } else { 0.0 };
        let lines = self.break_lines(&text, &spans, look, CONTENT_W - indent);
        let bidi = BidiInfo::new(&text, Some(if rtl { Level::rtl() } else { Level::ltr() }));
        let line_h = look.size * look.leading;

        if !self.page_empty() {
            self.y += look.before;
        }
        let needed = line_h * (lines.len().min(2) + keep) as f32;
        if needed > self.room() && !self.page_empty() {
            self.new_page();
        }
        for (i, range) in lines.into_iter().enumerate() {
            if line_h > self.room() {
                self.new_page();
            }
            let baseline = self.y + look.size * 1.15;
            let pieces = self.visual_pieces(&text, &spans, &bidi, range, look);
            let width: f32 = pieces.iter().map(|p| p.width).sum();
            let x = if rtl {
                MARGIN_X + CONTENT_W - indent - width
            } else {
                MARGIN_X + indent
            };
            let page = self.pages.last_mut().expect("a page");
            if i == 0 {
                if let Some(b) = bullet.filter(|b| !b.is_empty()) {
                    let (glyphs, w) = self.fonts.shape(false, b, false);
                    let bx = if rtl {
                        MARGIN_X + CONTENT_W - w * look.size
                    } else {
                        MARGIN_X
                    };
                    page.push(Line {
                        x: bx,
                        y: baseline,
                        pieces: vec![Piece {
                            text: b.to_string(),
                            glyphs,
                            bold: false,
                            color: MUTED,
                            size: look.size,
                            width: w * look.size,
                        }],
                    });
                }
            }
            page.push(Line {
                x,
                y: baseline,
                pieces,
            });
            self.y += line_h;
        }
        self.y += look.after;
    }

    /// A body paragraph whose line breaks (in notes) are kept. Every line takes the
    /// paragraph's direction; the bullet goes on the first.
    fn lines(&mut self, runs: &[Run], bullet: Option<&str>) {
        let mut lines: Vec<Vec<Run>> = vec![vec![]];
        for r in runs {
            for (i, part) in r.text.split('\n').enumerate() {
                if i > 0 {
                    lines.push(vec![]);
                }
                if !part.is_empty() {
                    let line = lines.last_mut().expect("a line");
                    line.push(Run {
                        text: part.to_string(),
                        style: r.style,
                    });
                }
            }
        }
        lines.retain(|l| l.iter().any(|r| !r.text.trim().is_empty()));
        let rtl = Some(runs_rtl(runs));
        let last = lines.len().saturating_sub(1);
        for (i, line) in lines.iter().enumerate() {
            let look = Look {
                before: if i == 0 { BODY.before } else { 0.0 },
                after: if i == last { BODY.after } else { 0.0 },
                ..BODY
            };
            // later lines of a bullet keep its indent, without the bullet
            let bullet = bullet.map(|b| if i == 0 { b } else { "" });
            self.paragraph(line, look, bullet, 0, rtl);
        }
    }

    /// Greedy line breaking at spaces, in logical order.
    fn break_lines(
        &self,
        text: &str,
        spans: &[(Range<usize>, Style)],
        look: Look,
        max_w: f32,
    ) -> Vec<Range<usize>> {
        // words with their trailing spaces
        let mut words: Vec<Range<usize>> = vec![];
        let mut start = 0;
        let mut in_space = false;
        for (i, c) in text.char_indices() {
            let space = c == ' ';
            if !space && in_space {
                words.push(start..i);
                start = i;
            }
            in_space = space;
        }
        words.push(start..text.len());

        // each style span of the range measured in its own font, as it is drawn
        let width = |r: &Range<usize>| -> f32 {
            spans
                .iter()
                .filter_map(|(sr, style)| {
                    let (a, b) = (sr.start.max(r.start), sr.end.min(r.end));
                    (a < b).then_some((a..b, *style))
                })
                .map(|(part, style)| {
                    let w = &text[part];
                    let bold = look.bold || style == Style::Bold;
                    // shaped in its own direction: Persian shaped left to right wouldn't join
                    self.fonts.shape(bold, w, super::is_rtl(w)).1 * look.size
                })
                .sum()
        };

        // a word wider than the line (a long link) is cut into pieces that fit. Each candidate
        // piece is measured as shaped (joined Persian letters are wider than isolated ones),
        // with a binary search over the places it may be cut: never before a combining mark.
        let mut pieces = Vec::with_capacity(words.len());
        for w in words {
            let core_end = w.start + text[w.clone()].trim_end().len();
            if width(&(w.start..core_end)) <= max_w {
                pieces.push(w);
                continue;
            }
            let cuts: Vec<usize> = text[w.start..core_end]
                .char_indices()
                .filter(|(_, c)| unicode_bidi::bidi_class(*c) != unicode_bidi::BidiClass::NSM)
                .map(|(i, _)| w.start + i)
                .skip(1)
                .chain(std::iter::once(core_end))
                .collect();
            let mut from = w.start;
            let mut first = 0; // cuts[first..] all lie after `from`
            while from < core_end {
                // the furthest cut whose piece still fits; at least one cut, so it advances
                let fits = cuts[first..].partition_point(|&end| width(&(from..end)) <= max_w);
                let end = cuts[first + fits.saturating_sub(1)];
                pieces.push(from..end);
                first = cuts.partition_point(|&c| c <= end);
                from = end;
            }
            // the word's trailing spaces stay with its last piece
            if let Some(last) = pieces.last_mut() {
                last.end = w.end;
            }
        }
        let words = pieces;

        let mut lines = vec![];
        let mut line_start = 0;
        let mut line_w = 0.0;
        for w in words {
            let ww = width(&w);
            // trailing spaces may hang past the margin
            let core = width(&(w.start..w.start + text[w.clone()].trim_end().len()));
            if line_w + core > max_w && w.start > line_start {
                lines.push(line_start..w.start);
                line_start = w.start;
                line_w = 0.0;
            }
            line_w += ww;
        }
        lines.push(line_start..text.len());
        lines
    }

    /// One line's pieces in visual (left-to-right) order: split by bidi run and style, each
    /// shaped in its own direction.
    fn visual_pieces(
        &self,
        text: &str,
        spans: &[(Range<usize>, Style)],
        bidi: &BidiInfo,
        line: Range<usize>,
        look: Look,
    ) -> Vec<Piece> {
        let mut line = line;
        while line.end > line.start && text[..line.end].ends_with(' ') {
            line.end -= 1;
        }
        let para = &bidi.paragraphs[0];
        let (levels, runs) = bidi.visual_runs(para, line.clone());
        let mut out = vec![];
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            let mut parts: Vec<(Range<usize>, Style)> = spans
                .iter()
                .filter_map(|(r, s)| {
                    let a = r.start.max(run.start);
                    let b = r.end.min(run.end);
                    (a < b).then_some((a..b, *s))
                })
                .collect();
            if rtl {
                parts.reverse();
            }
            for (r, style) in parts {
                let t = &text[r];
                let bold = look.bold || style == Style::Bold;
                let (mut glyphs, w) = self.fonts.shape(bold, t, rtl);
                let text = if rtl {
                    copy_text(t, &mut glyphs)
                } else {
                    t.to_string()
                };
                out.push(Piece {
                    text,
                    glyphs,
                    bold,
                    color: if style == Style::Muted {
                        MUTED
                    } else {
                        look.color
                    },
                    size: look.size,
                    width: w * look.size,
                });
            }
        }
        out
    }
}

fn lay_out(doc: &Doc, fonts: &Fonts) -> (Vec<Vec<Line>>, Vec<Vec<Pic>>) {
    let mut l = Layout::new(fonts);
    // the title keeps its own direction when it has one; the line under it follows
    let title = [Run::plain(doc.title.as_str())];
    let title_rtl = super::direction(&doc.title).unwrap_or(doc.rtl);
    l.paragraph(&title, TITLE, None, 1, Some(title_rtl));
    if !doc.meta.is_empty() {
        l.paragraph(
            &[Run::plain(doc.meta.as_str())],
            META,
            None,
            0,
            Some(title_rtl),
        );
    }
    let doc_dir = Some(doc.rtl);
    for b in &doc.blocks {
        match b {
            Block::Heading { level, text } => {
                let look = if *level <= 2 { H2 } else { H3 };
                l.paragraph(&[Run::plain(text.as_str())], look, None, 2, doc_dir);
            }
            Block::Speaker { name } => {
                l.paragraph(&[Run::plain(name.as_str())], SPEAKER, None, 1, doc_dir)
            }
            Block::Para { runs } => l.lines(runs, None),
            Block::Item { runs, .. } => l.lines(runs, Some("•")),
            Block::Slide {
                image,
                width,
                height,
                caption,
                ..
            } => l.slide(image, *width, *height, caption),
        }
    }
    (l.pages, l.pics)
}

/// Every piece of text the PDF draws.
fn doc_texts(doc: &Doc) -> impl Iterator<Item = &str> {
    [doc.title.as_str(), doc.meta.as_str()]
        .into_iter()
        .chain(doc.blocks.iter().flat_map(|b| -> Vec<&str> {
            match b {
                Block::Heading { text, .. } => vec![text.as_str()],
                Block::Speaker { name } => vec![name.as_str()],
                Block::Para { runs } | Block::Item { runs, .. } => {
                    runs.iter().map(|r| r.text.as_str()).collect()
                }
                Block::Slide { caption, .. } => vec![caption.as_str()],
            }
        }))
}

/// Scripts the bundled font (Vazirmatn: Persian, Arabic, Latin) lacks entirely: a transcript
/// in one of them would be unreadable as a PDF. Stray symbols and emoji the font lacks don't
/// count; they show as boxes, as before.
fn unsupported_script(c: char) -> bool {
    matches!(c as u32,
        0x0370..=0x03FF // Greek
        | 0x0400..=0x04FF // Cyrillic
        | 0x0530..=0x05FF // Armenian, Hebrew
        | 0x0900..=0x0DFF // Indic scripts
        | 0x10A0..=0x10FF // Georgian
        | 0x0E00..=0x0EFF // Thai, Lao
        | 0x0F00..=0x0FFF // Tibetan
        | 0x1000..=0x109F // Myanmar
        | 0x1200..=0x137F // Ethiopic
        | 0x1780..=0x17FF // Khmer
        | 0x1100..=0x11FF // Hangul jamo
        | 0x3040..=0x30FF // kana
        | 0x3400..=0x4DBF // Han extension A
        | 0x4E00..=0x9FFF // Han
        | 0xAC00..=0xD7AF // Hangul
        | 0xF900..=0xFAFF // Han compatibility
        | 0xFF61..=0xFF9F // half-width katakana
        | 0x20000..=0x3134F // Han extensions B–G
    )
}

/// A character of a script the bundled font can't draw (see `unsupported_script`), when such
/// letters make up more than 5% of the document's letters: a transcript in that script. A
/// stray "π" or foreign name shows as boxes, as before. The export dialog asks the same
/// check through the `pdf_unsupported` command.
pub fn unsupported_char(doc: &Doc) -> Option<char> {
    unsupported_in(doc_texts(doc))
}

/// `unsupported_char` for any texts (e.g. the transcript on its own).
pub fn unsupported_in<'a>(texts: impl Iterator<Item = &'a str>) -> Option<char> {
    let face = Face::from_slice(REGULAR, 0)?;
    let (mut letters, mut missing, mut first) = (0usize, 0usize, None);
    for c in texts.flat_map(str::chars) {
        if !c.is_alphabetic() {
            continue;
        }
        letters += 1;
        if unsupported_script(c) && face.glyph_index(c).is_none() {
            missing += 1;
            first.get_or_insert(c);
        }
    }
    (missing * 20 > letters).then_some(first).flatten()
}

pub fn write(doc: &Doc) -> anyhow::Result<Vec<u8>> {
    if let Some(c) = unsupported_char(doc) {
        anyhow::bail!(
            "PDF export can't show some of this transcript's characters (such as “{c}”) yet. \
             Export as Word or Markdown instead."
        );
    }
    let fonts = Fonts::load()?;
    let (pages, pics) = lay_out(doc, &fonts);

    let mut document = Document::new();
    document.set_metadata(
        Metadata::new()
            .title(doc.title.clone())
            .creator("What Was That About".into()),
    );
    let total = pages.len();
    for (n, lines) in pages.iter().enumerate() {
        let mut page = document.start_page_with(
            PageSettings::from_wh(PAGE_W, PAGE_H).ok_or_else(|| anyhow::anyhow!("page size"))?,
        );
        let mut surface = page.surface();
        for pic in &pics[n] {
            let image = Image::from_jpeg(pic.jpeg.as_ref().clone().into(), true)
                .map_err(|e| anyhow::anyhow!("couldn't read a slide image: {e}"))?;
            surface.push_transform(&Transform::from_translate(pic.x, pic.y));
            surface.draw_image(
                image,
                Size::from_wh(pic.w, pic.h).ok_or_else(|| anyhow::anyhow!("slide size"))?,
            );
            surface.pop();
            // a hairline around it, so a white slide doesn't melt into the page
            let mut border = PathBuilder::new();
            if let Some(r) = Rect::from_xywh(pic.x, pic.y, pic.w, pic.h) {
                border.push_rect(r);
            }
            if let Some(border) = border.finish() {
                surface.set_fill(None);
                surface.set_stroke(Some(Stroke {
                    paint: rgb::Color::new(0xd4, 0xd4, 0xd4).into(),
                    width: 0.5,
                    ..Default::default()
                }));
                surface.draw_path(&border);
                surface.set_stroke(None);
            }
        }
        let footer = format!("{} / {}", n + 1, total);
        let (glyphs, w) = fonts.shape(false, &footer, false);
        let footer = Line {
            x: (PAGE_W - w * 8.5) / 2.0,
            y: PAGE_H - MARGIN_BOTTOM / 2.0,
            pieces: vec![Piece {
                text: footer,
                glyphs,
                bold: false,
                color: MUTED,
                size: 8.5,
                width: w * 8.5,
            }],
        };
        for line in lines.iter().chain(std::iter::once(&footer)) {
            let mut x = line.x;
            for p in &line.pieces {
                let (r, g, b) = p.color;
                surface.set_fill(Some(Fill {
                    paint: rgb::Color::new(r, g, b).into(),
                    opacity: NormalizedF32::ONE,
                    rule: Default::default(),
                }));
                let font = fonts.get(p.bold).0.clone();
                surface.draw_glyphs(
                    Point::from_xy(x, line.y),
                    &p.glyphs,
                    font,
                    &p.text,
                    p.size,
                    false,
                );
                x += p.width;
            }
        }
        surface.finish();
        page.finish();
    }
    document
        .finish()
        .map_err(|e| anyhow::anyhow!("couldn't write the PDF: {e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_scripts_the_font_lacks() {
        let doc = |text: &str| Doc {
            title: "t".into(),
            meta: String::new(),
            rtl: false,
            blocks: vec![Block::Para {
                runs: vec![Run {
                    text: text.into(),
                    style: Style::Plain,
                }],
            }],
        };
        assert_eq!(unsupported_char(&doc("سلام دنیا، hello world 123.")), None);
        assert_eq!(unsupported_char(&doc("می\u{200c}شود")), None);
        assert_eq!(unsupported_char(&doc("Hello 你好")), Some('你'));
        // stray symbols, emoji and the odd foreign letter don't block a Persian PDF
        assert_eq!(unsupported_char(&doc("خلاصه → نکته ✓ ✅")), None);
        assert_eq!(
            unsupported_char(&doc("مساحت دایره برابر است با π ضرب در مربع شعاع آن")),
            None
        );
        assert_eq!(unsupported_char(&doc("こんにちは")), Some('こ'));
        assert_eq!(unsupported_char(&doc("שלום")), Some('ש'));
        let err = write(&doc("你好")).unwrap_err().to_string();
        assert!(err.contains("Word or Markdown"), "{err}");
    }

    #[test]
    fn copied_persian_keeps_its_letters() {
        let fonts = Fonts::load().unwrap();
        for bold in [false, true] {
            let (_, face) = fonts.get(bold);
            let glyph = face.glyph_index('\u{200a}').unwrap();
            assert_eq!(glyph.0 as u32, HALF_SPACE_GLYPH);
            assert!(face.glyph_hor_advance(glyph).unwrap() > 0);

            // Glyphs are in visual order, so a reader that turns their letters around one by
            // one has to end up with the text as typed.
            for text in ["سلام", "حالا", "می\u{200c}خواهیم", "لأن", "مدل‌های بزرگ"]
            {
                let (mut glyphs, _) = fonts.shape(bold, text, true);
                let spoken = copy_text(text, &mut glyphs);
                let visual: String = glyphs
                    .iter()
                    .map(|g| &spoken[g.text_range.clone()])
                    .collect();
                assert_eq!(visual.chars().rev().collect::<String>(), text);
            }
        }
    }

    fn sample(paras: usize) -> Doc {
        let mut blocks = vec![
            Block::Heading {
                level: 2,
                text: "Summary".into(),
            },
            Block::Para {
                runs: super::super::inline_md(
                    "در این جلسه درباره‌ی **مدل‌های زبانی بزرگ** مثل GPT-4 و Claude صحبت شد و استاد توضیح داد که چرا آموزش آن‌ها ۳ ماه طول می‌کشد.",
                ),
            },
            Block::Item {
                runs: super::super::inline_md("**مهلت تمرین**\n- شنبه ساعت ۱۲ شب\n- روی سامانه"),
                task: false,
            },
            Block::Item {
                runs: vec![
                    Run::muted("0:01\u{200e}–\u{200e}1:05"),
                    Run::plain(" "),
                    Run::plain("یادداشت درباره‌ی تکلیف هفته‌ی بعد"),
                ],
                task: false,
            },
            Block::Para {
                runs: vec![Run::plain("این کاملاً درست است: مُحَمَّد، جلسهٔ سوم، مؤلّف، الله، لأن")],
            },
            Block::Heading {
                level: 2,
                text: "Transcript".into(),
            },
            Block::Speaker {
                name: "دکتر احمدی".into(),
            },
        ];
        for i in 0..paras {
            blocks.push(Block::Para {
                runs: vec![
                    Run::muted(crate::text::fmt_time(i as f64 * 7.0)),
                    Run::plain(" "),
                    Run::plain(if i % 3 == 2 {
                        "This sentence is in English, with a word in Persian: سلام, and it is long enough to wrap onto a second line."
                    } else {
                        "خب بچه‌ها امروز می‌خواهیم درباره‌ی شبکه‌های عصبی صحبت کنیم، یعنی همان چیزی که در جلسه‌ی ۱۲ گفتیم و حالا با جزئیات بیشتری بررسی می‌کنیم."
                    }),
                ],
            });
        }
        Doc {
            title: "جلسه‌ی پنجم: یادگیری عمیق".into(),
            meta: "1:02:05 · 2026-11-30".into(),
            rtl: true,
            blocks,
        }
    }

    #[test]
    fn writes_a_paged_pdf() {
        let short = write(&sample(3)).unwrap();
        assert!(short.starts_with(b"%PDF-"));
        let fonts = Fonts::load().unwrap();
        assert_eq!(lay_out(&sample(3), &fonts).0.len(), 1);
        let (pages, _) = lay_out(&sample(200), &fonts);
        assert!(pages.len() > 5, "{} pages", pages.len());
        // every line stays inside the margins
        for line in pages.iter().flatten() {
            let w: f32 = line.pieces.iter().map(|p| p.width).sum();
            assert!(
                line.x >= MARGIN_X - 0.01 && line.x + w <= PAGE_W - MARGIN_X + 0.01,
                "x {} w {} {:?}",
                line.x,
                w,
                line.pieces
                    .iter()
                    .map(|p| (&p.text, p.width))
                    .collect::<Vec<_>>()
            );
            assert!(line.y <= PAGE_H - MARGIN_BOTTOM);
        }
        // a long link in a note, and a long run of joined Persian letters (wider joined than
        // isolated), are cut to fit the line
        let mut doc = sample(1);
        let url = format!("https://example.com/{}", "a".repeat(400));
        for text in [
            format!("لینک: {url} پایان"),
            "ه".repeat(300),
            "ـ".repeat(500),
        ] {
            doc.blocks.push(Block::Item {
                runs: vec![Run::plain(text.as_str())],
                task: false,
            });
            doc.blocks.push(Block::Para {
                runs: vec![Run::plain(text)],
            });
        }
        // a word whose middle is bold is measured in both fonts
        doc.blocks.push(Block::Para {
            runs: super::super::inline_md(&format!("a**{}**", "i".repeat(180))),
        });
        for line in lay_out(&doc, &fonts).0.iter().flatten() {
            let w: f32 = line.pieces.iter().map(|p| p.width).sum();
            assert!(line.x >= MARGIN_X - 0.01 && line.x + w <= PAGE_W - MARGIN_X + 0.01);
        }
        let long = write(&sample(200)).unwrap();
        // the fonts are subset: a long transcript doesn't embed all of Vazirmatn twice
        assert!(long.len() < 200_000, "{} bytes", long.len());
        // for eyeballing: WWTA_PDF_SAMPLE=/tmp/x.pdf (and the same document as .docx next to it)
        if let Ok(path) = std::env::var("WWTA_PDF_SAMPLE") {
            std::fs::write(&path, &short).unwrap();
            let docx = super::super::docx::write(&sample(3)).unwrap();
            std::fs::write(std::path::Path::new(&path).with_extension("docx"), docx).unwrap();
        }
    }
}
