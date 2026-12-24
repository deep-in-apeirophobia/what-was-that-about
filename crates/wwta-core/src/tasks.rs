//! Action items found in a recording by the AI analysis, and the cleaning that turns the
//! model's answer (or the user's edits) into valid tasks: known categories and priorities,
//! real dates, segment ids that exist.

use chrono::NaiveDate;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::types::Segment;

/// Kinds of task, in the order the UI lists them. "task" is the catch-all.
pub const CATEGORIES: &[&str] = &[
    "assignment",
    "reading",
    "project",
    "exam",
    "follow-up",
    "task",
];

/// Priorities, most urgent first.
pub const PRIORITIES: &[&str] = &["high", "medium", "low"];

/// Most action items kept from one analysis.
const MAX_ITEMS: usize = 40;
const MAX_TEXT: usize = 300;
const MAX_DETAILS: usize = 600;
const MAX_SHORT: usize = 80;

/// Something to do that the analysis found in a recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ActionItem {
    /// The task as a short imperative.
    pub text: String,
    /// Useful context (pages, exercise numbers, where to hand it in).
    #[serde(default)]
    pub details: String,
    /// One of [`CATEGORIES`].
    #[serde(default = "default_category")]
    pub category: String,
    /// One of [`PRIORITIES`].
    #[serde(default = "default_priority")]
    pub priority: String,
    /// Who should do it, as named in the recording.
    #[serde(default)]
    pub owner: Option<String>,
    /// Deadline as `YYYY-MM-DD`, when it could be worked out.
    #[serde(default)]
    pub due: Option<String>,
    /// The deadline as it was said ("before next session").
    #[serde(default)]
    pub due_text: Option<String>,
    /// Segments where it is mentioned.
    #[serde(default)]
    pub segments: Vec<u32>,
    /// Start of the first of those segments, in seconds.
    #[serde(default)]
    pub start: Option<f64>,
}

fn default_category() -> String {
    "task".into()
}

fn default_priority() -> String {
    "medium".into()
}

impl From<&str> for ActionItem {
    fn from(text: &str) -> Self {
        Self {
            text: text.trim().to_string(),
            details: String::new(),
            category: default_category(),
            priority: default_priority(),
            owner: None,
            due: None,
            due_text: None,
            segments: vec![],
            start: None,
        }
    }
}

impl ActionItem {
    /// One line for prompts and plain-text exports: `Read chapter 3 (Reza; due 2026-12-12, "by Friday")`.
    pub fn line(&self) -> String {
        let mut extra = Vec::new();
        if let Some(o) = &self.owner {
            extra.push(o.clone());
        }
        match (&self.due, &self.due_text) {
            (Some(d), Some(t)) => extra.push(format!("due {d}, \"{t}\"")),
            (Some(d), None) => extra.push(format!("due {d}")),
            (None, Some(t)) => extra.push(format!("due \"{t}\"")),
            (None, None) => {}
        }
        if extra.is_empty() {
            self.text.clone()
        } else {
            format!("{} ({})", self.text, extra.join("; "))
        }
    }
}

/// Analyses saved before action items had fields stored them as plain strings.
pub fn deserialize_items<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ActionItem>, D::Error> {
    let raw = Vec::<Value>::deserialize(d)?;
    Ok(raw
        .into_iter()
        .filter_map(|v| match v {
            Value::String(s) if !s.trim().is_empty() => Some(ActionItem::from(s.as_str())),
            Value::Object(_) => serde_json::from_value(v).ok(),
            _ => None,
        })
        .collect())
}

fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        let mut out: String = s.chars().take(max - 1).collect();
        out.push('…');
        out
    }
}

