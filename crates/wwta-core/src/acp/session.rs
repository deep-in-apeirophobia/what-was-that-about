//! [`Session`]: one ACP session on an [`super::AgentClient`]'s process. It holds one of the
//! client's session slots; dropping it cancels a running turn (answering pending permission
//! requests `cancelled`), closes the session and frees the slot. Chunk A1 fills this in.

use super::{AcpError, Block, PermissionId, SessionEvent};

pub struct Session {
    id: String,
}

impl Session {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Starts a prompt turn; events then arrive through [`Session::next`].
    pub async fn prompt(&mut self, blocks: Vec<Block>) -> Result<(), AcpError> {
        let _ = blocks;
        Err(AcpError::not_implemented())
    }

    /// Next event of the running turn; [`SessionEvent::Done`] ends it.
    pub async fn next(&mut self) -> Result<SessionEvent, AcpError> {
        Err(AcpError::not_implemented())
    }

    /// Answer a [`SessionEvent::Permission`]: `allow` picks the agent's allow-once option,
    /// otherwise its reject-once option (or `cancelled` when it has none).
    pub async fn permit(&mut self, request: PermissionId, allow: bool) -> Result<(), AcpError> {
        let _ = (request, allow);
        Err(AcpError::not_implemented())
    }

    /// Cancel the running turn (`session/cancel`); [`Session::next`] then ends with
    /// `Done { stop: Cancelled }`.
    pub async fn cancel(&mut self) {}
}
