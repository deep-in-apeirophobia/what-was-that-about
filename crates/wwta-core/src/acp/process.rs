//! Finding and starting the agent program (design section 3, "Launching agents"): PATH and
//! well-known folders, Windows `.cmd` shims (npm shims run as `node script.js`, others
//! through `cmd /d /s /c` with an argument allow-list), `CREATE_NO_WINDOW`, a job object that
//! kills the process tree with the app on Windows, a process group on Unix. Chunk A1 fills
//! this in.

use std::path::{Path, PathBuf};

use super::AcpError;

/// A program found on disk, and how to start it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// What to execute.
    pub path: PathBuf,
    /// Arguments that go before the configured ones (e.g. the script of an npm shim).
    pub prefix_args: Vec<String>,
}

/// Find `program`: an absolute path as is, else PATH (with PATHEXT on Windows), the
/// well-known install folders, and on Unix the login shell's PATH.
pub fn resolve(program: &str) -> Result<Resolved, AcpError> {
    let _ = program;
    Err(AcpError::not_implemented())
}

/// Start the agent with piped stdin/stdout/stderr, in its own process group (Unix) or job
/// object (Windows), without a console window, killed on drop.
pub fn spawn(
    resolved: &Resolved,
    args: &[String],
    env: &[(String, String)],
    cwd: &Path,
) -> std::io::Result<tokio::process::Child> {
    let _ = (resolved, args, env, cwd);
    Err(std::io::Error::other("not implemented"))
}
