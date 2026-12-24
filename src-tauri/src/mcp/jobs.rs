//! What the app's background jobs are doing, for `list_jobs`, `get_job` and `wait_for_job`.
//!
//! The tracker follows the events the worker, the slide scanner and model installs already
//! send to the UI (nothing in `worker.rs` changes). It reads only ids, stages, progress and
//! messages from them. One `watch` channel per job wakes waiting `wait_for_job` calls.
//! Jobs it hasn't seen an event for are worked out from the app's state by `AppBackend`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::{AppHandle, Listener};
use tokio::sync::watch;
use wwta_core::types::now_iso;
use wwta_mcp::types::{JobKey, JobKind, JobOut};

use crate::events;

/// Finished jobs are forgotten after this long.
const KEEP_FINISHED: Duration = Duration::from_secs(10 * 60);

/// Stage of the transcription a fresh import will queue once the file is decoded.
pub const AFTER_IMPORT: &str = "waitingForImport";

type Handler = fn(&JobTracker, &Value);

struct Entry {
    tx: watch::Sender<JobOut>,
    touched: Instant,
}

#[derive(Default)]
pub struct JobTracker {
    jobs: Mutex<HashMap<JobKey, Entry>>,
}

pub fn key(kind: JobKind, id: &str) -> JobKey {
    JobKey {
        kind,
        id: id.to_string(),
    }
}

pub fn job(kind: JobKind, id: &str, state: &str, stage: Option<&str>, progress: f32) -> JobOut {
    JobOut {
        kind,
        id: id.to_string(),
        state: state.into(),
        stage: stage.map(String::from),
        progress: progress.clamp(0.0, 1.0),
        message: None,
        updated_at: now_iso(),
    }
}

impl JobTracker {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Follow the app's job events for as long as it runs.
    pub fn listen(self: &Arc<Self>, app: &AppHandle) {
        let handlers: [(&str, Handler); 6] = [
            (events::TRANSCRIPTION_PROGRESS, JobTracker::on_transcription),
            (events::SPEAKER_PROGRESS, JobTracker::on_speakers),
            (events::SLIDES_PROGRESS, JobTracker::on_slides),
            (events::MODEL_PROGRESS, JobTracker::on_model),
            (events::RECORDING_UPDATED, JobTracker::on_recording_updated),
            (events::RECORDING_DELETED, JobTracker::on_recording_deleted),
        ];
        for (name, handle) in handlers {
            let me = self.clone();
            app.listen_any(name, move |e| {
                if let Ok(v) = serde_json::from_str::<Value>(e.payload()) {
                    handle(&me, &v);
                }
            });
        }
    }

    /// Record a job's new state; wakes waiters when it differs from the last one.
    pub fn set(&self, mut job: JobOut) {
        // progress and error messages come from the app's errors, which can name files
        job.message = wwta_mcp::scrub::opt(job.message);
        let mut jobs = self.jobs.lock().unwrap();
        prune(&mut jobs);
        let k = key(job.kind, &job.id);
        match jobs.get_mut(&k) {
            Some(e) => {
                e.touched = Instant::now();
                e.tx.send_if_modified(|cur| {
                    let same = cur.state == job.state
                        && cur.stage == job.stage
                        && cur.progress == job.progress
                        && cur.message == job.message;
                    if !same {
                        *cur = job;
                    }
                    !same
                });
            }
            None => {
                jobs.insert(
                    k,
                    Entry {
                        tx: watch::channel(job).0,
                        touched: Instant::now(),
                    },
                );
            }
        }
    }

    /// Take back `tentative`, set just before a start that was refused: `before` (or `idle`)
    /// is current again, unless an event replaced `tentative` in the meantime.
    pub fn restore(&self, tentative: &JobOut, before: Option<JobOut>) {
        let jobs = self.jobs.lock().unwrap();
        let Some(e) = jobs.get(&key(tentative.kind, &tentative.id)) else {
            return;
        };
        e.tx.send_if_modified(|cur| {
            let ours = cur == tentative;
            if ours {
                *cur =
                    before.unwrap_or_else(|| job(tentative.kind, &tentative.id, "idle", None, 0.0));
            }
            ours
        });
    }