/// Key two tasks with the same wording share (case and spacing ignored). The UI computes
/// the same key to tell which action items are already in the task list.
pub fn item_key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// A known category for whatever the model or the user wrote; "task" when unknown.
pub fn category(s: &str) -> String {
    let s = s.trim().to_lowercase().replace(['_', ' '], "-");
    let c = match s.as_str() {
        "assignment" | "homework" | "exercise" | "exercises" | "problem-set" | "assignments" => {
            "assignment"
        }
        "reading" | "read" | "reading-list" | "watch" | "listen" | "readings" => "reading",
        "project" | "projects" => "project",
        "exam" | "test" | "quiz" | "exam-prep" | "study" | "presentation" => "exam",
        "follow-up" | "followup" | "follow" | "contact" | "decision" => "follow-up",
        _ => "task",
    };
    c.to_string()
}

pub fn priority(s: &str) -> String {
    match s.trim().to_lowercase().as_str() {
        "high" | "urgent" | "important" | "1" => "high",
        "low" | "optional" | "3" => "low",
        _ => "medium",
    }
    .to_string()
}

/// A `YYYY-MM-DD` date from a date or an ISO date-time; None when it isn't a real date.
pub fn due_date(s: &str) -> Option<String> {
    let s = s.trim();
    let d = s.get(..10).unwrap_or(s);
    NaiveDate::parse_from_str(d, "%Y-%m-%d")
        .ok()
        .filter(|d| (2000..=2100).contains(&chrono::Datelike::year(d)))
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// A short optional text (owner, how the deadline was said); None for blanks and the
/// placeholders models write instead of null.
pub fn short_text(s: Option<&str>) -> Option<String> {
    let s = clip(s?, MAX_SHORT);
    let lower = s.to_lowercase();
    if s.is_empty() || matches!(lower.as_str(), "null" | "none" | "n/a" | "unknown" | "-") {
        None
    } else {
        Some(s)
    }
}

/// The local day of an RFC 3339 timestamp, as "Friday, 2026-12-04".
pub fn reference_day(rfc3339: &str) -> Option<String> {
    let t = chrono::DateTime::parse_from_rfc3339(rfc3339).ok()?;
    Some(
        t.with_timezone(&chrono::Local)
            .format("%A, %Y-%m-%d")
            .to_string(),
    )
}

fn str_field<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v.get(*k).and_then(Value::as_str))
}

