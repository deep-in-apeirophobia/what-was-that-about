//! AI features: analysis, transcript fixes, embeddings, and the tool-using agent behind Ask
//! threads (with image and voice attachments and history compaction) and interactive docs.
//! Chat-model requests go to OpenRouter or to a local coding agent (`llm::Backend`, chosen by
//! `Settings::ai_provider`); embeddings always go to OpenRouter.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, Result};
use futures_util::{StreamExt, TryStreamExt};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use wwta_core::agent::draft::Draft;
use wwta_core::agent::tools::{DocOutput, DocStats, Scope, SpeakerFilter, ToolBox};
use wwta_core::agent::{self, add_usage, Context, Host, RecordingFacts, RunRequest, Stats};
use wwta_core::context::{self, MsgCost};
use wwta_core::db::thread_title;
use wwta_core::llm::{
    self, rewrite_citations, speaker_names, CitationRewriter, Msg, Part, SpeakerNames, ToolCall,
    TranscriptText,
};
use wwta_core::search;
use wwta_core::types::{
    now_iso, Analysis, AskResult, ChatAttachment, ChatMessage, ChatThread, Doc, FixProgress,
    FixSummary, LlmModelInfo, LlmStreamEvent, Recording, SearchHit, Segment, Settings,
    SpeakerScope,
};

use crate::events;
use crate::state::AppState;
use crate::telemetry;

/// Reply budget for chat answers.
const ANSWER_TOKENS: usize = 4_000;
/// Reply budget for the analysis JSON.
const ANALYSIS_TOKENS: usize = 16_000;
/// Output budget of a speaker-naming request (a short JSON list).
const NAMING_TOKENS: usize = 2_000;
/// Reply budget for generated docs.
const DOC_TOKENS: usize = 32_000;
/// Tool rounds for reading a long recording and building its doc a part at a time.
const DOC_ROUNDS: u32 = 60;
/// Most verbatim chat history sent with a question; older turns are summarized.
const HISTORY_MAX_TOKENS: usize = 24_000;
/// Share (percent) of the prompt budget the verbatim history may take.
const HISTORY_SHARE: usize = 30;
/// Messages always sent verbatim (the last question and answer).
const KEEP_LAST_MESSAGES: usize = 2;
/// Voice clips longer than this are transcribed locally even for models that take audio.
const MAX_NATIVE_AUDIO_SECS: f64 = 300.0;
/// Images of earlier turns re-sent to vision models; older ones go as descriptions.
const MAX_HISTORY_IMAGES: usize = 6;
/// Voice clips of earlier turns re-sent to audio models.
const MAX_HISTORY_AUDIO: usize = 2;
const MAX_ATTACHMENTS: usize = 8;
/// Parallel requests while condensing a long transcript.
const CONDENSE_CONCURRENCY: usize = 4;

/// Record one AI request for analytics (kind, model, provider, latency, tokens, cost — never
/// prompts or answers) and report unexpected failures to Sentry. `model` is an OpenRouter id
/// or a local agent's label ([`model_label`]).
fn track_ai<T>(
    app: &AppHandle,
    kind: &str,
    model: &str,
    started: std::time::Instant,
    result: &Result<T>,
    usage: Option<llm::Usage>,
    extra: serde_json::Value,
) {
    let mut props = serde_json::json!({
        "kind": kind,
        "model": model,
        "provider": provider_of(model),
        "success": result.is_ok(),
        "latency_ms": started.elapsed().as_millis() as u64,
    });
    if let Some(u) = usage {
        props["prompt_tokens"] = u.prompt_tokens.into();
        props["completion_tokens"] = u.completion_tokens.into();
        if let Some(c) = u.cost {
            props["cost_usd"] = c.into();
        }
    }
    if let Err(e) = result {
        let msg = format!("{e:#}");
        log::warn!("AI request ({kind}, {model}) failed: {msg}");
        let ek = telemetry::error_kind(&msg);
        props["error_kind"] = ek.into();
        // the user's setup or connection, not a bug
        if !matches!(
            ek,
            "cancelled"
                | "auth"
                | "credits"
                | "rate_limited"
                | "network"
                | "agent_missing"
                | "agent_auth"
                | "agent_crashed"
                | "agent_timeout"
        ) {
            telemetry::report_error("ai_request", &msg, &[("ai_kind", kind), ("model", model)]);
        }
    }
    if let (serde_json::Value::Object(p), serde_json::Value::Object(x)) = (&mut props, extra) {
        p.extend(x);
    }
    app.state::<AppState>()
        .analytics
        .capture("ai request", props);
}

/// "agent" for a local agent's label, else "openrouter".
fn provider_of(model: &str) -> &'static str {
    if model.starts_with("agent:") {
        "agent"
    } else {
        "openrouter"
    }
}

/// The chat model as stored with results and sent in telemetry, from the settings:
/// the OpenRouter model id, or `agent:<preset>` / `agent:<preset>/<model>` like
/// `llm::Backend::model_label` (preset ids only, so never a program name or path).
pub fn model_label(s: &Settings) -> String {
    if provider_id(s) != "agent" {
        return s.llm_model.clone();
    }
    let preset = preset_id(&s.agent.preset);
    match s.agent.model.trim() {
        m if m.is_empty() || matches!(preset, "custom" | "none" | "other") => {
            format!("agent:{preset}")
        }
        m => format!("agent:{preset}/{}", wwta_core::acp::safe_model_id(m)),
    }
}

/// `Settings::ai_provider` for telemetry: "agent" or "openrouter".
pub fn provider_id(s: &Settings) -> &'static str {
    if s.ai_provider == "agent" {
        "agent"
    } else {
        "openrouter"
    }
}

/// An agent preset id for telemetry: a known id, "none" or "other" (never free text).
pub fn preset_id(preset: &str) -> &'static str {
    match preset {
        "claude" => "claude",
        "codex" => "codex",
        "gemini" => "gemini",
        "antigravity" => "antigravity",
        "custom" => "custom",
        "" => "none",
        _ => "other",
    }
}

fn settings_label(app: &AppHandle) -> String {
    model_label(&app.state::<AppState>().settings())
}

struct LlmJob {
    app: AppHandle,
    id: String,
    cancel: Arc<AtomicBool>,
}

impl LlmJob {
    fn start(app: &AppHandle, id: &str) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        app.state::<AppState>()
            .llm_jobs
            .lock()
            .unwrap()
            .insert(id.to_string(), cancel.clone());
        Self {
            app: app.clone(),
            id: id.to_string(),
            cancel,
        }
    }

    /// Like `start`, but `None` when a job with this id is already running.
    fn try_start(app: &AppHandle, id: &str) -> Option<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let state = app.state::<AppState>();
            let mut jobs = state.llm_jobs.lock().unwrap();
            if jobs.contains_key(id) {
                return None;
            }
            jobs.insert(id.to_string(), cancel.clone());
        }
        Some(Self {
            app: app.clone(),
            id: id.to_string(),
            cancel,
        })
    }

    fn send(&self, ev: LlmStreamEvent) {
        let _ = self.app.emit(events::LLM_STREAM, ev);
    }

    fn event(&self) -> LlmStreamEvent {
        LlmStreamEvent {
            request_id: self.id.clone(),
            delta: None,
            done: false,
            error: None,
            status: None,
            reset: false,
        }
    }

    fn delta(&self, text: String) {
        self.send(LlmStreamEvent {
            delta: Some(text),
            ..self.event()
        });
    }

    /// Tell the UI what the request is busy with before the answer streams (preparing
    /// attachments, summarizing, or what the agent is looking up).
    fn status(&self, status: String) {
        self.send(LlmStreamEvent {
            status: Some(status),
            ..self.event()
        });
    }

    /// Clear the text streamed so far: it was the model's preface to tool calls.
    fn reset(&self) {
        self.send(LlmStreamEvent {
            reset: true,
            ..self.event()
        });
    }

    fn finish<T>(&self, r: &Result<T>) {
        self.send(LlmStreamEvent {
            done: true,
            error: r.as_ref().err().map(|e| format!("{e:#}")),
            ..self.event()
        });
    }
}

