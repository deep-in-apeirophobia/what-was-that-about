//! The app's Moodle connector: list the user's connected sites, their courses and the
//! recordings in a course (read tools), and import some of them (a write tool). All need the
//! app, which holds the sites' sign-in tokens; none of them returns a token.
//!
//! Connecting a site (username and password) and the sign-in window stay in the app: they
//! need the user to sign in themselves.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router};

use super::inputs::{MoodleCourseIn, MoodleImportIn, MoodleSiteIn};
use super::out::{out, Json, MoodleCourses, MoodleImported, MoodleSites};
use super::WwtaServer;
use crate::backend::Backend;
use crate::error::McpFail;
use crate::types::MoodleRecordingsOut;

/// Most items one `import_moodle_recordings` call takes.
pub const MOODLE_IMPORT_MAX: usize = 50;

#[tool_router(router = moodle_read_tools, vis = "pub(super)")]
impl<B: Backend> WwtaServer<B> {
    /// The Moodle sites the user connected in the app (Moodle course…). Sites that show
    /// `needsSignIn` need the user to sign in again in the app first. Needs the app running.
    #[tool(annotations(
        title = "List Moodle sites",
        read_only_hint = true,
        open_world_hint = false
    ))]
    pub async fn list_moodle_sites(&self) -> Result<Json<MoodleSites>, McpFail> {
        out(MoodleSites {
            sites: self.backend.moodle_sites().await?,
        })
    }

    /// The courses the user is enrolled in on a connected Moodle site, most recently opened
    /// first. The app asks the Moodle site, as when the user opens the course picker.
    #[tool(annotations(
        title = "List Moodle courses",
        read_only_hint = true,
        open_world_hint = true
    ))]
    pub async fn list_moodle_courses(
        &self,
        Parameters(p): Parameters<MoodleSiteIn>,
    ) -> Result<Json<MoodleCourses>, McpFail> {
        out(MoodleCourses {
            courses: self.backend.moodle_courses(&p.site_id).await?,
        })
    }

    /// The recordings in a Moodle course (uploaded files, media links, BigBlueButton and
    /// Adobe Connect recordings), by section. Items already in the library carry their
    /// `recordingId`. The app reads the course from the Moodle site.
    #[tool(annotations(
        title = "List a Moodle course's recordings",
        read_only_hint = true,
        open_world_hint = true
    ))]
    pub async fn list_moodle_recordings(
        &self,
        Parameters(p): Parameters<MoodleCourseIn>,
    ) -> Result<Json<MoodleRecordingsOut>, McpFail> {
        out(self
            .backend
            .moodle_recordings(&p.site_id, p.course_id)
            .await?)
    }
}

#[tool_router(router = moodle_write_tools, vis = "pub(super)")]
impl<B: Backend> WwtaServer<B> {
    /// Imports recordings from a Moodle course (item ids from `list_moodle_recordings`, at
    /// most 50 per call). The app downloads each from the Moodle site or its BigBlueButton or
    /// Adobe Connect server, then transcribes it. Returns one result per item; follow each
    /// new recording with `wait_for_job` (kind "import", then "transcription").
    #[tool(annotations(
        title = "Import Moodle recordings",
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = true
    ))]
    pub async fn import_moodle_recordings(
        &self,
        Parameters(p): Parameters<MoodleImportIn>,
    ) -> Result<Json<MoodleImported>, McpFail> {
        if p.item_ids.is_empty() {
            return Err(McpFail::invalid("itemIds is empty"));
        }
        if p.item_ids.len() > MOODLE_IMPORT_MAX {
            return Err(McpFail::invalid(format!(
                "at most {MOODLE_IMPORT_MAX} items per call"
            )));
        }
        out(MoodleImported {
            results: self
                .backend
                .moodle_import(&p.site_id, p.course_id, p.item_ids)
                .await?,
        })
    }
}
