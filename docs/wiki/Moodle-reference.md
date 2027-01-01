# Moodle

[Wiki home](Home.md) › Developer reference. For the user's steps, read [Importing recordings](Importing-recordings.md#moodle-courses).

The Moodle connector signs in to a Moodle site the way the official Moodle app does, lists the
recordings in one of the user's courses, and imports the ones the user picks. It is built for
students whose class recordings sit in Moodle: uploaded files, links, BigBlueButton and Adobe
Connect recordings.

The connector never downloads anything itself. For every item it works out a link and hands it
to `import_url`, the same command a pasted link uses (see
[`remote_import.rs`](../../src-tauri/src/remote_import.rs)).

## The pieces

| File | What's there |
|---|---|
| [`crates/wwta-core/src/moodle.rs`](../../crates/wwta-core/src/moodle.rs) | The client: address clean-up, site check, sign-in, web service calls, finding recordings, web sessions |
| [`crates/wwta-core/src/moodle/tests.rs`](../../crates/wwta-core/src/moodle/tests.rs) | Tests against a fake Moodle server, and an opt-in live test |
| [`src-tauri/src/moodle.rs`](../../src-tauri/src/moodle.rs) | The commands, the sites file, in-memory sessions and listings, analytics events |
| [`crates/wwta-core/src/db.rs`](../../crates/wwta-core/src/db.rs) | The `moodle_items` table: which Moodle item each recording came from |
| [`src/components/MoodleDialog.tsx`](../../src/components/MoodleDialog.tsx), [`src/store/moodle.ts`](../../src/store/moodle.ts) | The dialog: sites, sign-in, courses, recordings |
| [`src/lib/mockMoodle.ts`](../../src/lib/mockMoodle.ts) | The connector in the browser mock |

```mermaid
sequenceDiagram
  autonumber
  participant UI as MoodleDialog
  participant Cmd as src-tauri moodle.rs
  participant M as Moodle site
  participant Imp as import_url

  UI->>Cmd: moodle_check_site(address)
  Cmd->>M: tool_mobile_get_public_config (no sign-in)
  UI->>Cmd: moodle_add_site(address, username, password)
  Cmd->>M: login/token.php (service moodle_mobile_app)
  M-->>Cmd: token, privatetoken
  Cmd->>M: core_webservice_get_site_info
  Cmd->>Cmd: save moodle-sites.json (0600)
  UI->>Cmd: moodle_list_courses(site)
  Cmd->>M: core_enrol_get_users_courses
  UI->>Cmd: moodle_list_recordings(site, course)
  Cmd->>M: core_course_get_contents, BigBlueButton functions
  opt recordings Moodle shows only on web pages
    Cmd->>M: tool_mobile_get_autologin_key, autologin.php
    Cmd->>M: activity pages with the session cookie
  end
  UI->>Cmd: moodle_import(site, course, item ids)
  Cmd->>Imp: file URL + token, or the playback link's target
  Cmd->>Cmd: moodle_items: item id → recording id
```

## Commands

