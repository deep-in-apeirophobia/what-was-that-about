import { create } from "zustand";
import { api } from "../lib/api";
import type { MoodleCourseRecordings, MoodleImportResult, MoodleSite } from "../lib/types";
import { useLibrary } from "./library";

/** Where the Moodle dialog is. */
export type MoodleStep =
  | { name: "sites" }
  /** `address` and `username` prefill "sign in again". */
  | { name: "add"; address?: string; username?: string }
  | { name: "courses"; siteId: string }
  | { name: "recordings"; siteId: string; courseId: number; courseName: string };

interface MoodleState {
  open: boolean;
  step: MoodleStep;
  sites: MoodleSite[];
  sitesLoaded: boolean;

  openDialog: () => Promise<void>;
  close: () => void;
  go: (step: MoodleStep) => void;
  loadSites: () => Promise<MoodleSite[]>;
  /** A site was added or signed in again. */
  siteAdded: (site: MoodleSite) => void;
  removeSite: (siteId: string) => Promise<void>;
  /** Import items; inserts the new recordings into the library and returns the results. */
  importItems: (siteId: string, courseId: number, itemIds: string[]) => Promise<MoodleImportResult[]>;
}

export const useMoodle = create<MoodleState>((set, get) => ({
  open: false,
  step: { name: "sites" },
  sites: [],
  sitesLoaded: false,

  openDialog: async () => {
    set({ open: true });
    const sites = await get().loadSites().catch(() => [] as MoodleSite[]);
    // one site: straight to its courses; none: add one
    set({
      step: sites.length === 0 ? { name: "add" } : sites.length === 1 && !sites[0].needsSignIn ? { name: "courses", siteId: sites[0].id } : { name: "sites" },
    });
  },
  close: () => set({ open: false }),
  go: (step) => set({ step }),

  loadSites: async () => {
    const sites = await api.moodleListSites();
    set({ sites, sitesLoaded: true });
    return sites;
  },
  siteAdded: (site) =>
    set((s) => ({
      sites: s.sites.some((x) => x.id === site.id) ? s.sites.map((x) => (x.id === site.id ? site : x)) : [...s.sites, site],
    })),
  removeSite: async (siteId) => {
    await api.moodleRemoveSite(siteId);
    set((s) => ({ sites: s.sites.filter((x) => x.id !== siteId) }));
  },
  importItems: async (siteId, courseId, itemIds) => {
    const results = await api.moodleImport(siteId, courseId, itemIds);
    for (const r of results) if (r.recording) useLibrary.getState().insertIfMissing(r.recording);
    return results;
  },
}));

/** Items that can be picked: importable and not already in the library (a failed import can
 *  be tried again). `failed` holds recording ids whose import ended in an error. */
export function selectableIds(list: MoodleCourseRecordings, failed: (recordingId: string) => boolean): string[] {
  return list.sections
    .flatMap((s) => s.items)
    .filter((i) => i.importable && (!i.recordingId || failed(i.recordingId)))
    .map((i) => i.id);
}
