//! Slide exports: a PDF (one page per slide or per appearance), a ZIP of the images with a
//! CSV index, or a ZIP with a Markdown file that puts each slide next to what was said.

use std::io::Write;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::{pdf, Appearance, Slide};
use crate::text::fmt_time;
use crate::types::Segment;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SlideFormat {
    Pdf,
    Images,
    Md,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SlideLayout {
    /// Each slide once, with every time it was shown.
    Unique,
    /// Every appearance in order (a slide shown twice appears twice).
    Timeline,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SlideExportOptions {
    pub format: SlideFormat,
    pub layout: SlideLayout,
    /// Markdown only: the transcript of each appearance under its slide.
    pub include_transcript: bool,
}

/// One entry of the export: a slide and the appearances it stands for.
struct Entry<'a> {
    slide: &'a Slide,
    number: usize,
    appearances: Vec<Appearance>,
}

fn entries<'a>(slides: &'a [Slide], layout: SlideLayout) -> Vec<Entry<'a>> {
    let numbered = slides.iter().enumerate().map(|(i, s)| (i + 1, s));
    match layout {
        SlideLayout::Unique => numbered
            .map(|(number, slide)| Entry {
                slide,
                number,
                appearances: slide.appearances.clone(),
            })
            .collect(),
        SlideLayout::Timeline => {
            let mut v: Vec<Entry> = numbered
                .flat_map(|(number, slide)| {
                    slide.appearances.iter().map(move |a| Entry {
                        slide,
                        number,
                        appearances: vec![*a],
                    })
                })
                .collect();
            v.sort_by(|a, b| a.appearances[0].start.total_cmp(&b.appearances[0].start));
            v
        }
    }
}

