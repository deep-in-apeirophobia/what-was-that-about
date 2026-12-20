import { describe, expect, it } from "vitest";
import { kindLabel } from "./api";

describe("kindLabel", () => {
  it("names media by its file type", () => {
    expect(kindLabel({ kind: "media", ext: "mp3", importable: true })).toBe("Audio file (MP3)");
    expect(kindLabel({ kind: "media", ext: "mp4", importable: true })).toBe("Video file (MP4)");
    expect(kindLabel({ kind: "media", ext: null, importable: true })).toBe("Media file");
  });

  it("says why an item can't be imported", () => {
    expect(kindLabel({ kind: "bbb", ext: null, importable: false })).toMatch(/not supported/);
    expect(kindLabel({ kind: "bbb", ext: null, importable: true })).toBe("BigBlueButton recording");
    expect(kindLabel({ kind: "player", ext: null, importable: false })).toMatch(/can't be downloaded/);
    expect(kindLabel({ kind: "stream", ext: null, importable: false })).toMatch(/not supported/);
  });
});
