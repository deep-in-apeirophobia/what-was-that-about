import { create } from "zustand";
import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import { PENDING_NOTE_PREFIX, compareNotes, layoutNotes, notePreview, upsertNote } from "../lib/notes";
import { mergeSegments } from "../lib/segments";
import { applySpeakerUpdate, type SpeakerFilter } from "../lib/speakers";
import type {
  Analysis,
  Doc,
  Note,
  NoteColor,
  Recording,
  RecordingDetail,
  SearchHit,
  Segment,
  SpeakerUpdate,
  Waveform,
} from "../lib/types";
import { useApp } from "./app";
import { attempt, toast } from "./toasts";

export type PanelTab = "ask" | "notes" | "overview" | "docs" | "slides" | "related";

const LS_FONT = "wwta.transcriptFontSize";
const LS_HIGHLIGHT_FIXES = "wwta.highlightFixes";
const LS_SPEAKERS_PANEL = "wwta.speakersPanel";

/** The speakers panel above the transcript starts closed. */
function readSpeakersPanel(): boolean {
  try {
    return localStorage.getItem(LS_SPEAKERS_PANEL) === "1";
  } catch {
    return false;
  }
}
export const FONT_SIZES = [15, 17, 19, 21, 24, 28] as const;

function readHighlightFixes(): boolean {
  try {
    return localStorage.getItem(LS_HIGHLIGHT_FIXES) !== "0";
  } catch {
    return true;
  }
}

function readFont(): number {
  try {
    const v = Number(localStorage.getItem(LS_FONT));
    return (FONT_SIZES as readonly number[]).includes(v) ? v : 19;
  } catch {
    return 19;
  }
}

export interface RelatedState {
  segmentId: number;
  text: string;
  hits: SearchHit[] | null;
  error: string | null;
}

/** A note being written. */
export interface NoteDraft {
  start: number;
  end: number;
  /** Transcript segment the composer appears after; null = in the Notes tab. */
  anchorSegmentId: number | null;
  /** Restored text after a failed save. */
  body?: string;
  color?: NoteColor | null;
}

/** A note being edited, and where its editor is shown. */
export interface NoteEditor {
  id: string;
  where: "transcript" | "panel";
  /** Restored text after a failed save. */
  body?: string;
  color?: NoteColor | null;
  /** The note was deleted elsewhere (by an agent) while it was being edited. It stays in the
   *  list until the editor closes, and saving adds it as a new note. */
  deleted?: boolean;
}

export type NoteFields = Pick<Note, "start" | "end" | "body" | "color">;

interface RecordingState {
  id: string | null;
  detail: RecordingDetail | null;
  loading: boolean;
  error: string | null;
  waveform: Waveform | null;
  waveformError: string | null;
  tab: PanelTab;
  selectedTag: string | null;
  related: RelatedState | null;
  /** Tab to go back to when the Related view is closed. */
  relatedReturnTab: PanelTab;
  findOpen: boolean;
  fontSize: number;
  /** Mark the words an AI fix changed in the transcript. */
  highlightFixes: boolean;
  /** Show only / hide some speakers' sentences in the transcript. */
  speakerFilter: SpeakerFilter | null;
  /** While a speaker filter is on, playback skips the sentences it hides. */
  skipHidden: boolean;
  /** The speakers panel above the transcript is open (remembered across recordings). */
  speakersPanel: boolean;
  /** In-flight doc generation (new doc) for the Docs tab. */
  pendingDoc: { requestId: string; prompt: string } | null;
  /** Ask the transcript to scroll to (and briefly flash) a segment. */
  reveal: { segmentId: number; nonce: number } | null;
  noteDraft: NoteDraft | null;
  noteEditor: NoteEditor | null;
  /** Ask the transcript to scroll to (and briefly flash) a note. */
  noteReveal: { noteId: string; nonce: number } | null;

