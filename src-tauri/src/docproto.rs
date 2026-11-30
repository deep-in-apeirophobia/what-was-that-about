//! `wwta-doc://localhost/<doc-id>` serves AI-generated HTML docs from their own origin with a
//! strict CSP (inline code allowed, no network). Loading them by URL instead of `srcdoc`
//! means they don't inherit the app's CSP, and the app's `frame-src` keeps them from
//! navigating anywhere else. The iframe is additionally `sandbox="allow-scripts"`.

use std::borrow::Cow;

use serde_json::json;
use tauri::http::{header, Request, Response, StatusCode};
use tauri::{AppHandle, Manager};
use wwta_core::llm::speaker_names;
use wwta_core::speakers::{in_scope, note_in_scope, scoped_analysis};
use wwta_core::types::{Analysis, Doc, Note, Recording, Segment, Speaker};

use crate::state::AppState;

pub const DOC_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
    img-src data: blob:; font-src data:; media-src data: blob:; form-action 'none'; base-uri 'none'";

const BRIDGE: &str = r#"<script>
window.WWTA = (function () {
  var data = __WWTA_DATA__;
  var listeners = [];
  window.addEventListener("message", function (e) {
    if (e.source !== window.parent) return;
    var m = e.data;
    if (m && m.type === "wwta:time" && typeof m.time === "number") {
      listeners.forEach(function (cb) { try { cb(m.time, !!m.playing); } catch (_) {} });
    }
  });
  function post(msg) { window.parent.postMessage(msg, "*"); }
  // focus inside the frame swallows Escape; let the app close the viewer
  window.addEventListener("keydown", function (e) { if (e.key === "Escape") post({ type: "wwta:escape" }); });
  return {
    recording: data.recording,
    segments: data.segments,
    analysis: data.analysis,
    notes: data.notes || [],
    speakers: data.speakers || [],
    seek: function (t) { var n = Number(t); if (isFinite(n) && n >= 0) post({ type: "wwta:seek", time: n }); },
    play: function () { post({ type: "wwta:play" }); },
    pause: function () { post({ type: "wwta:pause" }); },
    onTime: function (cb) { if (typeof cb === "function") listeners.push(cb); }
  };
})();
</script>"#;

/// JSON that is safe to embed inside a <script> element.
pub fn script_safe_json(v: &serde_json::Value) -> String {
    serde_json::to_string(v)
        .unwrap_or_else(|_| "null".into())
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

pub fn inject(html: &str, data: &serde_json::Value) -> String {
    let prelude = format!(
        "<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"{DOC_CSP}\">{}",
        BRIDGE.replace("__WWTA_DATA__", &script_safe_json(data))
    );
    let lower = html.to_ascii_lowercase();
    if let Some(i) = lower.find("<head") {
        if let Some(j) = lower[i..].find('>') {
            let at = i + j + 1;
            return format!("{}{}{}", &html[..at], prelude, &html[at..]);
        }
    }
    format!("<!doctype html><html><head>{prelude}</head><body>{html}</body></html>")
}

fn respond(status: StatusCode, body: String) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header("Content-Security-Policy", DOC_CSP)
        // the app grants microphone access (voice messages); generated docs never get it
        .header(
            "Permissions-Policy",
            "microphone=(), camera=(), geolocation=(), display-capture=()",
        )
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .body(Cow::Owned(body.into_bytes()))
        .unwrap()
}

pub fn handle(app: &AppHandle, req: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let id = req.uri().path().trim_start_matches('/').to_string();
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let Ok(doc) = db.doc(&id) else {
        return respond(StatusCode::NOT_FOUND, "<p>Document not found.</p>".into());
    };
    let rec = db.recording(&doc.recording_id).ok();
    let segs = db.segments(&doc.recording_id).unwrap_or_default();
    let analysis = db.analysis(&doc.recording_id).ok().flatten();
    let notes = db.notes(&doc.recording_id).unwrap_or_default();
    let speakers = db.speakers(&doc.recording_id).unwrap_or_default();
    drop(db);
    let data = bridge_data(
        &doc,
        rec.as_ref(),
        &segs,
        analysis.as_ref(),
        &notes,
        &speakers,
    );
    state.analytics.capture(
        "doc viewed",
        serde_json::json!({ "doc_chars": doc.html.len() }),
    );
    respond(StatusCode::OK, inject(&doc.html, &data))
}

