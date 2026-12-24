//! Prompts (4.5): templates that tell the connecting agent how to use the tools. They send
//! nothing anywhere themselves.

use rmcp::model::{
    GetPromptRequestParams, GetPromptResult, Prompt, PromptArgument, PromptMessage, Role,
};
use rmcp::ErrorData;

struct Spec {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    /// (name, description, required)
    args: &'static [(&'static str, &'static str, bool)],
}

const PROMPTS: &[Spec] = &[
    Spec {
        name: "summarize_recording",
        title: "Summarize a recording",
        description: "Summary, key points and chapters of a recording, with citations.",
        args: &[(
            "recordingId",
            "The recording's id (from list_recordings).",
            true,
        )],
    },
    Spec {
        name: "meeting_minutes",
        title: "Meeting minutes",
        description: "Participants, decisions, open questions and action items of a recording.",
        args: &[(
            "recordingId",
            "The recording's id (from list_recordings).",
            true,
        )],
    },
    Spec {
        name: "find_action_items",
        title: "Find action items",
        description: "Tasks with owner and due date from one recording or the library, \
                      compared with the task list.",
        args: &[(
            "recordingId",
            "The recording's id; leave out for the whole library.",
            false,
        )],
    },
    Spec {
        name: "ask_library",
        title: "Ask the library",
        description: "Answer a question from the user's recordings, with citations.",
        args: &[("question", "What to find out.", true)],
    },
    Spec {
        name: "transcribe_file",
        title: "Transcribe a file",
        description: "Import an audio or video file, wait for its transcript and show the \
                      start of it.",
        args: &[("path", "Absolute path of the file.", true)],
    },
];

pub(super) fn list() -> Vec<Prompt> {
    PROMPTS
        .iter()
        .map(|p| {
            let args = p
                .args
                .iter()
                .map(|(n, d, r)| {
                    PromptArgument::new(*n)
                        .with_description(*d)
                        .with_required(*r)
                })
                .collect();
            Prompt::new(p.name, Some(p.description), Some(args)).with_title(p.title)
        })
        .collect()
}

const CITE: &str = "Cite every moment you rely on as [segmentId] (mm:ss), as the transcript \
lines show them.";

fn text(name: &str, arg: impl Fn(&str) -> Option<String>) -> Result<String, ErrorData> {
    let need = |k: &str| {
        arg(k).filter(|v| !v.trim().is_empty()).ok_or_else(|| {
            ErrorData::invalid_params(format!("{name} needs the argument {k}"), None)
        })
    };
    Ok(match name {
        "summarize_recording" => {
            let id = need("recordingId")?;
            format!(
                "Summarize the recording {id} in What Was That About.\n\n\
                 1. Call get_recording with recordingId \"{id}\" for its title and length.\n\
                 2. Read the whole transcript with get_transcript, page by page: pass each \
                 nextSegment back as fromSegment until there is none.\n\
                 3. Write a short summary, the key points, and chapters with their start \
                 times.\n\n{CITE}"
            )
        }
        "meeting_minutes" => {
            let id = need("recordingId")?;
            format!(
                "Write minutes of the meeting recorded in {id} in What Was That About.\n\n\
                 1. Call list_speakers with recordingId \"{id}\" for the participants.\n\
                 2. Read the transcript with get_transcript, page by page (pass nextSegment \
                 back as fromSegment).\n\
                 3. Write: participants, decisions, open questions, and action items with \
                 owner and due date where they were said.\n\
                 4. Offer to save the action items with create_task (recordingId \"{id}\", \
                 segmentId where each was said), if the user wants that.\n\n{CITE}"
            )
        }
        "find_action_items" => {
            let scope = match arg("recordingId").filter(|v| !v.trim().is_empty()) {
                Some(id) => format!(
                    "the recording {id}: read it with get_transcript page by page (and \
                     get_analysis for the action items the app already found)"
                ),
                None => "the library: use list_recordings, search and get_analysis to find \
                         recordings with things to do"
                    .to_string(),
            };
            format!(
                "Find the action items in {scope}.\n\n\
                 For each: what to do, who should do it, the due date (YYYY-MM-DD when it can \
                 be worked out) and where it was said.\n\
                 Then call list_tasks and compare: list which items are already tasks and \
                 which are missing. Add the missing ones with create_task only after the user \
                 agrees.\n\n{CITE}"
            )
        }
        "ask_library" => {
            let q = need("question")?;
            format!(
                "Answer this question from the user's recordings in What Was That About:\n\n\
                 {q}\n\n\
                 1. Call search with words from the question (try a few phrasings).\n\
                 2. For the best hits, read around them with get_transcript (fromSegment a \
                 few segments before the hit, toSegment a few after).\n\
                 3. Answer from what was said, and say so when the recordings don't \
                 answer it.\n\n{CITE}"
            )
        }
        "transcribe_file" => {
            let path = need("path")?;
            format!(
                "Transcribe the file {path} with What Was That About.\n\n\
                 1. Call get_status: check that a speech model is installed (if not, show \
                 list_speech_models and ask which one to install with install_speech_model).\n\
                 2. Call import_recordings with paths [\"{path}\"].\n\
                 3. Call wait_for_job with kind \"import\" and the new recording's id until \
                 its state is done, then with kind \"transcription\" until done (call again \
                 while it is queued or running).\n\
                 4. Show the first lines with get_transcript (maxChars 2000)."
            )
        }
        _ => {
            return Err(ErrorData::invalid_params(
                format!("unknown prompt {name}"),
                None,
            ))
        }
    })
}

pub(super) fn get(req: &GetPromptRequestParams) -> Result<GetPromptResult, ErrorData> {
    let spec = PROMPTS
        .iter()
        .find(|p| p.name == req.name)
        .ok_or_else(|| ErrorData::invalid_params(format!("unknown prompt {}", req.name), None))?;
    let arg = |k: &str| {
        req.arguments
            .as_ref()
            .and_then(|a| a.get(k))
            .and_then(|v| match v {
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Null => None,
                other => Some(other.to_string()),
            })
    };
    let body = text(spec.name, arg)?;
    Ok(
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, body)])
            .with_description(spec.description),
    )
}
