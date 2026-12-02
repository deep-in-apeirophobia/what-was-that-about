import { describe, expect, it } from "vitest";
import type { Analysis, Note, Speaker } from "../../lib/types";
import { effectiveOptions, formatBlocker, optionBlocker, textDir } from "./ExportDialog";

const speaker: Speaker = { id: 0, name: "", profileId: null, autoNamed: false, aiNamed: false, speechSec: 3, segmentCount: 1 };
const full = { speakers: [speaker], analysis: {} as Analysis, notes: [{} as Note] };
const empty = { speakers: [], analysis: null, notes: [] };
const all = { timestamps: true, speakers: true, analysis: true, notes: true };

describe("export options", () => {
  it("documents and JSON take every option", () => {
    for (const f of ["pdf", "docx", "md", "json"] as const) {
      expect(effectiveOptions(f, all, full)).toEqual(all);
    }
  });

  it("transcript-only formats drop the summary and notes", () => {
    for (const f of ["txt", "csv"] as const) {
      expect(effectiveOptions(f, all, full)).toEqual({ timestamps: true, speakers: true, analysis: false, notes: false });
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
    expect(effectiveOptions("pdf", all, empty)).toEqual({ timestamps: true, speakers: false, analysis: false, notes: false });
    expect(optionBlocker("speakers", "pdf", empty)).toBe("Detect speakers first");
    expect(optionBlocker("analysis", "pdf", empty)).toBe("Analyze with AI first");
    expect(optionBlocker("notes", "pdf", empty)).toBe("No notes yet");
  });

  it("keeps the user's choice where it applies", () => {
    const o = { timestamps: false, speakers: false, analysis: true, notes: false };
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

describe("formatBlocker", () => {
  it("keeps PDF for scripts its font has and blocks the others", () => {
    expect(formatBlocker("pdf", ["سلام دنیا", "Hello, world."])).toBeNull();
    // symbols and emoji (e.g. in AI summaries) don't block it
    expect(formatBlocker("pdf", ["خلاصه → نکته ✓ ✅"])).toBeNull();
    // a stray foreign letter or name doesn't either
    expect(formatBlocker("pdf", ["مساحت دایره برابر است با π ضرب در مربع شعاع آن"])).toBeNull();
    expect(formatBlocker("pdf", ["今天天气很好。"])).toMatch(/Word/);
    expect(formatBlocker("pdf", ["こんにちは"])).toMatch(/Word/);
    expect(formatBlocker("pdf", ["שלום"])).toMatch(/Word/);
    expect(formatBlocker("pdf", ["नमस्ते"])).toMatch(/Word/);
    expect(formatBlocker("docx", ["今天天气很好。"])).toBeNull();
  });
});
