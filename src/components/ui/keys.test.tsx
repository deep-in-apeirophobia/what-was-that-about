import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderHook } from "@testing-library/react";
import { typeAhead } from "./Popover";
import { holdPage, isOverlayOpen, isPageCovered } from "./Dialog";

vi.mock("../../lib/api", () => ({ api: {}, isTauri: () => false }));
const { useApp } = await import("../../store/app");
const { useGlobalShortcuts } = await import("../../hooks/useAppEffects");

function list(rows: { title: string; meta: string }[]): HTMLElement {
  const root = document.createElement("div");
  for (const r of rows) {
    const b = document.createElement("button");
    b.dataset.typeahead = r.title;
    b.textContent = r.title + r.meta;
    root.append(b);
  }
  document.body.append(root);
  return root;
}
const key = (k: string) => ({ key: k, ctrlKey: false, metaKey: false, altKey: false, preventDefault: vi.fn() }) as unknown as React.KeyboardEvent;

describe("typeAhead", () => {
  // the typed buffer lives across calls (half a second); each test starts well after the last
  let clock = Date.UTC(2026, 0, 1);
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime((clock += 10_000));
  });
  afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = "";
  });

  it("matches titles, not the date on a row's second line", () => {
    const root = list([
      { title: "Lecture 3", meta: "10m · Today" },
      { title: "Thesis meeting", meta: "45m · Dec 3" },
    ]);
    (root.children[0] as HTMLElement).focus();
    typeAhead(key("t"), root, "button");
    expect(document.activeElement).toBe(root.children[1]);
    vi.setSystemTime((clock += 1000));
    typeAhead(key("d"), root, "button");
    // no title starts with "d": focus stays put
    expect(document.activeElement).toBe(root.children[1]);
  });

  it("cycles through titles when one letter is pressed again and again", () => {
    const root = list([
      { title: "Lecture 3", meta: "" },
      { title: "Interview", meta: "" },
      { title: "Lecture 4", meta: "" },
      { title: "Lecture 5", meta: "" },
    ]);
    (root.children[1] as HTMLElement).focus();
    typeAhead(key("l"), root, "button");
    expect(document.activeElement).toBe(root.children[2]);
    typeAhead(key("l"), root, "button");
    expect(document.activeElement).toBe(root.children[3]);
    typeAhead(key("l"), root, "button");
    expect(document.activeElement).toBe(root.children[0]);
  });
});

describe("the sidebar over a narrow window", () => {
  it("covers the page but isn't a dialog, so app-wide shortcuts still work", () => {
    const release = holdPage();
    expect(isPageCovered()).toBe(true);
    expect(isOverlayOpen()).toBe(false);
    renderHook(() => useGlobalShortcuts());
    useApp.setState({ narrow: true, narrowSidebarOpen: true, shortcutsOpen: false });
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "?" }));
    expect(useApp.getState().shortcutsOpen).toBe(true);
    release();
    release(); // releasing twice is harmless
    expect(isPageCovered()).toBe(false);
  });
});
