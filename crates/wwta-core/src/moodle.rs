//! A client for Moodle's mobile web service, the API the official Moodle app uses, to find a
//! course's recordings: uploaded audio and video files, links to media, BigBlueButton
//! recordings and Adobe Connect recordings.
//!
//! The flow: [`check_site`] reads the site's public config (no sign-in), [`login`] trades a
//! username and password for a token at `/login/token.php`, and [`Client`] calls web service
//! functions with that token. [`list_course`] turns a course's contents into [`Item`]s grouped
//! by section.
//!
//! Some recordings are reachable only through Moodle's web pages, not the web service:
//! BigBlueButton playback links (`bbb_view.php`, in every version), the recording lists of the
//! pre-4.0 BigBlueButtonBN plugin and its renamed copies (`littleredbuttonbn`), and Adobe
//! Connect recordings (`mod_adobeconnect` has no web service functions). For those,
//! [`open_web_session`] turns the token into a short-lived web session with
//! `tool_mobile_get_autologin_key`, the same way the Moodle app opens a page in the browser.
//!
//! Tokens, private tokens, autologin keys and session cookies never go into error messages or
//! logs: request errors are stripped of their URL, and messages are written here.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use reqwest::Url;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::remote;

/// The web service the Moodle app signs in to. Sites with "mobile web services" on have it.
pub const MOBILE_SERVICE: &str = "moodle_mobile_app";

/// `core_useragent::is_moodle_app()` looks for this in the user agent;
/// `tool_mobile_get_autologin_key` refuses other callers (a guard against pages in a browser
/// asking for a key). It is added to that one request only.
const MOODLE_APP_UA: &str = concat!(
    "what-was-that-about/",
    env!("CARGO_PKG_VERSION"),
    " MoodleMobile"
);

// ------------------------------------------------------------------ errors

/// An error Moodle reported (`{exception, errorcode, message}` from the web service,
/// `{error, errorcode}` from `login/token.php`). `Display` is a plain sentence for the user.
#[derive(Debug, Clone)]
pub struct MoodleError {
    /// Moodle's error code, e.g. `invalidlogin`. Safe for telemetry.
    pub code: String,
    /// What to show.
    pub message: String,
}

impl std::fmt::Display for MoodleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MoodleError {}

impl MoodleError {
    fn new(code: &str, site_message: &str) -> Self {
        Self {
            code: code.to_string(),
            message: plain_message(code, site_message),
        }
    }
}

/// The Moodle error code behind an error, if it came from Moodle.
pub fn error_code(e: &anyhow::Error) -> Option<&str> {
    e.downcast_ref::<MoodleError>().map(|m| m.code.as_str())
}

/// Whether the saved token no longer works and the user must sign in again.
pub fn needs_sign_in(e: &anyhow::Error) -> bool {
    matches!(
        error_code(e),
        Some("invalidtoken" | "accessexception" | "invalidsesskey")
    )
}

/// A plain message for a Moodle error code; the site's own text for codes not listed.
fn plain_message(code: &str, site_message: &str) -> String {
    let m = match code {
        "invalidlogin" => "The username or password is wrong.",
        "enablewsdescription" | "webservicesnotenabled" => {
            "This site has web services turned off, so apps can't sign in to it. Ask the site's \
             administrators to turn on web services for mobile devices."
        }
        "servicenotavailable" => {
            "This site doesn't offer the Moodle app's service, so apps can't sign in to it. Ask \
             the site's administrators to turn on web services for mobile devices."
        }
        "sitemaintenance" => "The site is in maintenance mode. Try again later.",
        "noguest" => "Guest accounts can't sign in from an app.",
        "usernotconfirmed" => {
            "This account isn't confirmed yet. Open the link in the confirmation email first."
        }
        "passwordisexpired" | "forcepasswordchangenotice" => {
            "The site wants you to change your password. Sign in on the website, change it, then \
             sign in here with the new one."
        }
        "restoredaccountresetpassword" => {
            "This account was restored from a backup. Reset its password on the website first."
        }
        "usernotfullysetup" => {
            "Your profile on the site is missing required fields. Sign in on the website, fill \
             them in, then try again."
        }
        "sitepolicynotagreed" => {
            "You haven't accepted the site's policy yet. Sign in on the website, accept it, then \
             try again."
        }
        "invalidtoken" | "accessexception" => {
            "The site no longer accepts this app's sign-in. Sign in again."
        }
        "requireloginerror" | "errorcoursecontextnotvalid" | "invalidrecord" | "nopermissions" => {
            "You don't have access to this on the site."
        }
        "autologinkeygenerationlockout" => {
            "Moodle lets apps open a web session only once every 6 minutes, and one was opened \
             recently (perhaps by the Moodle app). Try again in a few minutes."
        }
        "apprequired" => "The site only gives web sessions to the Moodle app.",
        "invalidprivatetoken" => {
            "The site didn't accept the app's private token. Remove the site and sign in again."
        }
        "autologinnotallowedtoadmins" => {
            "Moodle doesn't give web sessions to site administrators' app sign-ins, so these \
             recordings can't be reached with an administrator account."
        }
        "httpsrequired" => {
            "The site doesn't use https, and Moodle gives web sessions to apps only over https."
        }
        _ if !site_message.trim().is_empty() => return strip_tags(site_message),
        _ => return format!("The site reported an error ({code})."),
    };
    m.to_string()
}

/// Strip the URL from a request error: Moodle file and session URLs carry tokens and keys.
fn net_err(e: reqwest::Error, host: &str) -> anyhow::Error {
    let e = e.without_url();
    if e.is_timeout() {
        anyhow!("{host} didn't answer in time")
    } else if e.is_connect() {
        anyhow!("couldn't connect to {host}")
    } else {
        anyhow!("couldn't reach {host}: {e}")
    }
}

// ------------------------------------------------------------------ site address

/// A Moodle site address as the user typed it, cleaned up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteAddress {
    /// The site's root, without a trailing slash: `https://moodle.example.edu/moodle`.
    pub url: String,
    /// Whether the user typed `http://` or `https://` (if not, `https` is tried, then `http`).
    pub scheme_given: bool,
    /// A course id, when a course page's address was pasted (`/course/view.php?id=263`).
    pub course_id: Option<i64>,
}

/// First path segments of Moodle's own pages: everything from one of these on is cut off.
const MOODLE_PATHS: &[&str] = &[
    "admin",
    "auth",
    "badges",
    "blocks",
    "calendar",
    "cohort",
    "course",
    "draftfile.php",
    "enrol",
    "files",
    "grade",
    "index.php",
    "lib",
    "local",
    "login",
    "message",
    "mod",
    "my",
    "pluginfile.php",
    "question",
    "report",
    "search",
    "tag",
    "theme",
    "tokenpluginfile.php",
    "user",
    "webservice",
];