| Command | Does |
|---|---|
| `moodle_check_site(address)` | Cleans up the address and reads the site's public config. Returns `SiteCheck`: the site's own address and name, whether the app service is on, the login type, https, a course id from a pasted course address, and `problem` (why the app can't sign in) or `warning` |
| `moodle_add_site(address, username, password)` | Checks the site again, signs in, reads the site info and saves the site. Signing in again to the same site and user replaces the token and keeps the id |
| `moodle_list_sites()` | The connected sites, without tokens (`MoodleSite`) |
| `moodle_remove_site(siteId)` | Forgets a site and its token. `moodle_items` rows stay, so re-adding the site still knows what was imported |
| `moodle_list_courses(siteId)` | Enrolled courses: visible ones first, most recently opened first |
| `moodle_list_recordings(siteId, courseId)` | The course's recordings by section, with `recordingId` set on items already in the library. The listing is kept in memory for `moodle_import` |
| `moodle_import(siteId, courseId, itemIds)` | Imports items of the listed course, one `import_url` call each. Returns one result per item: the new recording, or an error |

A site whose token stops working (`invalidtoken`, `accessexception`) gets `needsSignIn` in the
sites file, and the dialog offers **Sign in again**.

Agents connected over [MCP](MCP-reference.md) reach the last four through `list_moodle_sites`,
`list_moodle_courses`, `list_moodle_recordings` and `import_moodle_recordings` (the app must be
running). Their results leave out tokens, the username and the user's full name. Adding a site
stays in the app, since it takes the user's password.

## The site address

`normalize_address` turns what the user typed into the site's root:

- No scheme: `https://` is assumed. If that fails to connect, `check_site` tries `http://`.
- The path is cut at the first segment that is one of Moodle's own pages (`course`, `mod`,
  `login`, `my`, `user`, `admin`, `webservice`, `pluginfile.php`, … or anything ending in `.php`),
  so `https://x.edu/moodle/course/view.php?id=263` becomes `https://x.edu/moodle`.
- `/course/view.php?id=N` also gives the course id; after sign-in the dialog opens that course.
- User names and passwords inside the URL are removed.

After the check, the address the site reports (`httpswwwroot`, else `wwwroot`) is used from then on.

## Site check

`tool_mobile_get_public_config` is called through `lib/ajax/service-nologin.php`, which needs no
sign-in. It exists since Moodle 3.2; older sites get "too old". The fields used:

| Field | Meaning |
|---|---|
| `enablewebservices`, `enablemobilewebservice` | Both must be 1, or no app can sign in |
| `typeoflogin` | 1 = username and password in the app (supported). 2 = in the browser, 3 = in an embedded browser: single sign-on, not supported yet; the user is told to download recordings from the website |
| `maintenanceenabled` | Sign-in is refused during maintenance |
| `authloginviaemail` | The username field says "Username or email" |
| `identityproviders` | Names of SSO buttons on the login page (shown for information only) |
| `sitename`, `wwwroot`, `httpswwwroot` | Shown and used as the site's address |

Single sign-on would need the `admin/tool/mobile/launch.php` flow (open the browser, catch the
`moodlemobile://token=…` redirect, decode the base64 token). It is left out because it needs a
URL scheme handler registered with the operating system on all three platforms.

## Sign-in and what is stored

`login/token.php` with `username`, `password` and `service=moodle_mobile_app`, sent as a form
body (never in the URL). It answers `{token, privatetoken}`. Moodle sends `privatetoken` only
over https and only to users who aren't site administrators; it is needed for web sessions
(below). Errors come back as `{error, errorcode}` from `token.php` and as
`{exception, errorcode, message}` from the web service. `MoodleError` keeps the code for
analytics and shows a plain sentence:

| Code | Shown |
|---|---|
| `invalidlogin` | The username or password is wrong. |
| `enablewsdescription`, `servicenotavailable` | The site has web services or the app's service turned off |
| `sitemaintenance` | The site is in maintenance mode |
| `usernotconfirmed`, `passwordisexpired`, `forcepasswordchangenotice`, `usernotfullysetup`, `sitepolicynotagreed`, `restoredaccountresetpassword` | What to do on the website first |
| `invalidtoken`, `accessexception` | Sign in again |
| `autologinkeygenerationlockout` | One web session per 6 minutes; try again later |
| others | The site's own message, without HTML |

Sites are saved in `moodle-sites.json` in the app data folder: id, address, site name, username,
full name, user id, token, private token, Moodle release, date added, `needsSignIn`. The file is
written like `settings.json`, except that the temporary file is created with mode 0600 before
the tokens are written into it, then renamed. On Windows the app data folder is already private
to the user. The password is never stored.

