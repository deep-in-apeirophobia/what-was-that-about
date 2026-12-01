//! Transcript export formats.

use crate::llm::{speaker_names, SpeakerNames};
use crate::text::fmt_time;
use crate::types::{Analysis, Note, Segment, Speaker};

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

pub fn srt(segs: &[Segment], names: &SpeakerNames) -> String {
    let mut o = String::new();
    for (i, s) in segs.iter().enumerate() {
        let speaker = who(s, names).map(|n| format!("{n}: ")).unwrap_or_default();
        o.push_str(&format!(
            "{}\n{} --> {}\n{speaker}{}\n\n",
            i + 1,
            ts(s.start, ','),
            ts(s.end, ','),
            s.text.trim()
        ));
    }
    o
}

pub fn vtt(segs: &[Segment], names: &SpeakerNames) -> String {
    let mut o = String::from("WEBVTT\n\n");
    for s in segs {
        // WebVTT voice spans name the speaker
        let speaker = who(s, names)
            .map(|n| format!("<v {}>", n.replace(['<', '>', '&'], "")))
            .unwrap_or_default();
        o.push_str(&format!(
            "{} --> {}\n{speaker}{}\n\n",
            ts(s.start, '.'),
            ts(s.end, '.'),
            s.text.trim()
        ));
    }
    o
}

