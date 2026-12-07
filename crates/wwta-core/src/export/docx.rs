//! Word (.docx) export: a minimal WordprocessingML package written by hand.
//!
//! Persian paragraphs get `w:bidi` and their runs `w:rtl`, so Word lays them out right to left
//! and uses the complex-script font. Slides are inline JPEG pictures in `word/media`. Text is set in Calibri and Tahoma, which come with Windows
//! and macOS and both cover Persian; Word substitutes on machines without them.

use std::io::Write;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::{is_rtl, runs_rtl, Block, Doc, Run, Style};

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="jpeg" ContentType="image/jpeg"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#;

const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#;

/// The styles relationship; each slide image adds one (`rIdSlide<n>`).
fn doc_rels(slides: &[(u32, &str)]) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
    );
    for (n, _) in slides {
        out.push_str(&format!(
            r#"<Relationship Id="rIdSlide{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/slide-{n}.jpeg"/>"#
        ));
    }
    out.push_str("</Relationships>");
    out
}

/// Text width of the page (A4 less 2 cm margins each side), in EMU (1 twip = 635 EMU).
const TEXT_W_EMU: u64 = (11906 - 2 * 1134) * 635;
/// A slide is at most this tall (about 13 cm), so tall ones leave room on the page.
const SLIDE_MAX_H_EMU: u64 = 4_680_000;

/// Sizes are in half-points, spacing in twentieths of a point.
const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Tahoma"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:bidi="fa-IR"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="100" w:line="300" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>
<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="60"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="40"/><w:szCs w:val="40"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Subtitle"><w:name w:val="Subtitle"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="320"/></w:pPr><w:rPr><w:color w:val="767676"/><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="320" w:after="120"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="28"/><w:szCs w:val="28"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr></w:style>
<w:style w:type="paragraph" w:customStyle="1" w:styleId="Speaker"><w:name w:val="Speaker"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="200" w:after="40"/></w:pPr><w:rPr><w:b/><w:bCs/><w:color w:val="2F6FC4"/><w:sz w:val="21"/><w:szCs w:val="21"/></w:rPr></w:style>
<w:style w:type="paragraph" w:customStyle="1" w:styleId="Slide"><w:name w:val="Slide"/><w:basedOn w:val="Normal"/><w:next w:val="Caption"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="60"/><w:jc w:val="center"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Caption"><w:name w:val="caption"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="200"/><w:jc w:val="center"/></w:pPr><w:rPr><w:sz w:val="18"/><w:szCs w:val="18"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="60"/><w:ind w:start="360" w:hanging="360"/></w:pPr></w:style>
</w:styles>"#;

pub fn write(doc: &Doc) -> anyhow::Result<Vec<u8>> {
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    // slides whose image can be read; the others are left out of the document
    let slides: Vec<(u32, &str)> = super::doc_slides(doc)
        .into_iter()
        .filter(|(_, path)| std::path::Path::new(path).is_file())
        .collect();
    for (name, body) in [
        ("[Content_Types].xml", CONTENT_TYPES.to_string()),
        ("_rels/.rels", RELS.to_string()),
        ("docProps/core.xml", core(doc)),
        ("word/_rels/document.xml.rels", doc_rels(&slides)),
        ("word/styles.xml", STYLES.to_string()),
        ("word/document.xml", document(doc, &slides)),
    ] {
        zip.start_file(name, opts)?;
        zip.write_all(body.as_bytes())?;
    }
    // JPEG doesn't compress further
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (n, path) in &slides {
        zip.start_file(format!("word/media/slide-{n}.jpeg"), stored)?;
        zip.write_all(&std::fs::read(path)?)?;
    }
    Ok(zip.finish()?.into_inner())
}

fn core(doc: &Doc) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:creator>What Was That About</dc:creator></cp:coreProperties>"#,
        esc(&doc.title)
    )
}

fn document(doc: &Doc, slides: &[(u32, &str)]) -> String {
    let mut body = String::new();
    // every drawing needs its own id, also when a slide is shown again
    let mut drawing_id = 0u32;
    // the title keeps its own direction when it has one; the line under it follows
    let title = [Run::plain(doc.title.as_str())];
    let title_rtl = super::direction(&doc.title).unwrap_or(doc.rtl);
    para(&mut body, "Title", &title, None, Some(title_rtl));
    if !doc.meta.is_empty() {
        let meta = [Run::plain(doc.meta.as_str())];
        para(&mut body, "Subtitle", &meta, None, Some(title_rtl));
    }
    let doc_dir = Some(doc.rtl);
    for b in &doc.blocks {
        match b {
            Block::Heading { level, text } => {
                let style = if *level <= 2 { "Heading2" } else { "Heading3" };
                para(
                    &mut body,
                    style,
                    &[Run::plain(text.as_str())],
                    None,
                    doc_dir,
                );
            }
            Block::Speaker { name } => para(
                &mut body,
                "Speaker",
                &[Run::plain(name.as_str())],
                None,
                doc_dir,
            ),
            Block::Para { runs } => para(&mut body, "Normal", runs, None, None),
            Block::Item { runs, task } => {
                let bullet = if *task { "☐" } else { "•" };
                para(&mut body, "ListParagraph", runs, Some(bullet), None)
            }
            Block::Slide {
                number,
                width,
                height,
                caption,
                ..
            } => {
                if !slides.iter().any(|(n, _)| n == number) {
                    continue;
                }
                drawing_id += 1;
                picture(&mut body, *number, drawing_id, *width, *height);
                para(
                    &mut body,
                    "Caption",
                    &[Run::muted(caption.as_str())],
                    None,
                    Some(false),
                );
            }
        }
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134" w:header="567" w:footer="567" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    )
}

/// A slide as an inline picture across the text width (shorter when tall), kept with its
/// caption.
fn picture(out: &mut String, number: u32, id: u32, width: u32, height: u32) {
    let (w, h) = if width > 0 && height > 0 {
        (width as u64, height as u64)
    } else {
        (16, 9)
    };
    let (mut cx, mut cy) = (TEXT_W_EMU, TEXT_W_EMU * h / w);
    if cy > SLIDE_MAX_H_EMU {
        (cx, cy) = (SLIDE_MAX_H_EMU * w / h, SLIDE_MAX_H_EMU);
    }
    out.push_str(&format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Slide"/></w:pPr><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="Slide {number}" descr="Slide {number}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="slide-{number}.jpeg"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdSlide{number}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:ln w="6350"><a:solidFill><a:srgbClr val="D4D4D4"/></a:solidFill></a:ln></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    ));
}