/// Turn what the user typed (`portal.example.org`, `https://x.org/moodle/login/index.php`,
/// a pasted course URL) into the site's root address.
pub fn normalize_address(input: &str) -> Result<SiteAddress> {
    let s = input.trim();
    if s.is_empty() {
        bail!("Type your Moodle site's address.");
    }
    let scheme_given = s.contains("://");
    let full = if scheme_given {
        s.to_string()
    } else {
        format!("https://{s}")
    };
    let mut u = Url::parse(&full).map_err(|_| anyhow!("That isn't a web address."))?;
    if !matches!(u.scheme(), "http" | "https") {
        bail!("The address must start with http:// or https://.");
    }
    if u.host_str().is_none_or(|h| h.is_empty()) {
        bail!("That isn't a web address.");
    }
    let segs: Vec<String> = u
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).map(String::from).collect())
        .unwrap_or_default();
    let course_id =
        (segs.len() >= 2 && segs[segs.len() - 2] == "course" && segs[segs.len() - 1] == "view.php")
            .then(|| {
                u.query_pairs()
                    .find(|(k, _)| k == "id")
                    .and_then(|(_, v)| v.parse::<i64>().ok())
            })
            .flatten();
    let keep = segs
        .iter()
        .position(|p| {
            MOODLE_PATHS.contains(&p.to_ascii_lowercase().as_str()) || p.ends_with(".php")
        })
        .unwrap_or(segs.len());
    let path = segs[..keep].join("/");
    u.set_path(&format!("/{path}"));
    u.set_query(None);
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    Ok(SiteAddress {
        url: u.as_str().trim_end_matches('/').to_string(),
        scheme_given,
        course_id,
    })
}

// ------------------------------------------------------------------ site check

/// How the site signs users in to the app (`typeoflogin` in the public config).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LoginKind {
    /// 1: username and password inside the app.
    App,
    /// 2: in the system browser (single sign-on).
    Browser,
    /// 3: in a browser embedded in the app (single sign-on).
    Embedded,
    Unknown,
}

impl LoginKind {
    fn from_code(n: i64) -> Self {
        match n {
            1 => Self::App,
            2 => Self::Browser,
            3 => Self::Embedded,
            _ => Self::Unknown,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Browser => "browser",
            Self::Embedded => "embedded",
            Self::Unknown => "unknown",
        }
    }
}

/// What a site's public config says, for the "add a site" step.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteCheck {
    /// The site's root address as the site itself reports it.
    pub url: String,
    pub site_name: String,
    /// Web services and the mobile service are both on.
    pub mobile_service: bool,
    pub login: LoginKind,
    pub maintenance: bool,
    pub https: bool,
    /// From a pasted course address.
    pub course_id: Option<i64>,
    /// The site lets users sign in with an email address instead of a username.
    pub login_via_email: bool,
    /// Names of the single sign-on providers the login page offers (Google, Microsoft…).
    pub identity_providers: Vec<String>,
    /// Why the app can't sign in, when it can't. `None` means go ahead.
    pub problem: Option<String>,
    /// Something to know that doesn't stop sign-in (no https).
    pub warning: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PublicConfig {
    wwwroot: String,
    httpswwwroot: String,
    sitename: String,
    enablewebservices: i64,
    enablemobilewebservice: i64,
    maintenanceenabled: i64,
    typeoflogin: i64,
    authloginviaemail: i64,
    identityproviders: Vec<IdentityProvider>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct IdentityProvider {
    name: String,
}

/// Read the site's public config (`tool_mobile_get_public_config`, no sign-in needed) and say
/// whether the app can sign in, and how.
pub async fn check_site(input: &str) -> Result<SiteCheck> {
    let addr = normalize_address(input)?;
    let client = crate::models::http_client()?;
    let config = match public_config(&client, &addr.url).await {
        Ok(c) => c,
        // "portal.example.org" typed without a scheme: try plain http before giving up
        Err(e) if !addr.scheme_given && e.downcast_ref::<MoodleError>().is_none() => {
            let http = addr.url.replacen("https://", "http://", 1);
            public_config(&client, &http).await.map_err(|_| e)?
        }
        Err(e) => return Err(e),
    };
    let reported = [&config.httpswwwroot, &config.wwwroot]
        .into_iter()
        .find(|u| u.starts_with("https://") || u.starts_with("http://"))
        .map(|u| u.trim_end_matches('/').to_string());
    let url = reported.unwrap_or(addr.url.clone());
    let https = url.starts_with("https://");
    let login = LoginKind::from_code(config.typeoflogin);
    let mobile_service = config.enablewebservices == 1 && config.enablemobilewebservice == 1;
    let problem = if !mobile_service {
        Some(
            "This site has the Moodle app's service turned off, so other apps can't sign in to \
             it. Ask the site's administrators to turn on web services for mobile devices."
                .to_string(),
        )
    } else if config.maintenanceenabled == 1 {
        Some("The site is in maintenance mode. Try again later.".to_string())
    } else if login != LoginKind::App {
        Some(
            "This site signs you in on a web page (single sign-on) rather than with a username \
             and password typed into the app. What Was That About can't sign in to such sites \
             yet; download the recordings from the website and drop them onto the app instead."
                .to_string(),
        )
    } else {
        None
    };
    let warning = (!https).then(|| {
        "This site doesn't use https: your password travels unencrypted, and BigBlueButton and \
         Adobe Connect recordings can't be reached (Moodle opens web sessions for apps only over \
         https)."
            .to_string()
    });
    Ok(SiteCheck {
        url,
        site_name: strip_tags(&config.sitename),
        mobile_service,
        login,
        maintenance: config.maintenanceenabled == 1,
        https,
        course_id: addr.course_id,
        login_via_email: config.authloginviaemail == 1,
        identity_providers: config
            .identityproviders
            .into_iter()
            .map(|p| p.name)
            .filter(|n| !n.is_empty())
            .collect(),
        problem,
        warning,
    })
}

async fn public_config(client: &reqwest::Client, base: &str) -> Result<PublicConfig> {
    let host = host_of(base);
    let resp = client
        .post(format!("{base}/lib/ajax/service-nologin.php?info=tool_mobile_get_public_config"))
        .json(&serde_json::json!([{ "index": 0, "methodname": "tool_mobile_get_public_config", "args": {} }]))
        .send()
        .await
        .map_err(|e| net_err(e, &host))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| net_err(e, &host))?;
    let not_moodle = || {
        anyhow!(
            "{host} doesn't look like a Moodle site, or it is older than Moodle 3.2 (the server \
             answered {status})."
        )
    };
    let v: Value = serde_json::from_str(&text).map_err(|_| not_moodle())?;
    let first = v.get(0).ok_or_else(not_moodle)?;
    if first["error"].as_bool() == Some(true) {
        let ex = &first["exception"];
        let code = ex["errorcode"].as_str().unwrap_or("unknown");
        if code == "servicenotavailable" || code == "invalidrecord" {
            bail!("{host} is a Moodle site, but too old for the app's sign-in (it needs Moodle 3.2 or later).");
        }
        return Err(MoodleError::new(code, ex["message"].as_str().unwrap_or("")).into());
    }
    serde_json::from_value(first["data"].clone()).map_err(|_| not_moodle())
}

fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(String::from))
        .unwrap_or_else(|| "the site".into())
}

// ------------------------------------------------------------------ login