pub fn txt(segs: &[Segment], names: &SpeakerNames) -> String {
    segs.iter()
        .map(|s| match who(s, names) {
            Some(n) => format!("[{}] {n}: {}", fmt_time(s.start), s.text.trim()),
            None => format!("[{}] {}", fmt_time(s.start), s.text.trim()),
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub fn markdown(
    title: &str,
    segs: &[Segment],
    analysis: Option<&Analysis>,
    notes: &[Note],
    names: &SpeakerNames,
) -> String {
    let mut o = format!("# {title}\n\n");
    if let Some(a) = analysis {
        if !a.summary.is_empty() {
            o.push_str(&format!("## Summary\n\n{}\n\n", a.summary));
        }
        if !a.key_points.is_empty() {
            o.push_str("## Key points\n\n");
            for k in &a.key_points {
                o.push_str(&format!("- {k}\n"));
            }
            o.push('\n');
        }
        if !a.action_items.is_empty() {
            o.push_str("## Action items\n\n");
            for k in &a.action_items {
                o.push_str(&format!("- [ ] {k}\n"));
            }
            o.push('\n');
        }
    }
    if !notes.is_empty() {
        o.push_str("## Notes\n\n");
        for n in notes {
            o.push_str(&format!(
                "- **{}–{}** {}\n",
                fmt_time(n.start),
                fmt_time(n.end),
                n.body.replace('\n', "\n  ")
            ));
        }
        o.push('\n');
    }
    o.push_str("## Transcript\n\n");
    let chapters = analysis.map(|a| a.chapters.as_slice()).unwrap_or(&[]);
    for s in segs {
        if let Some(c) = chapters.iter().find(|c| c.start_segment == s.id) {
            o.push_str(&format!("\n### {} ({})\n\n", c.title, fmt_time(c.start)));
        }
        let speaker = who(s, names)
            .map(|n| format!(" *{n}:*"))
            .unwrap_or_default();
        o.push_str(&format!(
            "**{}**{speaker} {}\n\n",
            fmt_time(s.start),
            s.text.trim()
        ));
    }
    o
}

pub fn json(
    title: &str,
    segs: &[Segment],
    analysis: Option<&Analysis>,
    notes: &[Note],
    speakers: &[Speaker],
) -> String {
    let mut v = serde_json::json!({
        "title": title,
        "segments": segs,
        "analysis": analysis,
        "notes": notes,
    });
    if !speakers.is_empty() {
        // segments refer to these by `speaker` id
        v["speakers"] = speakers
            .iter()
            .filter(|s| s.segment_count > 0)
            .map(|s| serde_json::json!({ "id": s.id, "name": s.label() }))
            .collect();
    }
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

pub fn render(
    format: &str,
    title: &str,
    segs: &[Segment],
    analysis: Option<&Analysis>,
    notes: &[Note],
    speakers: &[Speaker],
) -> Option<String> {
    let names = speaker_names(speakers);
    Some(match format {
        "srt" => srt(segs, &names),
        "vtt" => vtt(segs, &names),
        "txt" => txt(segs, &names),
        "md" => markdown(title, segs, analysis, notes, &names),
        "json" => json(title, segs, analysis, notes, speakers),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_in_markdown_and_json() {
        let segs = vec![Segment {
            id: 0,
            start: 1.5,
            end: 3.0,
            text: "سلام".into(),
            words: vec![],
            original_text: None,
            speaker: None,
        }];
        let note = Note {
            id: "n".into(),
            recording_id: "r".into(),
            start: 1.0,
            end: 65.0,
            body: "پیگیری".into(),
            color: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let md = render("md", "t", &segs, None, std::slice::from_ref(&note), &[]).unwrap();
        assert!(md.contains("## Notes") && md.contains("**0:01–1:05** پیگیری"));
        assert!(render("json", "t", &segs, None, &[note], &[])
            .unwrap()
            .contains("\"notes\""));
    }

    #[test]
    fn subtitle_formats() {
        let segs = vec![Segment {
            id: 0,
            start: 1.5,
            end: 3725.25,
            text: "سلام".into(),
            words: vec![],
            original_text: None,
            speaker: None,
        }];
        let none = SpeakerNames::new();
        assert_eq!(
            srt(&segs, &none),
            "1\n00:00:01,500 --> 01:02:05,250\nسلام\n\n"
        );
        assert!(vtt(&segs, &none).starts_with("WEBVTT\n\n00:00:01.500 --> 01:02:05.250"));
        assert_eq!(txt(&segs, &none), "[0:01] سلام\n");
        assert!(render("md", "t", &segs, None, &[], &[])
            .unwrap()
            .contains("**0:01** سلام"));
        assert!(render("docx", "t", &segs, None, &[], &[]).is_none());
    }

    #[test]
    fn speaker_names_in_every_format() {
        let seg = |id: u32, speaker: Option<u32>| Segment {
            id,
            start: id as f64 * 2.0,
            end: id as f64 * 2.0 + 1.5,
            text: "سلام".into(),
            words: vec![],
            original_text: None,
            speaker,
        };
        let segs = vec![seg(0, Some(0)), seg(1, Some(1)), seg(2, None)];
        let speakers = vec![
            Speaker {
                id: 0,
                name: "دکتر احمدی".into(),
                profile_id: None,
                auto_named: false,
                ai_named: false,
                name_reason: None,
                speech_sec: 1.5,
                segment_count: 1,
            },
            Speaker {
                id: 1,
                name: String::new(),
                profile_id: None,
                auto_named: false,
                ai_named: false,
                name_reason: None,
                speech_sec: 1.5,
                segment_count: 1,
            },
        ];
        let r = |f: &str| render(f, "t", &segs, None, &[], &speakers).unwrap();
        assert_eq!(
            r("txt"),
            "[0:00] دکتر احمدی: سلام\n[0:02] Speaker 2: سلام\n[0:04] سلام\n"
        );
        assert!(r("srt").contains("00:00:00,000 --> 00:00:01,500\nدکتر احمدی: سلام"));
        assert!(r("vtt").contains("<v Speaker 2>سلام"));
        assert!(r("md").contains("**0:00** *دکتر احمدی:* سلام"));
        let json: serde_json::Value = serde_json::from_str(&r("json")).unwrap();
        assert_eq!(json["speakers"][0]["name"], "دکتر احمدی");
        assert_eq!(json["segments"][1]["speaker"], 1);
        assert!(json["segments"][2].get("speaker").is_none());
    }
}
