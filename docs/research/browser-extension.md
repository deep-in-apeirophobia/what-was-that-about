# "Send to app" browser extension: store publishing and app communication

Research as of 2026-12-19. **[V]** marks a verified fact, with its source linked. **[I]** marks my inference or recommendation. developer.chrome.com refuses automated fetches from this machine, so Chrome pages were read from Wayback Machine snapshots taken 2026-11-24 to 2026-12-17. The links below point at the live pages.

## Summary

1. All three stores can publish **updates** from CI with no human step. Chrome and Edge can't create the **first** listing by API, so each needs one manual first submission in its dashboard. Firefox can create it with `web-ext sign` v8+ or the AMO v5 API.
2. Chrome: use **CWS API v2 with a service account**. Publishers created after 2026-12-16 can't call v1 at all, and v1 shuts down on 2027-06-30. `wxt submit` 6.2.0 supports this, but only with `CHROME_API_VERSION=v2` set. Left unset, it uses v1.1, and WXT's own example workflow still uses the v1.1 secrets.
3. Review is the part you can't automate. Chrome says "within a few days, up to a few weeks" and flags `cookies` + `webRequest` + broad host permissions as reasons for longer reviews. Edge says "up to 7 business days". Firefox says "up to 24 hours" unless a version is picked for manual review.
4. Off-store installs: Chrome and Edge on Windows and macOS only accept extensions from their stores (or by enterprise policy). Linux allows external CRX files. Firefox installs a self-hosted XPI that Mozilla has signed (unlisted channel), and it updates through `update_url`.
5. Firefox needs a sources ZIP with every version, plus `data_collection_permissions` in the manifest (mandatory for new add-ons since 2025-11-03). Chrome will require a privacy policy URL on every submission after a transition that starts in January 2027.
6. Recommended link to the app: **native messaging**. The app writes the host manifests itself, at user level, on every start, for Chrome, Edge, Chromium, Brave, Vivaldi and Firefox. No port, no pairing, and the browser checks which extension is calling. Keep the `wwta://` deep link only to open or focus the app, never to carry cookies. A loopback server is the fallback if Flatpak/Snap browsers turn out to matter.
7. Build it as a **separate extension**, not a feature of the BBB exporter. The two have different single purposes, and the review risk differs: `cookies` + `webRequest` + `nativeMessaging`. I'd keep it in the app repo, since the message protocol and the allowed extension IDs change together with the app. Copy `lib/bbb/url.ts` (41 lines). The app downloads the recording, so the rest of `lib/bbb` isn't needed.
8. One-time cost: US$5 for Chrome. Edge and Firefox are free. Expect about a day of form-filling plus 1–3 weeks of waiting on first reviews. **Check the country list first**: Chrome's registration page lists supported countries (Iran, for example, is not on it), and Partner Center has similar limits.

---

## 1. Chrome Web Store

