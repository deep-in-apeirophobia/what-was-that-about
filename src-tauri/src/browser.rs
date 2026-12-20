//! The sign-in window: a small browser in which the user signs in to a site (a university
//! portal, Moodle, Adobe Connect, BigBlueButton) and imports the recordings it finds on a page
//! with that window's cookies.
//!
//! One window, two web views:
//! - `browser-ui` (top): the app's own page `browser.html` with the address bar and the list
//!   of found recordings. It is trusted app code and calls the `browser_*` commands.
//! - `browser-site` (below): the site. It must never reach the app. No capability names it,
//!   Tauri refuses app commands from remote origins, `lib.rs` refuses every command from this
//!   web view whatever its origin, and it may only load web pages (see
//!   [`page_media::navigation_allowed`]). It keeps cookies in its own profile, apart from the
//!   main window.
//!
//! Results travel one way. A script ([`FINDER_JS`]) collects what the page shows; every
//! [`POLL`] the app evaluates a call to it and reads the return value. The page can't send
//! anything on its own, and what comes back is checked by [`page_media::parse_report`].
//! Imports start only from the toolbar, never from the page.
//!
//! Developer reference: docs/wiki/Sign-in-window-reference.md.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::webview::{DownloadEvent, NewWindowResponse, PageLoadEvent, WebviewBuilder};
use tauri::{
    AppHandle, Emitter, EventTarget, LogicalPosition, LogicalSize, Manager, Url, Webview,
    WebviewUrl, WindowEvent,
};
use wwta_core::page_media::{self, Found, FoundKind};
use wwta_core::remote::{self, Auth, LinkKind};
use wwta_core::types::Recording;

use crate::remote_import::{self, ImportUrlOptions};
use crate::state::AppState;

type CmdResult<T> = Result<T, String>;

pub const WINDOW: &str = "browser";
/// The toolbar web view (app page).
pub const UI: &str = "browser-ui";
/// The web view that shows the site. Untrusted.
pub const SITE: &str = "browser-site";
/// Sent to the toolbar only.
const STATE_EVENT: &str = "browser://state";
const UI_PAGE: &str = "browser.html";
/// A static app page the site view starts on. Starting on an app URL (not the site) matters:
/// Tauri derives the `Access-Control-Allow-Origin` of its `asset:` protocol from a web view's
/// first URL, and a site there could read library files.
const START_PAGE: &str = "browser-start.html";
/// Folder (in the app's local data folder) for the site view's cookies and storage.
pub const PROFILE_DIR: &str = "browser-profile";
/// macOS 14+ keeps the site's data in its own WKWebsiteDataStore (data folders are ignored).
#[cfg(target_os = "macos")]
const MAC_STORE_ID: [u8; 16] = *b"wwta-signin-v1\0\0";
const POLL: Duration = Duration::from_millis(1000);
/// Toolbar height before the toolbar page reports its own.
const DEFAULT_BAR: f64 = 92.0;

const FINDER_JS: &str = include_str!("browser_finder.js");

fn finder_script() -> String {
    let exts = serde_json::to_string(remote::MEDIA_EXTS).unwrap_or_else(|_| "[]".into());
    FINDER_JS.replace("__MEDIA_EXTS__", &exts)
}

/// True for web views that must never run a command (checked in `lib.rs`).
pub fn is_untrusted(webview_label: &str) -> bool {
    webview_label == SITE
}

// ------------------------------------------------------------------ state