/// What `/login/token.php` gives back. Keep these; never keep the password.
#[derive(Clone, Deserialize)]
pub struct Token {
    pub token: String,
    /// Sent only over https and only to non-administrators. Needed for web sessions.
    #[serde(default, rename = "privatetoken")]
    pub private_token: Option<String>,
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

/// Sign in with a username and password for the Moodle app's service.
pub async fn login(site: &str, username: &str, password: &str) -> Result<Token> {
    let host = host_of(site);
    let client = crate::models::http_client()?;
    let resp = client
        .post(format!("{site}/login/token.php"))
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(form(&[
            ("username", username.trim()),
            ("password", password),
            ("service", MOBILE_SERVICE),
        ]))
        .send()
        .await
        .map_err(|e| net_err(e, &host))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| net_err(e, &host))?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|_| anyhow!("{host} didn't answer the sign-in like a Moodle site ({status})."))?;
    if let Some(code) = v["errorcode"].as_str() {
        let msg = v["error"].as_str().or(v["message"].as_str()).unwrap_or("");
        return Err(MoodleError::new(code, msg).into());
    }
    if let Some(msg) = v["error"].as_str() {
        return Err(MoodleError::new("unknown", msg).into());
    }
    let token: Token = serde_json::from_value(v)
        .map_err(|_| anyhow!("{host} answered the sign-in without a token."))?;
    if token.token.is_empty() {
        bail!("{host} answered the sign-in without a token.");
    }
    Ok(Token {
        private_token: token.private_token.filter(|t| !t.is_empty()),
        ..token
    })
}

/// `application/x-www-form-urlencoded` body.
fn form(pairs: &[(&str, &str)]) -> String {
    let mut u = Url::parse("http://x/").expect("static url");
    {
        let mut q = u.query_pairs_mut();
        for (k, v) in pairs {
            q.append_pair(k, v);
        }
    }
    u.query().unwrap_or("").to_string()
}

// ------------------------------------------------------------------ web service client

/// `core_webservice_get_site_info`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SiteInfo {
    pub sitename: String,
    pub username: String,
    pub fullname: String,
    pub userid: i64,
    pub siteurl: String,
    /// "4.4.3 (Build: 20240916)".
    pub release: String,
    /// "2024042203.04".
    #[serde(deserialize_with = "string_or_number")]
    pub version: String,
    pub functions: Vec<SiteFunction>,
    /// 1 when the web service may download files.
    pub downloadfiles: i64,
    pub userissiteadmin: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SiteFunction {
    pub name: String,
}

impl SiteInfo {
    pub fn has_function(&self, name: &str) -> bool {
        self.functions.iter().any(|f| f.name == name)
    }
    /// "4.4", "3.8", from the release string; for coarse telemetry.
    pub fn major_version(&self) -> String {
        let mut it = self.release.split(|c: char| !c.is_ascii_digit());
        match (it.next(), it.next()) {
            (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => format!("{a}.{b}"),
            _ => "unknown".into(),
        }
    }
}

fn string_or_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    })
}

/// A course from `core_enrol_get_users_courses`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all(serialize = "camelCase"))]
pub struct Course {
    pub id: i64,
    pub fullname: String,
    pub shortname: String,
    /// Moodle 3.2+.
    pub displayname: Option<String>,
    pub visible: Option<i64>,
    /// Unix seconds; 0 when unset.
    pub startdate: Option<i64>,
    pub enddate: Option<i64>,
    pub lastaccess: Option<i64>,
    /// Hidden from the user's dashboard (Moodle 3.6+).
    pub hidden: Option<bool>,
}

/// A course section from `core_course_get_contents`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Section {
    pub id: i64,
    pub name: String,
    pub section: i64,
    pub modules: Vec<Module>,
}

/// An activity or resource ("course module").
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Module {
    /// The course module id (`cmid`), as in `mod/<modname>/view.php?id=`.
    pub id: i64,
    pub name: String,
    /// The activity's own id (e.g. the BigBlueButton room id).
    pub instance: i64,
    pub modname: String,
    /// The activity's page.
    pub url: Option<String>,
    pub uservisible: Option<bool>,
    /// HTML shown on the course page (labels, and activities set to show their description).
    pub description: Option<String>,
    pub contents: Vec<Content>,
}

/// A file or link of a module.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Content {
    /// "file", "url" or "content".
    #[serde(rename = "type")]
    pub kind: String,
    pub filename: String,
    pub filepath: Option<String>,
    pub filesize: Option<u64>,
    pub fileurl: Option<String>,
    pub timecreated: Option<i64>,
    pub timemodified: Option<i64>,
    pub mimetype: Option<String>,
}

/// An autologin key for one web session (`tool_mobile_get_autologin_key`).
#[derive(Clone, Deserialize)]
pub struct AutologinKey {
    pub key: String,
    pub autologinurl: String,
}

/// Calls web service functions on one site with a token.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    site: String,
    host: String,
    token: String,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "moodle::Client({})", self.host)
    }
}

impl Client {
    pub fn new(site: &str, token: &str) -> Result<Self> {
        let site = site.trim_end_matches('/').to_string();
        Ok(Self {
            http: crate::models::http_client()?,
            host: host_of(&site),
            site,
            token: token.to_string(),
        })
    }

    pub fn site(&self) -> &str {
        &self.site
    }

    /// Call a web service function. `args` are already in Moodle's form encoding
    /// (`courseids[0]`, `options[0][name]`…).
    pub async fn call<T: DeserializeOwned>(
        &self,
        function: &str,
        args: &[(&str, String)],
    ) -> Result<T> {
        self.call_as(function, args, None).await
    }

    async fn call_as<T: DeserializeOwned>(
        &self,
        function: &str,
        args: &[(&str, String)],
        user_agent: Option<&str>,
    ) -> Result<T> {
        let mut pairs: Vec<(&str, &str)> = vec![("wstoken", &self.token)];
        pairs.extend(args.iter().map(|(k, v)| (*k, v.as_str())));
        let mut req = self
            .http
            .post(format!(
                "{}/webservice/rest/server.php?moodlewsrestformat=json&wsfunction={function}",
                self.site
            ))
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(form(&pairs));
        if let Some(ua) = user_agent {
            req = req.header(reqwest::header::USER_AGENT, ua);
        }
        let resp = req.send().await.map_err(|e| net_err(e, &self.host))?;
        let status = resp.status();
        let text = resp.text().await.map_err(|e| net_err(e, &self.host))?;
        let v: Value = serde_json::from_str(&text).map_err(|_| {
            anyhow!(
                "{} answered {function} with something other than JSON ({status}).",
                self.host
            )
        })?;
        if let Some(code) = v.get("errorcode").and_then(Value::as_str) {
            if v.get("exception").is_some() || v.get("message").is_some() {
                let msg = v["message"].as_str().unwrap_or("");
                return Err(MoodleError::new(code, msg).into());
            }
        }
        serde_json::from_value(v).with_context(|| format!("unexpected answer from {function}"))
    }

    pub async fn site_info(&self) -> Result<SiteInfo> {
        self.call("core_webservice_get_site_info", &[]).await
    }

    pub async fn courses(&self, user_id: i64) -> Result<Vec<Course>> {
        self.call(
            "core_enrol_get_users_courses",
            &[("userid", user_id.to_string())],
        )
        .await
    }

    pub async fn course_contents(&self, course_id: i64) -> Result<Vec<Section>> {
        self.call(
            "core_course_get_contents",
            &[("courseid", course_id.to_string())],
        )
        .await
    }

    /// `mod_<modname>_get_recordings` (core BigBlueButton, Moodle 4.0+).
    pub async fn bbb_recordings(&self, modname: &str, instance: i64) -> Result<Vec<BbbRecording>> {
        let v: Value = self
            .call(
                &format!("mod_{modname}_get_recordings"),
                &[(&format!("{modname}id"), instance.to_string())],
            )
            .await?;
        parse_bbb_recordings(&v)
    }