Tokens stay in Rust. The UI gets `MoodleSite`, which has no token fields. Request errors are
stripped of their URL (`reqwest::Error::without_url`) because file URLs carry `token=`;
`remote::download_media` does the same. Nothing in the connector logs URLs.

## Web service calls

All calls are `POST webservice/rest/server.php?moodlewsrestformat=json&wsfunction=<name>`, with
`wstoken` and the arguments in the form body.

| Function | Used for | Available |
|---|---|---|
| `core_webservice_get_site_info` | User id, site name, release, the list of functions the token may call, `downloadfiles` | All versions |
| `core_enrol_get_users_courses` | The course list | All versions |
| `core_course_get_contents` | Sections, modules, their `contents[]` (files with `fileurl`, `mimetype`, size, dates) and `description` | All versions; `mimetype` since 3.3 |
| `mod_bigbluebuttonbn_get_recordings` | BigBlueButton recordings of one room | Moodle 4.0+ (core module) |
| `tool_mobile_get_autologin_key` | A key for one web session | Moodle 3.2+ |

`mod_bigbluebuttonbn_get_bigbluebuttonbns_by_courses` isn't called: the room's instance id
comes with the module in `core_course_get_contents`, and modules the user can't see are skipped
there already (`uservisible` false).

## Finding recordings

`list_course` walks every visible module of every section and makes `Item`s. Sections without
recordings are left out.

| Where | What becomes an item | Kind | How it is imported |
|---|---|---|---|
| Files of resources, folders and pages (`contents[]` with `type` "file") | Audio or video MIME type, or a media extension the app reads | `file` | `fileurl` moved to `webservice/pluginfile.php` with `token=` added; `mediaExt` from the MIME type or the name |
| URL activities (`modname` "url") | A link to a media file | `mediaLink` | The link itself, with `mediaExt` |
| | A BigBlueButton playback page (`/playback/…`, `playback.html?meetingId=`) | `bigBlueButton` | The link itself |
| | An Adobe Connect recording (`/p1a2b3…/` on a host with "connect" or "adobe" in it, or with `session=`/`proto=`) | `adobeConnect` | The link itself |
| | YouTube, Aparat | `youTube`, `aparat` | Listed, not importable yet |
| | Any other web page | none | |
| Any module's `description` (labels, pages) | `<video>`, `<audio>`, `<source>`, `<iframe>`, `<a>` pointing at media, YouTube, Aparat or BigBlueButton | as above | as above |
| BigBlueButton rooms | Each published recording | `bigBlueButton` | See below |
| Adobe Connect activities | Each recording on the activity page | `adobeConnect` | See below |

The token is added only when the file URL is on the site's own host, port and path. A link to
another server never gets it.

Titles: a resource gets the activity's name; a folder or page with several files gets
"Activity – file name"; files embedded in labels get the file name, because a label's "name" is
the start of its text. BigBlueButton recordings get their own name, or the room's name and date.

Every item has an `id` that stays the same between visits: `file:<cmid>:<path>`,
`link:<cmid>`, `embed:<cmid>:<path or link>`, `bbb:<cmid>:<recording id>`,
`connect:<cmid>:<sco id>`. A placeholder that only reports a problem ends in `:-`.

### What is already imported

`moodle_import` stores `(site address, item id) → recording id` in `moodle_items`, which
references `recordings` with `ON DELETE CASCADE`. `moodle_list_recordings` reads it back:
items whose recording still exists get `recordingId`. Deleting the recording frees the item, and
the dialog lets a failed import (recording status `error`) be picked again. The site address,
not the site id, is the key, so removing and re-adding a site keeps the marks.

## BigBlueButton

On Moodle 4.0 and later, BigBlueButton is a core module and `mod_bigbluebuttonbn_get_recordings`
returns the recordings table the activity page shows. Its `tabledata.data` is a JSON string of
rows (see `recording_data::get_recording_table` in Moodle's
`mod/bigbluebuttonbn/classes/local/bigbluebutton/recordings/`):

