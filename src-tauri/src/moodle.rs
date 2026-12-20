//! The Moodle connector: connected sites, their courses, and importing a course's recordings.
//! Names and argument shapes mirror `src/lib/api.ts` (`api.moodle*`).
//!
//! Sites are kept in `moodle-sites.json` in the app data folder (mode 0600 on Unix, like
//! `settings.json`): address, site name, username, the web service token and the private
//! token. Passwords are never stored. Tokens never leave this file except in requests to their
//! own site: the UI gets [`MoodleSite`] (no tokens), analytics get counts.
//!
//! Every import goes through `import_url`, like a pasted link; this module only decides which
//! link to hand it (a file URL with the token added, or the address a Moodle playback page
//! redirects to) and remembers which Moodle item each recording came from.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Manager};
use wwta_core::moodle::{
    self, CourseRecordings, Fetch, ItemKind, SessionSlot, SiteCheck, SiteInfo, WebSession,
};
use wwta_core::types::{now_iso, Recording};

use crate::remote_import::{import_url, ImportUrlOptions};
use crate::state::AppState;

type CmdResult<T> = Result<T, String>;

/// A web session is reused for this long; Moodle's own timeout is usually longer, and an
/// ended session is noticed and replaced anyway.
const SESSION_MAX_AGE: Duration = Duration::from_secs(30 * 60);

/// One connected site as stored on disk.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSite {
    id: String,
    /// The site's root address, as the site reports it (`https://moodle.example.edu`).
    url: String,
    site_name: String,
    username: String,
    #[serde(default)]
    full_name: String,
    user_id: i64,
    token: String,
    #[serde(default)]
    private_token: Option<String>,
    #[serde(default)]
    release: String,
    added_at: String,
    /// The site stopped accepting the token.
    #[serde(default)]
    needs_sign_in: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct SitesFile {
    #[serde(default)]
    sites: Vec<StoredSite>,
}

/// A connected site as the UI sees it: no tokens.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoodleSite {
    id: String,
    url: String,
    site_name: String,
    username: String,
    full_name: String,
    release: String,
    added_at: String,
    needs_sign_in: bool,
    /// The app can open the site's web pages (needed for BigBlueButton and Adobe Connect).
    web_sessions: bool,
}

impl From<&StoredSite> for MoodleSite {
    fn from(s: &StoredSite) -> Self {
        Self {
            id: s.id.clone(),
            url: s.url.clone(),
            site_name: s.site_name.clone(),
            username: s.username.clone(),
            full_name: s.full_name.clone(),
            release: s.release.clone(),
            added_at: s.added_at.clone(),
            needs_sign_in: s.needs_sign_in,
            web_sessions: s.private_token.is_some() && s.url.starts_with("https://"),
        }
    }
}

/// A course for the course picker.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoodleCourse {
    id: i64,
    name: String,
    short_name: String,
    /// Unix seconds.
    start_date: Option<i64>,
    end_date: Option<i64>,
    last_access: Option<i64>,
    /// Hidden from the user's dashboard, or by the teacher.
    hidden: bool,
}

/// What happened to one item of `moodle_import`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoodleImportResult {
    item_id: String,
    recording: Option<Recording>,
    error: Option<String>,
}

/// Managed state: the connected sites, plus web sessions and listings kept in memory only.
pub struct MoodleState {
    path: PathBuf,
    sites: Mutex<SitesFile>,
    sessions: Mutex<HashMap<String, WebSession>>,
    infos: Mutex<HashMap<String, SiteInfo>>,
    listings: Mutex<HashMap<(String, i64), CourseRecordings>>,
}

