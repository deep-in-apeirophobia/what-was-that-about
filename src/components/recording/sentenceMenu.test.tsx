import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MenuEntry, MenuItem } from "../ui/Menu";
import type { Segment, Speaker } from "../../lib/types";
import { useRecording } from "../../store/recording";
import type { SegmentHandlers } from "./SegmentRow";
import { sentenceMenu } from "./SpeakersBar";

const seg = (id: number, speaker: number | null): Segment => ({ id, start: id, end: id + 1, text: `s${id}`, words: [], speaker });
const sp = (id: number, name = ""): Speaker => ({ id, name, profileId: null, autoNamed: false, aiNamed: false, speechSec: 5, segmentCount: 2 });

const handlers: SegmentHandlers = {
  play: vi.fn(),
  copy: vi.fn(),
  related: vi.fn(),
  save: vi.fn(),
  addNote: vi.fn(),
  copyLink: vi.fn(),
  showNote: vi.fn(),
  restoreOriginal: vi.fn(),
  setSpeaker: vi.fn(),
  contextMenu: vi.fn(),
};

const isItem = (e: MenuEntry): e is MenuItem => typeof e === "object" && "key" in e;
const labels = (items: MenuEntry[]) => items.filter(isItem).map((i) => (typeof i.label === "string" ? i.label : i.key));
const pick = (items: MenuEntry[], key: string) => items.filter(isItem).find((i) => i.key === key)!;

const speakers = [sp(0, "Reza"), sp(1)];
const menu = (s: Segment, detect: (() => void) | null = null) =>
  sentenceMenu({
    seg: s,
    speakers,
    filter: useRecording.getState().speakerFilter,
    handlers,
    edit: vi.fn(),
    rename: vi.fn(),
    detect,
  });

describe("right-click menu of a sentence", () => {
  beforeEach(() => useRecording.getState().setSpeakerFilter(null));

  it("filters by the sentence's speaker", () => {
    const items = menu(seg(3, 0));
    expect(labels(items)).toEqual(expect.arrayContaining(["Show only Reza", "Hide Reza", "Rename Reza…"]));
    expect(labels(items)).not.toContain("Show everyone");

    pick(items, "only").onSelect();
    expect(useRecording.getState().speakerFilter).toEqual({ mode: "only", ids: [0] });
    // already showing only Reza: offer the way back instead
    const again = labels(menu(seg(3, 0)));
    expect(again).not.toContain("Show only Reza");
    expect(again).toContain("Show everyone");
  });

  it("hides more speakers one by one", () => {
    pick(menu(seg(3, 0)), "hide").onSelect();
    pick(menu(seg(4, 1)), "hide").onSelect();
    expect(useRecording.getState().speakerFilter).toEqual({ mode: "hide", ids: [0, 1] });
  });

  it("offers detection when there are no speakers", () => {
    const detect = vi.fn();
    const items = sentenceMenu({ seg: seg(0, null), speakers: [], filter: null, handlers, edit: vi.fn(), rename: vi.fn(), detect });
    expect(labels(items)).toContain("Detect speakers");
    expect(labels(items)).not.toContain("Hide Reza");
    pick(items, "detect").onSelect();
    expect(detect).toHaveBeenCalled();
  });
});
