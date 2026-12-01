import { describe, expect, it } from "vitest";
import { applySpeakerUpdate, joinNames, nextAllowedTime, otherSpeakersIn, passesFilter, speakerColor, speakerLabel, speakerName } from "./speakers";
import type { Segment, Speaker } from "./types";

const seg = (id: number, start: number, end: number, speaker: number | null = null): Segment => ({ id, start, end, text: `s${id}`, words: [], speaker });

const sp = (id: number, name = ""): Speaker => ({ id, name, profileId: null, autoNamed: false, aiNamed: false, speechSec: 0, segmentCount: 1 });

describe("speaker labels", () => {
  it("names unnamed speakers by number and joins lists", () => {
    expect(speakerLabel(sp(0))).toBe("Speaker 1");
    expect(speakerLabel(sp(2, "  Sara "))).toBe("Sara");
    expect(speakerName([sp(1, "Reza")], 1)).toBe("Reza");
    expect(speakerName([], 4)).toBe("Speaker 5");
    expect(joinNames(["A"])).toBe("A");
    expect(joinNames(["A", "B", "C"])).toBe("A, B and C");
    expect(speakerColor(0)).toBe(speakerColor(10));
    expect(speakerColor(0)).not.toBe(speakerColor(1));
  });
});

describe("speaker filter", () => {
  const segs = [seg(0, 0, 2, 0), seg(1, 2, 4, 1), seg(2, 4, 6, null), seg(3, 6, 8, 0)];

  it("shows only or hides the selected speakers", () => {
    const only = { mode: "only" as const, ids: [1] };
    expect(segs.filter((s) => passesFilter(s, only)).map((s) => s.id)).toEqual([1]);
    const hide = { mode: "hide" as const, ids: [1] };
    expect(segs.filter((s) => passesFilter(s, hide)).map((s) => s.id)).toEqual([0, 2, 3]);
    expect(segs.every((s) => passesFilter(s, null))).toBe(true);
    expect(segs.every((s) => passesFilter(s, { mode: "only", ids: [] }))).toBe(true);
  });

  it("finds where playback continues when hidden sentences are skipped", () => {
    const allowed = (s: Segment) => s.speaker === 0;
    expect(nextAllowedTime(segs, allowed, 1)).toBe(1);
    expect(nextAllowedTime(segs, allowed, 2.5)).toBe(6);
    expect(nextAllowedTime(segs, allowed, 8.5)).toBeNull();
  });
});

describe("speaker updates", () => {
  it("applies new speakers and keeps unchanged sentences as they were", () => {
    const segs = [seg(0, 0, 2, 0), seg(1, 2, 4, 1)];
    const out = applySpeakerUpdate(segs, {
      speakers: [sp(0)],
      speakerTurns: [],
      segmentSpeakers: [
        [0, 0],
        [1, 0],
      ],
    });
    expect(out[0]).toBe(segs[0]);
    expect(out[1].speaker).toBe(0);
  });

  it("lists other voices heard inside a sentence", () => {
    const s = seg(0, 10, 20, 0);
    const turns = [
      { start: 10, end: 15, speaker: 0 },
      { start: 15, end: 20, speaker: 2 },
      { start: 19.9, end: 25, speaker: 3 },
    ];
    expect(otherSpeakersIn(s, turns)).toEqual([2]);
    expect(otherSpeakersIn(seg(1, 0, 5, null), turns)).toEqual([]);
  });
});