    pub fn get(&self, k: &JobKey) -> Option<JobOut> {
        self.jobs
            .lock()
            .unwrap()
            .get(k)
            .map(|e| e.tx.borrow().clone())
    }

    /// A receiver of this job's changes; `initial` is its state when the tracker hasn't
    /// seen it yet.
    pub fn subscribe(
        &self,
        k: &JobKey,
        initial: impl FnOnce() -> JobOut,
    ) -> watch::Receiver<JobOut> {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(e) = jobs.get(k) {
            return e.tx.subscribe();
        }
        let (tx, rx) = watch::channel(initial());
        jobs.insert(
            k.clone(),
            Entry {
                tx,
                touched: Instant::now(),
            },
        );
        rx
    }

    /// Queued and running jobs, oldest change first.
    pub fn active(&self) -> Vec<JobOut> {
        let mut jobs = self.jobs.lock().unwrap();
        prune(&mut jobs);
        let mut v: Vec<JobOut> = jobs
            .values()
            .map(|e| e.tx.borrow().clone())
            .filter(|j| !j.is_terminal())
            .collect();
        v.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
        v
    }

    /// The job running on a recording, if any (an import first, then a transcription…).
    pub fn active_for(&self, recording_id: &str) -> Option<JobOut> {
        [
            JobKind::Import,
            JobKind::Transcription,
            JobKind::Speakers,
            JobKind::Slides,
        ]
        .into_iter()
        .filter_map(|kind| self.get(&key(kind, recording_id)))
        .find(|j| !j.is_terminal())
    }

    fn is_active(&self, kind: JobKind, id: &str) -> bool {
        self.get(&key(kind, id)).is_some_and(|j| !j.is_terminal())
    }

    /// A file was just imported: it decodes now, and (when `transcribes`) its transcription
    /// is queued after that.
    /// Call [`Self::recording_changed`] with the recording right after, in case decoding
    /// finished before this.
    pub fn import_started(&self, id: &str, transcribes: bool) {
        if self.get(&key(JobKind::Import, id)).is_none() {
            self.set(job(JobKind::Import, id, "running", Some("decoding"), 0.0));
        }
        if transcribes && self.get(&key(JobKind::Transcription, id)).is_none() {
            let mut t = job(
                JobKind::Transcription,
                id,
                "queued",
                Some(AFTER_IMPORT),
                0.0,
            );
            t.message = Some("Starts once the file is decoded.".into());
            self.set(t);
        }
    }

    /// The import is done and nothing was queued after it: no installed model fits.
    pub fn import_not_queued(&self, id: &str) {
        self.import_ended(id, "new", None);
    }

    /// The import ended: settle the transcription it was going to queue.
    fn import_ended(&self, id: &str, status: &str, error: Option<String>) {
        let k = key(JobKind::Transcription, id);
        let Some(t) = self.get(&k) else { return };
        if t.stage.as_deref() != Some(AFTER_IMPORT) || t.is_terminal() {
            return;
        }
        let t = match status {
            "queued" => job(JobKind::Transcription, id, "queued", Some("queued"), 0.0),
            "transcribing" => job(JobKind::Transcription, id, "running", None, 0.0),
            "ready" => job(JobKind::Transcription, id, "done", Some("done"), 1.0),
            "error" => {
                let mut t = job(JobKind::Transcription, id, "error", Some("error"), 0.0);
                t.message = error;
                t
            }
            _ => {
                let mut t = job(JobKind::Transcription, id, "idle", None, 0.0);
                t.message = Some(
                    "Not queued: no installed speech model handles this language. Install one \
                     (install_speech_model), then call transcribe."
                        .into(),
                );
                t
            }
        };
        self.set(t);
    }