| Column | Content |
|---|---|
| `playback` | HTML with one link per playback format: `<a href=".../mod/bigbluebuttonbn/bbb_view.php?action=play&bn=…&rid=…&rtype=presentation" data-target="presentation">` |
| `recording` | The name, inside an "in place editable" span; its `data-value` attribute is read |
| `date` | Start time in milliseconds |
| `duration` | Length in minutes, from the first playback that has one |

Rows without playback links (unpublished recordings) are skipped. A room created without
recordings answers `status: false` with the warning `instanceprofilewithoutrecordings` and is
treated as empty. Formats are chosen in the order `video`, `presentation`, `podcast`,
`screenshare`; `statistics` and `notes` are never chosen.

The playback link is not the recording: `bbb_view.php?action=play` checks the Moodle session and
redirects to the BigBlueButton server's playback URL. A web service token can't open it, so the
connector opens a web session (below) and reads the redirect without following it
(`resolve_play_link`). Moodle logs that as the user playing the recording, so it happens only
for recordings being imported, never while listing. The target is handed to `import_url`.

`import_url` recognises BigBlueButton playback links only once BigBlueButton support lands in
`remote::classify`. Until then such links fall through to the Adobe Connect path and the
recording fails with that error.

### Before Moodle 4.0, and `littleredbuttonbn`

Before 4.0, BigBlueButton was the BigBlueButtonBN plugin by Blindside Networks. Its 2.x versions
have no web service function for recordings; the activity page fills its table from
`bbb_ajax.php?action=recording_list_table`, a JSONP answer. `littleredbuttonbn` is the same
plugin with every "BigBlueButton" renamed to "LittleRedButton" (its public `README.md` and
`db/install.xml` match BigBlueButtonBN 2.4), installed next to the core module. Paths keep
`bbb_view.php` and `bbb_ajax.php`.

For these rooms (`bigbluebuttonbn` on a site without `mod_bigbluebuttonbn_get_recordings`, and
any `littleredbuttonbn`), `scrape_old_bbb` uses a web session:

1. `GET mod/<module>/view.php?id=<cmid>`. This also stores the room in the Moodle session, which
   `bbb_ajax.php` requires. If the room is set to show recordings as plain HTML, the table is in
   this page and is read from it (one `<tr>` per recording, name in the second cell).
2. Otherwise the page's `M.cfg` gives the `sesskey`, and
   `GET mod/<module>/bbb_ajax.php?sesskey=…&callback=wwta&id=<instance>&action=recording_list_table`
   gives `wwta({…, "data": {"columns": […], "data": [rows]}});`. The rows have the same columns
   as in 4.x, with the play link in `data-href` (`bbb_view.php?action=play&bn=…&mid=…&rid=…&rtype=…`).

Rooms are read one at a time, because the plugin keeps only the last viewed room in the session.
This path was written from the plugin's source (`viewlib.php`, `brokerlib.php`, `bbb_ajax.php`
on the `v2.4-stable` branch) and tested against a fake server only; no live 3.x site with
recordings was available.

## Adobe Connect

`mod_adobeconnect` has no web service functions, so its recordings are read from the activity
page with a web session: links to `joinrecording.php?id=…&recording=<sco id>&groupid=…&sesskey=…`.
At import, `joinrecording.php` signs in to Connect as the user and redirects to
`https://<connect server>/<recording>/?session=<BREEZESESSION>`; that link goes to `import_url`,
whose Adobe Connect importer downloads the source archive with the session. Untested against a
real site.

## Web sessions

Some pages only work for a signed-in browser. `open_web_session` turns the token into one, as
the Moodle app does when it opens a page in the browser:

1. `tool_mobile_get_autologin_key` with the private token in the POST body. Moodle refuses it
   when the private token is in the URL, and when the user agent doesn't contain `MoodleMobile`
   (a guard against web pages asking for keys), so this one request adds `MoodleMobile` to the
   app's user agent.
