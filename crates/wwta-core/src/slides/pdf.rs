//! A minimal PDF writer for image pages: each page holds one JPEG (embedded as-is with
//! DCTDecode) and a one-line caption in Helvetica. Captions are ASCII only (slide numbers
//! and times), so no font embedding or text shaping is needed.

use std::io::Write;

use anyhow::{bail, Result};

use super::{jpeg_components, jpeg_size};

pub struct Page {
    pub jpeg: Vec<u8>,
    pub caption: String,
}

/// Page width in points; height follows the image's aspect ratio.
const PAGE_W: f64 = 842.0;
const MARGIN: f64 = 24.0;
const CAPTION_H: f64 = 26.0;

fn pdf_string(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('(');
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            ' '..='~' => o.push(c),
            '–' | '—' => o.push('-'),
            '·' => o.push_str("\\267"),
            _ => o.push('?'),
        }
    }
    o.push(')');
    o
}

/// UTF-16BE text string (for the document title, which may be Persian).
fn pdf_text_string(s: &str) -> String {
    let mut o = String::from("<FEFF");
    for u in s.encode_utf16() {
        o.push_str(&format!("{u:04X}"));
    }
    o.push('>');
    o
}

/// Write a PDF with one page per image.
pub fn write(title: &str, pages: &[Page], out: &mut impl Write) -> Result<()> {
    if pages.is_empty() {
        bail!("no slides to export");
    }
    let mut buf: Vec<u8> = Vec::new();
    let mut offsets: Vec<usize> = Vec::new();
    buf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    // object ids: 1 catalog, 2 pages, 3 font, 4 info, then 3 per page (page, content, image)
    let n = pages.len();
    let page_id = |i: usize| 5 + i * 3;
    let obj = |buf: &mut Vec<u8>, offsets: &mut Vec<usize>, id: usize, body: &[u8]| {
        while offsets.len() < id {
            offsets.push(0);
        }
        offsets[id - 1] = buf.len();
        buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        buf.extend_from_slice(body);
        buf.extend_from_slice(b"\nendobj\n");
    };
    obj(
        &mut buf,
        &mut offsets,
        1,
        b"<< /Type /Catalog /Pages 2 0 R >>",
    );
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", page_id(i))).collect();
    obj(
        &mut buf,
        &mut offsets,
        2,
        format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")).as_bytes(),
    );
    obj(
        &mut buf,
        &mut offsets,
        3,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    );
    obj(
        &mut buf,
        &mut offsets,
        4,
        format!(
            "<< /Title {} /Producer (What Was That About) >>",
            pdf_text_string(title)
        )
        .as_bytes(),
    );
    for (i, p) in pages.iter().enumerate() {
        let Some((w, h)) = jpeg_size(&p.jpeg) else {
            bail!("slide {} is not a JPEG image", i + 1);
        };
        let img_w = PAGE_W - 2.0 * MARGIN;
        let img_h = img_w * h as f64 / w.max(1) as f64;
        let page_h = img_h + 2.0 * MARGIN + CAPTION_H;
        let (pid, cid, iid) = (page_id(i), page_id(i) + 1, page_id(i) + 2);
        obj(
            &mut buf,
            &mut offsets,
            pid,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.2} {page_h:.2}] \
                 /Resources << /Font << /F1 3 0 R >> /XObject << /Im{i} {iid} 0 R >> >> /Contents {cid} 0 R >>"
            )
            .as_bytes(),
        );
        let content = format!(
            "q {img_w:.2} 0 0 {img_h:.2} {MARGIN:.2} {:.2} cm /Im{i} Do Q\n\
             BT /F1 11 Tf 0.35 0.35 0.35 rg {MARGIN:.2} {:.2} Td {} Tj ET",
            MARGIN + CAPTION_H,
            MARGIN + 6.0,
            pdf_string(&p.caption)
        );
        obj(
            &mut buf,
            &mut offsets,
            cid,
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .as_bytes(),
        );
        let cs = if jpeg_components(&p.jpeg) == 1 {
            "/DeviceGray"
        } else {
            "/DeviceRGB"
        };
        let mut body = format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace {cs} \
             /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            p.jpeg.len()
        )
        .into_bytes();
        body.extend_from_slice(&p.jpeg);
        body.extend_from_slice(b"\nendstream");
        obj(&mut buf, &mut offsets, iid, &body);
    }
    let xref = buf.len();
    let count = offsets.len() + 1;
    buf.extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
    for off in &offsets {
        buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    buf.extend_from_slice(
        format!("trailer\n<< /Size {count} /Root 1 0 R /Info 4 0 R >>\nstartxref\n{xref}\n%%EOF\n")
            .as_bytes(),
    );
    out.write_all(&buf)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_captions() {
        assert_eq!(
            pdf_string("Slide (1) \\ 0:10–0:20"),
            "(Slide \\(1\\) \\\\ 0:10-0:20)"
        );
        assert_eq!(pdf_text_string("سلام"), "<FEFF0633064406270645>");
    }
}