    fn on_transcription(&self, v: &Value) {
        let Some(id) = v["recordingId"].as_str() else {
            return;
        };
        let stage = v["stage"].as_str().unwrap_or_default();
        let progress = v["progress"].as_f64().unwrap_or(0.0) as f32;
        let message = v["message"].as_str().map(String::from);
        let transcribing = self
            .get(&key(JobKind::Transcription, id))
            .is_some_and(|j| !j.is_terminal() && j.stage.as_deref() != Some(AFTER_IMPORT));
        let importing = self.is_active(JobKind::Import, id);
        // Decoding (and errors) happen both while importing and in a transcription job.
        let kind = match stage {
            "decoding" if !transcribing => JobKind::Import,
            "error" if !transcribing && importing => JobKind::Import,
            _ => JobKind::Transcription,
        };
        let state = match stage {
            "queued" => "queued",
            "done" => "done",
            "error" => "error",
            "cancelled" => "cancelled",
            _ => "running",
        };
        if kind == JobKind::Transcription && stage == "queued" && importing {
            self.set(job(JobKind::Import, id, "done", Some("done"), 1.0));
        }
        let mut j = job(kind, id, state, Some(stage), progress);
        j.message = message.clone();
        self.set(j);
        if kind == JobKind::Import && state == "error" {
            self.import_ended(id, "error", message);
        }
    }

    fn on_speakers(&self, v: &Value) {
        let Some(id) = v["recordingId"].as_str() else {
            return;
        };
        let stage = v["stage"].as_str().unwrap_or_default();
        let state = match stage {
            "queued" => "queued",
            "done" | "error" | "cancelled" => stage,
            _ => "running",
        };
        let mut j = job(
            JobKind::Speakers,
            id,
            state,
            Some(stage),
            v["progress"].as_f64().unwrap_or(0.0) as f32,
        );
        j.message = v["message"].as_str().map(String::from);
        self.set(j);
    }

    fn on_slides(&self, v: &Value) {
        let Some(id) = v["recordingId"].as_str() else {
            return;
        };
        let stage = v["stage"].as_str().unwrap_or_default();
        let state = match stage {
            "done" | "error" | "cancelled" => stage,
            _ => "running",
        };
        let mut j = job(
            JobKind::Slides,
            id,
            state,
            Some(stage),
            v["fraction"].as_f64().unwrap_or(0.0) as f32,
        );
        j.message = v["message"].as_str().map(String::from).or_else(|| {
            v["slideCount"]
                .as_u64()
                .map(|n| format!("{n} slides found"))
        });
        self.set(j);
    }

    fn on_model(&self, v: &Value) {
        let Some(id) = v["modelId"].as_str() else {
            return;
        };
        let stage = v["stage"].as_str().unwrap_or_default();
        let state = match stage {
            "done" | "error" | "cancelled" => stage,
            _ => "running",
        };
        let (done, total) = (
            v["doneBytes"].as_u64().unwrap_or(0),
            v["totalBytes"].as_u64().unwrap_or(0),
        );
        let progress = match state {
            "done" => 1.0,
            _ if total > 0 => done as f32 / total as f32,
            _ => 0.0,
        };
        let mut j = job(JobKind::ModelInstall, id, state, Some(stage), progress);
        // the file being downloaded is a name from the model's repository, not a local path
        j.message = v["message"].as_str().map(String::from);
        self.set(j);
    }

    /// A recording as `library://recording-updated` carries it (JSON).
    pub fn recording_changed(&self, recording: &Value) {
        self.on_recording_updated(recording);
    }