| | |
|---|---|
| **Automatable?** | Yes, for updates: upload → publish → poll status, from CI with a service account. **[V]** The API can't create items ([API reference](https://developer.chrome.com/docs/webstore/api), [Use the API](https://developer.chrome.com/docs/webstore/using-api)). |
| **One-time manual steps** | Register and pay the fee. Enable 2-step verification. Upload the first ZIP in the dashboard. Fill in the Store listing, Privacy (single purpose, a justification for each permission, remote code, data-use certification, privacy policy URL), Distribution and Test instructions tabs. Submit. Then: create a Google Cloud project, enable the CWS API, create a service account and a JSON key, and add the account's email under Developer Dashboard → Account. |
| **Secrets** | `CHROME_API_VERSION=v2`, `CHROME_PUBLISHER_ID`, `CHROME_EXTENSION_ID`, `CHROME_SERVICE_ACCOUNT_CLIENT_EMAIL`, `CHROME_SERVICE_ACCOUNT_PRIVATE_KEY` (or the OAuth client + refresh token, which v2 also accepts). |
| **Typical update review** | "within a few days, but it can take up to a few weeks". Contact support after 3 weeks. |
| **Sources** | [Review process](https://developer.chrome.com/docs/webstore/review-process), [Service accounts](https://developer.chrome.com/docs/webstore/service-accounts), [API v2 blog (2025-10-15)](https://developer.chrome.com/blog/cws-api-v2), [CWS updates (2026-12-16)](https://developer.chrome.com/blog/cws-updates-dec-2026), [Publish](https://developer.chrome.com/docs/webstore/publish), [Privacy fields](https://developer.chrome.com/docs/webstore/cws-dashboard-privacy), [Register](https://developer.chrome.com/docs/webstore/register), [Update](https://developer.chrome.com/docs/webstore/update) |

### API v2 (verified)

- **[V]** Base URL is `https://chromewebstore.googleapis.com/v2/publishers/PUBLISHER_ID/items/EXTENSION_ID`. Methods: `upload`, `:publish`, `:fetchStatus` (returns both `publishedItemRevisionStatus` and `submittedItemRevisionStatus`), `:cancelSubmission`, `:setPublishedDeployPercentage`, plus `rollback`, `fetchReviews`, `getRatingSummary` and `queryMetrics`, added in December 2026 ([blog v2](https://developer.chrome.com/blog/cws-api-v2), [Use the API](https://developer.chrome.com/docs/webstore/using-api), [Dec 2026 updates](https://developer.chrome.com/blog/cws-updates-dec-2026)).
- **[V]** Write scope: `https://www.googleapis.com/auth/chromewebstore`. Read-only calls also accept `.../chromewebstore.readonly`. v1 refresh tokens keep working with v2 ([Use the API](https://developer.chrome.com/docs/webstore/using-api)).
- **[V]** Service accounts: "you can only add one service account to your publisher." It gets authority over everything the publisher owns. You can get tokens through `gcloud ... --impersonate-service-account` or a JWT signed with a JSON key ([Service accounts](https://developer.chrome.com/docs/webstore/service-accounts)).
- **[V]** `publishType: STAGED_PUBLISH` stages the item after review instead of publishing it. After review, "you will have up to 30 days to publish", after which the submission goes back to a draft ([blog v2](https://developer.chrome.com/blog/cws-api-v2), [Publish](https://developer.chrome.com/docs/webstore/publish)).
- **[V]** v1 sunset: since 2026-12-16 new publishers can't call v1. Deprecation headers start in January 2027. From 2027-04-06 calls must send `acknowledgeDeprecation`. Shutdown is 2027-06-30 ([Dec 2026 updates](https://developer.chrome.com/blog/cws-updates-dec-2026)).
- **[V]** Apps with the write scope may not get Google "verified" status. "Unverified status won't block your ability to utilize this API" ([API reference](https://developer.chrome.com/docs/webstore/api)).
- **[V]** Partial rollout applies only to items with more than 10,000 seven-day active users ([Update](https://developer.chrome.com/docs/webstore/update)).

### First submission (verified)

- **[V]** "pay a one-time registration fee". The page doesn't state the amount ([Register](https://developer.chrome.com/docs/webstore/register)). The amount is US$5 per [Chromium blog 2020](https://blog.chromium.org/2020/03/new-developer-dashboard-and.html). **[I]** I found nothing newer that changes it.
- **[V]** Registration only works from the listed countries. As of the 2026-12 page, 208 countries and regions are listed. Iran, Syria and Cuba, for example, are not ([Register](https://developer.chrome.com/docs/webstore/register)).
- **[V]** 2-step verification is required to publish or update ([Use the API](https://developer.chrome.com/docs/webstore/using-api)).
- **[V]** A new publisher can have at most two published extensions. You can request more ([Publish](https://developer.chrome.com/docs/webstore/publish)). **[I]** That matters if both the BBB exporter and the send-to-app extension go up under the same publisher: that's exactly two.
- **[V]** Privacy tab fields: a single-purpose description, a justification for each permission, a remote-code declaration (none is allowed in MV3), data-use disclosures and certification, and a privacy policy URL ([Privacy fields](https://developer.chrome.com/docs/webstore/cws-dashboard-privacy)). "Requesting broader permissions than necessary may cause your extension to be rejected."
- **[V]** Coming in January 2027: an explicit "I do not collect any user data" checkbox, and a privacy policy URL "required for all new item submissions and item updates" after a four-week transition ([Dec 2026 updates](https://developer.chrome.com/blog/cws-updates-dec-2026)). **[I]** Host a privacy policy page before the first submission, e.g. on GitHub Pages or in the app's docs.
- **[I]** "Trader / non-trader" declaration: the dashboard asks for this (an EU DSA requirement), but none of the pages I read describe it. Expect it on the Account page.

### Review behaviour

- **[V]** "All submissions—whether for a new item or an update to an existing one—are subject to the same review process." Things that slow review: new developers, new extensions, "dangerous permission requests", significant code changes. Also: "broad host permissions or sensitive execution permissions", where the page names **`cookies` and `webRequest`** as examples, and a lot of code or minified code ([Review process](https://developer.chrome.com/docs/webstore/review-process)).
- **[V]** A rejected submission leaves the published listing and CRX unchanged ([Review process](https://developer.chrome.com/docs/webstore/review-process)). **[I]** So the previous version stays live while an update is pending.
- **[V]** You can cancel a pending review and upload again, in the dashboard or with `:cancelSubmission` ([Publish](https://developer.chrome.com/docs/webstore/publish), [blog v2](https://developer.chrome.com/blog/cws-api-v2)). publish-browser-extension exposes this as `CHROME_CANCEL_PENDING` (from its [config reference](https://github.com/aklinker1/publish-browser-extension/blob/main/docs/config-reference.md)). **[I]** Without it, a second upload while one is pending fails. Set it in CI so the newest tag always wins.
- **[V]** The review page says nothing about `nativeMessaging`. **[I]** It probably counts as a sensitive permission, so explain it in the justification ("talks only to the What Was That About desktop app, which the user installs separately").
- **[I]** To keep reviews short: declare no host permissions at install. Put `https://*/*` under `optional_host_permissions` (the exporter already does this) and call `permissions.request` for the one recording host when the user clicks. Ship code that isn't minified (`vite.build.minify: false`). Reviews still won't be fast. Plan on days, not hours.

### Self-hosting a .crx

- **[V]** Chrome supports two "external" install methods: a preferences JSON file (macOS, Linux) and the registry (Windows). "On Windows and macOS, the update_URL must point to the Chrome Web Store." "As of Chrome 33, no external installs are allowed from a path to a local CRX file on Windows… As of Chrome 44… on Mac OS." On Linux, the JSON can point at a CRX file or a self-hosted `updates.xml`, and the extension installs without a prompt ([Alternative installation methods](https://developer.chrome.com/docs/extensions/how-to/distribute/install-extensions)).
- **[V]** Edge documents the same two methods (registry on Windows, preferences JSON on macOS/Linux). The `BlockExternalExtensions` policy turns them off ([Edge alternate distribution](https://learn.microsoft.com/en-us/microsoft-edge/extensions/developer-guide/alternate-distribution-options)). No Edge page says a user can install an off-store CRX from a website.
- **[I]** So for Windows-first users there are only two options: a store listing, or "Load unpacked" in developer mode (what the exporter does today, with no auto-update). A self-hosted CRX is only realistic on Linux.
- Footnote: enterprise policy (`ExtensionInstallForcelist` / `ExtensionSettings`) can force-install a self-hosted CRX on any OS. It needs managed devices, so it isn't relevant to consumers.

---

## 2. Firefox (addons.mozilla.org)

| | |
|---|---|
| **Automatable?** | Yes, including the **first** submission: `web-ext sign` v8+ and the AMO v5 Add-on Create API can create a listed add-on. **[V]** ([Signing overview](https://extensionworkshop.com/documentation/publish/signing-and-distribution-overview/)) |
| **One-time manual steps** | Create a Mozilla account, generate API credentials at [addons.mozilla.org/developers/addon/api/key](https://addons.mozilla.org/en-US/developers/addon/api/key/), and accept the distribution agreement. Pick a fixed `browser_specific_settings.gecko.id`. Write the AMO metadata (name, summary, categories, license) once. Check that the sources ZIP rebuilds to the same output. |
| **Secrets** | `FIREFOX_EXTENSION_ID` (the gecko id), `FIREFOX_JWT_ISSUER`, `FIREFOX_JWT_SECRET`, and optionally `FIREFOX_CHANNEL` (`listed` is the default). With `web-ext`: `WEB_EXT_API_KEY`, `WEB_EXT_API_SECRET`, `WEB_EXT_CHANNEL`. |
| **Typical update review** | "It can take up to 24 hours for your submission to be signed and published, or longer if your submission is selected for manual review." Any version can be reviewed by hand later, and a review can reject current and earlier versions. |
| **Sources** | [Signing & distribution](https://extensionworkshop.com/documentation/publish/signing-and-distribution-overview/), [web-ext reference](https://extensionworkshop.com/documentation/develop/web-ext-command-reference/), [Self-distribution](https://extensionworkshop.com/documentation/publish/self-distribution/), [Updating](https://extensionworkshop.com/documentation/manage/updating-your-extension/), [Source code submission](https://extensionworkshop.com/documentation/publish/source-code-submission/), [AMO API auth](https://mozilla.github.io/addons-server/topics/api/auth.html), [AMO add-ons API](https://mozilla.github.io/addons-server/topics/api/addons.html), [Built-in data consent](https://extensionworkshop.com/documentation/develop/firefox-builtin-data-consent/) |

- **[V]** Listed versus unlisted. Listed add-ons appear on AMO, and Firefox updates them from AMO. Unlisted ("self-distributed") add-ons are signed by AMO but not shown there. You host the XPI yourself (served as `application/x-xpinstall`) and point `browser_specific_settings.gecko.update_url` at an `updates.json` that **must be served over HTTPS**. Each `update_link` must be HTTPS or come with an `update_hash`. Both channels go through automated validation before signing and can be reviewed by hand at any time ([Signing overview](https://extensionworkshop.com/documentation/publish/signing-and-distribution-overview/), [Updating](https://extensionworkshop.com/documentation/manage/updating-your-extension/)).
- **[V]** `web-ext sign` flags: `--channel listed|unlisted`, `--api-key`, `--api-secret`, `--amo-metadata` (JSON with `summary`, `categories` and version `license`, needed for the first listed submission), `--upload-source-code`, and `--approval-timeout` (default 15 minutes; `0` means don't wait) ([web-ext reference](https://extensionworkshop.com/documentation/develop/web-ext-command-reference/)).
- **[V]** JWT: HMAC-SHA256 with the API secret, `iss` = API key, and `exp` at most 5 minutes after `iat` ([AMO auth](https://mozilla.github.io/addons-server/topics/api/auth.html)).
- **[V]** Source code: required when a bundler or minifier produced the files. Reviewers rebuild it ("There must be no differences") on Ubuntu 24.04 ARM64 with Node 24.14 and npm 11.9 by default, using open-source tools and a lockfile ([Source code submission](https://extensionworkshop.com/documentation/publish/source-code-submission/)). **[I]** The exporter pins pnpm 11.18 through `packageManager`. Say in `SOURCE_CODE_REVIEW.md` that reviewers should run `corepack enable`. WXT's `wxt zip -b firefox` builds the sources ZIP for you ([WXT publishing](https://wxt.dev/guide/essentials/publishing)).
- **[V]** New add-ons (since 2025-11-03) must declare `browser_specific_settings.gecko.data_collection_permissions`. Use `"required": ["none"]` if the extension collects nothing. Firefox 140+ shows these in its own consent UI ([Built-in data consent](https://extensionworkshop.com/documentation/develop/firefox-builtin-data-consent/)). **[I]** Sending the session cookie to a local app isn't "collection" by Mozilla's definition when nothing leaves the device, but `authenticationInfo` is the closest category. Describe the flow in the listing either way.
- **[V]** publish-browser-extension supports `FIREFOX_CHANNEL=unlisted` but uses the v5 upload API and doesn't download the signed XPI (read from its 6.2.0 source in the exporter's `node_modules`). **[I]** If you want a signed XPI on GitHub Releases, run `web-ext sign --channel unlisted`, which saves the signed file to its artifacts directory. You can't put the same version number on both channels, so pick one: **listed** for simplicity, with Firefox updating from AMO.

---

## 3. Microsoft Edge Add-ons

| | |
|---|---|
| **Automatable?** | Yes, for updates: upload the package to the draft → poll → publish → poll. **[V]** No endpoint creates a product or edits listing metadata ([Using the API](https://learn.microsoft.com/en-us/microsoft-edge/extensions/update/api/using-addons-api)). |
| **One-time manual steps** | Register in Partner Center with a personal Microsoft account (work or school accounts aren't accepted), as an Individual or a Company (this can't be changed later), and wait for verification. Create the extension and upload the ZIP. Fill in Availability, Properties (category), Privacy (single purpose, a justification for each permission, remote code, data usage, a privacy policy if it collects personal data) and Store listings (description of 250–10,000 characters, logo). Publish with notes for certification. Then Partner Center → Publish API → Enable → Create API credentials. |
| **Secrets** | `EDGE_PRODUCT_ID` (the GUID from Partner Center, not the store ID), `EDGE_CLIENT_ID`, `EDGE_API_KEY`. |
| **Typical update review** | "The certification process for an update to an extension can take up to 7 business days" ([Update](https://learn.microsoft.com/en-us/microsoft-edge/extensions/update/update-extension)). The same figure applies to first submissions ([Publish](https://learn.microsoft.com/en-us/microsoft-edge/extensions/publish/publish-extension)). |
| **Sources** | [Using the Add-ons API](https://learn.microsoft.com/en-us/microsoft-edge/extensions/update/api/using-addons-api), [API reference](https://learn.microsoft.com/en-us/microsoft-edge/extensions/update/api/addons-api-reference), [Publish](https://learn.microsoft.com/en-us/microsoft-edge/extensions/publish/publish-extension), [Dev account](https://learn.microsoft.com/en-us/microsoft-edge/extensions/publish/create-dev-account), [Update](https://learn.microsoft.com/en-us/microsoft-edge/extensions/update/update-extension) |

- **[V]** Auth headers are `Authorization: ApiKey <key>` and `X-ClientID: <client id>`. Endpoints are on `https://api.addons.microsoftedge.microsoft.com`: `POST /v1/products/{id}/submissions/draft/package` (returns 202 with an operation id in `Location`), `GET …/draft/package/operations/{op}`, `POST /v1/products/{id}/submissions` (the body is the notes for certification), and `GET …/submissions/operations/{op}`. The Publish API page shows an **Expiry** date for each key, but the docs give no lifetime ([Using the API](https://learn.microsoft.com/en-us/microsoft-edge/extensions/update/api/using-addons-api)). **[I]** Third-party guides say about 72 days. Put a calendar reminder or a scheduled CI job on the expiry date, because this key rotation is the one recurring manual task.
- **[V]** "There is no registration fee." Individual verification is "shorter". Company verification takes "from a few days to a few weeks" ([Dev account](https://learn.microsoft.com/en-us/microsoft-edge/extensions/publish/create-dev-account)).
- **[I]** An Edge store listing gets its own extension ID, which differs from the Chrome one. Edge also lets users install from the Chrome Web Store. Native-messaging `allowed_origins` must list both IDs ([Edge native messaging](https://learn.microsoft.com/en-us/microsoft-edge/extensions/developer-guide/native-messaging): "you must add the extension IDs that correspond to both of the stores"). Since Edge users can use the Chrome listing, the Edge listing is optional. It costs one more review queue and one more key to rotate.

---

## 4. `wxt submit` and CI

- **[V]** `wxt submit` wraps [publish-browser-extension](https://github.com/aklinker1/publish-browser-extension). WXT 0.21.5 (the exporter's version) installs **6.2.0**, which supports Chrome, Firefox, Edge and Opera ([WXT publishing](https://wxt.dev/guide/essentials/publishing), [README](https://github.com/aklinker1/publish-browser-extension)). First submissions are manual: "You are responsible for uploading and submitting an extension for the first time by hand." `--dry-run` (or `DRY_RUN`) checks authentication without uploading. `wxt submit init` writes the values to `.env.submit`.
- **[V]** Chrome v2 + service accounts are supported from v5.0.0. The deciding detail, read in the 6.2.0 source: `chrome.apiVersion` is optional and falls back to **v1.1** when `CHROME_API_VERSION` isn't set. The v2-only options are `CHROME_PUBLISHER_ID`, `CHROME_SERVICE_ACCOUNT_CLIENT_EMAIL`, `CHROME_SERVICE_ACCOUNT_PRIVATE_KEY` (or `CHROME_SERVICE_ACCOUNT_ACCESS_TOKEN`), `CHROME_PUBLISH_TYPE`, `CHROME_CANCEL_PENDING` and `CHROME_SKIP_REVIEW` ([config reference](https://github.com/aklinker1/publish-browser-extension/blob/main/docs/config-reference.md)). WXT's own [example workflow](https://wxt.dev/guide/essentials/publishing) still uses the v1.1 `CHROME_CLIENT_ID/SECRET/REFRESH_TOKEN`. That flow is blocked for publishers created since 2026-12-16 and stops working for everyone on 2027-06-30.
- **[V]** Edge uses API v1.1 (`EDGE_API_KEY` + `EDGE_CLIENT_ID`). The old `EDGE_CLIENT_SECRET`/`EDGE_ACCESS_TOKEN_URL` were removed in v5.0.0 ([CHANGELOG](https://github.com/aklinker1/publish-browser-extension/blob/main/CHANGELOG.md)).
- **[V]** WXT targets Firefox with **MV2 by default**. Pass `--mv3` to get MV3 ([Target different browsers](https://wxt.dev/guide/essentials/target-different-browsers)). `wxt zip -b firefox` builds both the extension ZIP and the sources ZIP.
- Other Actions **[V]**: [PlasmoHQ/bpp](https://github.com/marketplace/actions/browser-platform-publisher) (Chrome/Firefox/Edge/Opera, v1.1-style Chrome OAuth keys), [ryohidaka/action-wxt-submit](https://github.com/ryohidaka/action-wxt-submit) (still takes the removed Edge v1 inputs), [wdzeng/chrome-extension](https://github.com/wdzeng/chrome-extension) (CWS v2, OAuth refresh token, no service account), [wdzeng/edge-addon](https://github.com/wdzeng/edge-addon) (v1.1), and [wdzeng/firefox-addon](https://github.com/wdzeng/firefox-addon) (AMO v5). **[I]** Running `pnpm wxt submit` directly is the best fit. It's already a dependency, supports service accounts, and puts nothing extra in the supply chain.

### Sketch: tag-triggered release to three stores and GitHub Releases

Based on the exporter's `.github/workflows/release.yml`. It assumes `wxt.config.ts` sets `browser_specific_settings.gecko` for Firefox, and that the first version of each store item was submitted by hand.

```yaml
name: Release

on:
  push:
    tags: ['v*']

permissions:
  contents: write

concurrency:
  group: release
  cancel-in-progress: false

jobs:
  release:
    runs-on: ubuntu-latest
    environment: stores          # protect the store secrets; optional required reviewers
    steps:
      - uses: actions/checkout@v7
      - uses: pnpm/action-setup@v6
      - uses: actions/setup-node@v7
        with:
          node-version: 22
          cache: pnpm
      - run: pnpm install --frozen-lockfile
      - run: pnpm compile
      - run: pnpm test
      - name: Check tag matches package.json version
        run: test "v$(node -p "require('./package.json').version")" = "$GITHUB_REF_NAME"

      - name: Build store packages
        run: |
          pnpm wxt zip                    # .output/*-chrome.zip (also used for Edge)
          pnpm wxt zip -b firefox --mv3   # .output/*-firefox.zip + *-sources.zip

      - name: Create GitHub release
        env:
          GH_TOKEN: ${{ github.token }}
        run: |
          gh release create "$GITHUB_REF_NAME" .output/*-chrome.zip .output/*-firefox.zip \
            --generate-notes --title "$GITHUB_REF_NAME"

      - name: Submit to Chrome, Firefox and Edge
        run: |
          pnpm wxt submit \
            --chrome-zip .output/*-chrome.zip \
            --firefox-zip .output/*-firefox.zip --firefox-sources-zip .output/*-sources.zip \
            --edge-zip .output/*-chrome.zip
        env:
          CHROME_API_VERSION: v2
          CHROME_PUBLISHER_ID: ${{ secrets.CHROME_PUBLISHER_ID }}
          CHROME_EXTENSION_ID: ${{ secrets.CHROME_EXTENSION_ID }}
          CHROME_SERVICE_ACCOUNT_CLIENT_EMAIL: ${{ secrets.CHROME_SERVICE_ACCOUNT_CLIENT_EMAIL }}
          CHROME_SERVICE_ACCOUNT_PRIVATE_KEY: ${{ secrets.CHROME_SERVICE_ACCOUNT_PRIVATE_KEY }}
          CHROME_CANCEL_PENDING: 'true'   # newest tag replaces a stuck review
          FIREFOX_EXTENSION_ID: ${{ secrets.FIREFOX_EXTENSION_ID }}
          FIREFOX_JWT_ISSUER: ${{ secrets.FIREFOX_JWT_ISSUER }}
          FIREFOX_JWT_SECRET: ${{ secrets.FIREFOX_JWT_SECRET }}
          FIREFOX_CHANNEL: listed
          EDGE_PRODUCT_ID: ${{ secrets.EDGE_PRODUCT_ID }}
          EDGE_CLIENT_ID: ${{ secrets.EDGE_CLIENT_ID }}
          EDGE_API_KEY: ${{ secrets.EDGE_API_KEY }}
```

Notes **[I]**:
- Add a `workflow_dispatch` job that runs `pnpm wxt submit --dry-run` with the same env. Run it once after you set the secrets, and again whenever the Edge key is rotated.
- `wxt submit` submits to each store separately. If one store fails, the others still go through. Rerunning the job fails at stores that already have that version number (versions must increase), so bump the patch version rather than rerunning.
- Pass `--edge-zip` only once the Edge listing exists. Until then, leave it and the `EDGE_*` vars out.
- Uploading to a store doesn't mean users have the version. Chrome and Edge can take days. A `fetchStatus`/status poll in a scheduled workflow can open an issue if a review is rejected.

---

## 5. Extension ↔ desktop app communication

### Option A: native messaging (recommended)

**Facts [V]:**
- The app registers a host manifest (`name`, `description`, `path`, `type: "stdio"`, `allowed_origins`, with no wildcards). The browser starts `path` as a new process with the caller's origin as its first argument and speaks length-prefixed JSON over stdin/stdout. A message from the host can be at most 1 MB; a message to the host at most 64 MiB. `connectNative` keeps one process alive for the life of the port and keeps the MV3 service worker alive (Chrome 105+). `sendNativeMessage` starts a new process for each message ([Chrome native messaging](https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging), [SW lifecycle](https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle)).
- Chrome manifest locations:
  - Windows: registry key `HKCU\Software\Google\Chrome\NativeMessagingHosts\<name>` (or `HKLM`), whose default value is the path to the manifest.
  - macOS, user level: `~/Library/Application Support/Google/Chrome/NativeMessagingHosts/` (Chromium: `~/Library/Application Support/Chromium/…`).
  - Linux, user level: `~/.config/google-chrome/NativeMessagingHosts/` (Chromium: `~/.config/chromium/…`).
  - System-wide: `/Library/Google/Chrome/…` on macOS, `/etc/opt/chrome/native-messaging-hosts/` on Linux ([Chrome native messaging](https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging)).
- Edge locations:
  - Windows: `HKCU\SOFTWARE\Microsoft\Edge\NativeMessagingHosts\<name>`. Edge also falls back to the Chromium and Chrome keys.
  - macOS: `~/Library/Application Support/Microsoft Edge/NativeMessagingHosts/`.
  - Linux: `~/.config/microsoft-edge/NativeMessagingHosts/`.
  - For an extension listed in both stores, `allowed_origins` must name both IDs ([Edge native messaging](https://learn.microsoft.com/en-us/microsoft-edge/extensions/developer-guide/native-messaging)).
- Firefox uses `allowed_extensions` (a list of add-on IDs, i.e. `gecko.id`) instead of `allowed_origins`. Manifest locations:
  - Windows: `HKCU\SOFTWARE\Mozilla\NativeMessagingHosts\<name>` (or HKLM), whose default value is the path to the manifest.
  - macOS: `~/Library/Application Support/Mozilla/NativeMessagingHosts/<name>.json`, or `/Library/Application Support/Mozilla/…` for all users.
  - Linux: `~/.mozilla/native-messaging-hosts/<name>.json`, or `/usr/lib/mozilla/…` / `/usr/lib64/mozilla/…` for all users.
  - Firefox passes the host two arguments: the manifest path and the add-on ID. Chrome passes the origin, plus the window handle on Windows. Message limits in Firefox: 1 MB from the host, 4 GB to it ([MDN native manifests](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/Native_manifests), [MDN native messaging](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/Native_messaging)).
  - **[I]** So the Firefox manifest needs its own file with a different allow-list key. The host's argv tells it which browser started it.

**How the app registers itself [I]:**
- Write the manifests **from the app on every start**, idempotently, at user level. No admin rights are needed, and this matches `nsis.installMode: currentUser`. Also do it from `NSIS_HOOK_POSTINSTALL` and remove them in `NSIS_HOOK_POSTUNINSTALL` ([Tauri installer hooks](https://v2.tauri.app/distribute/windows-installer/)), so the extension works before the app's first launch and nothing is left behind. On Linux `.deb`/`.rpm` packages, add system-wide manifests under `/etc/opt/chrome/native-messaging-hosts/`, `/etc/chromium/native-messaging-hosts/` and `/usr/lib/mozilla/native-messaging-hosts/`. AppImage builds can only use the per-user path written at runtime.
- Write one manifest for each browser and fork the app knows about. On Windows, Chromium forks that read Chrome's registry key (Edge does, by documentation) are covered by writing the Chrome key. On macOS and Linux, each fork has its own profile directory, e.g. `BraveSoftware/Brave-Browser`, `vivaldi` and `opera` under `~/.config`. Only create a directory when its parent profile directory exists. Anything not covered gets a "Repair browser connection" button in the app.
- `path` points at a small sidecar binary installed next to the app, or at the app binary itself. The manifest can't add arguments: Chrome passes only the caller's origin (plus `--parent-window` on Windows), and Firefox passes the manifest path and add-on ID. So the app binary would have to recognise host mode from its first argument (a `chrome-extension://` origin or a path to a `.json` manifest). A sidecar is simpler. The host process forwards messages to the running app through a local socket or named pipe, the same single-instance path deep links use ([Tauri deep-link + single-instance](https://v2.tauri.app/plugin/deep-linking/)), and starts the app if it isn't running. On Linux, `path` must be absolute. An AppImage's path changes when the user moves the file, so rewrite the manifests on every start.
- Extension IDs are fixed once each store item exists: the Chrome item ID, the Edge item ID, and the Firefox `gecko.id`. Hard-code them in the app's `allowed_origins` / `allowed_extensions`. For development, pin the unpacked extension's ID with the manifest `key` field so the same manifest also works locally.
- **Sandboxed browsers [V/I]:**
  - The portal proposal for native messaging ([xdg-desktop-portal#655](https://github.com/flatpak/xdg-desktop-portal/issues/655), PRs [#705](https://github.com/flatpak/xdg-desktop-portal/pull/705)/[#1537](https://github.com/flatpak/xdg-desktop-portal/pull/1537)) was never merged. The work moved to a separate D-Bus service, [xdg-native-messaging-proxy](https://github.com/flatpak/xdg-native-messaging-proxy).
  - That service's README says the portal patch "was shipped by Ubuntu for a number of releases". **[I]** That is how the Ubuntu **Snap** Firefox reaches host native-messaging manifests today.
  - A **Flatpak** browser must be granted `--talk-name=org.freedesktop.NativeMessagingProxy` and, for Firefox-based browsers, a pref (`widget.use-xdg-desktop-portal.native-messaging-proxy`), going by an open request to the [Zen Flatpak](https://github.com/flathub/app.zen_browser.zen/issues/235) to enable it by default.
  - **[I]** Expect native messaging *not* to work out of the box in Flathub Firefox, Chrome, Chromium, Brave or Vivaldi as of December 2026. The app can detect such a browser (`~/.var/app/<id>/` exists) and show a short help note. A Flatpak browser also can't run a host binary that lives outside its sandbox.
  - Windows and macOS don't have this problem.

### Option B: loopback HTTP/WebSocket server in the app

- **[V]** Chrome's Local Network Access (shipped in Chrome 142, with separate `local-network` / `loopback-network` permissions from Chrome 145) puts a permission prompt in front of requests from public origins to loopback ([LNA blog](https://developer.chrome.com/blog/local-network-access), [LNA guidance](https://github.com/GoogleChrome/modern-web-guidance/blob/main/skills/modern-web-guidance/guides/security/local-network-access.md)). For extensions, Chrome's LNA FAQ, quoted in [WICG/local-network-access#115](https://github.com/WICG/local-network-access/issues/115#issuecomment-4187784865), says: "We do not currently have plans to apply LNA restrictions to extensions. Currently, extensions that have the necessary host permissions are allowed to make local network requests." **[I]** So an extension with `http://127.0.0.1/*` permission can reach the app today. That's a statement of current plans, not a guarantee, and requests made from content scripts are still subject to the page's LNA rules.
- **[I]** Downsides: you have to choose and discover a port (or fall back to a range). Any local process, and in Firefox (which has no LNA) any web page, can send to the port. You need a pairing token: the app shows a code once and the extension stores it, which is a manual step. Firefox extension origins are `moz-extension://<random per-install UUID>`, so an `Origin` allowlist doesn't work there. Holding a port open all the time is more attack surface than a process the browser starts on demand.
- **[I]** The one upside: it works with Flatpak/Snap browsers, which share the host's network namespace. Zotero Connector works this way (port 23119).

### Option C: custom URL scheme (`wwta://`)

- **[V]** Tauri's deep-link plugin registers schemes from config. On Windows and Linux the link arrives as a command-line argument to a new process, and the single-instance plugin forwards it to the running app. macOS only supports schemes registered in config, and only in a bundled app in `/Applications` ([Tauri deep-linking](https://v2.tauri.app/plugin/deep-linking/)).
- **[I]** It's one-way: no reply, no progress, no "app not installed" detection beyond a failed navigation. Chrome asks "Open What Was That About?" on each new origin unless the user ticks "always allow". Anything in the URL ends up in the process command line, which other local processes can read on Windows and Linux. It may also land in browser history or logs and in crash reports (the app uses Sentry). **Never put session cookies in it.** It's fine as "open the app at this recording page" or "start the in-app sign-in window for this URL".

### Recommendation [I]

Use **native messaging** as the only channel that carries data. The extension sends `{url, title?, mediaUrl?, mediaExt?, cookie}` to `import_url` (which already takes `cookie` and `mediaExt`) and gets back `{recordingId}` or an error. The app checks that the caller's origin is one of the hard-coded extension IDs, which the browser enforces through `allowed_origins`. Reasons:
1. The user sets nothing up. The app or its installer writes the manifests, and the browser starts the host on demand.
2. The browser authenticates the extension. Nothing else on the machine, and no web page, can open the channel. No pairing code, no port.
3. It's the only option where the cookie never touches disk, a URL or a socket other processes can see.
4. It works in Chrome, Edge, Chromium forks and Firefox on all three OSes, with one well-known gap (sandboxed browsers, see below).

Use `wwta://` only to bring the app to the front. Add a loopback server later only if Linux users with Flatpak/Snap browsers show up in Sentry or issues.

---

## 6. What the extension needs

- **Cookies [V]:** `cookies.getAll` needs the `cookies` permission **and** host permission for the cookie's host. Results include HttpOnly cookies (`httpOnly: true` is a field of the returned `Cookie`). Calls default to unpartitioned cookies; pass `partitionKey` to see CHIPS-partitioned ones ([Chrome cookies API](https://developer.chrome.com/docs/extensions/reference/api/cookies)). Firefox works the same way: `cookies` plus host permissions. `getAll` returns only unpartitioned cookies unless you pass `partitionKey`, and needs `firstPartyDomain` when first-party isolation is on ([MDN cookies.getAll](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/API/cookies/getAll)). **[I]** Read cookies with `getAll({url: mediaUrl})` (not `{domain}`), so you get exactly what the browser would send for that request, path and `Secure` rules included. Turn the result into a `Cookie:` header for the app. Moodle, BBB and Adobe Connect sessions are usually first-party, unpartitioned cookies.
- **Host permissions [I]:** keep the exporter's approach. Declare `optional_host_permissions: ["https://*/*", "http://*/*"]` and request only the recording's origin on click. `activeTab` alone is not enough: it doesn't give the cookies API access, and it doesn't cover the media host when that's a different origin (BBB serves `/presentation/<id>/…` from the same host, but Moodle `pluginfile.php` downloads and Adobe Connect content can be on other hosts). Ask for the page origin and the media origin together in one `permissions.request` call.
- **webRequest [V]:** observing works in MV3 with `webRequest` + host permissions for both the request URL and its initiator. Only *blocking* needs `webRequestBlocking`, which in Chrome MV3 is limited to policy-installed extensions ([Chrome webRequest](https://developer.chrome.com/docs/extensions/reference/api/webRequest)). **[I]** Make it optional (`optional_permissions: ["webRequest"]`). Register `onResponseStarted` / `onCompleted` with `{urls: [<granted origin>/*], types: ["media", "xmlhttprequest", "other"]}` only after the user clicks "send this tab", then catch `.mp4`/`.webm`/`.m3u8`/`.mpd` URLs and the `content-type: video/*|audio/*` of the player's requests. The player has usually loaded its media already by the time the user clicks, so ask the user to press play, or reload the tab, after enabling detection. For BBB, `parseRecordingUrl` gives you the URL without webRequest. For Adobe Connect, the app already knows how to resolve the link. So webRequest is only for unknown players, and can wait for v2.
- **MV3 service worker [V]:** Chrome stops the worker after 30 s idle, if one event takes more than 5 min, or if a `fetch` response takes more than 30 s. An open `connectNative` port keeps it alive ([SW lifecycle](https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle)). **[I]** The extension doesn't download anything (the app does), so these limits don't matter. Keep the captured media URLs in `storage.session`, not in globals.
- **Firefox MV3 [V]:** event pages (`background.scripts`), not persistent backgrounds. Host permissions show in the install prompt from Firefox 127 and the user can revoke them ([MV3 migration guide](https://extensionworkshop.com/documentation/develop/manifest-v3-migration-guide/)). Firefox doesn't support `background.service_worker`. Since Firefox 121 a manifest can list both `scripts` and `service_worker`: Chrome uses the worker and ignores `scripts`, and Firefox uses `scripts` ([MDN background](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/manifest.json/background)). Firefox still supports blocking webRequest with `webRequestBlocking` ([MDN webRequest](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/API/webRequest)), but observing is all this extension needs. **[I]** WXT builds Firefox as MV2 unless you pass `--mv3`. With `--mv3`, check that the generated manifest uses `background.scripts` for Firefox.
- **Permissions summary [I]:** `permissions: ["storage", "nativeMessaging", "cookies", "activeTab"]`, `optional_permissions: ["webRequest"]`, `optional_host_permissions: ["https://*/*", "http://*/*"]`. In Chrome, `cookies` only shows an install warning together with host access, so the install prompt should only say "Communicate with cooperating native applications". **[V]** `nativeMessaging` is not available in content scripts, only in extension pages and the service worker, and the worker must validate `sender` before forwarding anything ([Chrome native messaging](https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging)).

### Sharing code with the exporter [I]

- `lib/bbb/url.ts` (`parseRecordingUrl`, `originPattern`; 41 lines, no extension APIs) is all the send-to-app extension needs from `lib/bbb`. `load.ts`/`parse.ts`/`timeline.ts` build the in-browser render timeline. The app's Rust BBB importer does that job on its side, and duplicating it in TypeScript would add review surface for no benefit.
- Don't build it as a feature of the exporter. Chrome's single-purpose policy ([Privacy fields](https://developer.chrome.com/docs/webstore/cws-dashboard-privacy)) makes "export BBB video in the browser" + "send any recording to a desktop app" a hard sell. The extra `cookies` + `nativeMessaging` would also slow the exporter's reviews.
- **Where it lives:** I'd put it in the app repo (for example `extension/`, as a pnpm workspace member, released on `ext-v*` tags). The host name, message schema, extension IDs in `allowed_origins`, and `import_url` options change together, and one PR can change both sides and test them end to end. Copy `url.ts` and its test. If more sharing comes up later, publish `lib/bbb` as a small package from the exporter repo. A new standalone repo is the alternative if you want the extension open-sourced separately or maintained by someone else.

---

## One-time checklist

| # | Step | Cost | Time (yours / waiting) |
|---|---|---|---|
| 0 | Check that your country is on [CWS's supported list](https://developer.chrome.com/docs/webstore/register) and is accepted by Partner Center. Decide on the publisher name and a dedicated email (CWS can't change it later). | – | 10 min |
| 1 | Write and host a privacy policy page ("cookies for the recording's host go only to the local app; nothing is sent anywhere else"). All three stores ask for it, and CWS requires one from early 2027. | – | 30 min |
| 2 | Chrome: register, pay, turn on 2-step verification. | US$5 | 15 min |
| 3 | Chrome: upload the first ZIP, fill in the listing (screenshots, 128px icon, description), Privacy tab (single purpose, a justification for each permission: `nativeMessaging`, `cookies`, optional host permissions, `webRequest`), Distribution, Test instructions (how a reviewer can test without the app: link to the app installer and a public sample recording). Submit. | – | 1–2 h / days to weeks |
| 4 | Chrome: Google Cloud project → enable the CWS API → service account → JSON key. Add the account's email in Dashboard → Account. Copy the publisher ID and item ID. | – (Cloud free tier) | 20 min |
| 5 | Firefox: create a Mozilla account, generate API keys, choose `gecko.id`. Add `data_collection_permissions` and `SOURCE_CODE_REVIEW.md`. Test that the sources ZIP rebuilds identically. First submission can go through `wxt submit` / `web-ext sign` with AMO metadata, or by hand. | – | 1 h / ≤ 24 h (longer if manually reviewed) |
| 6 | Edge (optional; Edge users can install from the Chrome Web Store): register in Partner Center as Individual, wait for verification, create the product, upload, fill in Privacy and listing, publish. Then Publish API → Enable → Create API credentials. | – | 1 h / days (account) + up to 7 business days |
| 7 | Put the IDs of all store items in the app's native-host manifests and ship an app release that writes them. | – | dev work |
| 8 | Add the GitHub environment `stores` with the secrets above. Run `wxt submit --dry-run` from `workflow_dispatch`. | – | 20 min |
| 9 | Recurring: rotate the Edge API key before its Expiry date. Watch for the CWS privacy-form change in January 2027. | – | 5 min each time |

---

## Open risks

1. **Store access from the user's country [V/I].** The CWS registration list excludes some countries. If the publisher is in one, CWS and Edge are closed and only Firefox (AMO) and Linux CRX remain. Users in some countries also can't reach the Chrome Web Store or have trouble with it. **[I]** Not verified per country here. Check before you invest in the Chrome listing.
2. **Review rejection for `cookies` + `nativeMessaging` [I].** A reviewer may read "reads your session cookies and hands them to another program" as credential harvesting. Mitigate: optional host permissions requested per site, unminified code, a clear single purpose, a privacy policy, and test instructions linking to the open-source app.
3. **Review latency [V].** Chrome "up to a few weeks", Edge "up to 7 business days". A fix to the extension can't ship quickly, so make the extension thin and keep logic in the app, which ships through its own updater.
4. **Sandboxed browsers on Linux [V/I].** See the Flatpak/Snap notes in §5. Native messaging may not work there without a portal.
5. **CWS v1 shutdown and WXT docs [V].** If anyone copies WXT's example workflow as written, it breaks on 2027-06-30. Set `CHROME_API_VERSION=v2`.
6. **LNA policy may change [V/I].** The extension exemption is a statement of current plans in a Chrome FAQ, which matters only if you choose the loopback option.
7. **Firefox source rebuild [V].** AMO reviewers rebuild on Ubuntu ARM64 with Node 24 / npm 11. A pnpm-only build that differs byte for byte gets the version rejected. Test the sources ZIP in that environment, e.g. a container in CI.
8. **Item limit [V].** A new CWS publisher can publish only 2 extensions. The BBB exporter plus send-to-app uses both.
9. **Edge key expiry [V/I].** A silent CI failure when the key expires. Add a scheduled dry-run.
