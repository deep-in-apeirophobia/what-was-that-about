import { describe, expect, it } from "vitest";
import type { Analysis, Note, Speaker } from "../../lib/types";
import { effectiveOptions, optionBlocker, textDir } from "./ExportDialog";

const speaker: Speaker = { id: 0, name: "", profileId: null, autoNamed: false, aiNamed: false, speechSec: 3, segmentCount: 1 };
const full = { speakers: [speaker], analysis: {} as Analysis, notes: [{} as Note], slides: 2 };
const empty = { speakers: [], analysis: null, notes: [], slides: 0 };
const all = { timestamps: true, speakers: true, analysis: true, notes: true, slides: true };

describe("export options", () => {
  it("documents take every option, JSON all but the slides", () => {
    for (const f of ["pdf", "docx", "md"] as const) {
      expect(effectiveOptions(f, all, full)).toEqual(all);
    }
    expect(effectiveOptions("json", all, full)).toEqual({ ...all, slides: false });
    expect(optionBlocker("slides", "json", full)).toBe("Only in PDF, Word and Markdown");
  });

  it("transcript-only formats drop the summary and notes", () => {
    for (const f of ["txt", "csv"] as const) {
      expect(effectiveOptions(f, all, full)).toEqual({ timestamps: true, speakers: true, analysis: false, notes: false, slides: false });
      expect(optionBlocker("notes", f, full)).toBe("Only in documents and JSON");
    }
  });

  it("subtitles always carry timings", () => {
    const off = { ...all, timestamps: false };
    expect(effectiveOptions("srt", off, full).timestamps).toBe(true);
    expect(optionBlocker("timestamps", "vtt", full)).toBe("Subtitles always have timings");
    expect(optionBlocker("speakers", "vtt", full)).toBeNull();
  });

  it("switches off what the recording doesn't have", () => {
    expect(effectiveOptions("pdf", all, empty)).toEqual({ timestamps: true, speakers: false, analysis: false, notes: false, slides: false });
    expect(optionBlocker("speakers", "pdf", empty)).toBe("Detect speakers first");
    expect(optionBlocker("slides", "pdf", empty)).toBe("Find slides first");
    // no video at all
    expect(optionBlocker("slides", "pdf", { ...full, slides: undefined })).toBe("No video");
    expect(optionBlocker("analysis", "pdf", empty)).toBe("Analyze with AI first");
    expect(optionBlocker("notes", "pdf", empty)).toBe("No notes yet");
  });

  it("keeps the user's choice where it applies", () => {
    const o = { timestamps: false, speakers: false, analysis: true, notes: false, slides: true };
    expect(effectiveOptions("docx", o, full)).toEqual(o);
  });
});

describe("textDir", () => {
  it("follows most of the letters", () => {
    expect(textDir("سلام hello")).toBe("rtl");
    expect(textDir("0:01 hello there سلام")).toBe("ltr");
    expect(textDir("Transformer با توجه، وابستگی‌های دور را مستقیم می‌بیند.")).toBe("rtl");
    expect(textDir("0:01‎–‎1:05 یادداشت")).toBe("rtl");
    expect(textDir("12:30")).toBeNull();
  });
});
