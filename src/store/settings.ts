import { create } from "zustand";
import { api } from "../lib/api";
import type { Settings, SystemInfo } from "../lib/types";
import { useHardware } from "./hardware";
import { attempt } from "./toasts";

interface SettingsState {
  settings: Settings | null;
  system: SystemInfo | null;
  load: () => Promise<void>;
  loadSystem: () => Promise<void>;
  /** Take over a default model the backend changed, keeping other edits that aren't saved yet. */
  syncDefaultModel: () => Promise<void>;
  /**
   * Apply a change optimistically and persist the whole settings object. Saves are
   * serialized so quick successive changes can't overwrite each other. On failure the
   * changed keys are reverted and a toast explains why. Resolves to success.
   */
  patch: (partial: Partial<Settings>) => Promise<boolean>;
}

let queue: Promise<unknown> = Promise.resolve();

export const useSettings = create<SettingsState>((set, get) => ({
  settings: null,
  system: null,

  load: async () => {
    const settings = await attempt("Couldn't load settings", () => api.getSettings());
    if (settings) set({ settings });
  },

  loadSystem: async () => {
    const system = await attempt("Couldn't read system information", () => api.getSystemInfo());
    if (system) set({ system });
  },

  syncDefaultModel: () => {
    const before = get().settings?.defaultModelId;
    const run = async () => {
      const saved = await attempt("Couldn't load settings", () => api.getSettings());
      const now = get().settings;
      // the user picked another model meanwhile: that choice is about to be saved
      if (!saved || !now || now.defaultModelId !== before || saved.defaultModelId === before) return;
      set({ settings: { ...now, defaultModelId: saved.defaultModelId } });
    };
    const p = queue.then(run, run);
    queue = p;
    return p;
  },

  patch: (partial) => {
    const before = get().settings;
    if (!before) return Promise.resolve(false);
    set({ settings: { ...before, ...partial } });
    const run = async () => {
      const toSave = get().settings!;
      const saved = await attempt("Couldn't save settings", () => api.saveSettings(toSave));
      if (saved) {
        // Only adopt the server copy if nothing changed locally in the meantime.
        if (get().settings === toSave) set({ settings: saved });
        // Estimates depend on whether the GPU may be used, the CPU threads and word alignment.
        if ("useGpu" in partial || "threads" in partial || "preciseWordTimings" in partial) void useHardware.getState().load();
        return true;
      }
      const revert: Partial<Settings> = {};
      for (const k of Object.keys(partial) as (keyof Settings)[]) {
        (revert as Record<string, unknown>)[k] = before[k];
      }
      set({ settings: { ...get().settings!, ...revert } });
      return false;
    };
    const p = queue.then(run, run);
    queue = p;
    return p;
  },
}));

/** Chat-model AI features can run: an OpenRouter key, or a chosen local agent. */
export const hasApiKey = (s: Settings | null) =>
  !!s && (s.aiProvider === "agent" ? !!s.agent.preset : !!s.openrouterApiKey.trim());
export const aiReady = hasApiKey;
/** Semantic search: embeddings come from OpenRouter whichever provider runs the chat features. */
export const hasOpenRouterKey = (s: Settings | null) => !!s?.openrouterApiKey.trim();
