import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Note, RecordingDetail } from "../lib/types";

vi.mock("../lib/api", () => ({
  api: {
    addNote: vi.fn(),
    updateNote: vi.fn(),
    deleteNote: vi.fn(),
    getRecording: vi.fn(),
    getWaveform: vi.fn(),
  },
}));

const { api } = await import("../lib/api");
const { useRecording } = await import("./recording");
const { useToasts } = await import("./toasts");

const mocked = api as unknown as Record<"addNote" | "updateNote" | "deleteNote" | "getRecording" | "getWaveform", ReturnType<typeof vi.fn>>;

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const base: Note = {
  id: "n1",
  recordingId: "r1",
  start: 10,
  end: 12,
  body: "first",
  color: null,
  createdAt: "2026-11-01T10:00:00Z",
  updatedAt: "2026-11-01T10:00:00Z",
};

function open(notes: Note[] = [base]) {
  useRecording.setState({
    id: "r1",
    detail: { notes, segments: [], docs: [], threads: [], analysis: null } as unknown as RecordingDetail,
    noteDraft: null,
    noteEditor: null,
  });
}

const notes = () => useRecording.getState().detail!.notes;
const toastTitles = () => useToasts.getState().toasts.map((t) => t.title);

beforeEach(() => {
  vi.clearAllMocks();
  useToasts.setState({ toasts: [] });
  open();
});

describe("addNote", () => {
  it("shows the note at once, then swaps in the saved one", async () => {
    const d = deferred<Note>();
    mocked.addNote.mockReturnValue(d.promise);
    const p = useRecording.getState().addNote({ start: 2, end: 4, body: "new", color: "red" });
    expect(notes().map((n) => n.body)).toEqual(["new", "first"]);
    expect(notes()[0].id).toMatch(/^pending:/);
    d.resolve({ ...base, id: "n2", start: 2, end: 4, body: "new", color: "red" });
    await p;
    expect(notes().map((n) => n.id)).toEqual(["n2", "n1"]);
    expect(mocked.addNote).toHaveBeenCalledWith("r1", 2, 4, "new", "red");
  });

  it("removes the note and reopens the composer with the text when saving fails", async () => {
    mocked.addNote.mockRejectedValue(new Error("disk full"));
    useRecording.getState().startNote({ start: 2, end: 4, anchorSegmentId: 0 });
    await useRecording.getState().saveDraft("keep me", "green");
    expect(notes().map((n) => n.id)).toEqual(["n1"]);
    expect(useRecording.getState().noteDraft).toMatchObject({ start: 2, end: 4, body: "keep me", color: "green" });
    expect(toastTitles()).toContain("Couldn't save the note");
  });
});

describe("updateNote", () => {
  it("applies the edit optimistically and reverts on failure", async () => {
    const d = deferred<Note>();
    mocked.updateNote.mockReturnValue(d.promise);
    const p = useRecording.getState().updateNote("n1", { start: 10, end: 12, body: "edited", color: "blue" });
    expect(notes()[0]).toMatchObject({ body: "edited", color: "blue" });
    d.reject(new Error("nope"));
    expect(await p).toBe(false);
    expect(notes()[0]).toMatchObject({ body: "first", color: null });
    expect(toastTitles()).toContain("Couldn't save the note");
  });
});

describe("deleteNote", () => {
  it("removes the note and offers undo", async () => {
    mocked.deleteNote.mockResolvedValue(undefined);
    await useRecording.getState().deleteNote("n1");
    expect(notes()).toEqual([]);
    const t = useToasts.getState().toasts.find((x) => x.title === "Note deleted");
    expect(t?.action?.label).toBe("Undo");
    mocked.addNote.mockResolvedValue({ ...base, id: "n3" });
    t!.action!.onClick();
    await vi.waitFor(() => expect(notes().map((n) => n.id)).toEqual(["n3"]));
  });

  it("puts the note back when deleting fails", async () => {
    mocked.deleteNote.mockRejectedValue(new Error("locked"));
    await useRecording.getState().deleteNote("n1");
    expect(notes().map((n) => n.id)).toEqual(["n1"]);
    expect(toastTitles()).toContain("Couldn't delete the note");
  });

  it("ignores results for a recording that is no longer open", async () => {
    const d = deferred<Note>();
    mocked.addNote.mockReturnValue(d.promise);
    const p = useRecording.getState().addNote({ start: 1, end: 2, body: "late", color: null });
    open([]);
    useRecording.setState({ id: "r2" });
    d.resolve({ ...base, id: "late" });
    await p;
    expect(notes()).toEqual([]);
  });
});

