//! Long calls: `wait_for_job`'s loop and the heartbeat of AI tools, both reporting
//! `notifications/progress` when the call carries a `progressToken`, and both stopping when
//! the client cancels the request.

use std::future::Future;
use std::time::Duration;

use rmcp::model::{ProgressNotificationParam, ProgressToken};
use rmcp::service::RequestContext;
use rmcp::RoleServer;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::backend::Backend;
use crate::error::{BResult, McpFail};
use crate::types::{JobKey, JobOut};

/// `wait_for_job` waits this long unless told otherwise.
pub const WAIT_DEFAULT_SEC: u64 = 25;
/// And never longer, to stay under clients' tool timeouts (Codex: 60 s).
pub const WAIT_MAX_SEC: u64 = 50;
/// At most two progress notifications a second.
const MIN_GAP: Duration = Duration::from_millis(500);
/// AI tools report at least this often, so clients that reset their timeout on progress
/// keep waiting.
const HEARTBEAT: Duration = Duration::from_secs(5);
/// A notification the client doesn't take in this long is given up on: progress is optional,
/// and a stalled connection mustn't hold up the result.
const SEND_LIMIT: Duration = Duration::from_secs(1);
/// After a cancelled AI call, how long its backend gets to stop on its own.
const CANCEL_GRACE: Duration = Duration::from_secs(2);

/// Sends progress for one request, if it asked for it. `progress` only goes up, as the spec
/// asks, though a job's own progress restarts at each stage.
struct Reporter {
    token: Option<ProgressToken>,
    peer: rmcp::Peer<RoleServer>,
    last: f64,
    last_at: Option<Instant>,
}

impl Reporter {
    fn new(ctx: &RequestContext<RoleServer>) -> Self {
        Self {
            token: ctx.meta.get_progress_token(),
            peer: ctx.peer.clone(),
            last: 0.0,
            last_at: None,
        }
    }

    fn wanted(&self) -> bool {
        self.token.is_some()
    }

    /// Time before another notification may go out.
    fn wait_before_next(&self) -> Duration {
        self.last_at
            .map(|t| MIN_GAP.saturating_sub(t.elapsed()))
            .unwrap_or_default()
    }

    /// `total` None: `progress` counts seconds of an open-ended call.
    async fn send(&mut self, progress: f64, total: Option<f64>, message: String, limit: Duration) {
        let Some(token) = self.token.clone() else {
            return;
        };
        let value = progress.max(self.last);
        self.last = value;
        self.last_at = Some(Instant::now());
        let mut param = ProgressNotificationParam::new(token, value).with_message(message);
        if let Some(total) = total {
            param = param.with_total(total);
        }
        match tokio::time::timeout(limit.min(SEND_LIMIT), self.peer.notify_progress(param)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => log::debug!("progress notification: {e}"),
            Err(_) => log::debug!("progress notification: the client isn't reading"),
        }
    }
}

fn job_message(j: &JobOut) -> String {
    match (&j.stage, &j.message) {
        (Some(s), Some(m)) => format!("{} · {s}: {m}", j.state),
        (Some(s), None) => format!("{} · {s}", j.state),
        (None, Some(m)) => format!("{}: {m}", j.state),
        (None, None) => j.state.clone(),
    }
}

fn job_progress(j: &JobOut) -> f64 {
    f64::from(j.progress.clamp(0.0, 1.0)) * 100.0
}

/// Waits until the job reaches a terminal state or `timeout` passes, and returns the job as
/// it is then. Cancelling the request stops the wait, not the job.
pub(super) async fn wait_for_job<B: Backend>(
    backend: &B,
    key: &JobKey,
    timeout: Duration,
    ctx: &RequestContext<RoleServer>,
) -> BResult<JobOut> {
    let deadline = Instant::now() + timeout;
    let mut rep = Reporter::new(ctx);
    let mut job = backend.job(key).await?;
    let mut sent: Option<JobOut> = None;
    loop {
        if rep.wanted()
            && sent.as_ref() != Some(&job)
            && (rep.wait_before_next().is_zero() || job.is_terminal())
        {
            let left = deadline.saturating_duration_since(Instant::now());
            tokio::select! {
                _ = rep.send(job_progress(&job), Some(100.0), job_message(&job), left) => {}
                _ = ctx.ct.cancelled() => return Ok(job),
            }
            sent = Some(job.clone());
        }
        if job.is_terminal() {
            return Ok(job);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(job);
        }
        let mut wait = deadline - now;
        // a change is waiting to be reported: come back when the next one may go out
        if rep.wanted() && sent.as_ref() != Some(&job) {
            wait = wait.min(rep.wait_before_next().max(Duration::from_millis(10)));
        }
        tokio::select! {
            _ = ctx.ct.cancelled() => return Ok(job),
            next = backend.job_changed(key, wait) => job = next?,
        }
    }
}

/// Runs an AI call with a cancellation token tied to the request, reporting progress every
/// few seconds while it runs.
pub(super) async fn run_ai<T, F, Fut>(
    ctx: &RequestContext<RoleServer>,
    label: &'static str,
    call: F,
) -> BResult<T>
where
    F: FnOnce(CancellationToken) -> Fut,
    Fut: Future<Output = BResult<T>>,
{
    let cancel = ctx.ct.child_token();
    let fut = call(cancel.clone());
    tokio::pin!(fut);
    let mut rep = Reporter::new(ctx);
    let started = Instant::now();
    if rep.wanted() {
        tokio::select! {
            _ = rep.send(0.0, None, format!("{label}…"), SEND_LIMIT) => {}
            _ = cancel.cancelled() => {}
        }
    }
    let mut beat = tokio::time::interval_at(started + HEARTBEAT, HEARTBEAT);
    loop {
        tokio::select! {
            r = &mut fut => return r,
            _ = cancel.cancelled() => break,
            _ = beat.tick(), if rep.wanted() => {
                let secs = started.elapsed().as_secs();
                tokio::select! {
                    _ = rep.send(secs as f64, None, format!("{label}… {secs} s"), SEND_LIMIT) => {}
                    _ = cancel.cancelled() => {}
                }
            }
        }
    }
    // The client gave up: the backend saw the token; let it finish its cleanup briefly.
    match tokio::time::timeout(CANCEL_GRACE, &mut fut).await {
        Ok(r) => r,
        Err(_) => Err(McpFail::Failed("Cancelled.".into())),
    }
}