    /// One autologin key. Moodle allows one per user every 6 minutes.
    pub async fn autologin_key(&self, private_token: &str) -> Result<AutologinKey> {
        self.call_as(
            "tool_mobile_get_autologin_key",
            &[("privatetoken", private_token.to_string())],
            Some(MOODLE_APP_UA),
        )
        .await
    }

    /// The address a stored file can be downloaded from with the token, or `None` when the
    /// URL is not one of this site's files (the token must never go to another host).
    pub fn file_download_url(&self, fileurl: &str) -> Option<String> {
        let site = Url::parse(&self.site).ok()?;
        let mut u = Url::parse(fileurl).ok()?;
        if !same_origin(&u, &site) {
            return None;
        }
        let path = u.path().to_string();
        let base = site.path().trim_end_matches('/');
        let rest = path.strip_prefix(base)?;
        let rest = if let Some(r) = rest.strip_prefix("/pluginfile.php/") {
            format!("/webservice/pluginfile.php/{r}")
        } else if rest.starts_with("/webservice/pluginfile.php/") {
            rest.to_string()
        } else {
            return None;
        };
        u.set_path(&format!("{base}{rest}"));
        let pairs: Vec<(String, String)> = u
            .query_pairs()
            .filter(|(k, _)| k != "token")
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        u.query_pairs_mut()
            .clear()
            .extend_pairs(pairs)
            .append_pair("token", &self.token);
        Some(u.to_string())
    }
}

// ------------------------------------------------------------------ BigBlueButton (4.0+)

/// One recording from `mod_bigbluebuttonbn_get_recordings`, or scraped from an older plugin's
/// recording table.
#[derive(Debug, Clone, PartialEq)]
pub struct BbbRecording {
    /// The recording's id in Moodle (`rid` in the playback link).
    pub id: String,
    pub name: String,
    /// Unix seconds.
    pub start: Option<i64>,
    pub duration_sec: Option<f64>,
    /// The chosen playback link: Moodle's `bbb_view.php?action=play…`, which redirects to the
    /// BigBlueButton server for a signed-in user.
    pub play_url: String,
    /// The playback format of that link ("video", "presentation", …).
    pub format: String,
}

/// Rows of `tabledata.data`, a JSON string (4.0+), or of the old plugin's AJAX answer.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct BbbRow {
    playback: String,
    recording: String,
    #[serde(deserialize_with = "lenient_f64")]
    date: Option<f64>,
    #[serde(deserialize_with = "lenient_f64")]
    duration: Option<f64>,
}

fn lenient_f64<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

fn parse_bbb_recordings(v: &Value) -> Result<Vec<BbbRecording>> {
    if v["status"].as_bool() == Some(false) || v.get("tabledata").is_none() {
        let warning = v["warnings"].as_array().and_then(|w| w.first());
        // a room set up without recordings: nothing to list, nothing went wrong
        if warning.and_then(|w| w["warningcode"].as_str())
            == Some("instanceprofilewithoutrecordings")
        {
            return Ok(vec![]);
        }
        let why = warning
            .and_then(|w| w["message"].as_str())
            .unwrap_or("the activity has no recordings list");
        bail!("{}", strip_tags(why));
    }
    let data = &v["tabledata"]["data"];
    let rows: Vec<BbbRow> = match data {
        Value::String(s) if s.trim().is_empty() => vec![],
        Value::String(s) => serde_json::from_str(s).context("unreadable recordings table")?,
        Value::Array(_) => {
            serde_json::from_value(data.clone()).context("unreadable recordings table")?
        }
        _ => vec![],
    };
    Ok(rows.into_iter().filter_map(bbb_from_row).collect())
}

fn bbb_from_row(row: BbbRow) -> Option<BbbRecording> {
    let (play_url, format, rid) = best_playback(&row.playback)?;
    let name = cell_text(&row.recording);
    Some(BbbRecording {
        id: rid,
        name,
        // BigBlueButton start times are in milliseconds
        start: row.date.filter(|d| *d > 0.0).map(|d| (d / 1000.0) as i64),
        // playback "length" is in minutes
        duration_sec: row.duration.filter(|d| *d > 0.0).map(|m| m * 60.0),
        play_url,
        format,
    })
}

/// Playback formats in order of preference: the ones with the class's audio first.
const PLAYBACK_ORDER: &[&str] = &["video", "presentation", "podcast", "screenshare"];

/// The preferred `bbb_view.php?action=play` link in a playback cell: (url, format, rid).
fn best_playback(html: &str) -> Option<(String, String, String)> {
    let mut found: Vec<(String, String, String)> = play_links(html);
    found.sort_by_key(|(_, fmt, _)| {
        PLAYBACK_ORDER
            .iter()
            .position(|p| p == fmt)
            .unwrap_or(PLAYBACK_ORDER.len())
    });
    found
        .into_iter()
        .find(|(_, fmt, _)| !matches!(fmt.as_str(), "statistics" | "notes"))
}

/// Every `bbb_view.php?action=play` link in some HTML (`href` in 4.x, `data-href` in the old
/// plugin): (url, format, rid).
fn play_links(html: &str) -> Vec<(String, String, String)> {
    static ATTR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:data-href|href)\s*=\s*["']([^"']*bbb_view\.php\?[^"']*)["']"#).unwrap()
    });
    let mut out = vec![];
    for c in ATTR.captures_iter(html) {
        let url = decode_entities(&c[1]);
        let Ok(u) = Url::parse(&url) else { continue };
        let q: HashMap<String, String> = u
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        if q.get("action").map(String::as_str) != Some("play") {
            continue;
        }
        let (Some(rid), Some(fmt)) = (q.get("rid"), q.get("rtype")) else {
            continue;
        };
        if !out
            .iter()
            .any(|(u2, _, _): &(String, String, String)| *u2 == url)
        {
            out.push((url, fmt.clone(), rid.clone()));
        }
    }
    out
}

// ------------------------------------------------------------------ web sessions

/// A Moodle web session opened from the token: a `MoodleSession` cookie.
#[derive(Clone)]
pub struct WebSession {
    cookie: String,
    pub opened: std::time::Instant,
}

impl std::fmt::Debug for WebSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WebSession(<redacted>)")
    }
}

impl WebSession {
    /// The `Cookie` header value. Only for requests to the same site.
    pub fn cookie(&self) -> &str {
        &self.cookie
    }
}