/// What a doc reads through `window.WWTA`. A doc limited to some speakers gets only their
/// segments, the notes on them and the chapter titles (the same limit the AI had while
/// writing it).
pub fn bridge_data(
    doc: &Doc,
    rec: Option<&Recording>,
    segs: &[Segment],
    analysis: Option<&Analysis>,
    notes: &[Note],
    speakers: &[Speaker],
) -> serde_json::Value {
    let scope = &doc.speakers;
    let names = speaker_names(speakers);
    let analysis = match analysis {
        Some(a) if !scope.is_empty() => Some(scoped_analysis(a)),
        a => a.cloned(),
    };
    json!({
        "recording": rec.map(|r| json!({ "id": r.id, "title": r.title, "durationSec": r.duration_sec })),
        "segments": segs
            .iter()
            .filter(|s| in_scope(scope, s))
            .map(|s| json!({
                "id": s.id,
                "start": s.start,
                "end": s.end,
                "text": s.text,
                "speaker": s.speaker.and_then(|id| names.get(&id)),
            }))
            .collect::<Vec<_>>(),
        "speakers": speakers
            .iter()
            .filter(|s| scope.is_empty() || scope.contains(&s.id))
            .map(|s| json!({ "id": s.id, "name": s.label() }))
            .collect::<Vec<_>>(),
        "analysis": analysis,
        "notes": notes
            .iter()
            .filter(|n| note_in_scope(scope, segs, n.start, n.end))
            .map(|n| json!({ "start": n.start, "end": n.end, "body": n.body, "color": n.color }))
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_docs_only_see_their_speakers() {
        let seg = |id: u32, speaker: Option<u32>, text: &str| Segment {
            id,
            start: id as f64 * 10.0,
            end: id as f64 * 10.0 + 9.0,
            text: text.into(),
            words: vec![],
            original_text: None,
            speaker,
        };
        let segs = [
            seg(0, Some(1), "mine"),
            seg(1, Some(2), "theirs"),
            seg(2, None, "unknown"),
        ];
        let speakers = [
            Speaker {
                id: 1,
                name: "Sara".into(),
                talk_sec: 9.0,
            },
            Speaker {
                id: 2,
                name: String::new(),
                talk_sec: 9.0,
            },
        ];
        let note = |start: f64, body: &str| Note {
            id: body.into(),
            recording_id: "r".into(),
            start,
            end: start + 5.0,
            body: body.into(),
            color: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let notes = [note(1.0, "on mine"), note(11.0, "on theirs")];
        let analysis = Analysis {
            summary: "everything".into(),
            chapters: vec![wwta_core::types::Chapter {
                title: "Intro".into(),
                summary: "about theirs".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut doc = Doc {
            id: "d".into(),
            recording_id: "r".into(),
            title: String::new(),
            prompt: String::new(),
            html: String::new(),
            model: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
            speakers: vec![],
        };
        let all = bridge_data(&doc, None, &segs, Some(&analysis), &notes, &speakers);
        assert_eq!(all["segments"].as_array().unwrap().len(), 3);
        assert_eq!(all["segments"][0]["speaker"], "Sara");
        assert_eq!(all["segments"][1]["speaker"], "Speaker 2");
        assert!(all["segments"][2]["speaker"].is_null());
        assert_eq!(all["analysis"]["summary"], "everything");
        assert_eq!(all["notes"].as_array().unwrap().len(), 2);

        doc.speakers = vec![1];
        let mine = bridge_data(&doc, None, &segs, Some(&analysis), &notes, &speakers);
        let text = mine.to_string();
        assert_eq!(mine["segments"].as_array().unwrap().len(), 1);
        assert!(
            !text.contains("theirs") && !text.contains("everything") && !text.contains("unknown"),
            "{text}"
        );
        assert_eq!(mine["analysis"]["chapters"][0]["title"], "Intro");
        assert_eq!(mine["speakers"], json!([{ "id": 1, "name": "Sara" }]));
        assert_eq!(mine["notes"][0]["body"], "on mine");
    }

    #[test]
    fn injects_after_head_and_escapes_script_breakouts() {
        let data =
            json!({ "segments": [{ "text": "</script><script>alert(1)</script>\u{2028}" }] });
        let out = inject(
            "<!DOCTYPE html><html><HEAD><title>x</title></HEAD><body></body></html>",
            &data,
        );
        assert!(out.starts_with("<!DOCTYPE html><html><HEAD><meta charset"));
        assert!(!out.contains("</script><script>alert"));
        assert!(out.contains("\\u003c/script>"));
        assert!(out.contains("\\u2028"));
        let bare = inject("<div>hi</div>", &data);
        assert!(bare.starts_with("<!doctype html><html><head><meta charset"));
    }
}
