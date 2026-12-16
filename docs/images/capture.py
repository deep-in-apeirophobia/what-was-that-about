"""Capture the wiki and README screenshots from the browser build of the UI.

The UI runs in a plain browser on the built-in demo data (src/lib/mock.ts), so no Rust
build, speech model or API key is needed:

    pnpm dev                                    # serves http://localhost:1420
    pip install playwright && playwright install chromium
    python docs/images/capture.py docs/images-new   # or: ... OUTDIR library,ask

Then compress the PNGs (e.g. `pngquant --quality=80-95` and `oxipng -o 3`) and copy them over
docs/images/. Shots are 1440x900 CSS pixels at 1.5x. The script saves a demo OpenRouter key
and installs the recommended speech model in the mock first, so no "needs a model" banners
show; the dark-theme shot uses a second browser context with a dark color scheme.
"""
import os
import sys

from playwright.sync_api import sync_playwright

OUT = sys.argv[1]
ONLY = set(sys.argv[2].split(",")) if len(sys.argv) > 2 else None
URL = "http://localhost:1420/"
VIEW = {"width": 1440, "height": 900}
DPR = 1.5
os.makedirs(OUT, exist_ok=True)

DISMISS = "try { localStorage.setItem('wwta.onboardingDismissed', '1'); localStorage.setItem('wwta.statsNoticeSeen', '1') } catch (e) {}"
# The real app has no "Browser preview (mock)" subtitle under the app name.
HIDE_MOCK = """() => { for (const el of document.querySelectorAll('div')) {
  if (el.childElementCount === 0 && el.textContent === 'Browser preview (mock)') el.remove(); } }"""


def want(name):
    return ONLY is None or name in ONLY


def shot(page, name, clip=None):
    page.evaluate(HIDE_MOCK)
    page.evaluate("() => { const r = document.querySelector('[aria-label=Notifications]'); if (r) r.style.visibility = 'hidden'; }")
    page.wait_for_timeout(500)
    page.mouse.move(1, 899)  # park the pointer so nothing shows a hover state
    page.wait_for_timeout(300)
    path = os.path.join(OUT, name + ".png")
    page.screenshot(path=path, clip=clip)
    print("saved", path, flush=True)


def new_page(browser, scheme="light", onboarding=False):
    ctx = browser.new_context(viewport=VIEW, device_scale_factor=DPR, color_scheme=scheme)
    if not onboarding:
        ctx.add_init_script(DISMISS)
    page = ctx.new_page()
    page.goto(URL)
    page.wait_for_selector("text=Library", timeout=60000)
    page.wait_for_timeout(1500)
    return page


def nav(page, name):
    page.get_by_role("navigation", name="Main").get_by_role("button", name=name).first.click()
    page.wait_for_timeout(800)


def setup(page, models_shot=False):
    """Save a demo OpenRouter key and install the recommended speech model."""
    page.get_by_role("button", name="Settings", exact=True).first.click()
    page.wait_for_timeout(800)
    page.locator("#api-key").fill("sk-or-v1-demo")
    page.get_by_role("button", name="Save", exact=True).first.click()
    page.wait_for_timeout(800)
    page.get_by_role("button", name="Open speech models").first.click()
    page.wait_for_timeout(1200)
    page.get_by_role("button", name="Install", exact=True).first.click()
    page.wait_for_timeout(1500)
    if models_shot:
        shot(page, "models")
    page.get_by_role("main").get_by_text("Installed", exact=True).first.wait_for(timeout=120000)
    page.wait_for_timeout(800)


def open_recording(page, text):
    nav(page, "Library")
    page.get_by_role("main").get_by_text(text).first.click()
    page.wait_for_timeout(2000)
    hide = page.get_by_role("button", name="Hide video")
    if hide.count():
        hide.first.click()
        page.wait_for_timeout(300)


def tab(page, name):
    page.get_by_role("tab", name=name).first.click()
    page.wait_for_timeout(900)


with sync_playwright() as p:
    browser = p.chromium.launch()

    if want("onboarding"):
        page = new_page(browser, onboarding=True)
        page.wait_for_selector("text=Welcome to What Was That About", timeout=20000)
        shot(page, "onboarding")
        page.context.close()

    page = new_page(browser)

    setup(page, models_shot=want("models"))

    if want("settings"):
        page.get_by_role("button", name="Settings", exact=True).first.click()
        page.wait_for_timeout(1200)
        shot(page, "settings")

    if want("library"):
        nav(page, "Library")
        shot(page, "library")

    # The meeting: transcript, overview, ask, docs, notes, slides, export.
    open_recording(page, "The team reviewed findings")
    seg = page.get_by_role("button", name="مهم‌ترین چیزی که شنیدیم").first
    seg.click()
    page.wait_for_timeout(1200)
    if want("recording"):
        tab(page, "Summary")
        page.get_by_role("region", name="Transcript").first.hover()
        shot(page, "recording")
    if want("overview"):
        tab(page, "Summary")
        page.set_viewport_size({"width": 1440, "height": 1700})
        page.wait_for_timeout(800)
        page.evaluate(HIDE_MOCK)
        page.mouse.move(1, 1)
        page.get_by_role("complementary", name="Recording details").screenshot(path=os.path.join(OUT, "overview.png"))
        print("saved overview", flush=True)
        page.set_viewport_size(VIEW)
        page.wait_for_timeout(800)
    if want("ask"):
        tab(page, "Ask AI")
        shot(page, "ask")
    if want("slides"):
        tab(page, "Slides")
        page.wait_for_timeout(500)
        btn = page.get_by_role("button", name="Find slides")
        if btn.count():
            btn.first.click()
            page.wait_for_timeout(9000)
        shot(page, "slides")
    if want("docs"):
        tab(page, "Docs")
        page.get_by_text("Interactive timeline").first.click()
        page.wait_for_timeout(2500)
        shot(page, "docs")
        page.keyboard.press("Escape")
        page.wait_for_timeout(500)
    if want("export"):
        page.get_by_role("button", name="Export", exact=True).first.click()
        page.wait_for_timeout(2500)
        shot(page, "export")
        page.keyboard.press("Escape")
        page.wait_for_timeout(500)

    if want("search"):
        page.keyboard.press("Control+k")
        page.wait_for_timeout(600)
        page.keyboard.type("privacy", delay=40)
        page.wait_for_timeout(2500)
        shot(page, "search")
        page.keyboard.press("Escape")
        page.wait_for_timeout(500)

    if want("rtl"):
        open_recording(page, "این درس‌گفتار")
        tab(page, "Summary")
        shot(page, "rtl")

    if want("tasks"):
        nav(page, "Tasks")
        shot(page, "tasks")
    if want("notes"):
        nav(page, "Library")
        page.get_by_role("navigation", name="Library sections").get_by_role("button", name="Notes").click()
        page.wait_for_timeout(1200)
        shot(page, "notes")
    if want("topics"):
        nav(page, "Library")
        page.get_by_role("navigation", name="Library sections").get_by_role("button", name="Topics").click()
        page.wait_for_timeout(1200)
        shot(page, "topics")
    if want("asklib"):
        nav(page, "Ask")
        page.wait_for_timeout(1000)
        shot(page, "asklib")
    page.context.close()

    if want("dark"):
        page = new_page(browser, scheme="dark")
        setup(page)
        open_recording(page, "The team reviewed findings")
        page.get_by_role("button", name="مهم‌ترین چیزی که شنیدیم").first.click()
        page.wait_for_timeout(1000)
        tab(page, "Summary")
        shot(page, "dark")
        page.context.close()

    browser.close()
