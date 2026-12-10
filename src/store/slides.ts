import { create } from "zustand";
import { api } from "../lib/api";
import type { Crop, Slide, SlideProgress, SlideToolStatus, SlidesInfo } from "../lib/types";
import { attempt, toast } from "./toasts";

// Slides found in a recording's video. One recording is shown at a time, but a scan keeps
// running (and reporting) when the user switches away, so progress is kept per recording.

interface SlidesState {
  tool: SlideToolStatus | null;
  toolLoading: boolean;
  /** Loaded slides, per recording id. */
  info: Record<string, SlidesInfo | undefined>;
  progress: Record<string, SlideProgress | undefined>;
  /** Recording whose slide export dialog is open. */
  exportFor: string | null;
  openExport: (id: string) => void;
  closeExport: () => void;
  loadTool: () => Promise<void>;
  setFfmpegPath: (path: string | null) => Promise<boolean>;
  load: (id: string) => Promise<void>;
  scan: (id: string, crop: Crop | null) => Promise<void>;
  cancel: (id: string) => Promise<void>;
  addAt: (id: string, time: number) => Promise<Slide | undefined>;
  setHidden: (slide: Slide, hidden: boolean) => Promise<void>;
  remove: (slide: Slide) => Promise<void>;
  applyProgress: (p: SlideProgress) => void;
}

function sortSlides(slides: Slide[]): Slide[] {
  return [...slides].sort((a, b) => a.idx - b.idx);
}

// Loads of a recording run concurrently and can finish out of order. Each gets a number when it
// starts; a result is applied only if it's newer than what the store shows already (a newer load
// that failed doesn't hide an older one that worked). A change applied from its own result makes
// the loads already running stale: they may have read the data from before it.
/** Per recording: the number of the latest load started. */
const loadsStarted: Record<string, number> = {};
/** Per recording: the number of the load (or the change) the store shows. */
const loadsApplied: Record<string, number> = {};

export const useSlides = create<SlidesState>((set, get) => ({
  tool: null,
  toolLoading: false,
  info: {},
  progress: {},
  exportFor: null,
  openExport: (id) => set({ exportFor: id }),
  closeExport: () => set({ exportFor: null }),

  loadTool: async () => {
    set({ toolLoading: true });
    const tool = await attempt("Couldn't check for ffmpeg", () => api.slidesToolStatus());
    set({ tool: tool ?? get().tool, toolLoading: false });
  },

  setFfmpegPath: async (path) => {
    const tool = await attempt("Couldn't use that ffmpeg", () => api.setFfmpegPath(path));
    if (!tool) return false;
    set({ tool });
    return true;
  },

  load: async (id) => {
    const seq = (loadsStarted[id] ?? 0) + 1;
    loadsStarted[id] = seq;
    const info = await attempt("Couldn't load the slides", () => api.getSlides(id));
    if (!info || seq <= (loadsApplied[id] ?? 0)) return;
    loadsApplied[id] = seq;
    set((s) => ({
      info: { ...s.info, [id]: { ...info, slides: sortSlides(info.slides) } },
      // a scan that ended while the event was missed
      progress: !info.running && s.progress[id]?.stage === "running" ? { ...s.progress, [id]: undefined } : s.progress,
    }));
  },

  scan: async (id, crop) => {
    set((s) => ({
      progress: { ...s.progress, [id]: { recordingId: id, stage: "running", fraction: 0, message: null, slideCount: null } },
    }));
    const ok = await attempt("Couldn't start looking for slides", async () => {
      await api.scanSlides(id, crop);
      return true;
    });
    if (!ok) set((s) => ({ progress: { ...s.progress, [id]: undefined } }));
  },

  cancel: async (id) => {
    await attempt("Couldn't cancel", () => api.cancelSlideScan(id));
  },

  addAt: async (id, time) => {
    const slide = await attempt("Couldn't capture this frame", () => api.addSlideAt(id, time));
    if (slide) await get().load(id);
    return slide;
  },

  setHidden: async (slide, hidden) => {
    const updated = await attempt("Couldn't update the slide", () => api.setSlideHidden(slide.id, hidden));
    if (!updated) return;
    const id = slide.recordingId;
    // Loads already running may have read the slide before the change: drop them, and load
    // again if there were any (they may also carry other changes, a delete or an added frame).
    const running = (loadsStarted[id] ?? 0) > (loadsApplied[id] ?? 0);
    loadsApplied[id] = loadsStarted[id] ?? 0;
    set((s) => {
      const info = s.info[slide.recordingId];
      if (!info) return s;
      return {
        info: {
          ...s.info,
          [slide.recordingId]: { ...info, slides: info.slides.map((x) => (x.id === slide.id ? updated : x)) },
        },
      };
    });
    if (running) void get().load(id);
  },

  remove: async (slide) => {
    const ok = await attempt("Couldn't delete the slide", async () => {
      await api.deleteSlide(slide.id);
      return true;
    });
    if (ok) await get().load(slide.recordingId);
  },

  applyProgress: (p) => {
    set((s) => ({ progress: { ...s.progress, [p.recordingId]: p } }));
    if (p.stage === "running") return;
    // done, cancelled or failed: the loaded info still says it's running until reloaded
    void get().load(p.recordingId);
    if (p.stage === "done") {
      const n = p.slideCount ?? 0;
      if (n === 0) toast.info("No slides found", "Nothing stayed on screen long enough to count as a slide.");
    } else if (p.stage === "error") {
      toast.error("Couldn't find slides", p.message ?? undefined);
    }
  },
}));

/** Slide on screen at `time` (the latest appearance that has started). */
export function slideAt(slides: Slide[], time: number): Slide | null {
  let best: Slide | null = null;
  let bestStart = -Infinity;
  for (const s of slides) {
    if (s.hidden) continue;
    for (const a of s.appearances) {
      if (a.start <= time + 0.05 && time < a.end && a.start > bestStart) {
        best = s;
        bestStart = a.start;
      }
    }
  }
  return best;
}
