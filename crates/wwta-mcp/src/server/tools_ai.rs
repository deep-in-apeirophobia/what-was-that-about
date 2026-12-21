//! AI tools (4.3): listed while "Agents may use the AI features" is on; need the app. They
//! run the app's own AI features with the app's provider, report progress every few seconds
//! and stop the provider call when the client cancels.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::service::RequestContext;
use rmcp::{tool, tool_router, RoleServer};
use wwta_core::types::{Analysis, FixSummary};

use super::inputs::{RecordingIdIn, ReviseDocIn};
use super::out::{out, DocCreated, Indexed, Json};
use super::progress::run_ai;
use super::WwtaServer;
use crate::backend::Backend;
use crate::error::McpFail;
use crate::types::{AskIn, AskOut, DocIn, SpeakersOut};

#[tool_router(router = ai_tools, vis = "pub(super)")]
impl<B: Backend> WwtaServer<B> {
    /// Uses the app's AI provider; may cost money and sends transcript text to it. Analyzes
    /// a recording (summary, key points, chapters, topics, action items), replacing an
    /// earlier analysis, and returns it. You can usually read the transcript and do this
    /// yourself instead.
    #[tool(annotations(
        title = "Analyze a recording",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    pub async fn analyze_recording(
        &self,
        Parameters(p): Parameters<RecordingIdIn>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<Analysis>, McpFail> {
        let b = self.backend.clone();
        out(run_ai(&ctx, "Analyzing", |ct| async move {
            b.analyze(&p.recording_id, ct).await
        })
        .await?)
    }

    /// Uses the app's AI provider; may cost money and sends transcript text to it. Fixes
    /// misheard words in a recording's transcript; the recognizer's text is kept so the user
    /// can revert in the app.
    #[tool(annotations(
        title = "Fix a transcript",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    pub async fn fix_transcript(
        &self,
        Parameters(p): Parameters<RecordingIdIn>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<FixSummary>, McpFail> {
        let b = self.backend.clone();
        out(run_ai(&ctx, "Fixing the transcript", |ct| async move {
            b.fix_transcript(&p.recording_id, ct).await
        })
        .await?)
    }

    /// Uses the app's AI provider; may cost money and sends transcript text to it. Names a
    /// recording's unnamed speakers from what is said ("I'm Dr. Ahmadi").
    #[tool(annotations(
        title = "Name speakers",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    pub async fn name_speakers(
        &self,
        Parameters(p): Parameters<RecordingIdIn>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<SpeakersOut>, McpFail> {
        let b = self.backend.clone();
        out(run_ai(&ctx, "Naming speakers", |ct| async move {
            b.name_speakers(&p.recording_id, ct).await
        })
        .await?)
    }

    /// Uses the app's AI provider; may cost money and sends transcript text to it. Asks the
    /// app's assistant about one recording or the whole library; the conversation is saved in
    /// the app (continue it with `threadId`). You can usually answer yourself with `search`
    /// and `get_transcript`.
    #[tool(annotations(
        title = "Ask the app's assistant",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    pub async fn ask(
        &self,
        Parameters(q): Parameters<AskIn>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<AskOut>, McpFail> {
        if q.question.trim().is_empty() {
            return Err(McpFail::invalid("question is empty"));
        }
        let b = self.backend.clone();
        out(run_ai(&ctx, "Thinking", |ct| async move { b.ask(q, ct).await }).await?)
    }

    /// Uses the app's AI provider; may cost money and sends transcript text to it. Generates
    /// a doc (study guide, quiz, minutes…) from a recording and saves it in the library;
    /// `template` names one of the app's templates. Can take minutes: raise your client's
    /// tool timeout if it gives up. A call that is cancelled before the doc is finished saves
    /// nothing; `list_docs` shows whether it was, and otherwise call this again.
    #[tool(annotations(
        title = "Generate a doc",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    pub async fn generate_doc(
        &self,
        Parameters(d): Parameters<DocIn>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<DocCreated>, McpFail> {
        if d.prompt.trim().is_empty() && d.template.is_none() {
            return Err(McpFail::invalid("give a prompt or a template"));
        }
        let b = self.backend.clone();
        let doc = run_ai(&ctx, "Writing the doc", |ct| async move {
            b.generate_doc(d, ct).await
        })
        .await?;
        out(DocCreated::from(&doc))
    }

    /// Uses the app's AI provider; may cost money and sends transcript text to it. Revises a
    /// generated doc as instructed and saves the new version.
    #[tool(annotations(
        title = "Revise a doc",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    pub async fn revise_doc(
        &self,
        Parameters(p): Parameters<ReviseDocIn>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<DocCreated>, McpFail> {
        if p.instruction.trim().is_empty() {
            return Err(McpFail::invalid("instruction is empty"));
        }
        let b = self.backend.clone();
        let doc = run_ai(&ctx, "Revising the doc", |ct| async move {
            b.revise_doc(&p.doc_id, &p.instruction, ct).await
        })
        .await?;
        out(DocCreated::from(&doc))
    }

    /// Uses the app's AI provider; may cost money and sends transcript text to it. Indexes
    /// a recording for meaning-based search, so `search` and `related_segments` find what
    /// is said in other words too.
    #[tool(annotations(
        title = "Enable semantic search",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = true
    ))]
    pub async fn enable_semantic_search(
        &self,
        Parameters(p): Parameters<RecordingIdIn>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<Indexed>, McpFail> {
        let b = self.backend.clone();
        run_ai(&ctx, "Indexing", |ct| async move {
            b.index_embeddings(&p.recording_id, ct).await
        })
        .await?;
        out(Indexed { indexed: true })
    }
}