impl MoodleState {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("moodle-sites.json");
        let sites = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            path,
            sites: Mutex::new(sites),
            sessions: Mutex::default(),
            infos: Mutex::default(),
            listings: Mutex::default(),
        }
    }

    fn site(&self, id: &str) -> CmdResult<StoredSite> {
        self.sites
            .lock()
            .unwrap()
            .sites
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or_else(|| "That Moodle site isn't connected any more.".to_string())
    }

    fn update(&self, f: impl FnOnce(&mut SitesFile)) -> CmdResult<()> {
        let mut sites = self.sites.lock().unwrap();
        f(&mut sites);
        store(&self.path, &sites).map_err(|e| format!("couldn't save the Moodle sites: {e}"))
    }

    fn forget(&self, id: &str) {
        self.sessions.lock().unwrap().remove(id);
        self.infos.lock().unwrap().remove(id);
        self.listings
            .lock()
            .unwrap()
            .retain(|(site, _), _| site != id);
    }

    fn session(&self, id: &str) -> Option<WebSession> {
        let mut s = self.sessions.lock().unwrap();
        match s.get(id) {
            Some(w) if w.opened.elapsed() < SESSION_MAX_AGE => Some(w.clone()),
            Some(_) => {
                s.remove(id);
                None
            }
            None => None,
        }
    }

    fn keep_session(&self, id: &str, slot: &SessionSlot<'_>) {
        let mut s = self.sessions.lock().unwrap();
        match slot.session() {
            Some(w) => s.insert(id.to_string(), w),
            None => s.remove(id),
        };
    }
}

/// Write the sites file readable by the user only: the temporary file is created 0600 before
/// any token is written to it, then renamed over the old one.
fn store(path: &Path, sites: &SitesFile) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(sites)?)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

fn client(site: &StoredSite) -> CmdResult<moodle::Client> {
    moodle::Client::new(&site.url, &site.token).map_err(err)
}

/// Mark a site whose token stopped working, so the UI asks to sign in again.
fn check_token(app: &AppHandle, site_id: &str, e: anyhow::Error) -> String {
    if moodle::needs_sign_in(&e) {
        let state = app.state::<MoodleState>();
        let _ = state.update(|f| {
            if let Some(s) = f.sites.iter_mut().find(|s| s.id == site_id) {
                s.needs_sign_in = true;
            }
        });
        state.forget(site_id);
    }
    err(e)
}

async fn site_info(app: &AppHandle, site: &StoredSite) -> CmdResult<SiteInfo> {
    let cached = app
        .state::<MoodleState>()
        .infos
        .lock()
        .unwrap()
        .get(&site.id)
        .cloned();
    if let Some(info) = cached {
        return Ok(info);
    }
    let info = client(site)?
        .site_info()
        .await
        .map_err(|e| check_token(app, &site.id, e))?;
    app.state::<MoodleState>()
        .infos
        .lock()
        .unwrap()
        .insert(site.id.clone(), info.clone());
    Ok(info)
}

fn capture(app: &AppHandle, event: &str, props: serde_json::Value) {
    app.state::<AppState>().analytics.capture(event, props);
}

/// Read a site's public config: is the Moodle app service on, and how does it sign in.
#[tauri::command]
pub async fn moodle_check_site(app: AppHandle, address: String) -> CmdResult<SiteCheck> {
    let check = moodle::check_site(&address).await.map_err(err)?;
    capture(
        &app,
        "moodle site checked",
        json!({
            "login_type": check.login.as_str(),
            "mobile_service": check.mobile_service,
            "https": check.https,
        }),
    );
    Ok(check)
}

