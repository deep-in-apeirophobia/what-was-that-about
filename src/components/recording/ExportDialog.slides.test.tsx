import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { RecordingDetail, Slide } from "../../lib/types";

const exportSlides = vi.fn((..._args: unknown[]) => Promise.resolve());
vi.mock("../../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/api")>()),
  api: {
    previewExport: vi.fn(() => new Promise(() => {})),
    pdfUnsupported: vi.fn(() => Promise.resolve(null)),
    exportSlides: (...args: unknown[]) => exportSlides(...args),
  },
}));

const { ExportDialog } = await import("./ExportDialog");
const { useSlides } = await import("../../store/slides");
const { slideAt } = await import("../../store/slides");

const slide = (id: string, idx: number, hidden: boolean, appearances: [number, number][]): Slide => ({
  id,
  recordingId: "r1",
  idx,
  imagePath: "data:image/png;base64,",
  width: 1280,
  height: 720,
  hash: id,
  origin: "detected",
  hidden,
  appearances: appearances.map(([start, end]) => ({ start, end })),
  createdAt: "",
});

const SLIDES = [slide("a", 0, false, [[0, 10], [50, 60]]), slide("b", 1, true, [[10, 30]]), slide("c", 2, false, [[30, 50]])];

const detail = (sourcePath: string, segments = 1) =>
  ({
    recording: { id: "r1", title: "Talk", status: "ready", sourcePath },
    segments: Array.from({ length: segments }, (_, i) => ({ id: i, start: i, end: i + 1, text: "hi", words: [] })),
    speakers: [],
    notes: [],
    analysis: null,
  }) as unknown as RecordingDetail;

afterEach(() => {
  cleanup();
  localStorage.clear();
  useSlides.setState({ info: {} });
});

describe("slide export", () => {
  it("offers slide formats only for recordings that may have video", () => {
    render(<ExportDialog detail={detail("/x/memo.m4a")} open onClose={() => {}} />);
    expect(screen.queryByRole("radio", { name: /^Slides PDF/ })).toBeNull();
    cleanup();
    render(<ExportDialog detail={detail("/x/talk.mp4")} open onClose={() => {}} />);
    expect(screen.getByRole("radio", { name: /^Slides PDF/ })).toBeTruthy();
  });

  it("starts with the hidden slides left out and exports the chosen ones", async () => {
    useSlides.setState({ info: { r1: { scan: null, slides: SLIDES, running: false, sourceMissing: false } } });
    render(<ExportDialog detail={detail("/x/talk.mp4")} open slidesFirst onClose={() => {}} />);
    const box = (name: RegExp) => screen.getByRole("checkbox", { name });
    expect(box(/^Slide 1$/).getAttribute("aria-checked")).toBe("true");
    expect(box(/^Slide 2 \(hidden\)$/).getAttribute("aria-checked")).toBe("false");

    // "each time" counts every appearance of the chosen slides
    fireEvent.click(screen.getByRole("radio", { name: "Each time" }));
    expect(screen.getByText("3 pages")).toBeTruthy();

    fireEvent.click(box(/^Slide 3$/));
    fireEvent.click(screen.getByRole("button", { name: /^Export Slides PDF/ }));
    await vi.waitFor(() => expect(exportSlides).toHaveBeenCalled());
    const [id, ids, options] = exportSlides.mock.calls[0];
    expect(id).toBe("r1");
    expect(ids).toEqual(["a"]);
    expect(options).toEqual({ format: "pdf", layout: "timeline", includeTranscript: false });
  });

  it("opens on the slides when there is no transcript, with the transcript formats off", () => {
    useSlides.setState({ info: { r1: { scan: null, slides: [], running: false, sourceMissing: false } } });
    render(<ExportDialog detail={detail("/x/talk.mp4", 0)} open onClose={() => {}} />);
    expect(screen.getByRole("radio", { name: /^Slides PDF/ }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("radio", { name: /^Word/ })).toHaveProperty("disabled", true);
    expect(screen.getByText("No slides yet")).toBeTruthy();
  });
});

describe("slideAt", () => {
  it("is the visible slide whose appearance holds the time", () => {
    expect(slideAt(SLIDES, 5)?.id).toBe("a");
    expect(slideAt(SLIDES, 55)?.id).toBe("a");
    expect(slideAt(SLIDES, 35)?.id).toBe("c");
    // b is hidden
    expect(slideAt(SLIDES, 15)).toBeNull();
  });
});