describe("release", () => {
  it("lets the recording go when nothing is in flight", () => {
    useRecording.getState().release();
    expect(useRecording.getState()).toMatchObject({ id: null, detail: null });
  });

  it("keeps it while a note save runs, so a failed save can restore the text on return", async () => {
    const d = deferred<Note>();
    mocked.updateNote.mockReturnValue(d.promise);
    const p = useRecording.getState().updateNote("n1", { start: 10, end: 12, body: "edited", color: null });
    useRecording.getState().release();
    expect(useRecording.getState().id).toBe("r1");
    d.reject(new Error("disk full"));
    await p;
    expect(notes()[0].body).toBe("first");
    useRecording.getState().release();
    expect(useRecording.getState().id).toBeNull();
  });

  it("keeps the text a failed save put back, for when the user returns", async () => {
    mocked.addNote.mockRejectedValue(new Error("disk full"));
    useRecording.getState().startNote({ start: 2, end: 4, anchorSegmentId: 0 });
    await useRecording.getState().saveDraft("keep me", null);
    useRecording.getState().release();
    expect(useRecording.getState().id).toBe("r1");
    expect(useRecording.getState().noteDraft).toMatchObject({ body: "keep me" });
  });

  it("keeps it while a doc is being generated", () => {
    useRecording.setState({ pendingDoc: { requestId: "q", prompt: "summary" } });
    useRecording.getState().release();
    expect(useRecording.getState().id).toBe("r1");
    useRecording.setState({ pendingDoc: null });
  });
});

describe("undoing a delete", () => {
  it("saves the note again while the reopened recording is still loading", async () => {
    mocked.deleteNote.mockResolvedValue(undefined);
    await useRecording.getState().deleteNote("n1");
    const undo = useToasts.getState().toasts.at(-1)?.action;
    // left and came back: the same recording, its details not loaded yet
    useRecording.setState({ detail: null });
    mocked.addNote.mockResolvedValue({ ...base, id: "n9" });
    mocked.getRecording.mockReturnValue(new Promise(() => {}));
    undo!.onClick();
    await vi.waitFor(() => expect(mocked.addNote).toHaveBeenCalledWith("r1", 10, 12, "first", null));
    await vi.waitFor(() => expect(mocked.getRecording).toHaveBeenCalledWith("r1"));
  });

  it("shows the restored note once the reload ends, even if an older load finishes after it", async () => {
    mocked.deleteNote.mockResolvedValue(undefined);
    await useRecording.getState().deleteNote("n1");
    const undo = useToasts.getState().toasts.at(-1)?.action;
    const detail = (notes: Note[]) => ({ notes, segments: [], docs: [], threads: [], analysis: null });
    // reopening: its load started before the note was back
    const older = deferred<unknown>();
    const newer = deferred<unknown>();
    mocked.getRecording.mockReturnValueOnce(older.promise).mockReturnValueOnce(newer.promise);
    useRecording.setState({ detail: null });
    const opening = useRecording.getState().reload();
    mocked.addNote.mockResolvedValue({ ...base, id: "n9" });
    undo!.onClick();
    await vi.waitFor(() => expect(mocked.getRecording).toHaveBeenCalledTimes(2));
    newer.resolve(detail([{ ...base, id: "n9" }]));
    await vi.waitFor(() => expect(useRecording.getState().detail?.notes.map((n) => n.id)).toEqual(["n9"]));
    older.resolve(detail([]));
    await opening;
    expect(useRecording.getState().detail?.notes.map((n) => n.id)).toEqual(["n9"]);
  });

  it("loads the waveform when its reload supersedes the one opening the recording", async () => {
    mocked.deleteNote.mockResolvedValue(undefined);
    await useRecording.getState().deleteNote("n1");
    const undo = useToasts.getState().toasts.at(-1)?.action;
    const detail = (notes: Note[]) => ({ recording: { status: "ready" }, notes, segments: [], docs: [], threads: [], analysis: null });
    // left and came back: opening it again starts a load
    useRecording.setState({ id: null, detail: null, waveform: null });
    const opening = deferred<unknown>();
    const refresh = deferred<unknown>();
    mocked.getRecording.mockReturnValueOnce(opening.promise).mockReturnValueOnce(refresh.promise);
    mocked.getWaveform.mockResolvedValue({ peaks: [], durationSec: 1 });
    const open = useRecording.getState().open("r1");
    mocked.addNote.mockResolvedValue({ ...base, id: "n9" });
    undo!.onClick();
    await vi.waitFor(() => expect(mocked.getRecording).toHaveBeenCalledTimes(2));
    // the opening read finishes first and is superseded by the Undo's
    opening.resolve(detail([]));
    await open;
    expect(mocked.getWaveform).not.toHaveBeenCalled();
    refresh.resolve(detail([{ ...base, id: "n9" }]));
    await vi.waitFor(() => expect(useRecording.getState().waveform).not.toBeNull());
    expect(useRecording.getState().detail?.notes.map((n) => n.id)).toEqual(["n9"]);
  });
});