fn no_redirect_client() -> Result<reqwest::Client> {
    crate::ensure_crypto_provider();
    Ok(reqwest::Client::builder()
        .user_agent(concat!("what-was-that-about/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(60))
        .build()?)
}

/// Open a web session as the signed-in user: `tool_mobile_get_autologin_key`, then
/// `admin/tool/mobile/autologin.php`, keeping the session cookie it sets. Needs the private
/// token, https, a non-administrator account, and at most one call per 6 minutes per user.
pub async fn open_web_session(
    client: &Client,
    user_id: i64,
    private_token: Option<&str>,
) -> Result<WebSession> {
    let Some(private_token) = private_token else {
        bail!(
            "The site didn't give the app a private token at sign-in (Moodle sends it only over \
             https and only to non-administrators), so the app can't open its web pages."
        );
    };
    let key = client.autologin_key(private_token).await?;
    let mut u =
        Url::parse(&key.autologinurl).context("the site sent an unusable autologin address")?;
    let site = Url::parse(&client.site)?;
    if !same_origin(&u, &site) {
        bail!("the site sent an autologin address on another host");
    }
    u.query_pairs_mut()
        .append_pair("userid", &user_id.to_string())
        .append_pair("key", &key.key)
        .append_pair("urltogo", &format!("{}/", client.site));
    let http = no_redirect_client()?;
    let resp = http
        .get(u)
        .send()
        .await
        .map_err(|e| net_err(e, &client.host))?;
    let mut cookies: BTreeMap<String, String> = BTreeMap::new();
    for v in resp.headers().get_all(reqwest::header::SET_COOKIE) {
        let Ok(s) = v.to_str() else { continue };
        let Some((name, value)) = s.split(';').next().and_then(|kv| kv.split_once('=')) else {
            continue;
        };
        let name = name.trim();
        if name.starts_with("MoodleSession") {
            // the last one wins: Moodle replaces the session id when it logs the user in
            if value.is_empty() || value == "deleted" {
                cookies.remove(name);
            } else {
                cookies.insert(name.to_string(), value.trim().to_string());
            }
        }
    }
    let location = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|l| l.to_str().ok())
        .unwrap_or("")
        .to_string();
    if !resp.status().is_redirection() || location.contains("/login/") || cookies.is_empty() {
        let body = resp.text().await.unwrap_or_default();
        if let Some(msg) = html_error(&body) {
            bail!("The site refused to open a web session for the app: {msg}");
        }
        bail!("The site refused to open a web session for the app.");
    }
    let cookie = cookies
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    Ok(WebSession {
        cookie,
        opened: std::time::Instant::now(),
    })
}

/// Moodle's error box text from an error page, if any.
fn html_error(body: &str) -> Option<String> {
    static ERR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?s)class="errormessage"[^>]*>(.*?)</"#).unwrap());
    ERR.captures(body)
        .map(|c| strip_tags(&c[1]))
        .filter(|s| !s.is_empty())
}

/// Same scheme, host and port: the only place the token or the web session may go. A
/// teacher-written `http://` link to the site's own host must not get them in the clear.
fn same_origin(u: &Url, site: &Url) -> bool {
    u.scheme() == site.scheme()
        && u.host_str() == site.host_str()
        && u.port_or_known_default() == site.port_or_known_default()
}

/// What a session GET gave back.
enum Fetched {
    Page(String),
    Redirect(String),
}

async fn session_get(client: &Client, session: &WebSession, url: &str) -> Result<Fetched> {
    let site = Url::parse(&client.site)?;
    let u = Url::parse(url).context("not a valid link")?;
    if !same_origin(&u, &site) {
        bail!("refusing to send the session to another address");
    }
    let http = no_redirect_client()?;
    let resp = http
        .get(u.clone())
        .header(reqwest::header::COOKIE, session.cookie())
        .send()
        .await
        .map_err(|e| net_err(e, &client.host))?;
    if resp.status().is_redirection() {
        let loc = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|l| l.to_str().ok())
            .unwrap_or("");
        let abs = u.join(loc).map(|l| l.to_string()).unwrap_or_default();
        if abs.contains("/login/index.php") {
            bail!(SessionExpired);
        }
        return Ok(Fetched::Redirect(abs));
    }
    if !resp.status().is_success() {
        bail!("the site answered {}", resp.status());
    }
    Ok(Fetched::Page(
        resp.text().await.map_err(|e| net_err(e, &client.host))?,
    ))
}

/// The web session ended (Moodle sent the login page).
#[derive(Debug)]
pub struct SessionExpired;

impl std::fmt::Display for SessionExpired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the site's web session ended")
    }
}

impl std::error::Error for SessionExpired {}

pub fn is_session_expired(e: &anyhow::Error) -> bool {
    e.downcast_ref::<SessionExpired>().is_some()
}

/// Follow one Moodle link that redirects to the recording (`bbb_view.php?action=play…`,
/// `mod/adobeconnect/joinrecording.php?…`) and return where it points. Moodle logs this as a
/// view of the recording, so it is done only for recordings being imported.
pub async fn resolve_play_link(client: &Client, session: &WebSession, url: &str) -> Result<String> {
    match session_get(client, session, url).await? {
        Fetched::Redirect(to) => {
            let site = Url::parse(&client.site)?;
            let t = Url::parse(&to).context("the site sent an unusable playback address")?;
            if t.host_str() == site.host_str() && t.path().contains("/mod/") {
                bail!("Moodle didn't give a playback link for this recording (it may have been deleted or not published).");
            }
            Ok(to)
        }
        Fetched::Page(body) => match html_error(&body) {
            Some(msg) => bail!("{msg}"),
            None => bail!("Moodle didn't redirect to the recording."),
        },
    }
}

/// Recordings of a pre-4.0 BigBlueButtonBN activity (or a renamed copy such as
/// `littleredbuttonbn`), read from its page: the recording table in the page itself, or the
/// AJAX answer that fills it.
pub async fn scrape_old_bbb(
    client: &Client,
    session: &WebSession,
    module: &Module,
) -> Result<Vec<BbbRecording>> {
    let base = format!("{}/mod/{}", client.site, module.modname);
    let page = match session_get(
        client,
        session,
        &format!("{base}/view.php?id={}", module.id),
    )
    .await?
    {
        Fetched::Page(p) => p,
        Fetched::Redirect(_) => bail!("the activity's page redirected elsewhere"),
    };
    let from_page = old_bbb_rows_from_html(&page);
    if !from_page.is_empty() {
        return Ok(from_page);
    }
    static SESSKEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""sesskey"\s*:\s*"([A-Za-z0-9]+)""#).unwrap());
    let Some(sesskey) = SESSKEY.captures(&page).map(|c| c[1].to_string()) else {
        bail!("couldn't read the activity's page");
    };
    let mut ajax = Url::parse(&format!("{base}/bbb_ajax.php"))?;
    ajax.query_pairs_mut()
        .append_pair("sesskey", &sesskey)
        .append_pair("callback", "wwta")
        .append_pair("id", &module.instance.to_string())
        .append_pair("action", "recording_list_table");
    let body = match session_get(client, session, ajax.as_str()).await? {
        Fetched::Page(p) => p,
        Fetched::Redirect(_) => bail!("the recordings list redirected elsewhere"),
    };
    parse_old_bbb_ajax(&body)
}

/// The JSONP answer of the old plugin's `bbb_ajax.php?action=recording_list_table`:
/// `wwta({…, "data": {"columns": […], "data": [rows]}});`.
fn parse_old_bbb_ajax(body: &str) -> Result<Vec<BbbRecording>> {
    let start = body.find('(').context("unexpected recordings list")?;
    let end = body.rfind(')').context("unexpected recordings list")?;
    let v: Value =
        serde_json::from_str(&body[start + 1..end]).context("unexpected recordings list")?;
    let rows = &v["data"]["data"];
    let rows: Vec<BbbRow> = if rows.is_array() {
        serde_json::from_value(rows.clone()).context("unexpected recordings list")?
    } else {
        vec![]
    };
    Ok(rows.into_iter().filter_map(bbb_from_row).collect())
}

/// The old plugin's plain HTML recording table (the "recordings as HTML" option): one `<tr>` per
/// recording, the name in the second cell.
fn old_bbb_rows_from_html(page: &str) -> Vec<BbbRecording> {
    let mut out: Vec<BbbRecording> = vec![];
    for row in page.split("<tr").skip(1) {
        let Some((play_url, format, rid)) = best_playback(row) else {
            continue;
        };
        if out.iter().any(|r| r.id == rid) {
            continue;
        }
        let name = row.split("<td").nth(2).map(cell_text).unwrap_or_default();
        out.push(BbbRecording {
            id: rid,
            name,
            start: None,
            duration_sec: None,
            play_url,
            format,
        });
    }
    out
}