#[derive(Default)]
pub struct Browser {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    bar: f64,
    url: String,
    title: String,
    loading: bool,
    /// The page script's id for the current document, and the last `seq` read from it.
    page: String,
    seq: u64,
    items: Vec<Found>,
    /// Imports started in this window, by item key.
    imports: HashMap<String, ImportState>,
    /// Items counted for telemetry this session (by key), and the counts.
    counted: HashSet<String>,
    found: HashMap<FoundKind, u32>,
    imported: HashMap<FoundKind, u32>,
    /// The start page's address (it differs between platforms and development builds).
    start: Option<Url>,
    /// When the poll now waiting for the page's answer was sent.
    polling: Option<Instant>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum ImportState {
    Starting,
    #[serde(rename_all = "camelCase")]
    Started {
        recording_id: String,
    },
    Failed {
        message: String,
    },
}

/// What the toolbar shows.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserView {
    /// The site view's address, or empty on the start page.
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub items: Vec<ItemView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemView {
    pub key: String,
    pub url: String,
    pub kind: FoundKind,
    pub name: String,
    pub host: String,
    pub ext: Option<String>,
    pub importable: bool,
    pub import: Option<ImportState>,
}

impl Browser {
    fn view(&self) -> BrowserView {
        let g = self.inner.lock().unwrap();
        BrowserView {
            url: g.url.clone(),
            title: g.title.clone(),
            loading: g.loading,
            items: g
                .items
                .iter()
                .map(|f| {
                    let key = f.key();
                    ItemView {
                        import: g.imports.get(&key).cloned(),
                        key,
                        url: f.url.clone(),
                        kind: f.kind,
                        name: f.name.clone(),
                        host: f.host.clone(),
                        ext: f.ext.clone(),
                        importable: importable(f),
                    }
                })
                .collect(),
        }
    }

    fn reset(&self) {
        *self.inner.lock().unwrap() = Inner {
            bar: DEFAULT_BAR,
            ..Default::default()
        };
    }
}

/// Whether this build can import the item. BigBlueButton links need the link importer to know
/// them: until it does, `remote::classify` falls back to Adobe Connect for them.
fn importable(f: &Found) -> bool {
    match f.kind {
        FoundKind::Bbb => !matches!(remote::classify(&f.url), Ok(LinkKind::AdobeConnect)),
        k => k.importable(),
    }
}

fn browser(app: &AppHandle) -> tauri::State<'_, Browser> {
    app.state::<Browser>()
}

/// Send the current state to the toolbar (only to it: the site view never listens).
fn push(app: &AppHandle) {
    let view = browser(app).view();
    let _ = app.emit_to(EventTarget::webview(UI), STATE_EVENT, view);
}

// ------------------------------------------------------------------ the window

/// Open the sign-in window, or bring it to the front.
#[tauri::command]
pub async fn browser_open(app: AppHandle, webview: Webview) -> CmdResult<()> {
    if is_untrusted(webview.label()) {
        return Err("not allowed".into());
    }
    if let Some(w) = app.get_window(WINDOW) {
        let _ = w.unminimize();
        let _ = w.set_focus();
        return Ok(());
    }
    create(&app).map_err(|e| format!("couldn't open the sign-in window: {e:#}"))?;
    app.state::<AppState>()
        .analytics
        .capture("sign-in window opened", serde_json::json!({}));
    Ok(())
}

