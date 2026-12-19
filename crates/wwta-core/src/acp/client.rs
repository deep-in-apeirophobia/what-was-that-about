//! [`AgentClient`]: one agent process per [`AgentConfig`], started lazily, shared by clones.
//! It runs `initialize` (and `authenticate`), hands out sessions up to `max_sessions` at a
//! time, applies the model and effort options, keeps the last lines of stderr for the log,
//! and stops the process after a while without sessions or on [`AgentClient::shutdown`].
//! Chunk A1 fills this in.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::{AcpError, AgentConfig, AgentInfo, Session, SessionRequest};
use crate::llm::{Msg, Usage};

/// Handle to a local agent. Cheap to clone; clones share the process.
#[derive(Clone)]
pub struct AgentClient {
    inner: Arc<Inner>,
}

struct Inner {
    cfg: AgentConfig,
}

impl AgentClient {
    /// Starts nothing: the process starts with the first request.
    pub fn new(cfg: AgentConfig) -> Self {
        Self {
            inner: Arc::new(Inner { cfg }),
        }
    }

    pub fn config(&self) -> &AgentConfig {
        &self.inner.cfg
    }

    /// Start if needed and return what the agent said about itself.
    pub async fn info(&self) -> Result<AgentInfo, AcpError> {
        Err(AcpError::not_implemented())
    }

    /// Sign in with one of the agent's own methods ([`AgentInfo::auth_methods`]).
    pub async fn authenticate(&self, method_id: &str) -> Result<(), AcpError> {
        let _ = method_id;
        Err(AcpError::not_implemented())
    }

    /// One-shot completion in a session without tools; same shape as
    /// [`crate::llm::Client::complete`]. Errors are [`AcpError`]s inside the `anyhow::Error`.
    pub async fn complete(
        &self,
        messages: &[Msg],
        json_mode: bool,
        cancel: &AtomicBool,
    ) -> anyhow::Result<(String, Option<Usage>)> {
        let _ = (messages, json_mode, cancel);
        Err(AcpError::not_implemented().into())
    }

    /// Open a session (waits for a free slot).
    pub async fn open_session(&self, req: SessionRequest) -> Result<Session, AcpError> {
        let _ = req;
        Err(AcpError::not_implemented())
    }

    /// Stop the agent process, if running. Later requests start it again.
    pub async fn shutdown(&self) {}
}
