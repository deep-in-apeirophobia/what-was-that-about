//! Event names (mirrored in src/lib/api.ts) and helpers.

use tauri::{AppHandle, Emitter};
use wwta_core::db::Db;

pub const MODEL_PROGRESS: &str = "model://progress";
/// An old speech model was deleted after its replacement worked. Payload: `ModelReplaced`.
pub const MODEL_REPLACED: &str = "model://replaced";
pub const TRANSCRIPTION_PROGRESS: &str = "transcription://progress";
pub const LLM_STREAM: &str = "llm://stream";
pub const TRANSCRIPT_FIX: &str = "transcript://fix-progress";
pub const SPEAKER_PROGRESS: &str = "speakers://progress";
pub const RECORDING_UPDATED: &str = "library://recording-updated";
pub const RECORDING_DELETED: &str = "library://recording-deleted";
pub const SLIDES_PROGRESS: &str = "slides://progress";
/// The task list changed outside a task command (action items added after an analysis).
pub const TASKS_CHANGED: &str = "tasks://changed";
/// The MCP server's state changed (payload `mcp::McpStatus`).
pub const MCP_STATUS: &str = "mcp://status";

pub fn recording_updated(app: &AppHandle, db: &Db, id: &str) {
    if let Ok(Some(r)) = db.get_recording(id) {
        let _ = app.emit(RECORDING_UPDATED, r);
    }
}
