import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { RecordingDetail } from "../../lib/types";

vi.mock("../../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/api")>()),
  api: { previewExport: vi.fn(() => new Promise(() => {})), pdfUnsupported: vi.fn(() => Promise.resolve(null)) },
}));

const { ExportDialog } = await import("./ExportDialog");

const detail = {
  recording: { id: "r1", title: "t", status: "ready" },
  segments: [{ id: 0, start: 0, end: 1, text: "hi", words: [] }],
  speakers: [],
  notes: [],
  analysis: null,
} as unknown as RecordingDetail;

afterEach(() => {
  cleanup();
  localStorage.clear();
});

describe("format radio group", () => {
  it("moves and selects with the arrow keys; only the selected format is tabbable", () => {
    render(<ExportDialog detail={detail} open onClose={() => {}} />);
    const radio = (name: RegExp) => screen.getByRole("radio", { name });
    expect(radio(/^PDF/)).toHaveProperty("tabIndex", 0);
    expect(radio(/^Word/)).toHaveProperty("tabIndex", -1);

    fireEvent.keyDown(radio(/^PDF/), { key: "ArrowDown" });
    expect(radio(/^Word/).getAttribute("aria-checked")).toBe("true");
    expect(document.activeElement).toBe(radio(/^Word/));
    expect(radio(/^Word/)).toHaveProperty("tabIndex", 0);
    expect(radio(/^PDF/)).toHaveProperty("tabIndex", -1);

    // wraps from the first format to the last
    fireEvent.keyDown(radio(/^Word/), { key: "ArrowUp" });
    fireEvent.keyDown(radio(/^PDF/), { key: "ArrowLeft" });
    expect(radio(/^WebVTT/).getAttribute("aria-checked")).toBe("true");
  });
});