/// `rtl` sets the direction; by default it follows the text.
fn para(out: &mut String, style: &str, runs: &[Run], bullet: Option<&str>, rtl: Option<bool>) {
    let rtl = rtl.unwrap_or_else(|| runs_rtl(runs));
    out.push_str("<w:p><w:pPr>");
    out.push_str(&format!(r#"<w:pStyle w:val="{style}"/>"#));
    if rtl {
        out.push_str("<w:bidi/>");
    }
    out.push_str("</w:pPr>");
    if let Some(b) = bullet {
        run(out, &format!("{b}\t"), Style::Plain, rtl);
    }
    for r in runs {
        // a timestamp stays a left-to-right run, so its digits keep their order
        run(
            out,
            &r.text,
            r.style,
            r.style != Style::Muted && (rtl || is_rtl(&r.text)),
        );
    }
    out.push_str("</w:p>");
}

fn run(out: &mut String, text: &str, style: Style, rtl: bool) {
    out.push_str("<w:r><w:rPr>");
    match style {
        Style::Plain => {}
        Style::Bold => out.push_str("<w:b/><w:bCs/>"),
        Style::Muted => out.push_str(r#"<w:color w:val="808080"/>"#),
    }
    if rtl {
        out.push_str("<w:rtl/>");
    }
    out.push_str("</w:rPr>");
    // line breaks inside a note become Word line breaks; tabs become tab stops
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push_str("<w:br/>");
        }
        for (j, part) in line.split('\t').enumerate() {
            if j > 0 {
                out.push_str("<w:tab/>");
            }
            if !part.is_empty() {
                out.push_str(&format!(r#"<w:t xml:space="preserve">{}</w:t>"#, esc(part)));
            }
        }
    }
    out.push_str("</w:r>");
}

/// XML text: escaped, without the control characters XML 1.0 forbids.
fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\t' | '\n' | '\r' => o.push(c),
            c if (c as u32) < 0x20 || c == '\u{fffe}' || c == '\u{ffff}' => {}
            c => o.push(c),
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn unzip(bytes: &[u8], name: &str) -> String {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut s = String::new();
        z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
        s
    }

    #[test]
    fn package_parts_are_well_formed_xml() {
        let doc = Doc {
            title: "جلسه <۱> & \u{1}".into(),
            meta: "1:00 · 2026-11-30".into(),
            rtl: true,
            blocks: vec![
                Block::Heading {
                    level: 2,
                    text: "Notes".into(),
                },
                Block::Item {
                    runs: vec![
                        Run::muted("0:01–1:05"),
                        Run::plain(" "),
                        Run::plain("خط اول\nخط دوم"),
                    ],
                    task: false,
                },
                Block::Speaker {
                    name: "دکتر احمدی".into(),
                },
                Block::Para {
                    runs: vec![
                        Run::muted("0:01"),
                        Run::plain(" "),
                        Run::plain("سلام OpenAI"),
                    ],
                },
                Block::Para {
                    runs: vec![Run::plain("hello")],
                },
            ],
        };
        let bytes = write(&doc).unwrap();
        for part in [
            "[Content_Types].xml",
            "_rels/.rels",
            "docProps/core.xml",
            "word/_rels/document.xml.rels",
            "word/styles.xml",
            "word/document.xml",
        ] {
            let xml = unzip(&bytes, part);
            let mut r = quick_xml::Reader::from_str(&xml);
            loop {
                match r.read_event() {
                    Ok(quick_xml::events::Event::Eof) => break,
                    Ok(_) => {}
                    Err(e) => panic!("{part}: {e}"),
                }
            }
        }
        let d = unzip(&bytes, "word/document.xml");
        assert!(d.contains("جلسه &lt;۱&gt; &amp; "));
        assert!(d.contains("خط اول</w:t><w:br/>"));
        // the Persian paragraph is right to left, its timestamp run is not; English stays LTR
        assert!(d.contains(
            r#"<w:bidi/></w:pPr><w:r><w:rPr><w:color w:val="808080"/></w:rPr><w:t xml:space="preserve">0:01</w:t>"#
        ));
        assert!(d.contains(r#"<w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">سلام OpenAI</w:t>"#));
        assert!(d.contains(r#"<w:pStyle w:val="Normal"/></w:pPr><w:r><w:rPr></w:rPr><w:t xml:space="preserve">hello</w:t>"#));
    }
}