    /// Payload: the `Recording`. Its status settles imports and transcriptions whose final
    /// progress event was missed.
    fn on_recording_updated(&self, v: &Value) {
        let Some(id) = v["id"].as_str() else { return };
        let status = v["status"].as_str().unwrap_or_default();
        let error = v["error"].as_str().map(String::from);
        if self.is_active(JobKind::Import, id) {
            match status {
                "needsDecode" => {
                    let mut j = job(JobKind::Import, id, "running", Some("needsDecode"), 0.0);
                    j.message = Some("Waiting for the app window to decode this format.".into());
                    self.set(j);
                }
                "error" => {
                    let mut j = job(JobKind::Import, id, "error", Some("error"), 0.0);
                    j.message = error.clone();
                    self.set(j);
                    self.import_ended(id, status, error);
                }
                // A link import is "transcribing" while it downloads; a new file without a
                // duration is still being decoded.
                "transcribing" => {}
                "new" if v["durationSec"].is_null() => {}
                // Decoded (the waveform and duration are stored). Its transcription is queued
                // right after, or the recording is marked new again when no model fits.
                "new" => self.set(job(JobKind::Import, id, "done", Some("done"), 1.0)),
                _ => {
                    self.set(job(JobKind::Import, id, "done", Some("done"), 1.0));
                    self.import_ended(id, status, error);
                }
            }
            return;
        }
        // the import finished just before: this settles the transcription it was to queue
        if self
            .get(&key(JobKind::Transcription, id))
            .is_some_and(|j| j.stage.as_deref() == Some(AFTER_IMPORT) && !j.is_terminal())
        {
            self.import_ended(id, status, error);
            return;
        }
        if self.is_active(JobKind::Transcription, id) {
            match status {
                "ready" => self.set(job(JobKind::Transcription, id, "done", Some("done"), 1.0)),
                "error" => {
                    let mut j = job(JobKind::Transcription, id, "error", Some("error"), 0.0);
                    j.message = error;
                    self.set(j);
                }
                _ => {}
            }
        }
    }

    /// Payload: the recording id. Its jobs end.
    fn on_recording_deleted(&self, v: &Value) {
        let Some(id) = v.as_str() else { return };
        for kind in [
            JobKind::Import,
            JobKind::Transcription,
            JobKind::Speakers,
            JobKind::Slides,
        ] {
            if self.is_active(kind, id) {
                let mut j = job(kind, id, "cancelled", None, 0.0);
                j.message = Some("The recording was deleted.".into());
                self.set(j);
            }
        }
    }
}