fn create(app: &AppHandle) -> anyhow::Result<()> {
    browser(app).reset();
    let window = tauri::window::WindowBuilder::new(app, WINDOW)
        .title("Sign in to a site")
        .inner_size(1200.0, 860.0)
        .min_inner_size(640.0, 480.0)
        .build()?;
    let size = window
        .inner_size()?
        .to_logical::<f64>(window.scale_factor()?);

    let ui = WebviewBuilder::new(UI, WebviewUrl::App(UI_PAGE.into()));
    window.add_child(
        ui,
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(size.width, DEFAULT_BAR),
    )?;

    let new_window_app = app.clone();
    let load_app = app.clone();
    let title_app = app.clone();
    let download_app = app.clone();
    let nav_app = app.clone();
    #[allow(unused_mut)]
    let mut site = WebviewBuilder::new(SITE, WebviewUrl::App(START_PAGE.into()))
        .initialization_script_for_all_frames(finder_script())
        .on_navigation(move |url| {
            let ok = page_media::navigation_allowed(url.as_str()) || {
                // Once the start page's address is known, only that exact address; before
                // (its first load), anything shaped like it.
                let start = browser(&nav_app).inner.lock().unwrap().start.clone();
                match start {
                    Some(start) => same_page(url, &start),
                    None => is_start_page(url),
                }
            };
            if !ok {
                log::info!(
                    "sign-in window: blocked a navigation to a {}: link",
                    url.scheme()
                );
            }
            ok
        })
        // Links that open a new window open in the same view.
        .on_new_window(move |url, _features| {
            if page_media::page_allowed(url.as_str()) {
                if let Some(site) = new_window_app.get_webview(SITE) {
                    let _ = site.navigate(url);
                }
            }
            NewWindowResponse::Deny
        })
        .on_page_load(move |_wv, payload| {
            let b = browser(&load_app);
            {
                let mut g = b.inner.lock().unwrap();
                g.url = shown_url(payload.url());
                match payload.event() {
                    PageLoadEvent::Started => {
                        g.loading = true;
                        g.items.clear();
                        g.page.clear();
                        g.seq = 0;
                    }
                    PageLoadEvent::Finished => g.loading = false,
                }
            }
            push(&load_app);
        })
        .on_document_title_changed(move |_wv, title| {
            browser(&title_app).inner.lock().unwrap().title = page_media::clean_name(&title);
            push(&title_app);
        })
        // The window has no downloads. A file the user tries to download is listed instead,
        // so it can be imported.
        .on_download(move |_wv, event| {
            if let DownloadEvent::Requested { url, .. } = event {
                if let Some(f) = page_media::check_item(url.as_str(), "element", "", "", "") {
                    let b = browser(&download_app);
                    {
                        let mut g = b.inner.lock().unwrap();
                        let key = f.key();
                        if !g.items.iter().any(|i| i.key() == key)
                            && g.items.len() < page_media::MAX_ITEMS
                        {
                            count_found(&mut g, &f);
                            g.items.insert(0, f);
                        }
                    }
                    push(&download_app);
                }
            }
            false
        });
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        site = site.data_directory(app.path().app_local_data_dir()?.join(PROFILE_DIR));
    }
    #[cfg(target_os = "macos")]
    {
        site = site.data_store_identifier(MAC_STORE_ID);
    }
    let site = window.add_child(
        site,
        LogicalPosition::new(0.0, DEFAULT_BAR),
        LogicalSize::new(size.width, (size.height - DEFAULT_BAR).max(1.0)),
    )?;
    browser(app).inner.lock().unwrap().start = site.url().ok().filter(is_start_page);
    layout(app);

    let ev_app = app.clone();
    window.on_window_event(move |e| match e {
        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => layout(&ev_app),
        WindowEvent::Destroyed => closed(&ev_app),
        _ => {}
    });
    spawn_poll(app.clone());
    Ok(())
}

/// The start page, which is an app page.
/// Same scheme, host, port and path (query and fragment ignored).
fn same_page(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
        && a.path() == b.path()
}

fn is_start_page(url: &Url) -> bool {
    let local = matches!(url.scheme(), "tauri")
        || matches!(url.host_str(), Some("localhost" | "tauri.localhost"));
    local && url.path() == format!("/{START_PAGE}")
}

/// The address bar shows nothing on the start page.
fn shown_url(url: &Url) -> String {
    if page_media::page_allowed(url.as_str()) {
        url.to_string()
    } else {
        String::new()
    }
}

fn closed(app: &AppHandle) {
    let b = browser(app);
    let (found, imported) = {
        let g = b.inner.lock().unwrap();
        (g.found.clone(), g.imported.clone())
    };
    let mut props = serde_json::Map::new();
    for k in FoundKind::ALL {
        props.insert(
            format!("found_{}", k.tag()),
            (*found.get(&k).unwrap_or(&0)).into(),
        );
        if k.importable() {
            props.insert(
                format!("imported_{}", k.tag()),
                (*imported.get(&k).unwrap_or(&0)).into(),
            );
        }
    }
    app.state::<AppState>()
        .analytics
        .capture("sign-in window closed", serde_json::Value::Object(props));
    b.reset();
}

/// Place the toolbar above the site view.
fn layout(app: &AppHandle) {
    let bar = browser(app).inner.lock().unwrap().bar;
    // Tauri puts child web views in a vertical GtkBox and ignores their bounds on Linux, so
    // give the toolbar a fixed height there and let the site take the rest.
    #[cfg(target_os = "linux")]
    if let Some(ui) = app.get_webview(UI) {
        let h = bar.round() as i32;
        let _ = ui.with_webview(move |wv| linux_toolbar_height(wv.inner(), h));
    }
    #[cfg(not(target_os = "linux"))]
    {
        let (Some(window), Some(ui), Some(site)) = (
            app.get_window(WINDOW),
            app.get_webview(UI),
            app.get_webview(SITE),
        ) else {
            return;
        };
        let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) else {
            return;
        };
        let size = size.to_logical::<f64>(scale);
        let _ = ui.set_position(LogicalPosition::new(0.0, 0.0));
        let _ = ui.set_size(LogicalSize::new(size.width, bar));
        let _ = site.set_position(LogicalPosition::new(0.0, bar));
        let _ = site.set_size(LogicalSize::new(size.width, (size.height - bar).max(1.0)));
    }
}

