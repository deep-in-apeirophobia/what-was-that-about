import { describe, expect, it } from "vitest";
import { applySpeakerEdit, labelOf, nextAudibleTime, passesFilter, pruneSelection, speakerColor, speakerLabel, speakerRuns } from "./speakers";
import type { Segment, Speaker } from "./types";

const seg = (id: number, start: number, end: number, speaker: number | null): Segment => ({
  id,
  start,
  end,
  text: `s${id}`,
  words: [],
  speaker,
});

const segs = [seg(0, 0, 4, 1), seg(1, 4.5, 8, 2), seg(2, 9, 12, 2), seg(3, 13, 15, 1), seg(4, 16, 17, null)];
const speakers: Speaker[] = [
  { id: 1, name: "", talkSec: 6 },
  { id: 2, name: " سارا ", talkSec: 6.5 },
];

describe("speaker labels", () => {
  it("names unnamed speakers by number", () => {
    expect(speakerLabel(speakers[0])).toBe("Speaker 1");
    expect(speakerLabel(speakers[1])).toBe("سارا");
    expect(labelOf(speakers, 2)).toBe("سارا");
    expect(labelOf(speakers, 7)).toBe("Speaker 7");
    expect(labelOf(speakers, null)).toBeNull();
  });

  it("gives speakers stable, distinct colors", () => {
    expect(speakerColor(1)).not.toBe(speakerColor(2));
    expect(speakerColor(1)).toBe(speakerColor(9));
    expect(speakerColor(null)).toContain("var(");
  });
});

describe("speaker filter", () => {
  it("passes everyone without a filter and only the selected speakers with one", () => {
    expect(segs.every((s) => passesFilter(s, []))).toBe(true);
    expect(segs.filter((s) => passesFilter(s, [2])).map((s) => s.id)).toEqual([1, 2]);
    expect(segs.filter((s) => passesFilter(s, [1, 2])).map((s) => s.id)).toEqual([0, 1, 2, 3]);
  });

  it("skips to the next sentence of a selected speaker while playing", () => {
    expect(nextAudibleTime(segs, [], 3)).toBeNull();
    expect(nextAudibleTime(segs, [2], 1)).toBe(4.5);
    expect(nextAudibleTime(segs, [2], 5)).toBeNull();
    expect(nextAudibleTime(segs, [2], 8.4)).toBe(9);
    expect(nextAudibleTime(segs, [2], 12.5)).toBe(Number.POSITIVE_INFINITY);
    expect(nextAudibleTime(segs, [1], 8.5)).toBe(13);
  });

  it("prunes speakers that were merged away", () => {
    expect(pruneSelection([1, 2, 3], speakers)).toEqual([1, 2]);
  });
});

describe("speaker edits and runs", () => {
  it("replaces changed sentences", () => {
    const out = applySpeakerEdit(segs, { speakers, changed: [{ ...segs[4], speaker: 1 }] });
    expect(out[4].speaker).toBe(1);
    expect(out[0]).toBe(segs[0]);
  });

  it("joins a speaker's consecutive sentences for the waveform", () => {
    expect(speakerRuns(segs)).toEqual([
      { start: 0, end: 4, speaker: 1 },
      { start: 4.5, end: 12, speaker: 2 },
      { start: 13, end: 15, speaker: 1 },
    ]);
  });
});