  open: (id: string) => Promise<void>;
  close: () => void;
  /** The recording's page closed: let its data go, unless a note save or doc request is in flight
   *  or a note is being written (coming back must find their state: a failed save restores the
   *  text, the doc its progress). */
  release: () => void;
  reload: () => Promise<void>;
  loadWaveform: () => Promise<void>;
  /** A recording row changed (event or command result). Reloads details when needed. */
  applyRecording: (r: Recording) => void;
  appendSegments: (recordingId: string, segs: Segment[]) => void;
  replaceSegment: (seg: Segment) => void;
  /** Replace sentences of the open recording that are already shown (AI fixes, reverts).
   *  The backend drops the semantic index when that happens, so it's marked as gone. */
  updateSegments: (recordingId: string, segs: Segment[]) => void;
  setAnalysis: (a: Analysis) => void;
  /** A speaker change of `recordingId` (rename, merge, count…) came back from the backend. */
  applySpeakers: (recordingId: string, u: SpeakerUpdate) => void;
  setSpeakerFilter: (f: SpeakerFilter | null) => void;
  setSkipHidden: (on: boolean) => void;
  setSpeakersPanel: (open: boolean) => void;
  setEmbeddingsIndexed: (v: boolean) => void;
  upsertDoc: (doc: Doc) => void;
  removeDoc: (docId: string) => void;
  setTab: (tab: PanelTab) => void;
  selectTag: (tag: string | null) => void;
  findRelated: (seg: Segment) => Promise<void>;
  closeRelated: () => void;
  setFindOpen: (open: boolean) => void;
  setFontSize: (size: number) => void;
  setHighlightFixes: (on: boolean) => void;
  setPendingDoc: (p: { requestId: string; prompt: string } | null) => void;
  revealSegment: (segmentId: number) => void;

  /** Open the composer for a new note (closes any other editor). */
  startNote: (draft: NoteDraft) => void;
  cancelNote: () => void;
  /** Close the composer and save; reopens it with the text if saving fails. */
  saveDraft: (body: string, color: NoteColor | null) => Promise<void>;
  editNote: (editor: NoteEditor | null) => void;
  /** Close the editor and save; reopens it with the text if saving fails. */
  saveEdit: (id: string, fields: NoteFields) => Promise<void>;
  /** Optimistic add: the note shows at once and is replaced by the saved one. */
  addNote: (fields: NoteFields) => Promise<Note | null>;
  updateNote: (id: string, fields: NoteFields) => Promise<boolean>;
  /** Optimistic delete with an "Undo" toast. */
  deleteNote: (id: string) => Promise<void>;
  revealNote: (noteId: string) => void;
}

let revealNonce = 0;
/** Bumped per `reload`, so a slower, older response can't overwrite a newer one. */
let reloadSeq = 0;
let pendingNoteSeq = 0;
/** Note saves and deletes in flight. */
let noteWrites = 0;
/** Bumped when a note write starts and when it ends. */
let noteWriteSeq = 0;
/** A reload kept the notes shown because a write was in flight: read them again after it. */
let notesStale = false;
/** Run a note write, counted in `noteWrites`. */
async function noteWrite<T>(write: () => Promise<T>): Promise<T> {
  noteWrites++;
  noteWriteSeq++;
  try {
    return await write();
  } finally {
    noteWrites--;
    noteWriteSeq++;
    if (noteWrites === 0 && notesStale) {
      notesStale = false;
      void useRecording.getState().reload();
    }
  }
}

/** The filter without speakers the recording no longer has (merged, detected again); null when none is left. */
function knownSpeakers(filter: SpeakerFilter | null, speakers: { id: number }[] | undefined): SpeakerFilter | null {
  if (!filter) return null;
  const ids = filter.ids.filter((id) => speakers?.some((s) => s.id === id));
  return ids.length ? { ...filter, ids } : null;
}