/// An Adobe Connect recording listed on a `mod_adobeconnect` activity page.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectRecording {
    /// The recording's sco id (`recording=` in the link).
    pub id: String,
    pub name: String,
    /// `joinrecording.php?…`, which signs in to Connect and redirects to the recording with a
    /// `?session=` for it.
    pub join_url: String,
}

pub async fn scrape_connect(
    client: &Client,
    session: &WebSession,
    module: &Module,
) -> Result<Vec<ConnectRecording>> {
    let base = format!("{}/mod/{}/", client.site, module.modname);
    let page =
        match session_get(client, session, &format!("{base}view.php?id={}", module.id)).await? {
            Fetched::Page(p) => p,
            Fetched::Redirect(_) => bail!("the activity's page redirected elsewhere"),
        };
    Ok(connect_links(&base, &page))
}

fn connect_links(base: &str, page: &str) -> Vec<ConnectRecording> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?s)<a\b[^>]*href\s*=\s*["']([^"']*joinrecording\.php\?[^"']*)["'][^>]*>(.*?)</a>"#,
        )
        .unwrap()
    });
    let Ok(base) = Url::parse(base) else {
        return vec![];
    };
    let mut out: Vec<ConnectRecording> = vec![];
    for c in LINK.captures_iter(page) {
        let Ok(u) = base.join(&decode_entities(&c[1])) else {
            continue;
        };
        let Some(id) = u
            .query_pairs()
            .find(|(k, _)| k == "recording")
            .map(|(_, v)| v.into_owned())
        else {
            continue;
        };
        if out.iter().any(|r| r.id == id) {
            continue;
        }
        out.push(ConnectRecording {
            id,
            name: strip_tags(&c[2]),
            join_url: u.to_string(),
        });
    }
    out
}

// ------------------------------------------------------------------ recordings in a course

/// What kind of recording an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    /// A file uploaded to the course (resource, folder, page, or embedded in a label).
    File,
    /// A link (URL activity) straight to a media file.
    MediaLink,
    YouTube,
    Aparat,
    BigBlueButton,
    AdobeConnect,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::MediaLink => "media_link",
            Self::YouTube => "youtube",
            Self::Aparat => "aparat",
            Self::BigBlueButton => "bigbluebutton",
            Self::AdobeConnect => "adobe_connect",
        }
    }
}

/// How an item is fetched. Never sent to the UI: it holds addresses that need the token or
/// the web session.
#[derive(Debug, Clone, PartialEq)]
pub enum Fetch {
    /// Download this URL as a media file with this extension; `token` adds the web service
    /// token (only for this site's own files).
    Media {
        url: String,
        ext: String,
        token: bool,
    },
    /// Hand this link to `import_url` as it is (BigBlueButton or Adobe Connect server links).
    Link { url: String },
    /// A Moodle page that redirects to the recording for a signed-in user; resolve it with a
    /// web session, then import where it points.
    Resolve { url: String },
    /// Listed, but can't be imported.
    None,
}

/// One recording found in a course.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// Stable id within the site, used to remember what was imported:
    /// `file:<cmid>:<path>`, `link:<cmid>`, `bbb:<cmid>:<recording id>`,
    /// `connect:<cmid>:<sco id>`, `embed:<cmid>:<path>`.
    pub id: String,
    /// The activity's course module id.
    pub cmid: i64,
    /// The activity's name.
    pub activity: String,
    /// Title for the recording in the library.
    pub title: String,
    pub kind: ItemKind,
    /// The activity's page on the site, to open in a browser.
    pub web_url: Option<String>,
    pub mime_type: Option<String>,
    /// Bytes, when known.
    pub size: Option<u64>,
    /// Unix seconds: when the file was added, or when the class was recorded.
    pub date: Option<i64>,
    pub duration_sec: Option<f64>,
    pub importable: bool,
    /// Why it can't be imported, or something to know about it.
    pub note: Option<String>,
    /// The library recording made from this item before, if any (filled in by the app).
    pub recording_id: Option<String>,
    #[serde(skip)]
    pub fetch: Fetch,
}

/// A section of the course with the recordings in it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseSection {
    pub id: i64,
    /// Position in the course (0 is the general section at the top).
    pub number: i64,
    pub name: String,
    pub items: Vec<Item>,
}

/// A course's recordings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseRecordings {
    pub course_id: i64,
    /// Only sections that have recordings, in course order.
    pub sections: Vec<CourseSection>,
    /// Problems that hid some recordings (a web session that couldn't be opened…).
    pub notices: Vec<String>,
}

/// Opens the web session lazily, at most once per listing or import.
pub struct SessionSlot<'a> {
    client: &'a Client,
    user_id: i64,
    private_token: Option<&'a str>,
    session: Option<WebSession>,
    error: Option<String>,
    /// A fresh session was opened (the caller may cache it).
    pub opened: bool,
}

impl<'a> SessionSlot<'a> {
    pub fn new(
        client: &'a Client,
        user_id: i64,
        private_token: Option<&'a str>,
        cached: Option<WebSession>,
    ) -> Self {
        Self {
            client,
            user_id,
            private_token,
            session: cached,
            error: None,
            opened: false,
        }
    }

    pub async fn get(&mut self) -> Result<WebSession> {
        if let Some(s) = &self.session {
            return Ok(s.clone());
        }
        if let Some(e) = &self.error {
            bail!("{e}");
        }
        match open_web_session(self.client, self.user_id, self.private_token).await {
            Ok(s) => {
                self.session = Some(s.clone());
                self.opened = true;
                Ok(s)
            }
            Err(e) => {
                self.error = Some(e.to_string());
                Err(e)
            }
        }
    }

    /// Forget a session the site ended, so the next `get` opens another.
    pub fn expire(&mut self) {
        self.session = None;
    }

    pub fn session(&self) -> Option<WebSession> {
        self.session.clone()
    }
}

/// Activity types that hold BigBlueButton rooms: the core module and renamed copies of the old
/// plugin (`littleredbuttonbn` is the BigBlueButtonBN 2.4 plugin with its names replaced).
fn is_bbb_module(modname: &str) -> bool {
    matches!(
        modname,
        "bigbluebuttonbn" | "littleredbuttonbn" | "bigbluebutton"
    )
}

/// List a course's recordings. Web pages are read only for BigBlueButton rooms on sites without
/// the 4.0 web service function and for Adobe Connect activities.
pub async fn list_course(
    client: &Client,
    info: &SiteInfo,
    course_id: i64,
    session: &mut SessionSlot<'_>,
) -> Result<CourseRecordings> {
    let sections = client.course_contents(course_id).await?;
    let mut out = CourseRecordings {
        course_id,
        sections: vec![],
        notices: vec![],
    };
    let mut session_notice: Option<String> = None;
    for s in &sections {
        let mut items = vec![];
        for m in &s.modules {
            if m.uservisible == Some(false) {
                continue;
            }
            items.extend(items_from_module(client, m));
            if is_bbb_module(&m.modname) {
                items.extend(bbb_items(client, info, m, session, &mut session_notice).await);
            } else if m.modname == "adobeconnect" {
                items.extend(connect_items(client, m, session, &mut session_notice).await);
            }
        }
        if !items.is_empty() {
            out.sections.push(CourseSection {
                id: s.id,
                number: s.section,
                name: if s.name.trim().is_empty() {
                    if s.section == 0 {
                        "General".into()
                    } else {
                        format!("Section {}", s.section)
                    }
                } else {
                    strip_tags(&s.name)
                },
                items,
            });
        }
    }
    if let Some(n) = session_notice {
        out.notices.push(n);
    }
    if info.downloadfiles == 0
        && out
            .sections
            .iter()
            .flat_map(|s| &s.items)
            .any(|i| i.kind == ItemKind::File)
    {
        out.notices.push(
            "This site doesn't let apps download files, so its uploaded recordings may fail to \
             download."
                .into(),
        );
    }
    Ok(out)
}

