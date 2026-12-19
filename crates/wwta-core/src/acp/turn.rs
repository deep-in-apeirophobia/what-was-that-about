//! [`run_turn`]: a tool-using turn (Ask, Docs) on a local agent, the counterpart of
//! [`crate::agent::Agent::run`] over the same [`Host`] (design sections 4.3 and 4.4). The
//! agent runs its own loop; our tools reach it through a [`super::bridge::ToolBridge`].
//! Chunk A2 fills this in.

use super::{AcpError, AgentClient};
use crate::agent::{Host, RunOutcome, RunRequest, Stats};

pub async fn run_turn(
    client: &AgentClient,
    req: RunRequest<'_>,
    host: &mut impl Host,
) -> RunOutcome {
    let _ = (client, req, host);
    RunOutcome {
        answer: Err(AcpError::not_implemented().into()),
        usage: None,
        stats: Stats::default(),
        summary: None,
        folded: 0,
    }
}
