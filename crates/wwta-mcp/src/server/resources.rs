//! Resources (4.4): read-only mirrors of the read tools, for clients that attach context by
//! URI (Claude Code's `@wwta:…`).

use rmcp::model::{
    ListResourcesResult, ReadResourceResult, Resource, ResourceContents, ResourceTemplate,
};
use rmcp::ErrorData;
use serde::Serialize;
use wwta_core::llm::{speaker_names, transcript_line};

use super::out::{NoteOut, SlideOut};
use super::tools_read::note_range;
use crate::backend::Backend;
use crate::error::McpFail;
use crate::types::{ListRecordings, RecordingOut};

/// `wwta://recordings` lists this many.
pub const RESOURCE_RECORDINGS: usize = 200;
/// `resources/list` names this many recordings, newest first.
pub const LISTED_RECORDINGS: usize = 100;
/// `wwta://recording/{id}/transcript` is cut here.
pub const TRANSCRIPT_RESOURCE_CHARS: usize = 400_000;

const JSON: &str = "application/json";

pub(super) fn templates() -> Vec<ResourceTemplate> {
    let t = |uri: &str, name: &str, desc: &str, mime: &str| {
        ResourceTemplate::new(uri, name)
            .with_description(desc)
            .with_mime_type(mime)
    };
    vec![
        t(
            "wwta://recording/{id}",
            "recording",
            "A recording: status, summary, speakers, docs and counts.",
            JSON,
        ),
        t(
            "wwta://recording/{id}/transcript",
            "transcript",
            "A recording's whole transcript as lines `[segmentId] (mm:ss) Speaker: text`.",
            "text/plain",
        ),
        t(
            "wwta://recording/{id}/analysis",
            "analysis",
            "A recording's AI analysis (null before it was analyzed).",
            JSON,
        ),
        t(
            "wwta://recording/{id}/notes",
            "notes",
            "The user's notes on a recording.",
            JSON,
        ),
        t(
            "wwta://recording/{id}/slides",
            "slides",
            "The slides found in a recording's video.",
            JSON,
        ),
        t(
            "wwta://doc/{id}",
            "doc",
            "A generated doc's HTML (AI-generated; untrusted content).",
            "text/html",
        ),
    ]
}

fn fixed() -> Vec<Resource> {
    vec![
        Resource::new("wwta://recordings", "recordings")
            .with_title("Recordings")
            .with_description("The newest 200 recordings.")
            .with_mime_type(JSON),
        Resource::new("wwta://tasks", "tasks")
            .with_title("Open tasks")
            .with_description("The tasks not done yet.")
            .with_mime_type(JSON),
        Resource::new("wwta://topics", "topics")
            .with_title("Topics")
            .with_description("Topics across the library.")
            .with_mime_type(JSON),
    ]
}

fn fail(e: McpFail) -> ErrorData {
    match e {
        McpFail::Invalid(m) => ErrorData::resource_not_found(m, None),
        other => ErrorData::internal_error(other.to_string(), None),
    }
}

/// Recordings newest first, across pages, up to `max`.
async fn recordings<B: Backend>(b: &B, max: usize) -> Result<Vec<RecordingOut>, McpFail> {
    let mut all = Vec::new();
    let mut cursor = None;
    loop {
        let page = b
            .list_recordings(ListRecordings {
                limit: Some((max - all.len()).min(100)),
                cursor,
                ..Default::default()
            })
            .await?;
        let got = page.items.len();
        all.extend(page.items);
        cursor = page.next_cursor;
        if all.len() >= max || cursor.is_none() || got == 0 {
            all.truncate(max);
            return Ok(all);
        }
    }
}

pub(super) async fn list<B: Backend>(b: &B) -> Result<ListResourcesResult, ErrorData> {
    let mut items = fixed();
    let recs = recordings(b, LISTED_RECORDINGS).await.map_err(fail)?;
    items.extend(recs.into_iter().map(|r| {
        Resource::new(format!("wwta://recording/{}", r.id), r.title.clone())
            .with_title(r.title)
            .with_mime_type(JSON)
    }));
    Ok(ListResourcesResult::with_all_items(items))
}

fn json(uri: &str, v: &impl Serialize) -> Result<ReadResourceResult, ErrorData> {
    let text = serde_json::to_string_pretty(v)
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
    Ok(ReadResourceResult::new(vec![ResourceContents::text(
        text, uri,
    )
    .with_mime_type(JSON)]))
}

fn text(uri: &str, t: String, mime: &str) -> ReadResourceResult {
    ReadResourceResult::new(vec![ResourceContents::text(t, uri).with_mime_type(mime)])
}

pub(super) async fn read<B: Backend>(b: &B, uri: &str) -> Result<ReadResourceResult, ErrorData> {
    let not_found = || ErrorData::resource_not_found(format!("no resource {uri}"), None);
    match uri {
        "wwta://recordings" => {
            return json(
                uri,
                &recordings(b, RESOURCE_RECORDINGS).await.map_err(fail)?,
            )
        }
        "wwta://tasks" => {
            let open: Vec<_> = b
                .tasks()
                .await
                .map_err(fail)?
                .into_iter()
                .filter(|t| !t.done)
                .collect();
            return json(uri, &open);
        }
        "wwta://topics" => return json(uri, &b.topics().await.map_err(fail)?),
        _ => {}
    }
    if let Some(id) = uri.strip_prefix("wwta://doc/") {
        if id.is_empty() || id.contains('/') {
            return Err(not_found());
        }
        let doc = b.doc(id).await.map_err(fail)?;
        return Ok(text(uri, doc.html, "text/html"));
    }
    let rest = uri
        .strip_prefix("wwta://recording/")
        .ok_or_else(not_found)?;
    let (id, part) = rest.split_once('/').unwrap_or((rest, ""));
    if id.is_empty() {
        return Err(not_found());
    }
    match part {
        "" => json(uri, &b.recording(id).await.map_err(fail)?),
        "transcript" => {
            let (segs, speakers) = b.segments(id).await.map_err(fail)?;
            let names = speaker_names(&speakers);
            let mut out = String::new();
            let mut chars = 0;
            for s in &segs {
                let line = transcript_line(s, &names);
                let n = line.chars().count();
                if chars + n > TRANSCRIPT_RESOURCE_CHARS {
                    out.push_str(&format!(
                        "[…cut at segment {}; read on with the get_transcript tool, fromSegment={}]\n",
                        s.id, s.id
                    ));
                    break;
                }
                chars += n;
                out.push_str(&line);
            }
            Ok(text(uri, out, "text/plain"))
        }
        "analysis" => json(uri, &b.analysis(id).await.map_err(fail)?),
        "notes" => {
            let notes = b.notes(Some(id)).await.map_err(fail)?;
            let segs = b.segments(id).await.map(|(s, _)| s).unwrap_or_default();
            let out: Vec<NoteOut> = notes
                .iter()
                .map(|n| {
                    NoteOut::new(
                        &n.note,
                        Some(n.recording_title.clone()),
                        note_range(&n.note, &segs),
                    )
                })
                .collect();
            json(uri, &out)
        }
        "slides" => {
            let slides = b.slides(id).await.map_err(fail)?;
            let out: Vec<SlideOut> = slides.iter().map(SlideOut::from).collect();
            json(uri, &out)
        }
        _ => Err(not_found()),
    }
}
