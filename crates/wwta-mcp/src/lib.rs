//! MCP server for What Was That About.
//!
//! One catalogue ([`WwtaServer`]) over a [`Backend`]: the app's own (HTTP, while it runs) or
//! [`db_backend::DbBackend`] (stdio with the app closed: the library, read-only). See
//! `docs/wiki/MCP-reference.md`.

pub mod backend;
pub mod db_backend;
pub mod discovery;
pub mod error;
pub mod proxy;
pub mod scrub;
pub mod server;
pub mod stdio;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;
pub mod types;

pub use backend::{Access, Backend};
pub use error::{BResult, McpFail};
#[cfg(feature = "http")]
pub use server::http_service;
pub use server::WwtaServer;
pub use tokio_util::sync::CancellationToken;

/// Version of this build; the app and the CLI come from the same workspace version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