/// Sign in and remember the site. The password is used once and dropped.
#[tauri::command]
pub async fn moodle_add_site(
    app: AppHandle,
    address: String,
    username: String,
    password: String,
) -> CmdResult<MoodleSite> {
    let check = moodle::check_site(&address).await.map_err(err)?;
    if let Some(problem) = check.problem {
        return Err(problem);
    }
    let token = match moodle::login(&check.url, &username, &password).await {
        Ok(t) => t,
        Err(e) => {
            capture(
                &app,
                "moodle sign-in failed",
                json!({ "error_code": moodle::error_code(&e).unwrap_or("other") }),
            );
            return Err(err(e));
        }
    };
    drop(password);
    let c = moodle::Client::new(&check.url, &token.token).map_err(err)?;
    let info = c.site_info().await.map_err(err)?;
    let state = app.state::<MoodleState>();
    let username = if info.username.is_empty() {
        username.trim().to_string()
    } else {
        info.username.clone()
    };
    let mut saved: Option<(StoredSite, bool)> = None;
    state.update(|f| {
        let existing = f
            .sites
            .iter()
            .position(|s| s.url == check.url && s.username.eq_ignore_ascii_case(&username));
        let site = StoredSite {
            id: existing
                .map(|i| f.sites[i].id.clone())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            url: check.url.clone(),
            site_name: if info.sitename.trim().is_empty() {
                check.site_name.clone()
            } else {
                moodle::strip_tags(&info.sitename)
            },
            username: username.clone(),
            full_name: info.fullname.clone(),
            user_id: info.userid,
            token: token.token.clone(),
            private_token: token.private_token.clone(),
            release: info.release.clone(),
            added_at: existing
                .map(|i| f.sites[i].added_at.clone())
                .unwrap_or_else(now_iso),
            needs_sign_in: false,
        };
        match existing {
            Some(i) => f.sites[i] = site.clone(),
            None => f.sites.push(site.clone()),
        }
        saved = Some((site, existing.is_some()));
    })?;
    let (site, reconnected) = saved.expect("saved above");
    state.forget(&site.id);
    state
        .infos
        .lock()
        .unwrap()
        .insert(site.id.clone(), info.clone());
    capture(
        &app,
        "moodle site connected",
        json!({
            "moodle_version": info.major_version(),
            "private_token": token.private_token.is_some(),
            "https": check.https,
            "bbb_web_service": info.has_function("mod_bigbluebuttonbn_get_recordings"),
            "reconnected": reconnected,
        }),
    );
    Ok(MoodleSite::from(&site))
}

#[tauri::command]
pub fn moodle_list_sites(app: AppHandle) -> Vec<MoodleSite> {
    app.state::<MoodleState>()
        .sites
        .lock()
        .unwrap()
        .sites
        .iter()
        .map(MoodleSite::from)
        .collect()
}

/// Forget a site and its token. What was imported from it stays in the library.
#[tauri::command]
pub fn moodle_remove_site(app: AppHandle, site_id: String) -> CmdResult<()> {
    let state = app.state::<MoodleState>();
    state.update(|f| f.sites.retain(|s| s.id != site_id))?;
    state.forget(&site_id);
    capture(&app, "moodle site removed", json!({}));
    Ok(())
}

/// The courses the user is enrolled in, most recently opened first.
#[tauri::command]
pub async fn moodle_list_courses(app: AppHandle, site_id: String) -> CmdResult<Vec<MoodleCourse>> {
    let site = app.state::<MoodleState>().site(&site_id)?;
    let info = site_info(&app, &site).await?;
    let courses = client(&site)?
        .courses(info.userid)
        .await
        .map_err(|e| check_token(&app, &site_id, e))?;
    let mut out: Vec<MoodleCourse> = courses
        .into_iter()
        .map(|c| MoodleCourse {
            id: c.id,
            name: moodle::strip_tags(
                c.displayname
                    .as_deref()
                    .filter(|d| !d.trim().is_empty())
                    .unwrap_or(&c.fullname),
            ),
            short_name: moodle::strip_tags(&c.shortname),
            start_date: c.startdate.filter(|d| *d > 0),
            end_date: c.enddate.filter(|d| *d > 0),
            last_access: c.lastaccess.filter(|d| *d > 0),
            hidden: c.hidden == Some(true) || c.visible == Some(0),
        })
        .collect();
    out.sort_by_key(|c| {
        (
            c.hidden,
            std::cmp::Reverse(c.last_access.unwrap_or(0)),
            std::cmp::Reverse(c.start_date.unwrap_or(0)),
        )
    });
    Ok(out)
}