/// Resolves once the user stops the job.
async fn stopped(job: &LlmJob) {
    while !job.cancel.load(Ordering::Relaxed) {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// Run a job's work, giving up as soon as the user stops it (whatever it's waiting on).
async fn until_stopped<T>(
    job: &LlmJob,
    work: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        r = work => r,
        _ = stopped(job) => Err(anyhow!("cancelled")),
    }
}

impl Drop for LlmJob {
    fn drop(&mut self) {
        self.app
            .state::<AppState>()
            .llm_jobs
            .lock()
            .unwrap()
            .remove(&self.id);
    }
}

/// A completion that must be one JSON object. Retries without `response_format` for
/// providers that reject it (never a local agent: it has none), and asks the model once to
/// repair invalid JSON.
async fn complete_json(
    client: &llm::Backend,
    model: &str,
    messages: &[Msg],
    max_tokens: u32,
    usage: &mut Option<llm::Usage>,
) -> Result<serde_json::Value> {
    let (raw, u) = match client.complete(model, messages, true, max_tokens).await {
        Ok(r) => r,
        Err(e) if e.to_string().contains("response_format") => {
            client.complete(model, messages, false, max_tokens).await?
        }
        Err(e) => return Err(e),
    };
    add_usage(usage, u);
    match llm::extract_json(&raw) {
        Ok(v) => Ok(v),
        Err(first) => {
            log::warn!("model JSON invalid ({first:#}); asking the model to repair it");
            let mut repair = messages.to_vec();
            repair.push(Msg::assistant(raw));
            repair.push(Msg::user(
                "That was not valid JSON. Reply again with only the corrected JSON object.",
            ));
            let (fixed, u) = client.complete(model, &repair, false, max_tokens).await?;
            add_usage(usage, u);
            llm::extract_json(&fixed)
        }
    }
}

/// One user-visible AI request: the backend and chat model, the job to report progress to
/// (when the UI watches a stream) and the token usage of every call made along the way.
struct Ai<'a> {
    app: &'a AppHandle,
    backend: llm::Backend,
    /// The OpenRouter model id, or the agent's label (`agent:claude/…`), which the agent
    /// backend ignores in requests. Stored with results.
    model: String,
    job: Option<&'a LlmJob>,
    usage: Mutex<Option<llm::Usage>>,
}

impl<'a> Ai<'a> {
    fn new(app: &'a AppHandle, job: Option<&'a LlmJob>) -> Result<Self> {
        let state = app.state::<AppState>();
        let s = state.settings();
        let backend = match s.ai_provider.as_str() {
            "agent" => llm::Backend::Agent(state.agent_client()?),
            _ => llm::Backend::OpenRouter(
                llm::Client::new(&s.openrouter_api_key)?.with_effort(&s.llm_effort),
            ),
        };
        Ok(Self {
            app,
            model: backend.model_label(&s.llm_model),
            backend,
            job,
            usage: Mutex::new(None),
        })
    }

    fn usage(&self) -> Option<llm::Usage> {
        *self.usage.lock().unwrap()
    }

    fn add_usage(&self, u: Option<llm::Usage>) {
        add_usage(&mut self.usage.lock().unwrap(), u);
    }

    fn status(&self, s: impl Into<String>) {
        if let Some(j) = self.job {
            j.status(s.into());
        }
    }

    fn check_cancel(&self) -> Result<()> {
        if self.job.is_some_and(|j| j.cancel.load(Ordering::Relaxed)) {
            bail!("cancelled");
        }
        Ok(())
    }

    async fn complete_with(
        &self,
        model: &str,
        messages: &[Msg],
        max_tokens: u32,
    ) -> Result<String> {
        self.check_cancel()?;
        // a local agent uses its own model whatever `model` says
        let call = self.backend.complete(model, messages, false, max_tokens);
        let (text, u) = match self.job {
            // Stop must not wait for a slow request to come back
            Some(job) => until_stopped(job, call).await?,
            None => call.await?,
        };
        self.add_usage(u);
        Ok(text.trim().to_string())
    }

    async fn complete(&self, messages: &[Msg], max_tokens: u32) -> Result<String> {
        self.complete_with(&self.model, messages, max_tokens).await
    }
}

/// OpenRouter's model list, cached for the session; None when it can't be fetched.
async fn model_list(app: &AppHandle) -> Option<Vec<LlmModelInfo>> {
    let state = app.state::<AppState>();
    let mut cache = state.llm_models.lock().await;
    if cache.is_none() {
        match llm::list_models().await {
            Ok(m) => *cache = Some(m),
            Err(e) => {
                log::info!("model list unavailable: {e:#}");
                return None;
            }
        }
    }
    cache.clone()
}

/// What the chat model accepts and how much fits in its context.
struct Caps {
    context: Option<u64>,
    image: bool,
    audio: bool,
    /// The model that puts images into words (for history the chat model doesn't get as
    /// files): the latest Luna on OpenRouter, the agent itself when it sees images, None
    /// when there's no such model (an agent without images: they go as stand-ins).
    describer: Option<String>,
}

/// The chat model's [`Caps`]: OpenRouter's model list, or what the local agent reported
/// (which starts it; its errors, like a missing install, end the request here).
async fn caps(ai: &Ai<'_>) -> Result<Caps> {
    if let llm::Backend::Agent(agent) = &ai.backend {
        let info = agent.info().await?;
        return Ok(Caps {
            context: Some(info.context_size.unwrap_or(context::DEFAULT_CONTEXT_TOKENS)),
            image: info.image,
            audio: info.audio,
            describer: info.image.then(|| ai.model.clone()),
        });
    }
    let list = model_list(ai.app).await.unwrap_or_default();
    let info = list.iter().find(|m| m.id == ai.model);
    Ok(Caps {
        context: info.and_then(|m| m.context_length),
        image: info.is_some_and(|m| m.accepts("image")),
        audio: info.is_some_and(|m| m.accepts("audio")),
        describer: Some(llm::latest_luna(&list)),
    })
}

fn prompt_tokens(messages: &[Msg]) -> usize {
    messages.iter().map(Msg::tokens).sum()
}

// ------------------------------------------------------------------ long transcripts

/// A stretch of transcript (or of lower-level notes) condensed on its own.
struct Section {
    first: u32,
    last: u32,
    start: f64,
    end: f64,
    input: String,
    text: String,
}