async fn bbb_items(
    client: &Client,
    info: &SiteInfo,
    m: &Module,
    session: &mut SessionSlot<'_>,
    notice: &mut Option<String>,
) -> Vec<Item> {
    let function = format!("mod_{}_get_recordings", m.modname);
    let result = if info.has_function(&function) {
        client.bbb_recordings(&m.modname, m.instance).await
    } else {
        match session.get().await {
            Ok(s) => match scrape_old_bbb(client, &s, m).await {
                Err(e) if is_session_expired(&e) => {
                    session.expire();
                    Err(e)
                }
                r => r,
            },
            Err(e) => {
                notice.get_or_insert_with(|| {
                    format!("BigBlueButton and Adobe Connect recordings couldn't be listed: {e}")
                });
                return vec![placeholder(
                    m,
                    ItemKind::BigBlueButton,
                    "Its recordings couldn't be listed (see above).",
                )];
            }
        }
    };
    match result {
        Ok(recs) if recs.is_empty() => vec![],
        Ok(recs) => recs
            .into_iter()
            .map(|r| {
                let title = if r.name.is_empty() || r.name == m.name {
                    match r.start.and_then(|t| chrono::DateTime::from_timestamp(t, 0)) {
                        Some(d) => format!("{} – {}", m.name, d.format("%Y-%m-%d")),
                        None => m.name.clone(),
                    }
                } else {
                    r.name.clone()
                };
                Item {
                    id: format!("bbb:{}:{}", m.id, r.id),
                    cmid: m.id,
                    activity: m.name.clone(),
                    title,
                    kind: ItemKind::BigBlueButton,
                    web_url: m.url.clone(),
                    mime_type: None,
                    size: None,
                    date: r.start,
                    duration_sec: r.duration_sec,
                    importable: true,
                    note: Some(format!("{} playback", r.format)),
                    recording_id: None,
                    fetch: Fetch::Resolve { url: r.play_url },
                }
            })
            .collect(),
        Err(e) => vec![placeholder(
            m,
            ItemKind::BigBlueButton,
            &format!("Its recordings couldn't be listed: {e}"),
        )],
    }
}

async fn connect_items(
    client: &Client,
    m: &Module,
    session: &mut SessionSlot<'_>,
    notice: &mut Option<String>,
) -> Vec<Item> {
    let s = match session.get().await {
        Ok(s) => s,
        Err(e) => {
            notice.get_or_insert_with(|| {
                format!("BigBlueButton and Adobe Connect recordings couldn't be listed: {e}")
            });
            return vec![placeholder(
                m,
                ItemKind::AdobeConnect,
                "Its recordings couldn't be listed (see above).",
            )];
        }
    };
    match scrape_connect(client, &s, m).await {
        Ok(recs) => recs
            .into_iter()
            .map(|r| Item {
                id: format!("connect:{}:{}", m.id, r.id),
                cmid: m.id,
                activity: m.name.clone(),
                title: if r.name.is_empty() {
                    m.name.clone()
                } else {
                    r.name
                },
                kind: ItemKind::AdobeConnect,
                web_url: m.url.clone(),
                mime_type: None,
                size: None,
                date: None,
                duration_sec: None,
                importable: true,
                note: None,
                recording_id: None,
                fetch: Fetch::Resolve { url: r.join_url },
            })
            .collect(),
        Err(e) => {
            if is_session_expired(&e) {
                session.expire();
            }
            vec![placeholder(
                m,
                ItemKind::AdobeConnect,
                &format!("Its recordings couldn't be listed: {e}"),
            )]
        }
    }
}

fn placeholder(m: &Module, kind: ItemKind, note: &str) -> Item {
    Item {
        id: format!(
            "{}:{}:-",
            if kind == ItemKind::AdobeConnect {
                "connect"
            } else {
                "bbb"
            },
            m.id
        ),
        cmid: m.id,
        activity: m.name.clone(),
        title: m.name.clone(),
        kind,
        web_url: m.url.clone(),
        mime_type: None,
        size: None,
        date: None,
        duration_sec: None,
        importable: false,
        note: Some(note.to_string()),
        recording_id: None,
        fetch: Fetch::None,
    }
}

/// Recordings among a module's files and links, and media embedded in its description.
pub fn items_from_module(client: &Client, m: &Module) -> Vec<Item> {
    let mut items = vec![];
    if m.modname == "url" {
        if let Some(link) = m
            .contents
            .iter()
            .find(|c| c.kind == "url")
            .and_then(|c| c.fileurl.clone())
        {
            if let Some(item) =
                link_item(client, m, &link, format!("link:{}", m.id), m.name.clone())
            {
                items.push(item);
            }
        }
    } else {
        let files: Vec<&Content> = m
            .contents
            .iter()
            .filter(|c| c.kind == "file" && media_ext_of(c).is_some())
            .collect();
        let single = files.len() == 1;
        for c in files {
            let Some(fileurl) = c.fileurl.as_deref() else {
                continue;
            };
            let ext = media_ext_of(c).unwrap_or_default();
            let path = format!("{}{}", c.filepath.as_deref().unwrap_or("/"), c.filename);
            let stem = c
                .filename
                .rsplit_once('.')
                .map(|(s, _)| s)
                .unwrap_or(&c.filename);
            let title = if single || m.modname == "resource" {
                m.name.clone()
            } else {
                format!("{} – {stem}", m.name)
            };
            let token = client.file_download_url(fileurl).is_some();
            items.push(Item {
                id: format!("file:{}:{path}", m.id),
                cmid: m.id,
                activity: m.name.clone(),
                title,
                kind: ItemKind::File,
                web_url: m.url.clone(),
                mime_type: c.mimetype.clone(),
                size: c.filesize.filter(|s| *s > 0),
                date: c.timecreated.or(c.timemodified).filter(|t| *t > 0),
                duration_sec: None,
                importable: true,
                note: None,
                recording_id: None,
                fetch: Fetch::Media {
                    url: fileurl.to_string(),
                    ext,
                    token,
                },
            });
        }
    }
    if let Some(html) = m.description.as_deref() {
        let mut seen: Vec<String> = items
            .iter()
            .filter_map(|i| match &i.fetch {
                Fetch::Media { url, .. } | Fetch::Link { url } => Some(link_key(client, url)),
                _ => None,
            })
            .collect();
        let links: Vec<String> = embedded_links(html)
            .into_iter()
            .filter(|l| {
                let key = link_key(client, l);
                let new = !seen.contains(&key);
                seen.push(key);
                new
            })
            .collect();
        let single = links.len() == 1 && items.is_empty();
        for link in links {
            let key = link_key(client, &link);
            let id_part = Url::parse(&key).map(|u| match u.query() {
                Some(q) => format!("{}?{q}", u.path()),
                None => u.path().to_string(),
            });
            let id = format!("embed:{}:{}", m.id, id_part.unwrap_or(key));
            let is_file = Url::parse(&link)
                .ok()
                .and_then(|u| remote::media_ext(&u))
                .is_some();
            // labels are named after their text; a file's own name is usually the better title
            let title = if is_file && (m.modname == "label" || !single || m.name.trim().is_empty())
            {
                remote::title_from_url(&link)
            } else if m.name.trim().is_empty() {
                "Video".to_string()
            } else {
                m.name.clone()
            };
            if let Some(item) = link_item(client, m, &link, id, title) {
                items.push(item);
            }
        }
    }
    items
}