async fn list(app: &AppHandle, site: &StoredSite, course_id: i64) -> CmdResult<CourseRecordings> {
    let info = site_info(app, site).await?;
    let c = client(site)?;
    let state = app.state::<MoodleState>();
    let mut slot = SessionSlot::new(
        &c,
        site.user_id,
        site.private_token.as_deref(),
        state.session(&site.id),
    );
    let result = moodle::list_course(&c, &info, course_id, &mut slot).await;
    state.keep_session(&site.id, &slot);
    let list = result.map_err(|e| check_token(app, &site.id, e))?;
    state
        .listings
        .lock()
        .unwrap()
        .insert((site.id.clone(), course_id), list.clone());
    Ok(list)
}

/// Fill in which items are already in the library.
fn mark_imported(app: &AppHandle, site: &StoredSite, list: &mut CourseRecordings) {
    let map = app
        .state::<AppState>()
        .db
        .lock()
        .unwrap()
        .moodle_items(&site.url)
        .unwrap_or_default();
    for item in list.sections.iter_mut().flat_map(|s| s.items.iter_mut()) {
        item.recording_id = map.get(&item.id).cloned();
    }
}

fn count_kinds<'a>(
    items: impl Iterator<Item = &'a ItemKind>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut m = serde_json::Map::new();
    for k in items {
        let e = m.entry(k.as_str()).or_insert(json!(0));
        *e = json!(e.as_u64().unwrap_or(0) + 1);
    }
    m
}

/// A course's recordings, grouped by section, with what's already imported marked.
#[tauri::command]
pub async fn moodle_list_recordings(
    app: AppHandle,
    site_id: String,
    course_id: i64,
) -> CmdResult<CourseRecordings> {
    let site = app.state::<MoodleState>().site(&site_id)?;
    let mut list = list(&app, &site, course_id).await?;
    mark_imported(&app, &site, &mut list);
    let items: Vec<_> = list.sections.iter().flat_map(|s| &s.items).collect();
    let mut props = json!({
        "sections": list.sections.len(),
        "items": items.len(),
        "importable": items.iter().filter(|i| i.importable).count(),
        "already_imported": items.iter().filter(|i| i.recording_id.is_some()).count(),
        "notices": list.notices.len(),
    });
    props.as_object_mut().unwrap().insert(
        "kinds".into(),
        json!(count_kinds(items.iter().map(|i| &i.kind))),
    );
    capture(&app, "moodle course listed", props);
    Ok(list)
}

/// Import the chosen items of a course (ids from `moodle_list_recordings`). Each one is
/// handed to `import_url`; results come back per item, in order.
#[tauri::command]
pub async fn moodle_import(
    app: AppHandle,
    site_id: String,
    course_id: i64,
    item_ids: Vec<String>,
) -> CmdResult<Vec<MoodleImportResult>> {
    let state = app.state::<MoodleState>();
    let site = state.site(&site_id)?;
    let cached = state
        .listings
        .lock()
        .unwrap()
        .get(&(site_id.clone(), course_id))
        .cloned();
    let listing = match cached {
        Some(l) => l,
        None => list(&app, &site, course_id).await?,
    };
    let items: HashMap<&str, &moodle::Item> = listing
        .sections
        .iter()
        .flat_map(|s| &s.items)
        .map(|i| (i.id.as_str(), i))
        .collect();
    let c = client(&site)?;
    let mut slot = SessionSlot::new(
        &c,
        site.user_id,
        site.private_token.as_deref(),
        state.session(&site.id),
    );
    let mut results = vec![];
    let mut done: Vec<ItemKind> = vec![];
    let mut failed = 0usize;
    for id in &item_ids {
        let Some(item) = items.get(id.as_str()) else {
            results.push(MoodleImportResult {
                item_id: id.clone(),
                recording: None,
                error: Some("This item isn't in the course any more. Reload the course.".into()),
            });
            failed += 1;
            continue;
        };
        match import_item(&app, &c, &mut slot, item).await {
            Ok(rec) => {
                let _ = app
                    .state::<AppState>()
                    .db
                    .lock()
                    .unwrap()
                    .link_moodle_item(&site.url, &item.id, &rec.id, course_id);
                done.push(item.kind);
                results.push(MoodleImportResult {
                    item_id: id.clone(),
                    recording: Some(rec),
                    error: None,
                });
            }
            Err(e) => {
                failed += 1;
                results.push(MoodleImportResult {
                    item_id: id.clone(),
                    recording: None,
                    error: Some(e),
                });
            }
        }
    }
    state.keep_session(&site.id, &slot);
    let mut props = json!({ "count": done.len(), "failed": failed });
    props
        .as_object_mut()
        .unwrap()
        .insert("kinds".into(), json!(count_kinds(done.iter())));
    capture(&app, "moodle items imported", props);
    Ok(results)
}