fn prune(jobs: &mut HashMap<JobKey, Entry>) {
    jobs.retain(|_, e| !(e.tx.borrow().is_terminal() && e.touched.elapsed() > KEEP_FINISHED));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state(t: &JobTracker, kind: JobKind, id: &str) -> Option<String> {
        t.get(&key(kind, id)).map(|j| j.state)
    }

    #[test]
    fn transcription_follows_progress_events() {
        let t = JobTracker::default();
        let p = |stage: &str, progress: f64| {
            json!({ "recordingId": "r", "stage": stage, "progress": progress, "message": null,
                    "newSegments": [{"id": 0, "text": "ignored"}] })
        };
        t.on_transcription(&p("queued", 0.0));
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("queued")
        );
        // decoding inside a transcription job belongs to the transcription
        t.on_transcription(&p("decoding", 0.5));
        assert_eq!(state(&t, JobKind::Import, "r"), None);
        t.on_transcription(&p("transcribing", 0.25));
        let j = t.get(&key(JobKind::Transcription, "r")).unwrap();
        assert_eq!(j.state, "running");
        assert_eq!(j.stage.as_deref(), Some("transcribing"));
        assert_eq!(j.progress, 0.25);
        assert_eq!(t.active().len(), 1);
        t.on_transcription(&p("done", 1.0));
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("done")
        );
        assert!(t.active().is_empty());
    }

    #[test]
    fn import_then_transcription() {
        let t = JobTracker::default();
        t.import_started("r", true);
        assert_eq!(state(&t, JobKind::Import, "r").as_deref(), Some("running"));
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("queued")
        );
        // decoding of a fresh import is the import
        t.on_transcription(&json!({ "recordingId": "r", "stage": "decoding", "progress": 0.4 }));
        let imp = t.get(&key(JobKind::Import, "r")).unwrap();
        assert_eq!((imp.state.as_str(), imp.progress), ("running", 0.4));
        // decoded (the duration is stored), then queued
        t.on_recording_updated(&json!({ "id": "r", "status": "new", "durationSec": 12.0 }));
        assert_eq!(state(&t, JobKind::Import, "r").as_deref(), Some("done"));
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("queued")
        );
        t.on_recording_updated(&json!({ "id": "r", "status": "queued", "durationSec": 12.0 }));
        t.on_transcription(&json!({ "recordingId": "r", "stage": "queued", "progress": 0.0 }));
        assert_eq!(state(&t, JobKind::Import, "r").as_deref(), Some("done"));
        let tr = t.get(&key(JobKind::Transcription, "r")).unwrap();
        assert_eq!(tr.state, "queued");
        assert_eq!(tr.stage.as_deref(), Some("queued"));
    }

    #[test]
    fn import_without_a_model_leaves_transcription_idle() {
        let t = JobTracker::default();
        t.import_started("r", true);
        // decoded: the transcription may still be queued
        t.on_recording_updated(&json!({ "id": "r", "status": "new", "durationSec": 3.0 }));
        assert_eq!(state(&t, JobKind::Import, "r").as_deref(), Some("done"));
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("queued")
        );
        // marked new again: no model handles the language
        t.on_recording_updated(&json!({ "id": "r", "status": "new", "durationSec": 3.0 }));
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("idle")
        );
    }

    #[test]
    fn a_link_import_without_a_model_leaves_transcription_idle() {
        let t = JobTracker::default();
        t.import_started("r", true);
        // a link import keeps this status until it is decoded, so "new" comes only once
        t.on_recording_updated(&json!({ "id": "r", "status": "transcribing", "durationSec": 9.0 }));
        t.on_recording_updated(&json!({ "id": "r", "status": "new", "durationSec": 9.0 }));
        assert_eq!(state(&t, JobKind::Import, "r").as_deref(), Some("done"));
        t.import_not_queued("r");
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("idle")
        );
        // one that runs isn't touched
        t.set(job(JobKind::Transcription, "r", "running", None, 0.1));
        t.import_not_queued("r");
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("running")
        );
    }

    #[test]
    fn a_browser_decoded_import_settles() {
        let t = JobTracker::default();
        t.import_started("r", false);
        t.on_recording_updated(&json!({ "id": "r", "status": "needsDecode", "durationSec": null }));
        // the decoded audio is stored, then the status changes
        t.on_recording_updated(&json!({ "id": "r", "status": "needsDecode", "durationSec": 9.0 }));
        assert_eq!(state(&t, JobKind::Import, "r").as_deref(), Some("running"));
        t.on_recording_updated(&json!({ "id": "r", "status": "new", "durationSec": 9.0 }));
        assert_eq!(state(&t, JobKind::Import, "r").as_deref(), Some("done"));
    }

    #[test]
    fn a_refused_start_is_taken_back_unless_an_event_came() {
        let t = JobTracker::default();
        let k = key(JobKind::Transcription, "r");
        let queued = job(JobKind::Transcription, "r", "queued", Some("queued"), 0.0);
        let running = job(
            JobKind::Transcription,
            "r",
            "running",
            Some("transcribing"),
            0.9,
        );
        t.set(running.clone());
        t.set(queued.clone());
        t.restore(&queued, Some(running.clone()));
        assert_eq!(t.get(&k), Some(running.clone()));
        // the running job finished before the start was refused
        t.set(queued.clone());
        t.on_transcription(&json!({ "recordingId": "r", "stage": "done", "progress": 1.0 }));
        t.restore(&queued, Some(running));
        assert_eq!(t.get(&k).unwrap().state, "done");
        // nothing before: idle
        let other = job(JobKind::Slides, "r", "running", Some("running"), 0.0);
        t.set(other.clone());
        t.restore(&other, None);
        assert_eq!(state(&t, JobKind::Slides, "r").as_deref(), Some("idle"));
    }

    #[test]
    fn import_errors() {
        let t = JobTracker::default();
        t.import_started("r", true);
        t.on_transcription(
            &json!({ "recordingId": "r", "stage": "error", "progress": 0.0,
                                     "message": "unsupported" }),
        );
        let imp = t.get(&key(JobKind::Import, "r")).unwrap();
        assert_eq!(imp.state, "error");
        assert_eq!(imp.message.as_deref(), Some("unsupported"));
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("error")
        );

        let t = JobTracker::default();
        t.import_started("s", false);
        t.on_recording_updated(&json!({ "id": "s", "status": "needsDecode" }));
        let imp = t.get(&key(JobKind::Import, "s")).unwrap();
        assert_eq!(imp.state, "running");
        assert!(imp.message.unwrap().contains("app window"));
        assert_eq!(state(&t, JobKind::Transcription, "s"), None);
    }

    #[test]
    fn import_still_decoding_stays_running() {
        let t = JobTracker::default();
        t.import_started("r", true);
        t.recording_changed(&json!({ "id": "r", "status": "new", "durationSec": null }));
        assert_eq!(state(&t, JobKind::Import, "r").as_deref(), Some("running"));
        // decoding finished before the import was recorded: settled from the recording
        let t = JobTracker::default();
        t.on_transcription(&json!({ "recordingId": "s", "stage": "queued", "progress": 0.0 }));
        t.import_started("s", true);
        t.recording_changed(&json!({ "id": "s", "status": "queued", "durationSec": 2.0 }));
        assert_eq!(state(&t, JobKind::Import, "s").as_deref(), Some("done"));
        assert_eq!(
            state(&t, JobKind::Transcription, "s").as_deref(),
            Some("queued")
        );
    }

    #[test]
    fn link_import_keeps_running_while_transcribing_status() {
        let t = JobTracker::default();
        t.import_started("r", true);
        t.on_recording_updated(&json!({ "id": "r", "status": "transcribing" }));
        assert_eq!(state(&t, JobKind::Import, "r").as_deref(), Some("running"));
    }

    #[test]
    fn speakers_slides_models() {
        let t = JobTracker::default();
        t.on_speakers(&json!({ "recordingId": "r", "stage": "embedding", "progress": 0.5 }));
        assert_eq!(
            state(&t, JobKind::Speakers, "r").as_deref(),
            Some("running")
        );
        t.on_speakers(&json!({ "recordingId": "r", "stage": "cancelled", "progress": 0.0 }));
        assert_eq!(
            state(&t, JobKind::Speakers, "r").as_deref(),
            Some("cancelled")
        );

        t.on_slides(&json!({ "recordingId": "r", "stage": "running", "fraction": 0.3 }));
        assert_eq!(t.get(&key(JobKind::Slides, "r")).unwrap().progress, 0.3);
        t.on_slides(
            &json!({ "recordingId": "r", "stage": "done", "fraction": 1.0, "slideCount": 4 }),
        );
        let s = t.get(&key(JobKind::Slides, "r")).unwrap();
        assert_eq!(s.state, "done");
        assert_eq!(s.message.as_deref(), Some("4 slides found"));

        t.on_model(
            &json!({ "modelId": "m", "stage": "downloading", "file": "model.bin",
                            "doneBytes": 25, "totalBytes": 100, "message": null }),
        );
        let m = t.get(&key(JobKind::ModelInstall, "m")).unwrap();
        assert_eq!((m.state.as_str(), m.progress), ("running", 0.25));
        t.on_model(
            &json!({ "modelId": "m", "stage": "error", "doneBytes": 0, "totalBytes": 0,
                            "message": "network" }),
        );
        let m = t.get(&key(JobKind::ModelInstall, "m")).unwrap();
        assert_eq!(m.state, "error");
        assert_eq!(m.message.as_deref(), Some("network"));
    }

    #[test]
    fn deleting_a_recording_ends_its_jobs() {
        let t = JobTracker::default();
        t.on_transcription(
            &json!({ "recordingId": "r", "stage": "transcribing", "progress": 0.1 }),
        );
        t.on_recording_deleted(&json!("r"));
        assert_eq!(
            state(&t, JobKind::Transcription, "r").as_deref(),
            Some("cancelled")
        );
    }

    #[tokio::test]
    async fn waiters_wake_on_change_only() {
        let t = JobTracker::default();
        let k = key(JobKind::Transcription, "r");
        let mut rx = t.subscribe(&k, || job(JobKind::Transcription, "r", "queued", None, 0.0));
        rx.borrow_and_update();
        // the same state again doesn't wake
        t.set(job(JobKind::Transcription, "r", "queued", None, 0.0));
        assert!(!rx.has_changed().unwrap());
        t.set(job(JobKind::Transcription, "r", "running", None, 0.5));
        tokio::time::timeout(Duration::from_secs(1), rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rx.borrow().state, "running");
        assert_eq!(t.active_for("r").unwrap().progress, 0.5);
    }
}