/// Fix the toolbar's height on Linux. A WebKitGTK view reports its current height as its
/// natural height, so in the window's GtkBox it would grow but never shrink. It goes into a
/// GtkScrolledWindow without scroll bars whose height is set here; the viewport inside gives
/// the view exactly that height.
#[cfg(target_os = "linux")]
fn linux_toolbar_height(view: webkit2gtk::WebView, h: i32) {
    use gtk::prelude::*;
    let holder = view
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.downcast::<gtk::ScrolledWindow>().ok());
    let holder = match holder {
        Some(sw) => sw,
        None => {
            let Some(vbox) = view.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) else {
                return;
            };
            let sw = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
            sw.set_policy(gtk::PolicyType::Never, gtk::PolicyType::External);
            sw.set_propagate_natural_height(false);
            sw.set_shadow_type(gtk::ShadowType::None);
            vbox.remove(&view);
            sw.add(&view);
            vbox.pack_start(&sw, false, true, 0);
            vbox.reorder_child(&sw, 0);
            sw.show_all();
            sw
        }
    };
    holder.set_max_content_height(-1);
    holder.set_min_content_height(h);
    holder.set_max_content_height(h);
}

// ------------------------------------------------------------------ reading the page

const POLL_JS: &str = "(function(){try{var f=window.__wwtaFinder;\
    return typeof f==='function'?f(__SINCE__,'__PAGE__'):{none:1}}catch(e){return {none:1}}})()";

/// A poll whose answer hasn't come back is given up on after this long.
const POLL_TIMEOUT: Duration = Duration::from_secs(10);

/// Ask the page for its list every [`POLL`] while the window is open.
fn spawn_poll(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(POLL).await;
            let Some(site) = app.get_webview(SITE) else {
                break;
            };
            // The engine's own idea of the address, not the page's.
            if let Ok(url) = site.url() {
                let shown = shown_url(&url);
                let changed = {
                    let b = browser(&app);
                    let mut g = b.inner.lock().unwrap();
                    let c = g.url != shown;
                    g.url = shown;
                    c
                };
                if changed {
                    push(&app);
                }
            }
            // One poll at a time: a page that answers slowly (or hugely) mustn't pile them up.
            let (since, page) = {
                let b = browser(&app);
                let mut g = b.inner.lock().unwrap();
                if g.polling.is_some_and(|t| t.elapsed() < POLL_TIMEOUT) {
                    continue;
                }
                g.polling = Some(Instant::now());
                // `page` is the id parse_report kept: ASCII letters and digits only.
                (g.seq, g.page.clone())
            };
            let js = POLL_JS
                .replace("__SINCE__", &since.to_string())
                .replace("__PAGE__", &page);
            let cb_app = app.clone();
            let sent = site.eval_with_callback(js, move |raw| {
                browser(&cb_app).inner.lock().unwrap().polling = None;
                on_report(&cb_app, &raw);
            });
            if sent.is_err() {
                browser(&app).inner.lock().unwrap().polling = None;
            }
        }
    });
}

fn on_report(app: &AppHandle, raw: &str) {
    let Some(mut r) = page_media::parse_report(raw) else {
        return;
    };
    let b = browser(app);
    {
        let mut g = b.inner.lock().unwrap();
        // Never closer to this machine than the page (see item_allowed_from).
        let page_url = g.url.clone();
        r.items
            .retain(|f| page_media::item_allowed_from(&f.url, &page_url));
        let new_page = r.page != g.page;
        if !new_page && r.seq <= g.seq {
            return;
        }
        if r.items.is_empty() && !new_page {
            // The list didn't change.
            g.seq = r.seq;
            return;
        }
        g.page = r.page;
        // A new page always sends its whole list (the poll passes the page id it knows). If
        // one still came back without items, ask for everything again next time rather than
        // trusting its `seq`.
        g.seq = if new_page && r.items.is_empty() {
            0
        } else {
            r.seq
        };
        // Keep files the user tried to download on this page.
        let downloads: Vec<Found> = if new_page {
            vec![]
        } else {
            g.items
                .iter()
                .filter(|i| !r.items.iter().any(|n| n.key() == i.key()))
                .cloned()
                .collect()
        };
        let mut items = r.items;
        for d in downloads {
            if items.len() < page_media::MAX_ITEMS {
                items.push(d);
            }
        }
        for f in &items {
            count_found(&mut g, f);
        }
        g.items = items;
    }
    push(app);
}