fn times(apps: &[Appearance]) -> String {
    apps.iter()
        .map(|a| format!("{}–{}", fmt_time(a.start), fmt_time(a.end)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Times for a one-line PDF caption: a slide shown many times lists the first few and how
/// many more (the CSV and Markdown have them all).
fn caption_times(apps: &[Appearance]) -> String {
    const SHOWN: usize = 5;
    if apps.len() <= SHOWN + 1 {
        return times(apps);
    }
    format!("{}, +{} more", times(&apps[..SHOWN]), apps.len() - SHOWN)
}

/// Transcript said during an appearance (segments whose middle falls inside it).
pub fn spoken_during(segs: &[Segment], a: &Appearance) -> String {
    segs.iter()
        .filter(|s| {
            let mid = (s.start + s.end) / 2.0;
            mid >= a.start && mid < a.end
        })
        .map(|s| s.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn file_name(number: usize) -> String {
    format!("slide-{number:02}.jpg")
}

fn read_image(s: &Slide) -> Result<Vec<u8>> {
    std::fs::read(&s.image_path).with_context(|| format!("reading slide image {}", s.image_path))
}

/// Markdown document for the slides (images referenced from `images/`).
pub fn markdown(title: &str, slides: &[Slide], segs: &[Segment], o: &SlideExportOptions) -> String {
    let mut md = format!("# {title}\n\n");
    for e in entries(slides, o.layout) {
        md.push_str(&format!(
            "## Slide {} · {}\n\n",
            e.number,
            times(&e.appearances)
        ));
        md.push_str(&format!(
            "![Slide {}](images/{})\n\n",
            e.number,
            file_name(e.number)
        ));
        if o.include_transcript {
            for a in &e.appearances {
                let said = spoken_during(segs, a);
                if said.is_empty() {
                    continue;
                }
                if e.appearances.len() > 1 {
                    md.push_str(&format!(
                        "**{}–{}**\n\n",
                        fmt_time(a.start),
                        fmt_time(a.end)
                    ));
                }
                md.push_str(&said);
                md.push_str("\n\n");
            }
        }
    }
    md
}

/// CSV index: one row per appearance.
pub fn csv(slides: &[Slide]) -> String {
    let mut o = String::from("slide,file,start_seconds,end_seconds,start,end\n");
    for (i, s) in slides.iter().enumerate() {
        for a in &s.appearances {
            o.push_str(&format!(
                "{},{},{:.1},{:.1},{},{}\n",
                i + 1,
                file_name(i + 1),
                a.start,
                a.end,
                fmt_time(a.start),
                fmt_time(a.end)
            ));
        }
    }
    o
}

/// Export `slides` (already chosen and in order) to `out`.
pub fn export(
    title: &str,
    slides: &[Slide],
    segs: &[Segment],
    o: &SlideExportOptions,
    out: &Path,
) -> Result<()> {
    if slides.is_empty() {
        bail!("choose at least one slide to export");
    }
    // written beside the target under a name nothing else uses, then moved into place
    let tmp = out.with_file_name(format!(
        ".{}.{}.part",
        out.file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default(),
        uuid::Uuid::new_v4().simple()
    ));
    let result = (|| -> Result<()> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        let mut f = std::io::BufWriter::new(file);
        match o.format {
            SlideFormat::Pdf => {
                let mut pages = Vec::new();
                for e in entries(slides, o.layout) {
                    pages.push(pdf::Page {
                        jpeg: read_image(e.slide)?,
                        caption: format!("Slide {} · {}", e.number, caption_times(&e.appearances)),
                    });
                }
                pdf::write(title, &pages, &mut f)?;
            }
            SlideFormat::Images | SlideFormat::Md => {
                let mut z = zip::ZipWriter::new(&mut f);
                let stored = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored);
                let deflated = zip::write::SimpleFileOptions::default();
                for (i, s) in slides.iter().enumerate() {
                    z.start_file(format!("images/{}", file_name(i + 1)), stored)?;
                    z.write_all(&read_image(s)?)?;
                }
                z.start_file("slides.csv", deflated)?;
                z.write_all(csv(slides).as_bytes())?;
                if o.format == SlideFormat::Md {
                    z.start_file("slides.md", deflated)?;
                    z.write_all(markdown(title, slides, segs, o).as_bytes())?;
                }
                z.finish()?;
            }
        }
        f.flush()?;
        Ok(())
    })();
    match result {
        Ok(()) => std::fs::rename(&tmp, out).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.into()
        }),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slide(n: u32, apps: &[(f64, f64)], image: &Path) -> Slide {
        Slide {
            id: format!("s{n}"),
            recording_id: "r".into(),
            idx: n,
            image_path: image.to_string_lossy().into_owned(),
            width: 640,
            height: 360,
            hash: "0".into(),
            origin: "detected".into(),
            hidden: false,
            appearances: apps
                .iter()
                .map(|&(start, end)| Appearance { start, end })
                .collect(),
            created_at: String::new(),
        }
    }

    fn seg(id: u32, start: f64, end: f64, text: &str) -> Segment {
        Segment {
            id,
            start,
            end,
            text: text.into(),
            words: vec![],
            original_text: None,
            speaker: None,
        }
    }

    fn tiny_jpeg() -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        b.extend_from_slice(&[0u8; 14]);
        b.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0x68, 0x02, 0x80, 0x03]);
        b.extend_from_slice(&[0u8; 12]);
        b.extend_from_slice(&[0xFF, 0xD9]);
        b
    }

    #[test]
    fn markdown_follows_layout_and_transcript() {
        let img = Path::new("/x.jpg");
        let slides = vec![
            slide(0, &[(0.0, 10.0), (30.0, 40.0)], img),
            slide(1, &[(10.0, 30.0)], img),
        ];
        let segs = vec![
            seg(0, 1.0, 4.0, "سلام"),
            seg(1, 12.0, 15.0, "دوم"),
            seg(2, 31.0, 33.0, "باز"),
        ];
        let o = SlideExportOptions {
            format: SlideFormat::Md,
            layout: SlideLayout::Unique,
            include_transcript: true,
        };
        let md = markdown("t", &slides, &segs, &o);
        assert!(md.contains("## Slide 1 · 0:00–0:10, 0:30–0:40"));
        assert!(md.contains("**0:30–0:40**\n\nباز"));
        let tl = markdown(
            "t",
            &slides,
            &segs,
            &SlideExportOptions {
                layout: SlideLayout::Timeline,
                ..o
            },
        );
        let order: Vec<_> = tl
            .match_indices("## Slide")
            .map(|(i, _)| &tl[i..i + 10])
            .collect();
        assert_eq!(order, vec!["## Slide 1", "## Slide 2", "## Slide 1"]);
        assert_eq!(csv(&slides).lines().count(), 4);
    }

    #[test]
    fn writes_pdf_and_zip() {
        let dir = tempfile::tempdir().unwrap();
        let img = dir.path().join("a.jpg");
        std::fs::write(&img, tiny_jpeg()).unwrap();
        let slides = vec![
            slide(0, &[(0.0, 5.0), (9.0, 12.0)], &img),
            slide(1, &[(5.0, 9.0)], &img),
        ];
        let pdf_path = dir.path().join("s.pdf");
        let o = SlideExportOptions {
            format: SlideFormat::Pdf,
            layout: SlideLayout::Timeline,
            include_transcript: false,
        };
        export("عنوان", &slides, &[], &o, &pdf_path).unwrap();
        let bytes = std::fs::read(&pdf_path).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("/Count 3"));
        assert!(text.trim_end().ends_with("%%EOF"));

        let zip_path = dir.path().join("s.zip");
        export(
            "t",
            &slides,
            &[],
            &SlideExportOptions {
                format: SlideFormat::Md,
                ..o
            },
            &zip_path,
        )
        .unwrap();
        let mut z = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        let mut names: Vec<String> = z.file_names().flatten().map(|n| n.into_owned()).collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "images/slide-01.jpg",
                "images/slide-02.jpg",
                "slides.csv",
                "slides.md"
            ]
        );
        assert!(z.by_name("slides.md").is_ok());
        assert!(export("t", &[], &[], &o, &zip_path).is_err());

        // a file of the user's that happens to be called like a temporary one is left alone,
        // and no temporary file stays behind
        std::fs::write(dir.path().join("s.part"), b"mine").unwrap();
        export("t", &slides, &[], &o, &pdf_path).unwrap();
        assert_eq!(std::fs::read(dir.path().join("s.part")).unwrap(), b"mine");
        let leftovers = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .count();
        assert_eq!(leftovers, 1);
    }

    #[test]
    fn a_slide_shown_many_times_keeps_its_caption_short() {
        let apps: Vec<Appearance> = (0..20)
            .map(|i| Appearance {
                start: i as f64 * 60.0,
                end: i as f64 * 60.0 + 30.0,
            })
            .collect();
        let c = caption_times(&apps);
        assert!(c.starts_with("0:00–0:30, 1:00–1:30"));
        assert!(c.ends_with(", +15 more"));
        assert_eq!(caption_times(&apps[..6]), times(&apps[..6]));
    }
}