2. `GET admin/tool/mobile/autologin.php?userid=…&key=…&urltogo=<site>/` without following
   redirects. Moodle logs the user in and sets `MoodleSession…` cookies; the last one wins,
   because logging in replaces the session id.

Conditions, all from Moodle: the site uses https, the user isn't a site administrator, the
private token was sent at sign-in, and at most one key per user every 6 minutes
(`autologinmintimebetweenreq`). Using the Moodle app on the phone counts too.

A session is opened at most once per listing or import (`SessionSlot`), kept in memory for 30
minutes, and dropped when a page redirects to `login/index.php`; then one new session is tried.
Session requests go only to the site's own host. When no session can be opened, rooms and
activities that need one show as a placeholder item, and the listing has one notice with the
reason.

## Analytics

Counts only, from [`src-tauri/src/moodle.rs`](../../src-tauri/src/moodle.rs). No addresses,
site or course names, usernames or tokens.

| Event | Properties |
|---|---|
| `moodle site checked` | `login_type`, `mobile_service`, `https` |
| `moodle sign-in failed` | `error_code` (Moodle's code, such as `invalidlogin`) |
| `moodle site connected` | `moodle_version` (major, such as `4.4`), `private_token`, `https`, `bbb_web_service`, `reconnected` |
| `moodle site removed` | none |
| `moodle course listed` | Counts of sections, items, importable and already imported items, notices, and items per kind |
| `moodle items imported` | Count, failures, and items per kind |

## Testing

- `cargo test -p wwta-core moodle` runs the client against a fake Moodle server: public config
  shapes (one modelled on a Moodle 3.x site), `token.php` errors, a course with every
  module type, BigBlueButton 4.x tables, the old plugin's JSONP through a web session, Adobe
  Connect pages, playback redirects, the autologin lock-out, and that tokens never appear in
  URLs or `Debug` output.
- `cargo test -p what-was-that-about moodle` checks the sites file is 0600 and the UI type has no
  tokens.
- `pnpm test src/components/MoodleDialog.test.tsx` runs the dialog against the browser mock.
- The live test is ignored by default. Use only public demo accounts, such as the ones the
  [Mount Orange demo site](https://school.moodledemo.net) lists on its login page:

  ```sh
  WWTA_MOODLE_LIVE=https://school.moodledemo.net WWTA_MOODLE_USER=student WWTA_MOODLE_PASS=<demo password> \
    cargo test -p wwta-core moodle::tests::live -- --ignored --nocapture
  ```

  `WWTA_MOODLE_COURSE=<id>` limits it to one course, `WWTA_MOODLE_DOWNLOAD=1` downloads the
  first file with the token, `WWTA_MOODLE_SESSION=1` opens a web session (this uses up the
  6-minute autologin allowance for that account).

In the browser mock, addresses choose the case: one ending in `.ir` or containing `postmba`
gives a Persian site with the old BigBlueButton plugin, Adobe Connect and Aparat items;
`sso` gives a single sign-on site, `nomobile` a site with the app service off, `notmoodle` an
error. The password `wrong` fails. Course `STAT150` on the English site shows the web-session
lock-out notice.

## Not done yet

- Single sign-on sites (`typeoflogin` 2 or 3).
- YouTube and Aparat links are listed but can't be imported.
- BigBlueButton playback links import once `import_url` supports BigBlueButton.
- The pre-4.0 BigBlueButton path and Adobe Connect were tested against a fake server only.
- Media in a page's own HTML (`index.html` in `contents[]`) isn't read; media in descriptions is.

## See also

- [Importing recordings](Importing-recordings.md#moodle-courses)
- [Adobe Connect](Adobe-Connect-reference.md)
- [Architecture](Architecture-reference.md)
- [Telemetry](Telemetry-reference.md)
