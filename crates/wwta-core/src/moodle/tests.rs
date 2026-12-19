//! Tests against a fake Moodle server. The JSON shapes follow Moodle's own code:
//! `admin/tool/mobile/classes/external.php` (public config, autologin key), `login/token.php`,
//! `lib/db/services.php` with `core_course_get_contents`, and for BigBlueButton
//! `mod/bigbluebuttonbn/classes/external/get_recordings.php` with
//! `classes/local/bigbluebutton/recordings/recording_data.php` (4.x) and the BigBlueButtonBN
//! 2.4 plugin's `bbb_ajax.php` / `brokerlib.php` (`littleredbuttonbn` is a renamed copy).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::*;

/// One request the fake server saw.
#[derive(Debug, Clone)]
struct Req {
    method: String,
    path: String,
    query: HashMap<String, String>,
    #[allow(dead_code)]
    body: String,
    form: HashMap<String, String>,
    headers: HashMap<String, String>,
}

struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

fn json_resp(v: Value) -> Resp {
    Resp {
        status: 200,
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: v.to_string(),
    }
}

fn html(body: &str) -> Resp {
    Resp {
        status: 200,
        headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
        body: body.to_string(),
    }
}

fn redirect(to: &str, cookies: &[&str]) -> Resp {
    let mut headers = vec![("Location".into(), to.to_string())];
    for c in cookies {
        headers.push(("Set-Cookie".into(), c.to_string()));
    }
    Resp {
        status: 303,
        headers,
        body: String::new(),
    }
}

fn parse_pairs(s: &str) -> HashMap<String, String> {
    Url::parse(&format!("http://x/?{s}"))
        .unwrap()
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

type Handler = dyn Fn(&Req, &str) -> Resp + Send + Sync;

/// Serve `handler` on a local port until the test ends. Returns the base URL and the log.
fn fake_moodle(handler: Arc<Handler>) -> (String, Arc<Mutex<Vec<Req>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(vec![]));
    let (log2, base2) = (log.clone(), base.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            if reader.read_line(&mut first).is_err() || first.is_empty() {
                continue;
            }
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let target = parts.next().unwrap_or("").to_string();
            let mut headers = HashMap::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
            let len: usize = headers
                .get("content-length")
                .and_then(|l| l.parse().ok())
                .unwrap_or(0);
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            let (path, q) = target.split_once('?').unwrap_or((&target, ""));
            let req = Req {
                method,
                path: path.to_string(),
                query: parse_pairs(q),
                form: if headers
                    .get("content-type")
                    .is_some_and(|c| c.contains("urlencoded"))
                {
                    parse_pairs(&body)
                } else {
                    HashMap::new()
                },
                body,
                headers,
            };
            log2.lock().unwrap().push(req.clone());
            let r = handler(&req, &base2);
            let mut head = format!(
                "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                r.status,
                r.body.len()
            );
            for (k, v) in &r.headers {
                head.push_str(&format!("{k}: {v}\r\n"));
            }
            head.push_str("\r\n");
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(r.body.as_bytes());
        }
    });
    (base, log)
}

const TOKEN: &str = "a1b2c3d4e5f6a7b8c9d0a1b2c3d4e5f6";
const PRIVATE: &str = "PrivTok0123456789PrivTok0123456789PrivTok0123456789PrivTok01";

fn public_config(base: &str, typeoflogin: i64, mobile: i64) -> Value {
    // the shape portal.postmba.org returns (Moodle 3.x: no showloginform / supportpage)
    json!([{ "error": false, "data": {
        "wwwroot": base, "httpswwwroot": base, "sitename": "پورتال آموزش های کاربردی",
        "guestlogin": 0, "rememberusername": 2, "authloginviaemail": 1, "registerauth": "",
        "forgottenpasswordurl": "", "authinstructions": "<div>…</div>", "authnoneenabled": 0,
        "enablewebservices": 1, "enablemobilewebservice": mobile, "maintenanceenabled": 0,
        "maintenancemessage": "", "typeoflogin": typeoflogin,
        "launchurl": format!("{base}/admin/tool/mobile/launch.php"),
        "identityproviders": if typeoflogin == 1 { json!([]) } else { json!([{ "name": "Google", "iconurl": "", "url": "" }]) },
        "country": "IR", "lang": "fa", "warnings": []
    }}])
}

fn ws_error(code: &str, message: &str) -> Value {
    json!({ "exception": "moodle_exception", "errorcode": code, "message": message })
}

fn site_info(base: &str, with_bbb_ws: bool) -> Value {
    let mut functions = vec![
        json!({ "name": "core_course_get_contents", "version": "2019111800" }),
        json!({ "name": "core_enrol_get_users_courses", "version": "2019111800" }),
        json!({ "name": "tool_mobile_get_autologin_key", "version": "2019111800" }),
    ];
    if with_bbb_ws {
        functions
            .push(json!({ "name": "mod_bigbluebuttonbn_get_recordings", "version": "2022041900" }));
    }
    json!({
        "sitename": "Mount Orange", "username": "student", "firstname": "Barbara", "lastname": "Gardner",
        "fullname": "Barbara Gardner", "lang": "en", "userid": 56, "siteurl": base,
        "userpictureurl": "", "functions": functions, "downloadfiles": 1, "uploadfiles": 1,
        "release": if with_bbb_ws { "4.4.3 (Build: 20240916)" } else { "3.8.2 (Build: 20200309)" },
        "version": if with_bbb_ws { "2024042203.04" } else { "2019111802" },
        "mobilecssurl": "", "advancedfeatures": [], "usercanmanageownfiles": true, "userquota": 0,
        "usermaxuploadfilesize": -1, "userhomepage": 1, "siteid": 1, "sitecalendartype": "gregorian",
        "usercalendartype": "gregorian", "userissiteadmin": false, "theme": "boost"
    })
}