fn count_found(g: &mut Inner, f: &Found) {
    if g.counted.len() < 10_000 && g.counted.insert(f.key()) {
        *g.found.entry(f.kind).or_default() += 1;
    }
}

// ------------------------------------------------------------------ toolbar commands

fn require_ui(webview: &Webview) -> CmdResult<()> {
    if webview.label() == UI {
        Ok(())
    } else {
        Err("only the sign-in window's toolbar can do this".into())
    }
}

fn site(app: &AppHandle) -> CmdResult<Webview> {
    app.get_webview(SITE)
        .ok_or_else(|| "The sign-in window is closed.".to_string())
}

#[tauri::command]
pub fn browser_state(app: AppHandle, webview: Webview) -> CmdResult<BrowserView> {
    require_ui(&webview)?;
    Ok(browser(&app).view())
}

/// Open what the user typed in the address bar.
#[tauri::command]
pub fn browser_navigate(app: AppHandle, webview: Webview, address: String) -> CmdResult<()> {
    require_ui(&webview)?;
    let url = page_media::address_to_url(&address)
        .ok_or("Type a web address, such as moodle.example.edu")?;
    let url = Url::parse(&url).map_err(|e| e.to_string())?;
    site(&app)?.navigate(url).map_err(|e| e.to_string())
}

/// `back`, `forward` or `reload`.
#[tauri::command]
pub fn browser_go(app: AppHandle, webview: Webview, action: String) -> CmdResult<()> {
    require_ui(&webview)?;
    let site = site(&app)?;
    match action.as_str() {
        "back" => site.eval("history.back()"),
        "forward" => site.eval("history.forward()"),
        "reload" => site.reload(),
        _ => return Err("unknown action".into()),
    }
    .map_err(|e| e.to_string())
}

/// The toolbar's height in logical pixels, as its page measured it.
#[tauri::command]
pub fn browser_set_bar(app: AppHandle, webview: Webview, height: f64) -> CmdResult<()> {
    require_ui(&webview)?;
    if !height.is_finite() {
        return Err("bad height".into());
    }
    let max = app
        .get_window(WINDOW)
        .and_then(|w| {
            Some(
                w.inner_size()
                    .ok()?
                    .to_logical::<f64>(w.scale_factor().ok()?),
            )
        })
        .map(|s| (s.height * 0.6).max(120.0))
        .unwrap_or(500.0);
    let h = height.clamp(48.0, max).ceil();
    {
        let b = browser(&app);
        let mut g = b.inner.lock().unwrap();
        if (g.bar - h).abs() < 0.5 {
            return Ok(());
        }
        g.bar = h;
    }
    layout(&app);
    Ok(())
}

/// Sign out of every site: delete the window's cookies, storage and cache.
#[tauri::command]
pub async fn browser_clear(app: AppHandle, webview: Webview) -> CmdResult<()> {
    require_ui(&webview)?;
    let site = site(&app)?;
    let s2 = site.clone();
    tauri::async_runtime::spawn_blocking(move || s2.clear_all_browsing_data())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("couldn't clear the sign-ins: {e}"))?;
    let start = browser(&app).inner.lock().unwrap().start.clone();
    match start {
        Some(u) => site.navigate(u),
        None => site.reload(),
    }
    .map_err(|e| e.to_string())
}