/// What makes two links the same recording: this site's files without their query
/// (`forcedownload`, `token`), other links whole (`/watch?v=…`), never the fragment.
fn link_key(client: &Client, url: &str) -> String {
    let no_fragment = url.split('#').next().unwrap_or(url);
    if client.file_download_url(no_fragment).is_some() {
        strip_query(no_fragment)
    } else {
        no_fragment.to_string()
    }
}

fn strip_query(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or(url).to_string()
}

/// An item for a link, if it points at a recording; `None` for ordinary web pages.
fn link_item(client: &Client, m: &Module, link: &str, id: String, title: String) -> Option<Item> {
    let u = Url::parse(link).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    let mut item = Item {
        id,
        cmid: m.id,
        activity: m.name.clone(),
        title,
        kind: ItemKind::MediaLink,
        web_url: m.url.clone(),
        mime_type: None,
        size: None,
        date: m
            .contents
            .first()
            .and_then(|c| c.timemodified.or(c.timecreated))
            .filter(|t| *t > 0),
        duration_sec: None,
        importable: true,
        note: None,
        recording_id: None,
        fetch: Fetch::None,
    };
    if let Some(ext) = remote::media_ext(&u) {
        let token = client.file_download_url(link).is_some();
        item.fetch = Fetch::Media {
            url: link.to_string(),
            ext,
            token,
        };
        if token {
            item.kind = ItemKind::File;
        }
        return Some(item);
    }
    if host == "youtu.be" || host.ends_with("youtube.com") || host.ends_with("youtube-nocookie.com")
    {
        item.kind = ItemKind::YouTube;
        item.importable = false;
        item.note = Some("YouTube videos can't be imported yet.".into());
        return Some(item);
    }
    if host.ends_with("aparat.com") {
        item.kind = ItemKind::Aparat;
        item.importable = false;
        item.note = Some("Aparat videos can't be imported yet.".into());
        return Some(item);
    }
    if is_bbb_playback(&u) {
        item.kind = ItemKind::BigBlueButton;
        item.fetch = Fetch::Link {
            url: link.to_string(),
        };
        return Some(item);
    }
    if is_connect_link(&u) {
        item.kind = ItemKind::AdobeConnect;
        item.fetch = Fetch::Link {
            url: link.to_string(),
        };
        return Some(item);
    }
    None
}

/// A BigBlueButton server's playback page (`/playback/presentation/2.3/<id>`, the 2.0 player's
/// `playback.html?meetingId=`, or a recording file under `/presentation/<id>/`).
fn is_bbb_playback(u: &Url) -> bool {
    let p = u.path();
    p.starts_with("/playback/")
        || p.contains("/playback/presentation/")
        || (p.starts_with("/presentation/") && p.len() > "/presentation/".len() + 20)
        || u.query_pairs().any(|(k, _)| k == "meetingId")
}

/// An Adobe Connect recording link: one short path segment like `/p1a2b3c4d5/` on a host that
/// looks like a Connect server, or with a Connect `session=` or `proto=`.
fn is_connect_link(u: &Url) -> bool {
    static SCO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/[a-z0-9]{6,}/?$").unwrap());
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if !SCO.is_match(u.path()) {
        return false;
    }
    host.contains("connect")
        || host.contains("adobe")
        || u.query_pairs().any(|(k, _)| k == "session" || k == "proto")
}

/// Links to media, YouTube, Aparat or BigBlueButton in an HTML description: `src` and `href`
/// of `<video>`, `<audio>`, `<source>`, `<iframe>` and `<a>`.
fn embedded_links(html: &str) -> Vec<String> {
    static ATTR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<(?:video|audio|source|iframe|a|embed)\b[^>]*?\s(?:src|href|data-src)\s*=\s*["']([^"']+)["']"#).unwrap()
    });
    let mut out: Vec<String> = vec![];
    for c in ATTR.captures_iter(html) {
        let link = decode_entities(&c[1]);
        let Ok(u) = Url::parse(&link) else { continue };
        if !matches!(u.scheme(), "http" | "https") {
            continue;
        }
        let host = u.host_str().unwrap_or("").to_ascii_lowercase();
        let wanted = remote::media_ext(&u).is_some()
            || host == "youtu.be"
            || host.ends_with("youtube.com")
            || host.ends_with("aparat.com")
            || is_bbb_playback(&u);
        if wanted && !out.contains(&link) {
            out.push(link);
        }
    }
    out
}

/// The media extension of a module file: from its MIME type, else its name.
fn media_ext_of(c: &Content) -> Option<String> {
    let from_name = c
        .filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| remote::MEDIA_EXTS.contains(&e.as_str()));
    let mime = c.mimetype.as_deref().unwrap_or("").to_ascii_lowercase();
    if !(mime.starts_with("audio/") || mime.starts_with("video/")) {
        return from_name;
    }
    from_name.or_else(|| remote::ext_for_content_type(&mime).map(String::from))
}

// ------------------------------------------------------------------ HTML helpers

/// Text of a table cell: an in-place editable's `data-value`, else the text without tags.
fn cell_text(html: &str) -> String {
    static VALUE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"data-value\s*=\s*"([^"]*)""#).unwrap());
    if let Some(c) = VALUE.captures(html) {
        let v = decode_entities(&c[1]).trim().to_string();
        if !v.is_empty() {
            return v;
        }
    }
    // the old plugin: the name is the first <span>, an edit link may follow
    static SPAN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<span[^>]*>(.*?)</span>").unwrap());
    if let Some(c) = SPAN.captures(html) {
        let v = strip_tags(&c[1]);
        if !v.is_empty() {
            return v;
        }
    }
    strip_tags(html)
}

/// Text without HTML tags, entities decoded, whitespace collapsed.
pub fn strip_tags(html: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
    let text = TAG.replace_all(html, " ");
    decode_entities(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    static ENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z]+);").unwrap());
    ENT.replace_all(s, |c: &regex::Captures| {
        let e = &c[1];
        let ch = if let Some(hex) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        } else if let Some(dec) = e.strip_prefix('#') {
            dec.parse().ok().and_then(char::from_u32)
        } else {
            match e {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "ndash" => Some('–'),
                "mdash" => Some('—'),
                "hellip" => Some('…'),
                "laquo" => Some('«'),
                "raquo" => Some('»'),
                "lsquo" => Some('‘'),
                "rsquo" => Some('’'),
                "ldquo" => Some('“'),
                "rdquo" => Some('”'),
                // Persian text uses the zero-width non-joiner inside words
                "zwnj" => Some('\u{200c}'),
                "zwj" => Some('\u{200d}'),
                _ => None,
            }
        };
        ch.map(String::from).unwrap_or_else(|| c[0].to_string())
    })
    .into_owned()
}

#[cfg(test)]
mod tests;