async fn import_item(
    app: &AppHandle,
    c: &moodle::Client,
    slot: &mut SessionSlot<'_>,
    item: &moodle::Item,
) -> CmdResult<Recording> {
    if !item.importable {
        return Err(item
            .note
            .clone()
            .unwrap_or_else(|| "This item can't be imported.".into()));
    }
    let title = Some(item.title.clone());
    match &item.fetch {
        Fetch::Media { url, ext, token } => {
            let url = if *token {
                c.file_download_url(url)
                    .ok_or_else(|| "This file isn't on the Moodle site.".to_string())?
            } else {
                url.clone()
            };
            let opts = ImportUrlOptions {
                title,
                media_ext: Some(ext.clone()),
                ..Default::default()
            };
            import_url(app.clone(), url, Some(opts)).await
        }
        Fetch::Link { url } => {
            let opts = ImportUrlOptions {
                title,
                ..Default::default()
            };
            import_url(app.clone(), url.clone(), Some(opts)).await
        }
        Fetch::Resolve { url } => {
            let target = resolve(c, slot, url).await?;
            let opts = ImportUrlOptions {
                title,
                ..Default::default()
            };
            import_url(app.clone(), target, Some(opts)).await
        }
        Fetch::None => Err("This item can't be imported.".into()),
    }
}

/// Where a Moodle playback page points, opening (or reopening, once) the web session.
async fn resolve(c: &moodle::Client, slot: &mut SessionSlot<'_>, url: &str) -> CmdResult<String> {
    for attempt in 0..2 {
        let session = slot.get().await.map_err(|e| {
            format!(
                "The app couldn't open the site's web pages, where this recording is listed: {e}"
            )
        })?;
        match moodle::resolve_play_link(c, &session, url).await {
            Err(e) if moodle::is_session_expired(&e) && attempt == 0 => slot.expire(),
            r => return r.map_err(err),
        }
    }
    Err("the site's web session ended".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> StoredSite {
        StoredSite {
            id: "s1".into(),
            url: "https://moodle.example.edu".into(),
            site_name: "Example".into(),
            username: "student".into(),
            full_name: "A Student".into(),
            user_id: 56,
            token: "tok3n-secret".into(),
            private_token: Some("pr1vate-secret".into()),
            release: "4.4".into(),
            added_at: now_iso(),
            needs_sign_in: false,
        }
    }

    #[test]
    fn sites_file_is_private_and_the_ui_sees_no_tokens() {
        let dir =
            std::env::temp_dir().join(format!("wwta-moodle-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = MoodleState::load(&dir);
        state.update(|f| f.sites.push(sample())).unwrap();
        let path = dir.join("moodle-sites.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // a second save replaces the file and keeps it private
        state.update(|f| f.sites[0].needs_sign_in = true).unwrap();
        let again = MoodleState::load(&dir);
        let s = again.site("s1").unwrap();
        assert_eq!(s.token, "tok3n-secret");
        assert!(s.needs_sign_in);
        assert!(!dir.join("moodle-sites.json.tmp").exists());

        let ui = serde_json::to_string(&MoodleSite::from(&s)).unwrap();
        assert!(!ui.contains("secret"), "{ui}");
        assert!(ui.contains("\"webSessions\":true"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