/// A 4.x `get_recordings` answer: `tabledata.data` is a JSON string of rows.
fn bbb_recordings_4x(base: &str) -> Value {
    let play = |rid: u32, t: &str, label: &str| {
        format!(
            r#"<span class="p-1"><a href="{base}/mod/bigbluebuttonbn/bbb_view.php?action=play&amp;bn=3&amp;rid={rid}&amp;rtype={t}" id="recording-play-{t}-{rid}" class="btn btn-sm btn-default" data-action="play" data-target="{t}">{label}</a></span>"#
        )
    };
    let rows = json!([
        {
            "playback": format!(r#"<div id="playbacks-12" data-imported="false" data-recordingid="12" data-additionaloptions="" title="">{}{}</div>"#,
                play(12, "presentation", "Presentation"), play(12, "statistics", "Statistics")),
            "recording": r#"<span class="inplaceeditable inplaceeditable-text" data-inplaceeditable="1" data-component="mod_bigbluebuttonbn" data-itemtype="name" data-itemid="12" data-value="Week 3 &amp; pricing" data-editlabel="Edit name" data-type="text" data-options=""><span>Week 3 &amp; pricing</span></span>"#,
            "description": "<span></span>",
            "date": 1700000000000.0,
            "duration": 92
        },
        {
            "playback": format!(r#"<div id="playbacks-13">{}{}</div>"#, play(13, "presentation", "Presentation"), play(13, "video", "Video")),
            "recording": "<span>Week 4</span>",
            "description": "",
            "date": 1700600000000.0,
            "duration": 0
        },
        {
            // not published: no playback links, skipped
            "playback": r#"<div id="playbacks-14" data-imported="false" data-recordingid="14"></div>"#,
            "recording": "<span>Week 5</span>", "description": "", "date": 1701200000000.0, "duration": 80
        }
    ]);
    json!({
        "status": true,
        "tabledata": {
            "activity": "ended", "ping_interval": 10000, "locale": "en",
            "profile_features": ["all"],
            "columns": [{ "key": "playback", "label": "Playback", "width": "125px", "type": "html", "allowHTML": true }],
            "data": rows.to_string()
        },
        "warnings": []
    })
}

/// The BigBlueButtonBN 2.4 plugin's JSONP answer, here from the renamed `littleredbuttonbn`.
fn old_bbb_ajax(base: &str, callback: &str) -> String {
    let link = format!("{base}/mod/littleredbuttonbn/bbb_view.php?action=play&amp;bn=7&amp;mid=abc-7&amp;rid=f00d-1600000000000&amp;rtype=presentation");
    let data = json!({
        "activity": "ended", "ping_interval": 10000, "locale": "fa", "profile_features": ["all"],
        "recordings_html": false,
        "data": {
            "columns": [{ "key": "playback", "label": "Playback", "width": "125px", "allowHTML": true }],
            "data": [{
                "playback": format!(r##"<div id="playbacks-f00d" data-imported="false" data-meetingid="abc-7" data-recordingid="f00d-1600000000000" title=""><a id="recording-play-presentation-f00d" class="btn btn-sm btn-default" onclick="M.mod_littleredbuttonbn.recordings.recordingPlay(this);" data-action="play" data-target="presentation" data-href="{link}" href="#">Presentation</a>&#32;</div>"##),
                "recording": "<span>جلسه دوم</span>",
                "description": "<span></span>",
                "date": 1600000000000.0,
                "date_formatted": "Sun, 13 Sep 2020, 4:26 PM IRDT",
                "duration": 75,
                "duration_formatted": 75
            }]
        }
    });
    format!("{callback}({data});")
}

fn course_contents(base: &str) -> Value {
    let wsfile = |ctx: u32, comp: &str, name: &str| {
        format!("{base}/webservice/pluginfile.php/{ctx}/{comp}/{name}?forcedownload=1")
    };
    json!([
        { "id": 100, "name": "", "visible": 1, "summary": "", "summaryformat": 1, "section": 0, "hiddenbynumsections": 0, "uservisible": true,
          "modules": [
            { "id": 501, "url": format!("{base}/mod/resource/view.php?id=501"), "name": "Lecture 1", "instance": 11, "visible": 1, "uservisible": true,
              "modicon": "", "modname": "resource", "modplural": "Files", "indent": 0,
              "contents": [{ "type": "file", "filename": "lecture-1.mp4", "filepath": "/", "filesize": 123456789,
                "fileurl": wsfile(80, "mod_resource/content/1", "lecture-1.mp4"), "timecreated": 1695000000, "timemodified": 1695000100,
                "sortorder": 1, "mimetype": "video/mp4", "isexternalfile": false, "userid": 2, "author": "Teacher", "license": "allrightsreserved" }] },
            { "id": 502, "url": format!("{base}/mod/resource/view.php?id=502"), "name": "Slides", "instance": 12, "uservisible": true, "modname": "resource",
              "contents": [{ "type": "file", "filename": "slides.pdf", "filepath": "/", "filesize": 1000,
                "fileurl": wsfile(81, "mod_resource/content/1", "slides.pdf"), "timecreated": 1695000000, "timemodified": 1695000000, "mimetype": "application/pdf" }] },
            { "id": 503, "url": format!("{base}/mod/forum/view.php?id=503"), "name": "Announcements", "instance": 1, "uservisible": true, "modname": "forum" }
          ] },
        { "id": 101, "name": "هفته اول", "section": 1, "uservisible": true,
          "modules": [
            { "id": 510, "url": format!("{base}/mod/folder/view.php?id=510"), "name": "Audio", "instance": 20, "uservisible": true, "modname": "folder",
              "contents": [
                { "type": "file", "filename": "part 1.m4a", "filepath": "/week1/", "filesize": 5000, "fileurl": wsfile(90, "mod_folder/content/0/week1", "part%201.m4a"), "timecreated": 1695100000, "timemodified": 1695100000, "mimetype": "audio/mp4" },
                { "type": "file", "filename": "part 2", "filepath": "/week1/", "filesize": 6000, "fileurl": wsfile(90, "mod_folder/content/0/week1", "part%202"), "timecreated": 1695100000, "timemodified": 1695100000, "mimetype": "audio/mpeg" },
                { "type": "file", "filename": "notes.docx", "filepath": "/", "filesize": 6000, "fileurl": wsfile(90, "mod_folder/content/0", "notes.docx"), "mimetype": "application/vnd.openxmlformats-officedocument.wordprocessingml.document" }
              ] },
            { "id": 511, "url": format!("{base}/mod/url/view.php?id=511"), "name": "Recording (direct)", "instance": 30, "uservisible": true, "modname": "url",
              "contents": [{ "type": "url", "filename": "Recording (direct)", "filepath": null, "filesize": 0, "fileurl": "https://media.example.org/class/week1.mp3", "timecreated": null, "timemodified": 1695200000 }] },
            { "id": 512, "url": format!("{base}/mod/url/view.php?id=512"), "name": "On YouTube", "instance": 31, "uservisible": true, "modname": "url",
              "contents": [{ "type": "url", "filename": "On YouTube", "fileurl": "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "timemodified": 1695200000 }] },
            { "id": 513, "url": format!("{base}/mod/url/view.php?id=513"), "name": "Reading", "instance": 32, "uservisible": true, "modname": "url",
              "contents": [{ "type": "url", "filename": "Reading", "fileurl": "https://en.wikipedia.org/wiki/Pricing", "timemodified": 1695200000 }] },
            { "id": 514, "url": format!("{base}/mod/url/view.php?id=514"), "name": "Recorded class", "instance": 33, "uservisible": true, "modname": "url",
              "contents": [{ "type": "url", "filename": "Recorded class", "fileurl": "https://bbb.example.org/playback/presentation/2.3/6e35e3b2778883f5db637d7a5dba0a427f692e91-1698325498384", "timemodified": 1698325498 }] },
            { "id": 515, "name": "", "instance": 40, "uservisible": true, "modname": "label",
              "description": "<p>ویدیو جلسه:</p><div class=\"h_iframe-aparat_embed_frame\"><iframe src=\"https://www.aparat.com/video/video/embed/videohash/abc12/vt/frame\" allowFullScreen></iframe></div><video controls><source src=\"".to_string() + &format!("{base}/webservice/pluginfile.php/95/mod_label/intro/clip.webm") + "\" type=\"video/webm\"></video>" },
            { "id": 516, "url": format!("{base}/mod/page/view.php?id=516"), "name": "Week 1 page", "instance": 41, "uservisible": true, "modname": "page",
              "contents": [
                { "type": "file", "filename": "index.html", "filepath": "/", "filesize": 0, "fileurl": wsfile(96, "mod_page/content", "index.html"), "mimetype": null },
                { "type": "file", "filename": "voice.ogg", "filepath": "/", "filesize": 700, "fileurl": wsfile(96, "mod_page/content", "voice.ogg"), "timecreated": 1695300000, "mimetype": "audio/ogg" }
              ] },
            { "id": 518, "url": format!("{base}/mod/page/view.php?id=518"), "name": "Videos to watch", "instance": 42, "uservisible": true, "modname": "page",
              "description": "<a href=\"https://www.youtube.com/watch?v=aaa111\">one</a> <a href=\"https://www.youtube.com/watch?v=bbb222#t=10\">two</a> <a href=\"https://www.youtube.com/watch?v=aaa111\">again</a>",
              "contents": [{ "type": "file", "filename": "index.html", "filepath": "/", "filesize": 0, "fileurl": wsfile(97, "mod_page/content", "index.html") }] },
            { "id": 517, "url": format!("{base}/mod/resource/view.php?id=517"), "name": "Restricted", "instance": 13, "uservisible": false, "modname": "resource",
              "availabilityinfo": "Not available unless…", "contents": [] }
          ] },
        { "id": 102, "name": "Live classes", "section": 2, "uservisible": true,
          "modules": [
            { "id": 520, "url": format!("{base}/mod/bigbluebuttonbn/view.php?id=520"), "name": "Class room", "instance": 3, "uservisible": true, "modname": "bigbluebuttonbn" },
            { "id": 521, "url": format!("{base}/mod/littleredbuttonbn/view.php?id=521"), "name": "Old room", "instance": 7, "uservisible": true, "modname": "littleredbuttonbn" },
            { "id": 522, "url": format!("{base}/mod/adobeconnect/view.php?id=522"), "name": "Connect room", "instance": 8, "uservisible": true, "modname": "adobeconnect" }
          ] },
        { "id": 103, "name": "Empty", "section": 3, "uservisible": true, "modules": [] }
    ])
}

/// A whole site: `bbb_ws` turns on the 4.0 BigBlueButton function; `lockout` makes the
/// autologin key fail as Moodle does within 6 minutes of the last one.
fn site(bbb_ws: bool, lockout: bool) -> Arc<Handler> {
    Arc::new(move |r: &Req, base: &str| {
        let session_ok = r
            .headers
            .get("cookie")
            .is_some_and(|c| c.contains("MoodleSession=s3cond"));
        match r.path.as_str() {
            "/lib/ajax/service-nologin.php" => json_resp(public_config(base, 1, 1)),
            "/login/token.php" => {
                if r.form.get("password").map(String::as_str) == Some("right") && r.form.get("service").map(String::as_str) == Some(MOBILE_SERVICE) {
                    json_resp(json!({ "token": TOKEN, "privatetoken": PRIVATE }))
                } else {
                    json_resp(json!({ "error": "Invalid login, please try again", "errorcode": "invalidlogin", "stacktrace": null, "debuginfo": null, "reproductionlink": null }))
                }
            }
            "/webservice/rest/server.php" => {
                if r.form.get("wstoken").map(String::as_str) != Some(TOKEN) {
                    return json_resp(ws_error("invalidtoken", "Invalid token - token not found"));
                }
                match r.query.get("wsfunction").map(String::as_str).unwrap_or("") {
                    "core_webservice_get_site_info" => json_resp(site_info(base, bbb_ws)),
                    "core_enrol_get_users_courses" => json_resp(json!([
                        { "id": 263, "shortname": "MKT", "fullname": "مدیریت بازاریابی", "displayname": "مدیریت بازاریابی", "enrolledusercount": 40, "idnumber": "", "visible": 1, "summary": "", "summaryformat": 1, "format": "topics", "showgrades": true, "lang": "", "enablecompletion": true, "category": 4, "startdate": 1694000000, "enddate": 0, "lastaccess": 1700000000, "hidden": false }
                    ])),
                    "core_course_get_contents" => json_resp(course_contents(base)),
                    "mod_bigbluebuttonbn_get_recordings" if bbb_ws => {
                        assert_eq!(r.form.get("bigbluebuttonbnid").map(String::as_str), Some("3"));
                        json_resp(bbb_recordings_4x(base))
                    }
                    "tool_mobile_get_autologin_key" => {
                        assert!(r.headers.get("user-agent").is_some_and(|u| u.contains("MoodleMobile")));
                        assert!(!r.query.contains_key("privatetoken"), "privatetoken must not be in the URL");
                        if lockout {
                            json_resp(ws_error("autologinkeygenerationlockout", "Too many requests to get an auto-login key."))
                        } else if r.form.get("privatetoken").map(String::as_str) == Some(PRIVATE) {
                            json_resp(json!({ "key": "k3y", "autologinurl": format!("{base}/admin/tool/mobile/autologin.php"), "warnings": [] }))
                        } else {
                            json_resp(ws_error("invalidprivatetoken", "Invalid private token."))
                        }
                    }
                    f => json_resp(ws_error("accessexception", &format!("no {f}"))),
                }
            }
            "/admin/tool/mobile/autologin.php" => {
                assert_eq!(r.query.get("key").map(String::as_str), Some("k3y"));
                assert_eq!(r.query.get("userid").map(String::as_str), Some("56"));
                redirect(&format!("{base}/"), &["MoodleSession=f1rst; path=/; HttpOnly", "MoodleSession=s3cond; path=/; HttpOnly"])
            }
            _ if !session_ok => redirect(&format!("{base}/login/index.php"), &[]),
            "/mod/littleredbuttonbn/view.php" => html(r#"<html><script>M.cfg = {"wwwroot":"x","sesskey":"Ses5Key","sessiontimeout":"7200"};</script><div id="littleredbuttonbn_recordings_table"></div></html>"#),
            "/mod/littleredbuttonbn/bbb_ajax.php" => {
                assert_eq!(r.query.get("sesskey").map(String::as_str), Some("Ses5Key"));
                assert_eq!(r.query.get("id").map(String::as_str), Some("7"));
                html(&old_bbb_ajax(base, r.query.get("callback").map(String::as_str).unwrap_or("cb")))
            }
            "/mod/adobeconnect/view.php" => html(r#"<div class="aconmtgrec"><div class="aconrecording"><a target="_blank" href="joinrecording.php?id=522&amp;recording=98765&amp;groupid=0&amp;sesskey=Ses5Key">Session 1 &ndash; intro</a></div></div>"#),
            "/mod/adobeconnect/joinrecording.php" => redirect("https://connect.example.ir/p8abcdef/?session=na7breeze", &[]),
            "/mod/bigbluebuttonbn/bbb_view.php" => match r.query.get("rid").map(String::as_str) {
                Some("12") => redirect("https://bbb.example.org/playback/presentation/2.3/aaaa-1700000000000", &[]),
                _ => redirect(&format!("{base}/mod/bigbluebuttonbn/view.php?id=520"), &[]),
            },
            "/mod/littleredbuttonbn/bbb_view.php" => redirect("https://lrb.example.org/playback/presentation/2.0/playback.html?meetingId=f00d-1600000000000", &[]),
            _ => Resp { status: 404, headers: vec![], body: "not found".into() },
        }
    })
}

#[test]
fn normalizes_addresses() {
    let a = normalize_address("portal.postmba.org").unwrap();
    assert_eq!(a.url, "https://portal.postmba.org");
    assert!(!a.scheme_given);
    let a =
        normalize_address(" https://portal.postmba.org/course/view.php?id=263#section-2 ").unwrap();
    assert_eq!(a.url, "https://portal.postmba.org");
    assert_eq!(a.course_id, Some(263));
    assert!(a.scheme_given);
    let a = normalize_address("http://uni.example.edu/moodle/login/index.php").unwrap();
    assert_eq!(a.url, "http://uni.example.edu/moodle");
    let a = normalize_address("https://uni.example.edu/lms/my/").unwrap();
    assert_eq!(a.url, "https://uni.example.edu/lms");
    let a = normalize_address("https://uni.example.edu/moodle/mod/bigbluebuttonbn/view.php?id=9")
        .unwrap();
    assert_eq!(a.url, "https://uni.example.edu/moodle");
    assert_eq!(a.course_id, None);
    let a = normalize_address("uni.example.edu:8443/index.php").unwrap();
    assert_eq!(a.url, "https://uni.example.edu:8443");
    let a = normalize_address("https://user:pw@uni.example.edu/").unwrap();
    assert_eq!(a.url, "https://uni.example.edu");
    assert!(normalize_address("").is_err());
    assert!(normalize_address("ftp://x.org").is_err());
    assert!(normalize_address("https://").is_err());
}

#[tokio::test]
async fn checks_sites() {
    let (base, _) = fake_moodle(site(false, false));
    let c = check_site(&format!("{base}/course/view.php?id=263"))
        .await
        .unwrap();
    assert_eq!(c.url, base);
    assert_eq!(c.site_name, "پورتال آموزش های کاربردی");
    assert_eq!(c.login, LoginKind::App);
    assert!(c.mobile_service && c.login_via_email && c.problem.is_none());
    assert_eq!(c.course_id, Some(263));
    // the fake server is plain http
    assert!(!c.https && c.warning.is_some());

    let sso: Arc<Handler> = Arc::new(|_r: &Req, base: &str| json_resp(public_config(base, 2, 1)));
    let (base, _) = fake_moodle(sso);
    let c = check_site(&base).await.unwrap();
    assert_eq!(c.login, LoginKind::Browser);
    assert!(c.problem.unwrap().contains("single sign-on"));
    assert_eq!(c.identity_providers, vec!["Google".to_string()]);

    let off: Arc<Handler> = Arc::new(|_r: &Req, base: &str| json_resp(public_config(base, 1, 0)));
    let (base, _) = fake_moodle(off);
    let c = check_site(&base).await.unwrap();
    assert!(!c.mobile_service);
    assert!(c.problem.unwrap().contains("turned off"));

    let not_moodle: Arc<Handler> = Arc::new(|_r: &Req, _b: &str| html("<html>hello</html>"));
    let (base, _) = fake_moodle(not_moodle);
    let e = check_site(&base).await.unwrap_err().to_string();
    assert!(e.contains("doesn't look like a Moodle site"), "{e}");
}

#[tokio::test]
async fn logs_in_and_maps_errors() {
    let (base, log) = fake_moodle(site(false, false));
    let t = login(&base, " Student ", "right").await.unwrap();
    assert_eq!(t.token, TOKEN);
    assert_eq!(t.private_token.as_deref(), Some(PRIVATE));
    assert!(!format!("{t:?}").contains(TOKEN));
    {
        let log = log.lock().unwrap();
        let r = log.last().unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.form.get("username").map(String::as_str), Some("Student"));
        assert!(r.query.is_empty(), "credentials must go in the body");
    }

    let e = login(&base, "student", "wrong").await.unwrap_err();
    assert_eq!(error_code(&e), Some("invalidlogin"));
    assert_eq!(e.to_string(), "The username or password is wrong.");

    let bad = Client::new(&base, "nope").unwrap();
    let e = bad.site_info().await.unwrap_err();
    assert!(needs_sign_in(&e));
    assert_eq!(
        e.to_string(),
        "The site no longer accepts this app's sign-in. Sign in again."
    );
}

#[tokio::test]
async fn reads_site_info_and_courses() {
    let (base, log) = fake_moodle(site(false, false));
    let c = Client::new(&base, TOKEN).unwrap();
    let info = c.site_info().await.unwrap();
    assert_eq!(info.userid, 56);
    assert_eq!(info.major_version(), "3.8");
    assert_eq!(info.version, "2019111802");
    assert!(!info.has_function("mod_bigbluebuttonbn_get_recordings"));
    let courses = c.courses(info.userid).await.unwrap();
    assert_eq!(courses[0].id, 263);
    assert_eq!(courses[0].displayname.as_deref(), Some("مدیریت بازاریابی"));
    for r in log.lock().unwrap().iter() {
        assert!(
            !r.path.contains(TOKEN) && !r.query.values().any(|v| v == TOKEN),
            "token in a URL"
        );
    }
}

#[test]
fn file_urls_get_the_token_only_on_the_site() {
    let c = Client::new("https://moodle.example.edu/lms", TOKEN).unwrap();
    assert_eq!(
        c.file_download_url("https://moodle.example.edu/lms/webservice/pluginfile.php/80/mod_resource/content/1/a%20b.mp4?forcedownload=1").unwrap(),
        format!("https://moodle.example.edu/lms/webservice/pluginfile.php/80/mod_resource/content/1/a%20b.mp4?forcedownload=1&token={TOKEN}")
    );
    // plain pluginfile.php (older sites, embedded files) goes through the web service
    assert_eq!(
        c.file_download_url("https://moodle.example.edu/lms/pluginfile.php/95/mod_label/intro/clip.webm").unwrap(),
        format!("https://moodle.example.edu/lms/webservice/pluginfile.php/95/mod_label/intro/clip.webm?token={TOKEN}")
    );
    assert!(c
        .file_download_url("https://evil.example.org/lms/webservice/pluginfile.php/1/x.mp4")
        .is_none());
    assert!(c
        .file_download_url("https://moodle.example.edu:8443/lms/pluginfile.php/1/x.mp4")
        .is_none());
    // Plain http to the site's own host (even on port 443) would send the token in the clear.
    assert!(c
        .file_download_url("http://moodle.example.edu:443/lms/pluginfile.php/1/x.mp4")
        .is_none());
    assert!(c
        .file_download_url("http://moodle.example.edu/lms/pluginfile.php/1/x.mp4")
        .is_none());
    assert!(c
        .file_download_url("https://moodle.example.edu/other/pluginfile.php/1/x.mp4")
        .is_none());
    assert!(c
        .file_download_url("https://moodle.example.edu/lms/mod/resource/view.php?id=1")
        .is_none());
}

fn by_id<'a>(c: &'a CourseRecordings, id: &str) -> &'a Item {
    c.sections
        .iter()
        .flat_map(|s| &s.items)
        .find(|i| i.id == id)
        .unwrap_or_else(|| panic!("no item {id}"))
}

#[tokio::test]
async fn lists_a_moodle_4_course() {
    let (base, log) = fake_moodle(site(true, false));
    let c = Client::new(&base, TOKEN).unwrap();
    let info = c.site_info().await.unwrap();
    let mut slot = SessionSlot::new(&c, info.userid, Some(PRIVATE), None);
    let list = list_course(&c, &info, 263, &mut slot).await.unwrap();
    assert!(list.notices.is_empty(), "{:?}", list.notices);
    // empty sections are left out
    let names: Vec<&str> = list.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["General", "هفته اول", "Live classes"]);

    let lecture = by_id(&list, "file:501:/lecture-1.mp4");
    assert_eq!(lecture.title, "Lecture 1");
    assert_eq!(lecture.kind, ItemKind::File);
    assert_eq!(lecture.size, Some(123456789));
    assert_eq!(lecture.date, Some(1695000000));
    assert!(matches!(&lecture.fetch, Fetch::Media { ext, token: true, .. } if ext == "mp4"));
    // PDFs, docx and forums aren't recordings
    assert!(list.sections[0].items.len() == 1);

    // a folder's files are titled after the folder and the file
    let p1 = by_id(&list, "file:510:/week1/part 1.m4a");
    assert_eq!(p1.title, "Audio – part 1");
    let p2 = by_id(&list, "file:510:/week1/part 2");
    assert!(
        matches!(&p2.fetch, Fetch::Media { ext, .. } if ext == "mp3"),
        "extension from the MIME type"
    );

    let direct = by_id(&list, "link:511");
    assert_eq!(direct.kind, ItemKind::MediaLink);
    assert!(matches!(&direct.fetch, Fetch::Media { token: false, ext, .. } if ext == "mp3"));
    let yt = by_id(&list, "link:512");
    assert_eq!(yt.kind, ItemKind::YouTube);
    assert!(!yt.importable);
    assert!(
        list.sections
            .iter()
            .flat_map(|s| &s.items)
            .all(|i| i.id != "link:513"),
        "web pages aren't recordings"
    );
    let bbb_link = by_id(&list, "link:514");
    assert_eq!(bbb_link.kind, ItemKind::BigBlueButton);
    assert!(matches!(&bbb_link.fetch, Fetch::Link { .. }));

    // a label embedding an Aparat video and an uploaded clip
    let label: Vec<&Item> = list.sections[1]
        .items
        .iter()
        .filter(|i| i.cmid == 515)
        .collect();
    assert_eq!(label.len(), 2);
    assert_eq!(label[0].kind, ItemKind::Aparat);
    assert!(!label[0].importable);
    assert_eq!(label[1].kind, ItemKind::File);
    assert_eq!(label[1].title, "clip");
    assert!(matches!(&label[1].fetch, Fetch::Media { token: true, ext, .. } if ext == "webm"));

    // two different YouTube videos on one page, one of them linked twice
    let yts: Vec<&str> = list.sections[1]
        .items
        .iter()
        .filter(|i| i.cmid == 518)
        .map(|i| i.id.as_str())
        .collect();
    assert_eq!(
        yts,
        ["embed:518:/watch?v=aaa111", "embed:518:/watch?v=bbb222"]
    );
    assert_eq!(label[0].title, "Video");

    let page = by_id(&list, "file:516:/voice.ogg");
    assert_eq!(page.title, "Week 1 page");
    assert!(
        list.sections
            .iter()
            .flat_map(|s| &s.items)
            .all(|i| i.cmid != 517),
        "restricted modules are skipped"
    );

    // BigBlueButton through the 4.0 web service
    let w3 = by_id(&list, "bbb:520:12");
    assert_eq!(w3.title, "Week 3 & pricing");
    assert_eq!(w3.date, Some(1700000000));
    assert_eq!(w3.duration_sec, Some(92.0 * 60.0));
    assert!(
        matches!(&w3.fetch, Fetch::Resolve { url } if url.contains("rid=12") && url.contains("rtype=presentation"))
    );
    let w4 = by_id(&list, "bbb:520:13");
    assert!(
        matches!(&w4.fetch, Fetch::Resolve { url } if url.contains("rtype=video")),
        "video playback preferred"
    );
    assert_eq!(w4.duration_sec, None);
    assert!(
        list.sections[2].items.iter().all(|i| i.id != "bbb:520:14"),
        "unpublished recordings are skipped"
    );

    // the old plugin's copy and Adobe Connect need the web session
    assert!(slot.opened);
    let old = by_id(&list, "bbb:521:f00d-1600000000000");
    assert_eq!(old.title, "جلسه دوم");
    assert_eq!(old.date, Some(1600000000));
    assert_eq!(old.duration_sec, Some(75.0 * 60.0));
    let ac = by_id(&list, "connect:522:98765");
    assert_eq!(ac.title, "Session 1 – intro");
    assert!(
        matches!(&ac.fetch, Fetch::Resolve { url } if url.ends_with("/mod/adobeconnect/joinrecording.php?id=522&recording=98765&groupid=0&sesskey=Ses5Key"))
    );

    // one autologin key for the whole listing, and the session cookie that Moodle set last
    let log = log.lock().unwrap();
    assert_eq!(
        log.iter()
            .filter(|r| r.query.get("wsfunction").map(String::as_str)
                == Some("tool_mobile_get_autologin_key"))
            .count(),
        1
    );
    assert!(log.iter().filter(|r| r.path.starts_with("/mod/")).all(|r| r
        .headers
        .get("cookie")
        .map(String::as_str)
        == Some("MoodleSession=s3cond")));
    // listing never follows playback links (Moodle logs those as views)
    assert!(!log
        .iter()
        .any(|r| r.path.ends_with("bbb_view.php") || r.path.ends_with("joinrecording.php")));
}

#[tokio::test]
async fn resolves_playback_links() {
    let (base, _) = fake_moodle(site(true, false));
    let c = Client::new(&base, TOKEN).unwrap();
    let s = open_web_session(&c, 56, Some(PRIVATE)).await.unwrap();
    assert!(!format!("{s:?}").contains("s3cond"));
    let to = resolve_play_link(
        &c,
        &s,
        &format!(
            "{base}/mod/bigbluebuttonbn/bbb_view.php?action=play&bn=3&rid=12&rtype=presentation"
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        to,
        "https://bbb.example.org/playback/presentation/2.3/aaaa-1700000000000"
    );
    let to = resolve_play_link(&c, &s, &format!("{base}/mod/adobeconnect/joinrecording.php?id=522&recording=98765&groupid=0&sesskey=Ses5Key")).await.unwrap();
    assert_eq!(to, "https://connect.example.ir/p8abcdef/?session=na7breeze");
    // Moodle sends a missing recording back to the activity page
    let e = resolve_play_link(
        &c,
        &s,
        &format!("{base}/mod/bigbluebuttonbn/bbb_view.php?action=play&bn=3&rid=99&rtype=video"),
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("didn't give a playback link"));
    // the session never goes to another host
    assert!(resolve_play_link(&c, &s, "https://bbb.example.org/x")
        .await
        .is_err());
    // an ended session is reported as such
    let stale = WebSession {
        cookie: "MoodleSession=old".into(),
        opened: std::time::Instant::now(),
    };
    let e = resolve_play_link(
        &c,
        &stale,
        &format!("{base}/mod/bigbluebuttonbn/bbb_view.php?action=play&rid=12"),
    )
    .await
    .unwrap_err();
    assert!(is_session_expired(&e));
}

#[tokio::test]
async fn explains_when_no_web_session() {
    let (base, _) = fake_moodle(site(false, true));
    let c = Client::new(&base, TOKEN).unwrap();
    let info = c.site_info().await.unwrap();
    let mut slot = SessionSlot::new(&c, info.userid, Some(PRIVATE), None);
    let list = list_course(&c, &info, 263, &mut slot).await.unwrap();
    assert_eq!(list.notices.len(), 1);
    assert!(
        list.notices[0].contains("only once every 6 minutes"),
        "{:?}",
        list.notices
    );
    let old = by_id(&list, "bbb:521:-");
    assert!(!old.importable);
    // without the 4.0 function the core module needs the session too
    assert!(!by_id(&list, "bbb:520:-").importable);
    assert!(!by_id(&list, "connect:522:-").importable);
    // files still list
    assert!(by_id(&list, "file:501:/lecture-1.mp4").importable);

    let e = open_web_session(&c, 56, None).await.unwrap_err();
    assert!(e.to_string().contains("private token"));
}

#[test]
fn rooms_without_recordings_are_empty() {
    let v = json!({ "status": false, "warnings": [{ "item": 4, "warningcode": "instanceprofilewithoutrecordings", "message": "This instance profile cannot display recordings" }] });
    assert_eq!(parse_bbb_recordings(&v).unwrap(), vec![]);
    let v = json!({ "status": false, "warnings": [{ "item": 4, "warningcode": "nosuchinstance", "message": "No such instance" }] });
    assert_eq!(
        parse_bbb_recordings(&v).unwrap_err().to_string(),
        "No such instance"
    );
}

#[test]
fn parses_old_plugin_html_table() {
    let page = r##"<table><tr><th>Playback</th></tr>
        <tr><td><div><a href="#" data-href="https://m.example.org/mod/bigbluebuttonbn/bbb_view.php?action=play&amp;bn=2&amp;mid=m&amp;rid=r1&amp;rtype=presentation" data-action="play">Presentation</a></div></td><td><span>Lecture one</span></td><td></td></tr>
        <tr><td><a href="#" data-href="https://m.example.org/mod/bigbluebuttonbn/bbb_view.php?action=play&amp;bn=2&amp;mid=m&amp;rid=r2&amp;rtype=statistics">Statistics</a></td><td>Stats only</td></tr>
        </table>"##;
    let rows = old_bbb_rows_from_html(page);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "r1");
    assert_eq!(rows[0].name, "Lecture one");
    assert_eq!(rows[0].play_url, "https://m.example.org/mod/bigbluebuttonbn/bbb_view.php?action=play&bn=2&mid=m&rid=r1&rtype=presentation");
}

#[test]
fn html_helpers() {
    assert_eq!(
        strip_tags("<b>a &amp; b</b>\n <i>c&#39;d</i> &#x645;"),
        "a & b c'd م"
    );
    assert_eq!(decode_entities("&unknown; &lt;"), "&unknown; <");
    assert!(is_connect_link(
        &Url::parse("https://connect.uni.ir/p1a2b3c4d5/").unwrap()
    ));
    assert!(is_connect_link(
        &Url::parse("https://vc.uni.ir/rx1y2z3w4/?proto=true").unwrap()
    ));
    assert!(!is_connect_link(
        &Url::parse("https://shop.example.com/products/").unwrap()
    ));
    assert!(is_bbb_playback(
        &Url::parse("https://bbb.x.org/playback/presentation/2.0/playback.html?meetingId=abc")
            .unwrap()
    ));
    let e = MoodleError::new("weird", "<p>Something <b>odd</b></p>");
    assert_eq!(e.to_string(), "Something odd");
}

/// Live check against a real site, off by default. Only use public demo accounts, e.g.
/// `WWTA_MOODLE_LIVE=https://school.moodledemo.net WWTA_MOODLE_USER=student
/// WWTA_MOODLE_PASS=<published demo password> cargo test -p wwta-core moodle::tests::live -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn live() {
    let (Ok(url), Ok(user), Ok(pass)) = (
        std::env::var("WWTA_MOODLE_LIVE"),
        std::env::var("WWTA_MOODLE_USER"),
        std::env::var("WWTA_MOODLE_PASS"),
    ) else {
        panic!("set WWTA_MOODLE_LIVE, WWTA_MOODLE_USER and WWTA_MOODLE_PASS");
    };
    let check = check_site(&url).await.unwrap();
    println!("site check: {check:#?}");
    let token = login(&check.url, &user, &pass).await.unwrap();
    println!("private token: {}", token.private_token.is_some());
    let c = Client::new(&check.url, &token.token).unwrap();
    let info = c.site_info().await.unwrap();
    println!(
        "release {} ({}), user {}, downloadfiles {}, bbb ws {}",
        info.release,
        info.major_version(),
        info.userid,
        info.downloadfiles,
        info.has_function("mod_bigbluebuttonbn_get_recordings")
    );
    let courses = c.courses(info.userid).await.unwrap();
    println!("{} courses", courses.len());
    let mut slot = SessionSlot::new(&c, info.userid, token.private_token.as_deref(), None);
    let only: Option<i64> = std::env::var("WWTA_MOODLE_COURSE")
        .ok()
        .and_then(|c| c.parse().ok());
    for course in courses.iter().filter(|k| only.is_none_or(|o| o == k.id)) {
        let list = match list_course(&c, &info, course.id, &mut slot).await {
            Ok(l) => l,
            Err(e) => {
                println!("course {}: error {e}", course.id);
                continue;
            }
        };
        if std::env::var("WWTA_MOODLE_DOWNLOAD").is_ok() {
            for i in list.sections.iter().flat_map(|s| &s.items) {
                if let Fetch::Media {
                    url,
                    ext,
                    token: true,
                } = &i.fetch
                {
                    let dir = tempfile::tempdir().unwrap();
                    let got = crate::remote::download_media(
                        &c.file_download_url(url).unwrap(),
                        &crate::remote::Auth::default(),
                        dir.path(),
                        "source",
                        Some(ext),
                        &std::sync::atomic::AtomicBool::new(false),
                        &mut |_, _| {},
                    )
                    .await
                    .unwrap();
                    let head = std::fs::read(&got.path).unwrap();
                    println!(
                        "downloaded {} ({} bytes, starts {:?})",
                        i.id,
                        got.bytes,
                        String::from_utf8_lossy(&head[..4.min(head.len())])
                    );
                    break;
                }
            }
        }
        let n: usize = list.sections.iter().map(|s| s.items.len()).sum();
        println!(
            "course {} {:?}: {} sections with recordings, {n} items, notices {:?}",
            course.id,
            course.fullname,
            list.sections.len(),
            list.notices
        );
        for s in &list.sections {
            for i in &s.items {
                println!(
                    "  [{}] {} | {:?} | {} | importable {} | date {:?} | dur {:?} | size {:?} | {:?}",
                    s.name, i.id, i.kind, i.title, i.importable, i.date, i.duration_sec, i.size, i.note
                );
            }
        }
    }
    println!("web session opened: {}", slot.opened);
    // Opens a web session with an autologin key (Moodle allows one every 6 minutes per user).
    if std::env::var("WWTA_MOODLE_SESSION").is_ok() && !slot.opened {
        let s = open_web_session(&c, info.userid, token.private_token.as_deref())
            .await
            .unwrap();
        match session_get(&c, &s, &format!("{}/user/profile.php", check.url))
            .await
            .unwrap()
        {
            Fetched::Page(p) => println!(
                "web session works: profile page {} bytes, has name {}",
                p.len(),
                p.contains(&info.fullname)
            ),
            Fetched::Redirect(to) => panic!("profile redirected to {to}"),
        }
    }
}