fn render_sections(sections: &[Section]) -> String {
    sections
        .iter()
        .map(|s| {
            format!(
                "{}{}\n",
                llm::section_heading(s.first, s.last, s.start, s.end),
                s.text.trim()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Notes on the whole recording within `budget` tokens: each ~10-minute section condensed
/// by the model (cached per recording), and groups of section notes condensed again while
/// they're still too long.
async fn condensed_transcript(
    ai: &Ai<'_>,
    rid: &str,
    title: &str,
    segs: &[Segment],
    names: &SpeakerNames,
    budget: usize,
    max_section: usize,
) -> Result<String> {
    let lines: Vec<String> = segs
        .iter()
        .map(|s| llm::transcript_line(s, names))
        .collect();
    let toks: Vec<usize> = lines.iter().map(|l| context::estimate_tokens(l)).collect();
    let mut sections: Vec<Section> = context::sections(segs, &toks, max_section)
        .into_iter()
        .map(|r| Section {
            first: segs[r.start].id,
            last: segs[r.end - 1].id,
            start: segs[r.start].start,
            end: segs[r.end - 1].end,
            input: lines[r].concat(),
            text: String::new(),
        })
        .collect();
    let mut level = 0u32;
    loop {
        condense_level(ai, rid, title, level, &mut sections).await?;
        let notes = render_sections(&sections);
        if context::estimate_tokens(&notes) <= budget {
            return Ok(notes);
        }
        if sections.len() <= 1 || level >= 3 {
            return Ok(context::clip_middle(&notes, budget));
        }
        level += 1;
        // each group's notes form one condensing request, so they must fit like a section
        let sizes: Vec<usize> = sections
            .iter()
            .map(|s| context::estimate_tokens(&s.text) + 16)
            .collect();
        sections = context::group_by_tokens(&sizes, max_section, context::SECTIONS_PER_GROUP)
            .into_iter()
            .map(|r| &sections[r])
            .map(|g| Section {
                first: g[0].first,
                last: g[g.len() - 1].last,
                start: g[0].start,
                end: g[g.len() - 1].end,
                input: render_sections(g),
                text: String::new(),
            })
            .collect();
    }
}

/// Fill in each section's notes from the cache, condensing the missing ones in parallel.
async fn condense_level(
    ai: &Ai<'_>,
    rid: &str,
    title: &str,
    level: u32,
    sections: &mut [Section],
) -> Result<()> {
    let state = ai.app.state::<AppState>();
    let mut todo = Vec::new();
    let language = {
        let db = state.db.lock().unwrap();
        for (i, s) in sections.iter_mut().enumerate() {
            let fp = context::fingerprint(&s.input);
            match db.digest(rid, level, s.first, s.last, &fp)? {
                Some(t) => s.text = t,
                None => todo.push((i, fp, s.input.clone(), s.first, s.last)),
            }
        }
        db.recording(rid).ok().and_then(|r| r.language)
    };
    let language = llm::transcript_language(language.as_deref()).to_string();
    let language = language.as_str();
    if todo.is_empty() {
        return Ok(());
    }
    let total = todo.len();
    let done = AtomicUsize::new(0);
    let progress = |n: usize| {
        ai.status(format!(
            "Condensing the long transcript for the model ({n}/{total})…"
        ))
    };
    progress(0);
    let state = &state;
    let (done, progress) = (&done, &progress);
    let results: Vec<(usize, String)> = futures_util::stream::iter(todo)
        .map(|(i, fp, input, first, last)| async move {
            let text = ai
                .complete(
                    &llm::condense_messages(title, &input, level, language),
                    3_000,
                )
                .await?;
            if text.is_empty() {
                bail!("the model returned empty notes while condensing the transcript");
            }
            state
                .db
                .lock()
                .unwrap()
                .save_digest(rid, level, first, last, &fp, &text, &ai.model)?;
            progress(done.fetch_add(1, Ordering::Relaxed) + 1);
            Ok((i, text))
        })
        .buffer_unordered(CONDENSE_CONCURRENCY)
        .try_collect()
        .await?;
    for (i, text) in results {
        sections[i].text = text;
    }
    Ok(())
}

/// The transcript within `budget` tokens: every line when it fits, otherwise condensed notes
/// on the whole recording.
async fn fit_transcript(
    ai: &Ai<'_>,
    caps: &Caps,
    rid: &str,
    title: &str,
    segs: &[Segment],
    names: &SpeakerNames,
    budget: usize,
) -> Result<TranscriptText> {
    let full = TranscriptText::full(segs, names);
    if context::estimate_tokens(&full.text) <= budget {
        return Ok(full);
    }
    let max_section =
        (context::input_budget(caps.context, 3_000) / 2).clamp(2_000, context::MAX_SECTION_TOKENS);
    let notes = condensed_transcript(ai, rid, title, segs, names, budget, max_section).await?;
    Ok(TranscriptText {
        text: notes,
        condensed: true,
    })
}

// ------------------------------------------------------------------ attachments

fn speech_model_installed(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    wwta_core::models::catalog()
        .iter()
        .any(|m| wwta_core::models::model_file(&state.paths.models, m.id).is_some())
}

async fn read_attachment(a: &ChatAttachment) -> Result<Vec<u8>> {
    tokio::fs::read(&a.path)
        .await
        .map_err(|e| anyhow!("the attached file “{}” is missing ({e})", a.name))
}

/// Fill in a voice clip's transcript using the local speech model.
async fn transcribe_attachment(ai: &Ai<'_>, a: &mut ChatAttachment) -> Result<()> {
    ai.status("Transcribing the voice message…");
    let app = ai.app.clone();
    let path = a.path.clone();
    let cancel = ai.job.map(|j| j.cancel.clone()).unwrap_or_default();
    let (text, model) = tokio::task::spawn_blocking(move || {
        let samples = wwta_core::audio::read_wav_16k(Path::new(&path))?;
        crate::worker::transcribe_clip(&app, &samples, &cancel)
    })
    .await??;
    ai.app
        .state::<AppState>()
        .db
        .lock()
        .unwrap()
        .set_attachment_text(&a.id, &text, model)?;
    a.text = Some(text);
    a.text_model = Some(model.into());
    Ok(())
}

/// Fill in an image's description using the latest Luna model (or the local agent, when
/// it sees images). Without a model that can, the image stays without one: a local agent
/// that can't see images never causes an OpenRouter request.
async fn describe_attachment(
    ai: &Ai<'_>,
    caps: &Caps,
    a: &mut ChatAttachment,
    question: &str,
) -> Result<()> {
    let Some(by) = caps.describer.as_deref() else {
        return Ok(());
    };
    if ai.backend.is_agent() {
        ai.status("Describing the image…");
    } else {
        ai.status(format!("Describing the image with {by}…"));
    }
    let bytes = read_attachment(a).await?;
    let messages = llm::describe_image_messages(Part::image(&a.mime, &bytes), question);
    let text = ai.complete_with(by, &messages, 1_500).await?;
    if text.is_empty() {
        bail!("{by} returned an empty image description");
    }
    ai.app
        .state::<AppState>()
        .db
        .lock()
        .unwrap()
        .set_attachment_text(&a.id, &text, by)?;
    a.text = Some(text);
    a.text_model = Some(by.to_string());
    Ok(())
}

/// An image that a model without image support knows nothing about but its name.
fn image_not_described(a: &ChatAttachment) -> bool {
    a.kind == "image" && a.text.as_deref().unwrap_or("").trim().is_empty()
}

/// What a model gets instead of a file it can't take (or that was left out).
fn stand_in(a: &ChatAttachment) -> String {
    let text = a.text.as_deref().unwrap_or("").trim();
    let by = a.text_model.as_deref().unwrap_or("another model");
    match (a.kind.as_str(), text.is_empty()) {
        ("image", false) => format!(
            "[Attached image \"{}\". You can't see images, so here is a description by {by}:]\n{text}",
            a.name
        ),
        ("image", true) => format!("[Attached image \"{}\" (not available to you)]", a.name),
        (_, false) => format!("[Voice message from the user, transcribed:]\n{text}"),
        _ => "[Voice message from the user (not available as text)]".into(),
    }
}

/// Should the current message's attachment go to the model as a file?
fn send_file_now(caps: &Caps, a: &ChatAttachment, speech_installed: bool) -> bool {
    match a.kind.as_str() {
        "image" => caps.image,
        _ => {
            caps.audio
                && (a.duration_sec.unwrap_or(0.0) <= MAX_NATIVE_AUDIO_SECS || !speech_installed)
        }
    }
}

/// For earlier messages: which attachments are re-sent as files (the most recent few the
/// model accepts), per message and attachment.
fn history_file_plan(caps: &Caps, msgs: &[ChatMessage], speech_installed: bool) -> Vec<Vec<bool>> {
    let (mut images, mut audio) = (0usize, 0usize);
    let mut plan: Vec<Vec<bool>> = msgs
        .iter()
        .rev()
        .map(|m| {
            m.attachments
                .iter()
                .rev()
                .map(|a| {
                    if a.kind == "image" {
                        let ok = caps.image && images < MAX_HISTORY_IMAGES;
                        images += ok as usize;
                        ok
                    } else {
                        // same rule as for the current message: long clips go as text
                        // when a speech model can transcribe them
                        let short = a.duration_sec.unwrap_or(0.0) <= MAX_NATIVE_AUDIO_SECS;
                        let ok =
                            caps.audio && (short || !speech_installed) && audio < MAX_HISTORY_AUDIO;
                        audio += ok as usize;
                        ok
                    }
                })
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        })
        .collect();
    plan.reverse();
    plan
}

/// Estimated prompt tokens of an earlier message under a file plan.
fn message_cost(m: &ChatMessage, files: &[bool]) -> usize {
    let mut t = context::estimate_tokens(&m.content) + 4;
    for (a, &file) in m.attachments.iter().zip(files) {
        t += match (file, a.kind.as_str()) {
            (true, "image") => llm::IMAGE_TOKENS,
            (true, _) => (a.duration_sec.unwrap_or(60.0) * 32.0) as usize,
            (false, _) => a
                .text
                .as_deref()
                .map(context::estimate_tokens)
                .unwrap_or(300),
        };
    }
    t
}

/// Prompt parts for one attachment: the file itself when `as_file`, otherwise its text
/// stand-in, created on first use (voice: local speech model; image: `caps.describer`, if
/// any).
async fn attachment_parts(
    ai: &Ai<'_>,
    caps: &Caps,
    a: &mut ChatAttachment,
    as_file: bool,
    question: &str,
) -> Result<Vec<Part>> {
    let image = a.kind == "image";
    if as_file {
        let bytes = read_attachment(a).await?;
        return Ok(if image {
            vec![
                Part::text(format!("[Attached image \"{}\"]", a.name)),
                Part::image(&a.mime, &bytes),
            ]
        } else {
            vec![
                Part::text("[Voice message from the user]"),
                Part::wav(&bytes),
            ]
        });
    }
    if a.text.is_none() {
        if image {
            describe_attachment(ai, caps, a, question).await?;
        } else {
            transcribe_attachment(ai, a).await?;
        }
    }
    Ok(vec![Part::text(stand_in(a))])
}

// ------------------------------------------------------------------ chat compaction

/// Earlier messages as plain text for the summarizer.
fn conversation_text(msgs: &[ChatMessage]) -> String {
    let mut out = String::new();
    for m in msgs {
        let who = if m.role == "user" {
            "User"
        } else {
            "Assistant"
        };
        let mut body = m.content.trim().to_string();
        for a in &m.attachments {
            body.push('\n');
            body.push_str(&stand_in(a));
        }
        out.push_str(&format!(
            "{who}: {}\n\n",
            context::clip_middle(&body, 3_000)
        ));
    }
    out
}

/// Fold a thread's oldest messages into its summary when the verbatim history would go over
/// `budget` tokens. Returns the summary and how many leading messages it replaces.
async fn compact_history(
    ai: &Ai<'_>,
    caps: &Caps,
    thread: &ChatThread,
    msgs: &mut [ChatMessage],
    budget: usize,
    about: &str,
) -> Result<(Option<String>, usize, bool)> {
    let start = (thread.compacted_count as usize).min(msgs.len());
    let hist = &mut msgs[start..];
    let plan = history_file_plan(caps, hist, speech_model_installed(ai.app));
    let costs: Vec<MsgCost> = hist
        .iter()
        .zip(&plan)
        .map(|(m, files)| MsgCost {
            is_user: m.role == "user",
            tokens: message_cost(m, files),
        })
        .collect();
    let fold = context::messages_to_fold(&costs, budget, KEEP_LAST_MESSAGES);
    if fold == 0 {
        return Ok((thread.summary.clone(), start, false));
    }
    // files the model saw directly have no text yet; the summary needs it to keep them
    let mut missing = false;
    for m in hist[..fold].iter_mut() {
        let asked = m.content.clone();
        for a in m.attachments.iter_mut().filter(|a| a.text.is_none()) {
            if let Err(e) = attachment_parts(ai, caps, a, false, &asked).await {
                ai.check_cancel()?;
                log::warn!("couldn't put an attachment into words for the summary: {e:#}");
                missing = true;
            }
        }
    }
    // Folding now would lose that file for good; wait for a later turn while the history
    // still fits comfortably (but not forever, if the describing model stays unavailable).
    let total: usize = costs.iter().map(|c| c.tokens).sum();
    if missing && total <= budget * 2 {
        return Ok((thread.summary.clone(), start, false));
    }
    ai.status("Summarizing earlier messages to fit the model's context…");
    let previous = thread.summary.as_deref();
    let room = context::input_budget(caps.context, 1_500)
        .saturating_sub(previous.map_or(0, context::estimate_tokens) + 1_000)
        .max(2_000);
    let convo = context::clip_middle(&conversation_text(&hist[..fold]), room);
    let summary = ai
        .complete(&llm::summary_messages(previous, &convo, about), 1_500)
        .await?;
    if summary.is_empty() {
        bail!("the model returned an empty summary of the conversation");
    }
    let count = start + fold;
    ai.app
        .state::<AppState>()
        .db
        .lock()
        .unwrap()
        .set_thread_summary(&thread.id, &summary, count as u32)?;
    Ok((Some(summary), count, true))
}

pub async fn analyze(app: &AppHandle, id: &str) -> Result<Analysis> {
    let started = std::time::Instant::now();
    let model = settings_label(app);
    let (r, usage) = match Ai::new(app, None) {
        Ok(ai) => {
            let r = analyze_inner(&ai, id).await;
            (r, ai.usage())
        }
        Err(e) => (Err(e), None),
    };
    let extra = match &r {
        Ok(a) => serde_json::json!({
            "chapters": a.chapters.len(),
            "tags": a.tags.len(),
            "action_items": a.action_items.len(),
            "action_items_due": a.action_items.iter().filter(|i| i.due.is_some()).count(),
        }),
        Err(_) => serde_json::json!({}),
    };
    track_ai(app, "analyze", &model, started, &r, usage, extra);
    r
}

async fn analyze_inner(ai: &Ai<'_>, id: &str) -> Result<Analysis> {
    let app = ai.app;
    let state = app.state::<AppState>();
    let settings = state.settings();
    let (rec, segs, names, nameable) = {
        let db = state.db.lock().unwrap();
        let speakers = db.speakers(id)?;
        (
            db.recording(id)?,
            db.segments(id)?,
            speaker_names(&speakers),
            nameable_speakers(&db, id, &speakers)?,
        )
    };
    if segs.is_empty() {
        bail!("transcribe the recording before analyzing it");
    }
    let labels: Vec<String> = nameable.iter().map(|(_, l)| l.clone()).collect();
    let caps = caps(ai).await?;
    let empty = TranscriptText {
        text: String::new(),
        condensed: true,
    };
    let day = wwta_core::tasks::reference_day(&rec.created_at);
    let overhead = prompt_tokens(&llm::analysis_messages(
        &rec.title,
        &segs,
        &empty,
        &settings.ai_language,
        llm::transcript_language(rec.language.as_deref()),
        &labels,
        day.as_deref(),
    ));
    let room = context::input_budget(caps.context, ANALYSIS_TOKENS)
        .saturating_sub(overhead)
        .max(2_000);
    let transcript = fit_transcript(ai, &caps, id, &rec.title, &segs, &names, room).await?;
    let messages = llm::analysis_messages(
        &rec.title,
        &segs,
        &transcript,
        &settings.ai_language,
        llm::transcript_language(rec.language.as_deref()),
        &labels,
        day.as_deref(),
    );
    let model = ai.model.clone();
    let mut usage = None;
    let value = complete_json(
        &ai.backend,
        &model,
        &messages,
        ANALYSIS_TOKENS as u32,
        &mut usage,
    )
    .await;
    ai.add_usage(usage);
    let value = value?;
    let analysis = llm::parse_analysis(&value, &segs, &model, &settings.ai_language);
    {
        let mut db = state.db.lock().unwrap();
        db.save_analysis(id, &analysis)?;
        // use the AI title unless the user renamed the recording
        if let Some(t) = &analysis.title {
            db.set_suggested_title(id, t)?;
        }
        if !nameable.is_empty() {
            if let Some(found) = llm::parse_speaker_names(&value, &nameable) {
                db.set_ai_speaker_names(id, &found)?;
            }
        }
        // the task list only takes them when the user asked for that
        if settings.auto_add_tasks && !analysis.action_items.is_empty() {
            let added = db.add_action_items(id, &analysis.action_items)?;
            if !added.is_empty() {
                let _ = app.emit(events::TASKS_CHANGED, ());
                crate::commands::track_tasks_added(&state, &added, "auto");
            }
        }
        events::recording_updated(app, &db, id);
    }
    Ok(analysis)
}

/// Speakers the AI may name, with the labels its transcript shows: unnamed ones and ones
/// it named before. Speakers without segments aren't in the transcript.
fn nameable_speakers(
    db: &wwta_core::db::Db,
    id: &str,
    speakers: &[wwta_core::types::Speaker],
) -> Result<Vec<(u32, String)>> {
    let open = db.unnamed_speakers(id)?;
    Ok(speakers
        .iter()
        .filter(|s| s.segment_count > 0 && open.contains(&s.id))
        .map(|s| (s.id, s.label()))
        .collect())
}

/// Name a recording's speakers from what is said in it, without a full analysis. Returns
/// how many got a name.
pub async fn name_speakers(app: &AppHandle, id: &str) -> Result<usize> {
    let started = std::time::Instant::now();
    let model = settings_label(app);
    let (r, usage) = match Ai::new(app, None) {
        Ok(ai) => {
            let r = name_speakers_inner(&ai, id).await;
            (r, ai.usage())
        }
        Err(e) => (Err(e), None),
    };
    let extra = match &r {
        Ok(n) => serde_json::json!({ "named": n }),
        Err(_) => serde_json::json!({}),
    };
    track_ai(app, "name_speakers", &model, started, &r, usage, extra);
    r
}

async fn name_speakers_inner(ai: &Ai<'_>, id: &str) -> Result<usize> {
    let app = ai.app;
    let state = app.state::<AppState>();
    let settings = state.settings();
    let (rec, segs, names, nameable) = {
        let db = state.db.lock().unwrap();
        let speakers = db.speakers(id)?;
        (
            db.recording(id)?,
            db.segments(id)?,
            speaker_names(&speakers),
            nameable_speakers(&db, id, &speakers)?,
        )
    };
    if names.is_empty() {
        bail!("detect speakers before naming them");
    }
    if nameable.is_empty() {
        return Ok(0);
    }
    let labels: Vec<String> = nameable.iter().map(|(_, l)| l.clone()).collect();
    let caps = caps(ai).await?;
    let empty = TranscriptText {
        text: String::new(),
        condensed: true,
    };
    let overhead = prompt_tokens(&llm::speaker_naming_messages(
        &rec.title,
        &empty,
        &settings.ai_language,
        llm::transcript_language(rec.language.as_deref()),
        &labels,
    ));
    let room = context::input_budget(caps.context, NAMING_TOKENS)
        .saturating_sub(overhead)
        .max(2_000);
    let transcript = fit_transcript(ai, &caps, id, &rec.title, &segs, &names, room).await?;
    let messages = llm::speaker_naming_messages(
        &rec.title,
        &transcript,
        &settings.ai_language,
        llm::transcript_language(rec.language.as_deref()),
        &labels,
    );
    let mut usage = None;
    let value = complete_json(
        &ai.backend,
        &ai.model,
        &messages,
        NAMING_TOKENS as u32,
        &mut usage,
    )
    .await;
    ai.add_usage(usage);
    let found = llm::parse_speaker_names(&value?, &nameable)
        .ok_or_else(|| anyhow!("the AI model didn't answer with speaker names"))?;
    let mut db = state.db.lock().unwrap();
    db.set_ai_speaker_names(id, &found)?;
    events::recording_updated(app, &db, id);
    Ok(found.len())
}

/// Fix requests in flight at once.
const FIX_CONCURRENCY: usize = 4;

/// `llm_jobs` key of a recording's transcript fix; `cancel_llm` with it stops the fix.
pub fn fix_job_id(recording_id: &str) -> String {
    format!("fix:{recording_id}")
}

/// Correct recognition errors in the transcript, batch by batch. Each batch is saved and
/// sent to the UI as it finishes, so a failed or cancelled run keeps what was done.
pub async fn fix_transcript(app: &AppHandle, id: &str) -> Result<FixSummary> {
    let job = LlmJob::try_start(app, &fix_job_id(id))
        .ok_or_else(|| anyhow!("this transcript is already being fixed"))?;
    let started = std::time::Instant::now();
    let model = settings_label(app);
    let (r, usage) = match Ai::new(app, None) {
        Ok(ai) => {
            let r = fix_transcript_inner(&ai, id, &job).await;
            (r, ai.usage())
        }
        Err(e) => (Err(e), None),
    };
    let extra = match &r {
        Ok(s) => {
            serde_json::json!({ "changed": s.changed, "batches": s.batches, "failed": s.failed })
        }
        Err(_) => serde_json::json!({}),
    };
    track_ai(app, "fix_transcript", &model, started, &r, usage, extra);
    r
}

async fn fix_transcript_inner(ai: &Ai<'_>, id: &str, job: &LlmJob) -> Result<FixSummary> {
    let app = ai.app;
    let state = app.state::<AppState>();
    let (rec, segs, analysis) = {
        let db = state.db.lock().unwrap();
        (db.recording(id)?, db.segments(id)?, db.analysis(id)?)
    };
    if segs.is_empty() {
        bail!("transcribe the recording before fixing it");
    }
    let summary = analysis.as_ref().map(|a| a.summary.as_str());
    let mut pending = llm::fix_batches(&segs).into_iter().map(|range| {
        let messages = llm::fix_messages(
            &rec.title,
            summary,
            &segs,
            range.clone(),
            llm::transcript_language(rec.language.as_deref()),
        );
        (range, messages)
    });
    let batches = pending.len() as u32;
    let mut running = tokio::task::JoinSet::new();
    let mut spawn_next = |running: &mut tokio::task::JoinSet<_>| {
        if let Some((range, messages)) = pending.next() {
            let (client, model) = (ai.backend.clone(), ai.model.clone());
            running.spawn(async move {
                let mut usage = None;
                let r = complete_json(&client, &model, &messages, llm::FIX_MAX_TOKENS, &mut usage)
                    .await;
                (range, r, usage)
            });
        }
    };
    for _ in 0..FIX_CONCURRENCY {
        spawn_next(&mut running);
    }
    let (mut done, mut changed, mut failed) = (0u32, 0u32, 0u32);
    let mut first_error: Option<String> = None;
    loop {
        // Dropping `running` on cancel aborts the requests still in flight.
        let joined = tokio::select! {
            j = running.join_next() => j,
            _ = stopped(job) => bail!("cancelled"),
        };
        let Some(joined) = joined else { break };
        spawn_next(&mut running);
        let (range, r, u) = joined?;
        ai.add_usage(u);
        done += 1;
        let fixed = match r {
            Ok(v) => {
                let fixes = llm::parse_fixes(&v, &segs[range]);
                state.db.lock().unwrap().apply_fixes(id, &fixes)?
            }
            Err(e) => {
                log::warn!("transcript fix batch failed: {e:#}");
                failed += 1;
                first_error.get_or_insert_with(|| format!("{e:#}"));
                vec![]
            }
        };
        changed += fixed.len() as u32;
        let _ = app.emit(
            events::TRANSCRIPT_FIX,
            FixProgress {
                recording_id: id.to_string(),
                done,
                total: batches,
                changed: fixed,
            },
        );
    }
    if failed == batches {
        bail!(first_error.unwrap_or_default());
    }
    Ok(FixSummary {
        changed,
        batches,
        failed,
        error: first_error,
    })
}

pub async fn index_embeddings(app: &AppHandle, id: &str) -> Result<()> {
    let started = std::time::Instant::now();
    let model = app.state::<AppState>().settings().embedding_model;
    let mut inputs = 0usize;
    let r = index_embeddings_inner(app, id, &mut inputs).await;
    track_ai(
        app,
        "embed",
        &model,
        started,
        &r,
        None,
        serde_json::json!({ "inputs": inputs }),
    );
    r
}

async fn index_embeddings_inner(app: &AppHandle, id: &str, inputs: &mut usize) -> Result<()> {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let client = llm::Client::new(&settings.openrouter_api_key)?;
    let segs = state.db.lock().unwrap().segments(id)?;
    if segs.is_empty() {
        bail!("transcribe the recording first");
    }
    let chunks = search::chunk_segments(&segs, 450);
    let texts: Vec<String> = chunks.iter().map(|c| c.2.clone()).collect();
    *inputs = texts.len();
    let vectors = client.embed(&settings.embedding_model, &texts).await?;
    let rows: Vec<wwta_core::db::EmbeddingRow> = chunks
        .iter()
        .zip(vectors)
        .enumerate()
        .map(|(i, (c, v))| wwta_core::db::EmbeddingRow {
            recording_id: id.to_string(),
            chunk: i as u32,
            start_seg: c.0,
            end_seg: c.1,
            vector: v,
        })
        .collect();
    let mut db = state.db.lock().unwrap();
    // An edit, AI fix or new transcript while the request ran would leave stale vectors.
    if db.segments(id)? != segs {
        bail!("the transcript changed while indexing; enable semantic search again");
    }
    db.replace_embeddings(id, &settings.embedding_model, &rows)?;
    Ok(())
}

/// Semantic hits for a free-text query; empty (not an error) when offline or not indexed.
pub async fn semantic_search(
    app: &AppHandle,
    query: &str,
    recording_id: Option<&str>,
    limit: usize,
) -> Vec<SearchHit> {
    let state = app.state::<AppState>();
    let settings = state.settings();
    if settings.openrouter_api_key.trim().is_empty() {
        return vec![];
    }
    let rows = match state
        .db
        .lock()
        .unwrap()
        .embeddings(&settings.embedding_model, recording_id)
    {
        Ok(r) if !r.is_empty() => r,
        _ => return vec![],
    };
    let Ok(client) = llm::Client::new(&settings.openrouter_api_key) else {
        return vec![];
    };
    let started = std::time::Instant::now();
    let embedded = client
        .embed(&settings.embedding_model, &[query.to_string()])
        .await;
    track_ai(
        app,
        "semantic_search",
        &settings.embedding_model,
        started,
        &embedded,
        None,
        serde_json::json!({}),
    );
    let q = match embedded {
        Ok(mut v) if !v.is_empty() => v.remove(0),
        Ok(_) => return vec![],
        Err(e) => {
            log::info!("semantic search unavailable: {e:#}");
            return vec![];
        }
    };
    let db = state.db.lock().unwrap();
    search::semantic_hits(&db, &rows, &q, None, limit, 0.45).unwrap_or_default()
}

/// Runs the agent's tools against the library and streams its text to the UI.
struct ToolHost<'a> {
    app: &'a AppHandle,
    job: &'a LlmJob,
    tools: ToolBox,
    /// Limits semantic search to one recording.
    recording_id: Option<String>,
    /// Library chat: turns `[R3#14]` aliases into `[rec:<uuid>#14]` while streaming.
    rewriter: Option<CitationRewriter>,
}

impl<'a> ToolHost<'a> {
    fn new(
        app: &'a AppHandle,
        job: &'a LlmJob,
        recording_id: Option<&str>,
        docs: bool,
        speakers: Option<SpeakerFilter>,
    ) -> Self {
        let scope = match recording_id {
            Some(id) => Scope::Recording(id.to_string()),
            None => Scope::Library,
        };
        let mut tools = ToolBox::new(scope, docs);
        if let Some(f) = speakers {
            tools = tools.with_speakers(f);
        }
        Self {
            app,
            job,
            tools,
            recording_id: recording_id.map(String::from),
            rewriter: recording_id.is_none().then(CitationRewriter::default),
        }
    }
}

impl Host for ToolHost<'_> {
    fn finished(&self) -> bool {
        self.tools.finished()
    }

    fn follow_up(&mut self, answer: &str) -> Option<String> {
        self.tools.follow_up(answer)
    }

    fn on_cut(&mut self, call_id: &str, kept: &str) -> Option<String> {
        self.tools.on_cut(call_id, kept)
    }

    fn tools(&self) -> Vec<Value> {
        self.tools.definitions()
    }

    async fn run_tool(&mut self, call: &ToolCall) -> String {
        let state = self.app.state::<AppState>();
        let label = self.tools.label(&state.db.lock().unwrap(), call);
        self.job.status(format!("{label}…"));
        let semantic = match ToolBox::search_query(call) {
            Some(q) => semantic_search(self.app, &q, self.recording_id.as_deref(), 12).await,
            None => vec![],
        };
        let db = state.db.lock().unwrap();
        self.tools.run(&db, call, semantic)
    }

    fn on_text(&mut self, delta: &str) {
        let out = match self.rewriter.as_mut() {
            Some(r) => r.push(delta, self.tools.recording_ids()),
            None => delta.to_string(),
        };
        if !out.is_empty() {
            self.job.delta(out);
        }
    }

    fn on_reset(&mut self) {
        if let Some(r) = self.rewriter.as_mut() {
            r.reset();
        }
        self.job.reset();
    }
}

/// "A", "A and B", "A, B and C".
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The tools' speaker filter for a scope (None = everyone).
fn speaker_filter(
    db: &wwta_core::db::Db,
    recording_id: Option<&str>,
    scope: &SpeakerScope,
) -> Result<Option<SpeakerFilter>> {
    let mut allowed: std::collections::HashMap<String, std::collections::HashSet<u32>> =
        Default::default();
    let names: Vec<String> = match recording_id {
        Some(rid) if !scope.speakers.is_empty() => {
            let picked: Vec<_> = db
                .speakers(rid)?
                .into_iter()
                .filter(|s| scope.speakers.contains(&s.id))
                .collect();
            if picked.is_empty() {
                bail!("the chosen speakers are no longer in this recording; choose again");
            }
            allowed.insert(rid.to_string(), picked.iter().map(|s| s.id).collect());
            picked.iter().map(|s| s.label()).collect()
        }
        None if !scope.profiles.is_empty() => {
            let names: Vec<String> = db
                .profiles()?
                .into_iter()
                .filter(|p| scope.profiles.contains(&p.id))
                .map(|p| p.name)
                .collect();
            if names.is_empty() {
                bail!("the chosen voices were deleted; choose again");
            }
            for (rid, sp) in db.profile_speakers(&scope.profiles)? {
                allowed.entry(rid).or_default().insert(sp);
            }
            if allowed.is_empty() {
                bail!(
                    "{} isn't recognized in any recording yet",
                    join_names(&names)
                );
            }
            names
        }
        _ => return Ok(None),
    };
    Ok(Some(SpeakerFilter {
        allowed,
        label: join_names(&names),
    }))
}

fn facts(rec: &Recording, notes: usize) -> RecordingFacts<'_> {
    RecordingFacts {
        title: &rec.title,
        duration_sec: rec.duration_sec,
        segment_count: rec.segment_count,
        has_analysis: rec.has_analysis,
        notes,
    }
}

/// The agent's token budget: what the model's context leaves after the reply, at most
/// [`agent::CONTEXT_BUDGET`].
fn agent_budget(caps: &Caps, answer_tokens: usize) -> usize {
    context::input_budget(caps.context, answer_tokens)
        .clamp(agent::MIN_BUDGET, agent::CONTEXT_BUDGET)
}

fn stats_props(stats: Stats) -> serde_json::Value {
    serde_json::json!({
        "requests": stats.requests,
        "tool_calls": stats.tool_calls,
        "compactions": stats.compactions,
        "nudges": stats.nudges,
        "pruned": stats.pruned,
        "rejected_permissions": stats.rejected_permissions,
    })
}

/// What a doc run used, without any prompt, instruction, or HTML content.
#[derive(Default)]
struct DocRunStats {
    agent: Stats,
    draft: DocStats,
    source: Option<&'static str>,
    /// A built-in template's name, never free text.
    skill: Option<String>,
}

fn doc_props(stats: DocRunStats) -> Value {
    let mut props = stats_props(stats.agent);
    let draft = stats.draft;
    props["draft_writes"] = draft.writes.into();
    props["draft_edits"] = draft.edits.into();
    props["failed_edits"] = draft.failed_edits.into();
    props["draft_reads"] = draft.reads.into();
    props["finish_attempts"] = draft.finish_attempts.into();
    props["finished"] = draft.finished.into();
    props["transcript_read_pct"] = draft.transcript_read_pct.into();
    if let Some(source) = stats.source {
        props["source"] = source.into();
    }
    if let Some(skill) = stats.skill {
        props["skill"] = skill.into();
    }
    props
}

/// What a question used, for usage statistics (counts and flags only).
#[derive(Default)]
struct AskStats {
    images: usize,
    voice: usize,
    compacted: bool,
    agent: Stats,
}

pub async fn ask(
    app: &AppHandle,
    recording_id: Option<String>,
    thread_id: Option<String>,
    question: String,
    attachment_ids: Vec<String>,
    request_id: String,
    speaker_scope: SpeakerScope,
) -> Result<AskResult> {
    let job = LlmJob::start(app, &request_id);
    let started = std::time::Instant::now();
    let model = settings_label(app);
    let kind = if recording_id.is_some() {
        "ask"
    } else {
        "ask_library"
    };
    let new_thread = thread_id.is_none();
    let mut stats = AskStats::default();
    let (r, usage) = match Ai::new(app, Some(&job)) {
        Ok(ai) => {
            let work = ask_inner(
                &ai,
                &job,
                recording_id,
                thread_id,
                question,
                attachment_ids,
                &speaker_scope,
                &mut stats,
            );
            let r = until_stopped(&job, work).await;
            (r, ai.usage())
        }
        Err(e) => (Err(e), None),
    };
    job.finish(&r);
    let mut props = stats_props(stats.agent);
    props["images"] = stats.images.into();
    props["voice_messages"] = stats.voice.into();
    props["history_compacted"] = stats.compacted.into();
    props["new_thread"] = new_thread.into();
    props["speaker_scope"] = (!speaker_scope.is_empty()).into();
    track_ai(app, kind, &model, started, &r, usage, props);
    r
}

#[allow(clippy::too_many_arguments)]
async fn ask_inner(
    ai: &Ai<'_>,
    job: &LlmJob,
    recording_id: Option<String>,
    thread_id: Option<String>,
    question: String,
    attachment_ids: Vec<String>,
    speaker_scope: &SpeakerScope,
    stats: &mut AskStats,
) -> Result<AskResult> {
    let app = ai.app;
    let state = app.state::<AppState>();
    let settings = state.settings();
    let asked_at = now_iso();
    let question = question.trim().to_string();
    let rid = recording_id.as_deref();
    if attachment_ids.len() > MAX_ATTACHMENTS {
        bail!("attach at most {MAX_ATTACHMENTS} files to one message");
    }
    let (thread, mut prior, mut attachments) = {
        let db = state.db.lock().unwrap();
        let thread = match thread_id.as_deref() {
            Some(id) => {
                let t = db.thread(id)?;
                if t.recording_id.as_deref() != rid {
                    bail!("this conversation belongs to another recording");
                }
                Some(t)
            }
            None => None,
        };
        let prior = match &thread {
            Some(t) => db.thread_messages(&t.id)?,
            None => vec![],
        };
        let atts = attachment_ids
            .iter()
            .map(|id| db.pending_attachment(id))
            .collect::<Result<Vec<_>>>()?;
        (thread, prior, atts)
    };
    if question.is_empty() && attachments.is_empty() {
        bail!("empty question");
    }
    stats.images = attachments.iter().filter(|a| a.kind == "image").count();
    stats.voice = attachments.len() - stats.images;
    let (system, about, filter) = {
        let db = state.db.lock().unwrap();
        let filter = speaker_filter(&db, rid, speaker_scope)?;
        let (system, about) = match rid {
            Some(id) => {
                let rec = db.recording(id)?;
                if rec.segment_count == 0 {
                    bail!("transcribe the recording before asking about it");
                }
                let notes = db.notes(id)?.len();
                (
                    agent::recording_chat_system(&facts(&rec, notes), &settings.ai_language),
                    format!("the recording \"{}\"", rec.title),
                )
            }
            None => {
                let n = db.list_recordings()?.len();
                if n == 0 {
                    bail!("your library is empty; import and transcribe some recordings first");
                }
                (
                    agent::library_chat_system(n, &settings.ai_language),
                    "the user's library of transcribed recordings".into(),
                )
            }
        };
        let system = match &filter {
            Some(f) => system + &agent::speaker_scope_note(&f.label),
            None => system,
        };
        (system, about, filter)
    };
    let caps = caps(ai).await?;
    let speech = speech_model_installed(app);

    // the new message: files the model takes, text stand-ins for the rest
    let mut parts = Vec::new();
    if !question.is_empty() {
        parts.push(Part::text(question.clone()));
    }
    for a in attachments.iter_mut() {
        let as_file = send_file_now(&caps, a, speech);
        parts.extend(attachment_parts(ai, &caps, a, as_file, &question).await?);
    }
    // a local agent that can't take images got only a line saying one was attached (no other
    // model describes it on this path): say so under the answer. A description saved by an
    // earlier try with another model does reach the agent, so it needs no note.
    let context_note = (ai.backend.is_agent()
        && !caps.image
        && attachments.iter().any(image_not_described))
    .then(|| "The agent can't see images, so it only knew that an image was attached.".to_string());

    // earlier messages, the oldest folded into the thread summary when they'd crowd out
    // what the agent reads with its tools
    let budget = agent_budget(&caps, ANSWER_TOKENS);
    let history_budget = (budget * HISTORY_SHARE / 100).min(HISTORY_MAX_TOKENS);
    let (summary, kept_from) = match &thread {
        Some(t) => {
            let (summary, from, compacted) =
                compact_history(ai, &caps, t, &mut prior, history_budget, &about).await?;
            stats.compacted = compacted;
            (summary, from)
        }
        None => (None, 0),
    };
    let mut host = ToolHost::new(app, job, rid, false, filter);
    // stored answers cite `[rec:<uuid>#14]`; show the model the aliases its tools use
    let summary = summary.map(|s| host.tools.aliasify(&s));
    let kept = &mut prior[kept_from..];
    let plan = history_file_plan(&caps, kept, speech);
    let mut history = Vec::with_capacity(kept.len());
    for (m, files) in kept.iter_mut().zip(plan) {
        let content = host.tools.aliasify(&m.content);
        if m.role != "user" {
            history.push(Msg::assistant(content));
            continue;
        }
        let mut p = Vec::new();
        if !content.trim().is_empty() {
            p.push(Part::text(content));
        }
        let asked = m.content.clone();
        for (a, as_file) in m.attachments.iter_mut().zip(files) {
            match attachment_parts(ai, &caps, a, as_file, &asked).await {
                Ok(x) => p.extend(x),
                Err(e) => {
                    ai.check_cancel()?;
                    log::warn!("earlier attachment left out: {e:#}");
                    p.push(Part::text(stand_in(a)));
                }
            }
        }
        if p.is_empty() {
            p.push(Part::text("(empty message)"));
        }
        history.push(Msg::user_parts(p));
    }

    let mut ctx = Context::new(system, summary, history, Msg::user_parts(parts));
    ctx.budget = budget;
    ai.check_cancel()?;
    let req = RunRequest {
        model: &ai.model,
        max_tokens: ANSWER_TOKENS as u32,
        max_rounds: None,
        cancel: &job.cancel,
        ctx,
    };
    let run = agent::run_with(&ai.backend, req, &mut host).await;
    ai.add_usage(run.usage);
    stats.agent = run.stats;
    let result = run.answer;
    // the agent folded more of the history: remember it so later questions don't redo it
    // (OpenRouter only; a local agent keeps its own context)
    if let (Some(t), Some(summary)) = (&thread, &run.summary) {
        if run.folded > 0 {
            let summary = rewrite_citations(summary, host.tools.recording_ids());
            let count = (kept_from + run.folded) as u32;
            state
                .db
                .lock()
                .unwrap()
                .set_thread_summary(&t.id, &summary, count)?;
            stats.compacted = true;
        }
    }
    let answer = result?;
    if answer.trim().is_empty() {
        bail!("the model didn't answer");
    }
    let answer = match host.rewriter.as_mut() {
        Some(r) => {
            let tail = r.finish(host.tools.recording_ids());
            if !tail.is_empty() {
                job.delta(tail);
            }
            rewrite_citations(&answer, host.tools.recording_ids())
        }
        None => answer,
    };

    let db = state.db.lock().unwrap();
    // a thread deleted while the answer streamed: keep the answer in a new one
    let thread = match thread.filter(|t| db.thread(&t.id).is_ok()) {
        Some(t) => t,
        None => {
            let spoken = attachments
                .iter()
                .find(|a| a.kind == "audio")
                .and_then(|a| a.text.clone());
            let source = if question.is_empty() {
                spoken.unwrap_or_default()
            } else {
                question.clone()
            };
            db.create_thread(rid, &thread_title(&source, &attachments))?
        }
    };
    let asked = ChatMessage {
        id: uuid::Uuid::new_v4().to_string(),
        recording_id: recording_id.clone(),
        thread_id: thread.id.clone(),
        role: "user".into(),
        content: question,
        created_at: asked_at,
        model: None,
        attachments,
        context_note: None,
    };
    db.add_chat(&asked)?;
    let answered = ChatMessage {
        id: uuid::Uuid::new_v4().to_string(),
        recording_id,
        thread_id: thread.id.clone(),
        role: "assistant".into(),
        content: answer,
        created_at: now_iso(),
        model: Some(ai.model.clone()),
        attachments: vec![],
        context_note,
    };
    db.add_chat(&answered)?;
    Ok(AskResult {
        thread: db.thread(&thread.id)?,
        question: asked,
        answer: answered,
    })
}

/// Let the doc agent work on one recording and return the HTML it wrote.
async fn write_doc(
    ai: &Ai<'_>,
    job: &LlmJob,
    recording_id: &str,
    request: String,
    speakers: &[u32],
    draft: Option<&str>,
    stats: &mut DocRunStats,
) -> Result<DocOutput> {
    let state = ai.app.state::<AppState>();
    let settings = state.settings();
    let (system, filter) = {
        let db = state.db.lock().unwrap();
        let rec = db.recording(recording_id)?;
        if rec.segment_count == 0 {
            bail!("transcribe the recording before generating docs");
        }
        let notes = db.notes(recording_id)?.len();
        let scope = SpeakerScope {
            speakers: speakers.to_vec(),
            profiles: vec![],
        };
        let filter = speaker_filter(&db, Some(recording_id), &scope)?;
        let system = agent::doc_system(&facts(&rec, notes), &settings.ai_language);
        match &filter {
            Some(f) => (system + &agent::speaker_scope_note(&f.label), filter),
            None => (system, filter),
        }
    };
    let caps = caps(ai).await?;
    let mut ctx = Context::new(system, None, vec![], Msg::user(request));
    ctx.budget = agent_budget(&caps, DOC_TOKENS);
    ctx.keep_rounds = Some(agent::DOC_KEEP_ROUNDS);
    let mut host = ToolHost::new(ai.app, job, Some(recording_id), true, filter);
    host.tools.fit_window(ctx.budget);
    if let Some(html) = draft {
        host.tools.set_draft(html);
    }
    let req = RunRequest {
        model: &ai.model,
        max_tokens: DOC_TOKENS as u32,
        max_rounds: Some(DOC_ROUNDS),
        cancel: &job.cancel,
        ctx,
    };
    let run = agent::run_with(&ai.backend, req, &mut host).await;
    ai.add_usage(run.usage);
    stats.agent = run.stats;
    stats.draft = host.tools.doc_stats();
    let answer = run.answer?;
    host.tools.doc_result(&answer)
}

pub async fn generate_doc(
    app: &AppHandle,
    id: String,
    prompt: String,
    skill: Option<String>,
    request_id: String,
    speakers: Vec<u32>,
) -> Result<Doc> {
    let job = LlmJob::start(app, &request_id);
    let started = std::time::Instant::now();
    let model = settings_label(app);
    let mut stats = DocRunStats {
        // only the built-in template names, never free text
        skill: skill
            .as_deref()
            .and_then(agent::skills::get)
            .map(|s| s.name.clone()),
        ..Default::default()
    };
    let (r, usage) = match Ai::new(app, Some(&job)) {
        Ok(ai) => {
            let work = generate_doc_inner(
                &ai,
                &job,
                &id,
                &prompt,
                skill.as_deref(),
                &speakers,
                &mut stats,
            );
            let r = until_stopped(&job, work).await;
            (r, ai.usage())
        }
        Err(e) => (Err(e), None),
    };
    job.finish(&r);
    track_ai(
        app,
        "generate_doc",
        &model,
        started,
        &r,
        usage,
        doc_props(stats),
    );
    r
}

async fn generate_doc_inner(
    ai: &Ai<'_>,
    job: &LlmJob,
    id: &str,
    prompt: &str,
    skill: Option<&str>,
    speakers: &[u32],
    stats: &mut DocRunStats,
) -> Result<Doc> {
    let request = agent::doc_request(prompt, skill);
    let DocOutput { html, source } = write_doc(ai, job, id, request, speakers, None, stats).await?;
    let now = now_iso();
    let doc = Doc {
        id: uuid::Uuid::new_v4().to_string(),
        recording_id: id.to_string(),
        title: llm::html_title(&html).unwrap_or_else(|| prompt.chars().take(60).collect()),
        prompt: prompt.to_string(),
        html,
        model: ai.model.clone(),
        created_at: now.clone(),
        updated_at: now,
        speakers: speakers.to_vec(),
    };
    ai.app
        .state::<AppState>()
        .db
        .lock()
        .unwrap()
        .save_doc(&doc)?;
    stats.source = Some(source);
    Ok(doc)
}

pub async fn revise_doc(
    app: &AppHandle,
    doc_id: String,
    instruction: String,
    request_id: String,
) -> Result<Doc> {
    let job = LlmJob::start(app, &request_id);
    let started = std::time::Instant::now();
    let model = settings_label(app);
    let mut stats = DocRunStats::default();
    let (r, usage) = match Ai::new(app, Some(&job)) {
        Ok(ai) => {
            let work = revise_doc_inner(&ai, &job, &doc_id, &instruction, &mut stats);
            let r = until_stopped(&job, work).await;
            (r, ai.usage())
        }
        Err(e) => (Err(e), None),
    };
    job.finish(&r);
    track_ai(
        app,
        "revise_doc",
        &model,
        started,
        &r,
        usage,
        doc_props(stats),
    );
    r
}

async fn revise_doc_inner(
    ai: &Ai<'_>,
    job: &LlmJob,
    doc_id: &str,
    instruction: &str,
    stats: &mut DocRunStats,
) -> Result<Doc> {
    let doc = ai
        .app
        .state::<AppState>()
        .db
        .lock()
        .unwrap()
        .doc(doc_id)
        .map_err(|_| anyhow!("doc not found"))?;
    let summary = Draft::load(&doc.html).summary();
    let request = agent::doc_revision(&doc.prompt, &summary, instruction);
    let DocOutput { html, source } = write_doc(
        ai,
        job,
        &doc.recording_id,
        request,
        &doc.speakers,
        Some(&doc.html),
        stats,
    )
    .await?;
    let updated = Doc {
        title: llm::html_title(&html).unwrap_or(doc.title.clone()),
        html,
        model: ai.model.clone(),
        updated_at: now_iso(),
        ..doc
    };
    ai.app
        .state::<AppState>()
        .db
        .lock()
        .unwrap()
        .save_doc(&updated)?;
    stats.source = Some(source);
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wwta_core::types::AgentSettings;

    fn agent_settings(preset: &str, model: &str) -> Settings {
        let mut s = Settings {
            ai_provider: "agent".into(),
            ..Default::default()
        };
        s.agent.preset = preset.into();
        s.agent.model = model.into();
        s
    }

    #[test]
    fn labels_name_presets_and_models_only() {
        let s = Settings {
            llm_model: "openai/gpt-x".into(),
            ..Default::default()
        };
        assert_eq!(model_label(&s), "openai/gpt-x");
        assert_eq!(provider_of(&model_label(&s)), "openrouter");
        assert_eq!(model_label(&agent_settings("claude", "")), "agent:claude");
        assert_eq!(
            model_label(&agent_settings("codex", " gpt-5 ")),
            "agent:codex/gpt-5"
        );
        let mut custom = agent_settings("custom", "m");
        custom.agent.command = "/home/someone/bin/agent".into();
        assert_eq!(model_label(&custom), "agent:custom");
        assert_eq!(model_label(&agent_settings("", "")), "agent:none");
        assert_eq!(model_label(&agent_settings("my agent", "m")), "agent:other");
        // a model id the agent offered that looks like a path never goes into telemetry
        assert_eq!(
            model_label(&agent_settings("claude", r"C:\Users\a\m.gguf")),
            "agent:claude/other"
        );
        assert_eq!(provider_of("agent:claude"), "agent");
        // the label matches what the backend reports for the same agent
        let a = agent_settings("custom", "");
        let cfg = wwta_core::acp::AgentConfig::from_settings(
            &AgentSettings {
                command: "x".into(),
                ..a.agent.clone()
            },
            "",
            "/w".into(),
            ("/app".into(), vec![]),
        )
        .unwrap();
        let backend = llm::Backend::Agent(wwta_core::acp::AgentClient::new(cfg));
        assert!(backend.is_agent());
        assert_eq!(backend.model_label("ignored"), model_label(&a));
    }

    fn attachment(kind: &str, text: Option<&str>) -> ChatAttachment {
        ChatAttachment {
            id: "a".into(),
            kind: kind.into(),
            name: "photo.png".into(),
            mime: "image/png".into(),
            size_bytes: 0,
            duration_sec: Some(10.0),
            path: String::new(),
            text: text.map(String::from),
            text_model: None,
        }
    }

    #[test]
    fn agents_without_images_get_stand_ins() {
        let caps = Caps {
            context: Some(128_000),
            image: false,
            audio: true,
            describer: None,
        };
        let image = attachment("image", None);
        assert!(!send_file_now(&caps, &image, true));
        assert_eq!(
            stand_in(&image),
            "[Attached image \"photo.png\" (not available to you)]"
        );
        // the note under the answer: only when the agent got no description either
        assert!(image_not_described(&image));
        assert!(image_not_described(&attachment("image", Some(" "))));
        assert!(!image_not_described(&attachment("image", Some("A cat"))));
        assert!(!image_not_described(&attachment("audio", None)));
        // an agent that takes audio gets short clips as files
        assert!(send_file_now(&caps, &attachment("audio", None), true));
    }
}