/// The action items of a model's analysis answer (`"actionItems"`), cleaned and ranked:
/// high priority first, the model's order kept within a priority. Plain strings are
/// accepted too.
pub fn parse_items(v: &Value, segs: &[Segment]) -> Vec<ActionItem> {
    let n = segs.len() as u32;
    let Some(list) = v.as_array() else {
        return vec![];
    };
    let mut seen = std::collections::HashSet::new();
    let mut items: Vec<ActionItem> = list
        .iter()
        .filter_map(|x| {
            let mut item = match x {
                Value::String(s) => ActionItem::from(s.as_str()),
                Value::Object(_) => {
                    let text = str_field(x, &["text", "title", "task"])?;
                    let segments = x
                        .get("segments")
                        .and_then(Value::as_array)
                        .map(|a| {
                            let mut s: Vec<u32> = a
                                .iter()
                                .filter_map(crate::llm::as_u32)
                                .filter(|&i| i < n)
                                .collect();
                            s.sort_unstable();
                            s.dedup();
                            s
                        })
                        .unwrap_or_default();
                    ActionItem {
                        text: text.to_string(),
                        details: clip(
                            str_field(x, &["details", "detail"]).unwrap_or(""),
                            MAX_DETAILS,
                        ),
                        category: category(str_field(x, &["category"]).unwrap_or("")),
                        priority: priority(str_field(x, &["priority"]).unwrap_or("")),
                        owner: short_text(str_field(x, &["owner", "who"])),
                        due: str_field(x, &["due", "deadline"]).and_then(due_date),
                        due_text: short_text(str_field(x, &["dueText", "due_text"])),
                        segments,
                        start: None,
                    }
                }
                _ => return None,
            };
            item.text = clip(&item.text, MAX_TEXT);
            if item.text.is_empty() || !seen.insert(item_key(&item.text)) {
                return None;
            }
            item.start = item
                .segments
                .first()
                .and_then(|&id| segs.iter().find(|s| s.id == id))
                .map(|s| s.start);
            Some(item)
        })
        .take(MAX_ITEMS)
        .collect();
    let rank = |p: &str| PRIORITIES.iter().position(|x| *x == p).unwrap_or(1);
    items.sort_by_key(|i| rank(&i.priority));
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn segs(n: u32) -> Vec<Segment> {
        (0..n)
            .map(|i| Segment {
                id: i,
                start: i as f64 * 10.0,
                end: i as f64 * 10.0 + 9.0,
                text: format!("s{i}"),
                words: vec![],
                original_text: None,
                speaker: None,
            })
            .collect()
    }

    #[test]
    fn parses_ranks_and_cleans_items() {
        let v = json!([
            { "text": "Skim the slides", "category": "Reading", "priority": "low", "segments": [3] },
            { "text": "Solve exercises 1-5 of chapter 2", "details": "  hand in   on paper ",
              "category": "homework", "priority": "HIGH", "owner": "everyone",
              "due": "2026-12-12", "dueText": "by next Friday", "segments": ["4", 2, 99, 2] },
            { "text": "solve  exercises 1-5 of Chapter 2" },
            { "text": "Email the TA", "category": "something", "priority": "?", "owner": "null",
              "due": "2026-02-30", "dueText": "" },
            "Prepare questions for the guest",
            { "details": "no text" },
            42
        ]);
        let items = parse_items(&v, &segs(10));
        let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Solve exercises 1-5 of chapter 2",
                "Email the TA",
                "Prepare questions for the guest",
                "Skim the slides"
            ]
        );
        let hw = &items[0];
        assert_eq!(hw.category, "assignment");
        assert_eq!(hw.priority, "high");
        assert_eq!(hw.details, "hand in on paper");
        assert_eq!(hw.owner.as_deref(), Some("everyone"));
        assert_eq!(hw.due.as_deref(), Some("2026-12-12"));
        assert_eq!(hw.due_text.as_deref(), Some("by next Friday"));
        assert_eq!(hw.segments, [2, 4]);
        assert_eq!(hw.start, Some(20.0));
        let email = &items[1];
        assert_eq!(
            (email.category.as_str(), email.priority.as_str()),
            ("task", "medium")
        );
        assert_eq!(
            (
                email.owner.clone(),
                email.due.clone(),
                email.due_text.clone()
            ),
            (None, None, None)
        );
        assert_eq!(items[3].category, "reading");
        assert_eq!(items[3].start, Some(30.0));
    }

    #[test]
    fn reads_analyses_saved_with_plain_string_items() {
        #[derive(Deserialize)]
        struct A {
            #[serde(deserialize_with = "deserialize_items")]
            items: Vec<ActionItem>,
        }
        let a: A = serde_json::from_value(json!({ "items": [
            "Read chapter 3", "", { "text": "Call Sara", "category": "follow-up", "due": "2026-12-01" }
        ] }))
        .unwrap();
        assert_eq!(a.items.len(), 2);
        assert_eq!(a.items[0], ActionItem::from("Read chapter 3"));
        assert_eq!(a.items[1].category, "follow-up");
        assert_eq!(a.items[1].priority, "medium");
        assert_eq!(a.items[1].line(), "Call Sara (due 2026-12-01)");
    }

    #[test]
    fn dates_and_keys() {
        assert_eq!(
            due_date("2026-12-05T10:00:00Z").as_deref(),
            Some("2026-12-05")
        );
        assert_eq!(due_date("12/05/2026"), None);
        assert_eq!(due_date("1403-09-15"), None);
        assert_eq!(item_key("  Read   Chapter 3 "), "read chapter 3");
        assert_eq!(category("Follow up"), "follow-up");
        assert_eq!(category("exam_prep"), "exam");
        assert!(reference_day("2026-12-04T12:00:00Z")
            .unwrap()
            .contains(", 2026-12-0"));
        assert_eq!(reference_day("yesterday"), None);
    }
}
