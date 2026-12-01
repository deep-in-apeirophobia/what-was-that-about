import { beforeEach, describe, expect, it, vi } from "vitest";
import type { FixSummary, RecordingDetail, Segment } from "../../lib/types";

vi.mock("../../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/api")>()),
  api: {
    fixTranscript: vi.fn(),
    analyze: vi.fn(),
    revertTranscriptFixes: vi.fn(),
    getRecording: vi.fn(),
  },
}));

const { api } = await import("../../lib/api");
const { analyzeRecording, fixTranscript, revertTranscriptFixes } = await import("./actions");
const { useLibrary } = await import("../../store/library");
const { useRecording } = await import("../../store/recording");
const { useToasts } = await import("../../store/toasts");

const mocked = api as unknown as Record<"fixTranscript" | "analyze" | "revertTranscriptFixes" | "getRecording", ReturnType<typeof vi.fn>>;

const seg = (id: number, text: string, originalText?: string): Segment => ({
  id,
  start: id,
  end: id + 1,
  text,
  words: [],
  originalText,
});

function open(segments: Segment[]) {
  useRecording.setState({
    id: "r1",
    detail: { segments, notes: [], docs: [], chat: [], analysis: null, embeddingsIndexed: true } as unknown as RecordingDetail,
  });
}

const texts = () => useRecording.getState().detail!.segments.map((s) => s.text);
const toastTitles = () => useToasts.getState().toasts.map((t) => t.title);

beforeEach(() => {
  vi.clearAllMocks();
  mocked.getRecording.mockImplementation(async () => useRecording.getState().detail);
  useToasts.setState({ toasts: [] });
  useLibrary.setState({ fixing: {}, analyzing: {} });
  open([seg(0, "سلام"), seg(1, "خداحافز")]);
});

describe("fixTranscript", () => {
  it("tracks progress, applies changed sentences and reports the result", async () => {
    let finish!: (s: FixSummary) => void;
    mocked.fixTranscript.mockReturnValue(new Promise<FixSummary>((r) => (finish = r)));
    const run = fixTranscript("r1");
    expect(useLibrary.getState().fixing.r1).toEqual({ done: 0, total: 0 });

    // what the backend event handler does for `transcript://fix-progress`
    useLibrary.getState().applyFixProgress({ recordingId: "r1", done: 1, total: 2, changed: [] });
    useRecording.getState().updateSegments("r1", [seg(1, "خداحافظ", "خداحافز"), seg(7, "unknown")]);
    expect(useLibrary.getState().fixing.r1).toEqual({ done: 1, total: 2 });
    expect(texts()).toEqual(["سلام", "خداحافظ"]);
    expect(useRecording.getState().detail!.embeddingsIndexed).toBe(false);

    finish({ changed: 1, batches: 2, failed: 0, error: null });
    await run;
    expect(useLibrary.getState().fixing.r1).toBeUndefined();
    expect(toastTitles()).toEqual(["Transcript fixed"]);
  });

  it("reloads the open recording at the end, so a progress event lost to a load can't stick", async () => {
    mocked.getRecording.mockResolvedValueOnce({
      segments: [seg(0, "سلام"), seg(1, "خداحافظ", "خداحافز")],
      notes: [],
      docs: [],
      chat: [],
      analysis: null,
    });
    mocked.fixTranscript.mockResolvedValueOnce({ changed: 1, batches: 1, failed: 0, error: null });
    await fixTranscript("r1");
    await vi.waitFor(() => expect(texts()).toEqual(["سلام", "خداحافظ"]));
    expect(mocked.getRecording).toHaveBeenCalledWith("r1");
  });

  it("doesn't let an older, slower load overwrite that final reload", async () => {
    let slow!: (d: unknown) => void;
    mocked.getRecording.mockReturnValueOnce(new Promise((r) => (slow = r)));
    const earlier = useRecording.getState().reload();
    mocked.getRecording.mockResolvedValueOnce({ segments: [seg(0, "سلام"), seg(1, "خداحافظ", "خداحافز")], notes: [], docs: [], chat: [], analysis: null });
    mocked.fixTranscript.mockResolvedValueOnce({ changed: 1, batches: 1, failed: 0, error: null });
    await fixTranscript("r1");
    await vi.waitFor(() => expect(texts()).toEqual(["سلام", "خداحافظ"]));
    slow({ segments: [seg(0, "سلام"), seg(1, "خداحافز")], notes: [], docs: [], chat: [], analysis: null });
    await earlier;
    expect(texts()).toEqual(["سلام", "خداحافظ"]);
  });

  it("ignores progress for fixes this window didn't start", () => {
    useLibrary.getState().applyFixProgress({ recordingId: "r2", done: 1, total: 2, changed: [] });
    expect(useLibrary.getState().fixing).toEqual({});
  });

  it("reports failed parts, and a stop as information rather than an error", async () => {
    mocked.fixTranscript.mockResolvedValueOnce({ changed: 0, batches: 3, failed: 1, error: "OpenRouter rate limit reached (429)" });
    await fixTranscript("r1");
    expect(toastTitles()).toEqual(["1 of 3 parts couldn't be fixed"]);

    useToasts.setState({ toasts: [] });
    mocked.fixTranscript.mockRejectedValueOnce("cancelled");
    await fixTranscript("r1");
    expect(toastTitles()).toEqual(["Stopped fixing"]);
    expect(useLibrary.getState().fixing).toEqual({});
  });
});