/// Import one found item with the site view's cookies for its link. Returns the new recording.
#[tauri::command]
pub async fn browser_import(app: AppHandle, webview: Webview, key: String) -> CmdResult<Recording> {
    require_ui(&webview)?;
    let item = {
        let b = browser(&app);
        let mut g = b.inner.lock().unwrap();
        let item = g
            .items
            .iter()
            .find(|i| i.key() == key)
            .cloned()
            .ok_or("This item is no longer on the page.")?;
        if !importable(&item) {
            return Err("This one can't be imported.".into());
        }
        if matches!(g.imports.get(&key), Some(ImportState::Starting)) {
            return Err("Already starting.".into());
        }
        g.imports.insert(key.clone(), ImportState::Starting);
        item
    };
    push(&app);
    let res = import_item(&app, &item).await;
    {
        let b = browser(&app);
        let mut g = b.inner.lock().unwrap();
        let state = match &res {
            Ok(rec) => {
                *g.imported.entry(item.kind).or_default() += 1;
                ImportState::Started {
                    recording_id: rec.id.clone(),
                }
            }
            Err(e) => ImportState::Failed { message: e.clone() },
        };
        g.imports.insert(key, state);
    }
    push(&app);
    if let Ok(rec) = &res {
        // The main window learns about the new recording from this event.
        let state = app.state::<AppState>();
        let db = state.db.lock().unwrap();
        crate::events::recording_updated(&app, &db, &rec.id);
    }
    res
}

async fn import_item(app: &AppHandle, item: &Found) -> CmdResult<Recording> {
    let url = Url::parse(&item.url).map_err(|e| e.to_string())?;
    let cookie = cookies_for(&site(app)?, url).await?;
    let mut opts = ImportUrlOptions {
        title: Some(item.name.clone()),
        cookie,
        media_ext: None,
    };
    match item.kind {
        FoundKind::Media => {
            let ext = match &item.ext {
                Some(e) => e.clone(),
                None => probe_ext(&item.url, &opts.cookie).await?,
            };
            opts.media_ext = Some(ext);
        }
        FoundKind::Bbb | FoundKind::Connect => {}
        FoundKind::Stream | FoundKind::Player => return Err("This one can't be imported.".into()),
    }
    remote_import::import_url(app.clone(), item.url.clone(), Some(opts)).await
}

/// The `Cookie` header the site view would send to `url`, HttpOnly cookies included. Read on
/// a blocking thread: on Windows, reading cookies on the main thread deadlocks.
async fn cookies_for(site: &Webview, url: Url) -> CmdResult<Option<String>> {
    let site = site.clone();
    let cookies = tauri::async_runtime::spawn_blocking(move || site.cookies_for_url(url))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("couldn't read the window's cookies: {e}"))?;
    Ok(page_media::cookie_header(
        cookies.iter().map(|c| (c.name(), c.value())),
    ))
}

/// The file type of a media link whose URL doesn't show it: ask the server for one byte.
async fn probe_ext(url: &str, cookie: &Option<String>) -> CmdResult<String> {
    use wwta_core::reqwest::header::{CONTENT_TYPE, RANGE};
    let client = wwta_core::models::http_client().map_err(|e| format!("{e:#}"))?;
    let auth = Auth {
        cookie: cookie.clone(),
    };
    let resp = auth
        .apply(client.get(url).header(RANGE, "bytes=0-0"))
        .send()
        .await
        .map_err(|_| "couldn't reach the server".to_string())?;
    if !resp.status().is_success() {
        return Err(format!("the server answered {}", resp.status()));
    }
    let ctype = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ctype.contains("text/html") {
        return Err(
            "the server sent a web page instead of a recording, probably a login page".into(),
        );
    }
    remote::ext_for_content_type(&ctype)
        .map(String::from)
        .or_else(|| remote::media_ext(resp.url()))
        .ok_or_else(|| format!("the link isn't a recording the app can read ({ctype})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_page_is_only_the_app_page() {
        for ok in [
            "tauri://localhost/browser-start.html",
            "http://tauri.localhost/browser-start.html",
            "http://localhost:1420/browser-start.html",
        ] {
            assert!(is_start_page(&Url::parse(ok).unwrap()), "{ok}");
        }
        for bad in [
            "tauri://localhost/index.html",
            "https://evil.example/browser-start.html",
            "http://tauri.localhost/browser.html",
        ] {
            assert!(!is_start_page(&Url::parse(bad).unwrap()), "{bad}");
        }
    }

    #[test]
    fn finder_script_is_filled_in() {
        let s = finder_script();
        assert!(!s.contains("__MEDIA_EXTS__"));
        assert!(s.contains("\"mp4\""));
    }
}