export const useRecording = create<RecordingState>((set, get) => ({
  id: null,
  detail: null,
  loading: false,
  error: null,
  waveform: null,
  waveformError: null,
  tab: "ask",
  selectedTag: null,
  related: null,
  relatedReturnTab: "ask",
  findOpen: false,
  fontSize: readFont(),
  highlightFixes: readHighlightFixes(),
  speakerFilter: null,
  skipHidden: false,
  speakersPanel: readSpeakersPanel(),
  pendingDoc: null,
  reveal: null,
  noteDraft: null,
  noteEditor: null,
  noteReveal: null,

  open: async (id) => {
    if (get().id === id && get().detail) return;
    set({
      id,
      detail: null,
      loading: true,
      error: null,
      waveform: null,
      waveformError: null,
      selectedTag: null,
      related: null,
      findOpen: false,
      speakerFilter: null,
      skipHidden: false,
      pendingDoc: null,
      reveal: null,
      noteDraft: null,
      noteEditor: null,
      noteReveal: null,
      tab: get().tab === "related" ? "ask" : get().tab,
    });
    await get().reload();
  },

  close: () => set({ id: null, detail: null, waveform: null }),

  release: () => {
    const { pendingDoc, noteDraft, noteEditor } = get();
    if (noteWrites === 0 && !pendingDoc && !noteDraft && !noteEditor) get().close();
  },

  reload: async () => {
    const id = get().id;
    if (!id) return;
    const seq = ++reloadSeq;
    const writesBefore = noteWriteSeq;
    const current = () => get().id === id && seq === reloadSeq;
    try {
      const detail = await api.getRecording(id);
      if (!current()) return;
      let notes = [...(detail.notes ?? [])].sort(compareNotes);
      const { detail: shown, noteEditor } = get();
      // Read before or during a note write here, so its notes may be from before it: keep the
      // ones shown, and read them again once no write is in flight.
      const outdated = !!shown && (noteWrites > 0 || noteWriteSeq !== writesBefore);
      let editor = noteEditor;
      if (outdated) {
        notes = shown.notes;
      } else {
        const edited = noteEditor && shown?.notes.find((n) => n.id === noteEditor.id);
        if (edited && !notes.some((n) => n.id === edited.id)) {
          notes = upsertNote(notes, edited);
          if (!noteEditor.deleted) {
            editor = { ...noteEditor, deleted: true };
            toast.info("The note you're editing was deleted", "Save to keep your text as a new note.");
          }
        }
      }
      set((s) => ({
        detail: { ...detail, notes },
        noteEditor: editor,
        speakerFilter: knownSpeakers(s.speakerFilter, detail.speakers),
        loading: false,
        error: null,
      }));
      // whichever reload fills the recording starts the waveform: a later one replaces the one
      // that opened it
      if (!get().waveform && !get().waveformError) void get().loadWaveform();
      if (outdated) {
        if (noteWrites > 0) notesStale = true;
        else void get().reload();
      }
    } catch (e) {
      if (!current()) return;
      set({ loading: false, error: errorMessage(e) });
    }
  },

  loadWaveform: async () => {
    const id = get().id;
    const rec = get().detail?.recording;
    if (!id || !rec || rec.status === "needsDecode") return;
    try {
      const waveform = await api.getWaveform(id);
      if (get().id === id) set({ waveform, waveformError: null });
    } catch (e) {
      if (get().id === id) set({ waveform: null, waveformError: errorMessage(e) });
    }
  },

  applyRecording: (r) => {
    const { id, detail } = get();
    if (id !== r.id || !detail) return;
    const prev = detail.recording;
    set({ detail: { ...detail, recording: r } });
    const becameReady = prev.status !== "ready" && r.status === "ready";
    const restarted = (r.status === "queued" || r.status === "transcribing") && prev.status !== r.status && prev.status !== "queued";
    const analysisChanged = prev.hasAnalysis !== r.hasAnalysis;
    const segmentsChanged = r.status === "ready" && prev.segmentCount !== r.segmentCount;
    if (restarted) {
      set((s) => (s.detail ? { detail: { ...s.detail, segments: [], analysis: null }, selectedTag: null } : s));
    }
    if (becameReady || analysisChanged || segmentsChanged || (prev.status === "needsDecode" && r.status !== "needsDecode")) {
      void get().reload();
    }
    if (prev.durationSec !== r.durationSec || (prev.status === "needsDecode" && r.status !== "needsDecode")) {
      void get().loadWaveform();
    }
  },

  appendSegments: (recordingId, segs) => {
    const { id, detail } = get();
    if (id !== recordingId || !detail || !segs.length) return;
    set({ detail: { ...detail, segments: mergeSegments(detail.segments, segs) } });
  },

  replaceSegment: (seg) => {
    const { detail } = get();
    if (!detail) return;
    set({ detail: { ...detail, segments: detail.segments.map((s) => (s.id === seg.id ? seg : s)) } });
  },

  updateSegments: (recordingId, segs) => {
    const { id, detail } = get();
    if (id !== recordingId || !detail || !segs.length) return;
    const byId = new Map(segs.map((s) => [s.id, s]));
    if (!detail.segments.some((s) => byId.has(s.id))) return;
    set({ detail: { ...detail, segments: detail.segments.map((s) => byId.get(s.id) ?? s), embeddingsIndexed: false } });
  },

  setAnalysis: (analysis) => {
    const { detail } = get();
    if (detail) set({ detail: { ...detail, analysis } });
  },

  applySpeakers: (recordingId, u) => {
    const { id, detail, speakerFilter } = get();
    if (id !== recordingId || !detail) return;
    set({
      detail: { ...detail, segments: applySpeakerUpdate(detail.segments, u), speakers: u.speakers, speakerTurns: u.speakerTurns },
      speakerFilter: knownSpeakers(speakerFilter, u.speakers),
    });
  },

  setSpeakerFilter: (speakerFilter) => set({ speakerFilter: speakerFilter?.ids.length ? speakerFilter : null }),
  setSkipHidden: (skipHidden) => set({ skipHidden }),
  setSpeakersPanel: (speakersPanel) => {
    try {
      localStorage.setItem(LS_SPEAKERS_PANEL, speakersPanel ? "1" : "0");
    } catch {
      /* ignore */
    }
    set({ speakersPanel });
  },

  setEmbeddingsIndexed: (embeddingsIndexed) => {
    const { detail } = get();
    if (detail) set({ detail: { ...detail, embeddingsIndexed } });
  },

  upsertDoc: (doc) => {
    const { detail } = get();
    if (!detail || doc.recordingId !== detail.recording.id) return;
    const exists = detail.docs.some((d) => d.id === doc.id);
    set({
      detail: { ...detail, docs: exists ? detail.docs.map((d) => (d.id === doc.id ? doc : d)) : [doc, ...detail.docs] },
    });
  },

  removeDoc: (docId) => {
    const { detail } = get();
    if (detail) set({ detail: { ...detail, docs: detail.docs.filter((d) => d.id !== docId) } });
  },

  setTab: (tab) => set({ tab }),
  selectTag: (selectedTag) => set({ selectedTag }),

  closeRelated: () => {
    const { tab, relatedReturnTab } = get();
    set({ related: null, tab: tab === "related" ? relatedReturnTab : tab });
  },

  findRelated: async (seg) => {
    const id = get().id;
    if (!id) return;
    const tab = get().tab;
    useApp.getState().showPanel();
    set({
      related: { segmentId: seg.id, text: seg.text, hits: null, error: null },
      tab: "related",
      relatedReturnTab: tab === "related" ? get().relatedReturnTab : tab,
    });
    try {
      const hits = await api.relatedSegments(id, seg.id, 12);
      if (get().related?.segmentId === seg.id) set({ related: { segmentId: seg.id, text: seg.text, hits, error: null } });
    } catch (e) {
      if (get().related?.segmentId === seg.id)
        set({ related: { segmentId: seg.id, text: seg.text, hits: [], error: errorMessage(e) } });
    }
  },

  setFindOpen: (findOpen) => set({ findOpen }),
  setFontSize: (fontSize) => {
    try {
      localStorage.setItem(LS_FONT, String(fontSize));
    } catch {
      /* ignore */
    }
    set({ fontSize });
  },
  setHighlightFixes: (highlightFixes) => {
    try {
      localStorage.setItem(LS_HIGHLIGHT_FIXES, highlightFixes ? "1" : "0");
    } catch {
      /* ignore */
    }
    set({ highlightFixes });
  },
  setPendingDoc: (pendingDoc) => set({ pendingDoc }),
  revealSegment: (segmentId) => set({ reveal: { segmentId, nonce: ++revealNonce } }),

  // ---- notes

  startNote: (noteDraft) => {
    dropDeletedNote();
    set({ noteDraft, noteEditor: null });
  },
  cancelNote: () => set({ noteDraft: null }),

  saveDraft: async (body, color) => {
    const { noteDraft: draft, id } = get();
    if (!draft || !id) return;
    set({ noteDraft: null });
    const saved = await get().addNote({ start: draft.start, end: draft.end, body, color });
    if (!saved && get().id === id && !get().noteDraft && !get().noteEditor) {
      set({ noteDraft: { ...draft, body, color } });
    }
  },

  editNote: (noteEditor) => {
    dropDeletedNote();
    set({ noteEditor, noteDraft: null });
  },

  saveEdit: async (noteId, fields) => {
    const { noteEditor: editor, id } = get();
    if (!id) return;
    if (editor?.id === noteId && editor.deleted) {
      const { start, end, body, color } = fields;
      // saved like a new note, which also brings the text back, where it was, if that fails
      const anchorSegmentId = editor.where === "transcript" ? cardAnchor(noteId) : null;
      get().startNote({ start, end, anchorSegmentId });
      await get().saveDraft(body, color);
      return;
    }
    if (editor?.id === noteId) set({ noteEditor: null });
    const ok = await noteWrite(() => get().updateNote(noteId, fields));
    const still = get().detail?.notes.some((n) => n.id === noteId);
    if (!ok && editor && still && get().id === id && !get().noteDraft && !get().noteEditor) {
      set({ noteEditor: { ...editor, body: fields.body, color: fields.color } });
    }
  },

  addNote: async (fields) => {
    const recordingId = get().id;
    if (!recordingId || !get().detail) return null;
    const now = new Date().toISOString();
    const pending: Note = { ...fields, id: `${PENDING_NOTE_PREFIX}${++pendingNoteSeq}`, recordingId, createdAt: now, updatedAt: now };
    mutateNotes(recordingId, (list) => upsertNote(list, pending));
    try {
      const saved = await noteWrite(() => api.addNote(recordingId, fields.start, fields.end, fields.body, fields.color));
      mutateNotes(recordingId, (list) => upsertNote(list.filter((n) => n.id !== pending.id), saved));
      return saved;
    } catch (e) {
      mutateNotes(recordingId, (list) => list.filter((n) => n.id !== pending.id));
      toast.error("Couldn't save the note", e);
      return null;
    }
  },

  updateNote: async (noteId, fields) => {
    const recordingId = get().id;
    const prev = get().detail?.notes.find((n) => n.id === noteId);
    if (!recordingId || !prev) return false;
    const exists = (list: Note[]) => list.some((n) => n.id === noteId);
    mutateNotes(recordingId, (list) => upsertNote(list, { ...prev, ...fields, updatedAt: new Date().toISOString() }));
    try {
      const saved = await noteWrite(() => api.updateNote({ id: noteId, ...fields }));
      mutateNotes(recordingId, (list) => (exists(list) ? upsertNote(list, saved) : list));
      return true;
    } catch (e) {
      mutateNotes(recordingId, (list) => (exists(list) ? upsertNote(list, prev) : list));
      toast.error("Couldn't save the note", e);
      return false;
    }
  },

  deleteNote: async (noteId) => {
    const recordingId = get().id;
    const prev = get().detail?.notes.find((n) => n.id === noteId);
    if (!recordingId || !prev) return;
    if (get().noteEditor?.deleted && get().noteEditor?.id === noteId) {
      get().editNote(null);
      return;
    }
    mutateNotes(recordingId, (list) => list.filter((n) => n.id !== noteId));
    if (get().noteEditor?.id === noteId) set({ noteEditor: null });
    try {
      await noteWrite(() => api.deleteNote(noteId));
    } catch (e) {
      mutateNotes(recordingId, (list) => upsertNote(list, prev));
      toast.error("Couldn't delete the note", e);
      return;
    }
    toast.success("Note deleted", notePreview(prev.body, 80), {
      label: "Undo",
      onClick: () => void restoreNote(prev),
    });
  },

  revealNote: (noteId) => set({ noteReveal: { noteId, nonce: ++revealNonce } }),
}));