describe("reload", () => {
  it("drops speakers that are gone from the filter", async () => {
    const speakers = [{ id: 0 }, { id: 2 }];
    mocked.getRecording.mockResolvedValue({ notes: [], segments: [], docs: [], threads: [], analysis: null, speakers });
    // an agent merged speaker 1 into 0
    useRecording.setState({ speakerFilter: { ids: [1, 2] } as never });
    await useRecording.getState().reload();
    expect(useRecording.getState().speakerFilter?.ids).toEqual([2]);
    useRecording.setState({ speakerFilter: { ids: [1] } as never });
    await useRecording.getState().reload();
    expect(useRecording.getState().speakerFilter).toBeNull();
  });

  const detail = (notes: Note[]) => ({ recording: { status: "ready" }, notes, segments: [], docs: [], threads: [], analysis: null, speakers: [] });

  it("loads the waveform when an agent's change supersedes the opening load", async () => {
    useRecording.setState({ id: null, detail: null, waveform: null, waveformError: null });
    const first = deferred<unknown>();
    const second = deferred<unknown>();
    mocked.getRecording.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    mocked.getWaveform.mockResolvedValue({ peaks: [], durationSec: 1 });
    const opening = useRecording.getState().open("r1");
    const change = useRecording.getState().reload();
    first.resolve(detail([]));
    await opening;
    second.resolve(detail([]));
    await change;
    await vi.waitFor(() => expect(useRecording.getState().waveform).not.toBeNull());
  });

  it("doesn't bring back a note deleted while it was reading", async () => {
    const read = deferred<unknown>();
    const agents = { ...base, id: "n2", body: "from the agent" };
    mocked.getRecording.mockReturnValueOnce(read.promise).mockResolvedValue(detail([agents]));
    const reloading = useRecording.getState().reload();
    mocked.deleteNote.mockResolvedValue(undefined);
    await useRecording.getState().deleteNote("n1");
    read.resolve(detail([base, agents]));
    await reloading;
    expect(notes().map((n) => n.id)).not.toContain("n1");
    // and reads again for what the agent changed
    await vi.waitFor(() => expect(notes().map((n) => n.id)).toEqual(["n2"]));
  });

  it("waits for a write in flight before taking the notes", async () => {
    const write = deferred<void>();
    mocked.deleteNote.mockReturnValue(write.promise);
    const deleting = useRecording.getState().deleteNote("n1");
    mocked.getRecording.mockResolvedValueOnce(detail([base])).mockResolvedValue(detail([]));
    await useRecording.getState().reload();
    expect(notes()).toEqual([]);
    expect(mocked.getRecording).toHaveBeenCalledTimes(1);
    write.resolve();
    await deleting;
    await vi.waitFor(() => expect(mocked.getRecording).toHaveBeenCalledTimes(2));
    expect(notes()).toEqual([]);
  });

  describe("when an agent deletes the note being edited", () => {
    beforeEach(async () => {
      useRecording.getState().editNote({ id: "n1", where: "panel" });
      mocked.getRecording.mockResolvedValue(detail([]));
      await useRecording.getState().reload();
      await useRecording.getState().reload();
    });

    it("keeps the editor open and says so once", () => {
      expect(notes().map((n) => n.id)).toEqual(["n1"]);
      expect(useRecording.getState().noteEditor).toMatchObject({ id: "n1", deleted: true });
      expect(toastTitles()).toEqual(["The note you're editing was deleted"]);
    });

    it("saves the text as a new note", async () => {
      mocked.addNote.mockResolvedValue({ ...base, id: "n5", body: "mine" });
      await useRecording.getState().saveEdit("n1", { start: 10, end: 12, body: "mine", color: null });
      expect(mocked.updateNote).not.toHaveBeenCalled();
      expect(mocked.addNote).toHaveBeenCalledWith("r1", 10, 12, "mine", null);
      expect(notes().map((n) => n.id)).toEqual(["n5"]);
    });

    it("keeps the text when that fails", async () => {
      mocked.addNote.mockRejectedValue(new Error("disk full"));
      await useRecording.getState().saveEdit("n1", { start: 10, end: 12, body: "mine", color: null });
      expect(notes()).toEqual([]);
      expect(useRecording.getState().noteDraft).toMatchObject({ body: "mine" });
    });

    it("keeps the text in the transcript when it was edited there", async () => {
      const { detail: d, noteEditor } = useRecording.getState();
      const segments = [
        { id: 3, start: 0, end: 10 },
        { id: 4, start: 10, end: 12 },
        { id: 5, start: 12, end: 20 },
      ] as unknown as RecordingDetail["segments"];
      useRecording.setState({
        detail: { ...d!, notes: d!.notes.map((n) => ({ ...n, start: 10, end: 12 })), segments },
        noteEditor: { ...noteEditor!, where: "transcript" },
      });
      mocked.addNote.mockRejectedValue(new Error("disk full"));
      await useRecording.getState().saveEdit("n1", { start: 10, end: 12, body: "mine", color: null });
      expect(useRecording.getState().noteDraft).toMatchObject({ body: "mine", anchorSegmentId: 4 });
    });

    it("lets the note go when the edit is cancelled", () => {
      useRecording.getState().editNote(null);
      expect(notes()).toEqual([]);
    });
  });
});
