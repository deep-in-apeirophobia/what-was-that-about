//! Long-running jobs (4.6): look and wait (read tools), and cancel (a write tool).

use std::time::Duration;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::service::RequestContext;
use rmcp::{tool, tool_router, RoleServer};

use super::inputs::WaitIn;
use super::out::{out, Jobs, Json};
use super::progress::{self, WAIT_DEFAULT_SEC, WAIT_MAX_SEC};
use super::WwtaServer;
use crate::backend::Backend;
use crate::error::McpFail;
use crate::types::{JobKey, JobOut};

#[tool_router(router = job_tools, vis = "pub(super)")]
impl<B: Backend> WwtaServer<B> {
    /// Queued and running jobs: imports, transcriptions, speaker detection, slide scans and
    /// model installs.
    #[tool(annotations(title = "List jobs", read_only_hint = true, open_world_hint = false))]
    pub async fn list_jobs(&self) -> Result<Json<Jobs>, McpFail> {
        out(Jobs {
            jobs: self.backend.jobs().await?,
        })
    }

    /// One job's state ("queued", "running", "done", "error", "cancelled", or "idle" when
    /// nothing runs), stage and progress (0..1). `id` is the recording id, or the model id for
    /// `modelInstall`.
    #[tool(annotations(title = "Get a job", read_only_hint = true, open_world_hint = false))]
    pub async fn get_job(
        &self,
        Parameters(key): Parameters<JobKey>,
    ) -> Result<Json<JobOut>, McpFail> {
        out(self.backend.job(&key).await?)
    }

    /// Waits until a job is done, failed or cancelled, or until `timeoutSec` (default 25, at
    /// most 50) passes, and returns the job as it is then. Call it again while `state` is
    /// "queued" or "running". Reports progress while waiting when the client asks for it.
    /// Cancelling this call stops the waiting only; the job goes on (stop it with
    /// `cancel_job`).
    #[tool(annotations(
        title = "Wait for a job",
        read_only_hint = true,
        open_world_hint = false
    ))]
    pub async fn wait_for_job(
        &self,
        Parameters(p): Parameters<WaitIn>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<Json<JobOut>, McpFail> {
        let secs = p
            .timeout_sec
            .unwrap_or(WAIT_DEFAULT_SEC)
            .clamp(1, WAIT_MAX_SEC);
        let key = JobKey {
            kind: p.kind,
            id: p.id,
        };
        out(
            progress::wait_for_job(self.backend.as_ref(), &key, Duration::from_secs(secs), &ctx)
                .await?,
        )
    }
}

#[tool_router(router = job_write_tools, vis = "pub(super)")]
impl<B: Backend> WwtaServer<B> {
    /// Stops a queued or running job and returns it.
    #[tool(annotations(
        title = "Cancel a job",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    pub async fn cancel_job(
        &self,
        Parameters(key): Parameters<JobKey>,
    ) -> Result<Json<JobOut>, McpFail> {
        out(self.backend.cancel_job(&key).await?)
    }
}