/** Apply `fn` to the open recording's notes, if `recordingId` is still the one open. */
function mutateNotes(recordingId: string, fn: (notes: Note[]) => Note[]): void {
  const { id, detail } = useRecording.getState();
  if (id !== recordingId || !detail) return;
  useRecording.setState({ detail: { ...detail, notes: fn(detail.notes) } });
}

/** The transcript segment a note's card is shown at. */
function cardAnchor(noteId: string): number | null {
  const detail = useRecording.getState().detail;
  const note = detail?.notes.find((n) => n.id === noteId);
  if (!detail || !note) return null;
  const { after, firstSegment } = layoutNotes(detail.segments, [note]);
  return [...after.keys()][0] ?? firstSegment.get(noteId) ?? null;
}

/** Take the note kept only for its open editor (deleted elsewhere) out of the list. */
function dropDeletedNote(): void {
  const { id, noteEditor } = useRecording.getState();
  if (id && noteEditor?.deleted) mutateNotes(id, (list) => list.filter((n) => n.id !== noteEditor.id));
}

/** Undo a delete: add the note again (it gets a new id). */
async function restoreNote(note: Note): Promise<void> {
  const fields: NoteFields = { start: note.start, end: note.end, body: note.body, color: note.color };
  const { id, detail } = useRecording.getState();
  if (id === note.recordingId && detail) {
    await useRecording.getState().addNote(fields);
    return;
  }
  const saved = await attempt("Couldn't restore the note", () =>
    api.addNote(note.recordingId, fields.start, fields.end, fields.body, fields.color),
  );
  // its details were still loading, and may have been read before the note was back
  if (saved && useRecording.getState().id === note.recordingId) await useRecording.getState().reload();
}