describe("analyzeRecording", () => {
  const analysis = { summary: "s", chapters: [], tags: [], keyPoints: [], actionItems: [], model: "m" };

  it("fixes the transcript first, then analyzes, with one toast for both", async () => {
    let finish!: (s: FixSummary) => void;
    mocked.fixTranscript.mockReturnValue(new Promise<FixSummary>((r) => (finish = r)));
    mocked.analyze.mockResolvedValueOnce(analysis);
    const run = analyzeRecording("r1", { fixFirst: true });
    expect(useLibrary.getState().analyzing.r1).toBe(true);
    expect(useLibrary.getState().fixing.r1).toBeDefined();
    expect(mocked.analyze).not.toHaveBeenCalled();

    finish({ changed: 2, batches: 1, failed: 0, error: null });
    expect(await run).toBe(true);
    expect(mocked.analyze).toHaveBeenCalledWith("r1");
    expect(useLibrary.getState().analyzing).toEqual({});
    expect(toastTitles()).toEqual(["Analysis ready"]);
  });

  it("stops when the fix is stopped", async () => {
    mocked.fixTranscript.mockRejectedValueOnce("cancelled");
    expect(await analyzeRecording("r1", { fixFirst: true })).toBe(false);
    expect(mocked.analyze).not.toHaveBeenCalled();
    expect(toastTitles()).toEqual(["Stopped fixing"]);
    expect(useLibrary.getState().analyzing).toEqual({});
  });

  it("still analyzes when the fix fails", async () => {
    mocked.fixTranscript.mockRejectedValueOnce(new Error("rate limited"));
    mocked.analyze.mockResolvedValueOnce(analysis);
    expect(await analyzeRecording("r1", { fixFirst: true })).toBe(true);
    expect(toastTitles()).toEqual(["Couldn't fix the transcript", "Analysis ready"]);
  });

  it("skips the fix unless asked", async () => {
    mocked.analyze.mockResolvedValueOnce(analysis);
    await analyzeRecording("r1");
    expect(mocked.fixTranscript).not.toHaveBeenCalled();
    expect(mocked.analyze).toHaveBeenCalledWith("r1");
  });
});

describe("revertTranscriptFixes", () => {
  it("puts the returned sentences back in the transcript", async () => {
    open([seg(0, "سلام"), seg(1, "خداحافظ", "خداحافز")]);
    mocked.revertTranscriptFixes.mockResolvedValueOnce([seg(1, "خداحافز")]);
    expect(await revertTranscriptFixes("r1", [1])).toBe(true);
    expect(mocked.revertTranscriptFixes).toHaveBeenCalledWith("r1", [1]);
    expect(texts()).toEqual(["سلام", "خداحافز"]);
    expect(useRecording.getState().detail!.segments[1].originalText).toBeUndefined();
  });

  it("leaves another recording's transcript alone", async () => {
    mocked.revertTranscriptFixes.mockResolvedValueOnce([seg(1, "x")]);
    await revertTranscriptFixes("r2", null);
    expect(texts()).toEqual(["سلام", "خداحافز"]);
    expect(useRecording.getState().detail!.embeddingsIndexed).toBe(true);
  });
});
