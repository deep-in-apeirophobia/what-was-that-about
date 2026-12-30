import { create } from "zustand";
import { api } from "../lib/api";
import type { ModelInfo, ModelProgress, ModelReplaced } from "../lib/types";
import { formatBytes } from "../lib/format";
import { useHardware } from "./hardware";
import { useSettings } from "./settings";
import { attempt, toast } from "./toasts";

interface ModelsState {
  /** Speech recognition models. */
  models: ModelInfo[];
  /** Voice models for speaker detection. */
  speakerModels: ModelInfo[];
  loaded: boolean;
  progress: Record<string, ModelProgress>;
  refresh: () => Promise<void>;
  applyProgress: (p: ModelProgress) => void;
  applyReplaced: (r: ModelReplaced) => void;
  install: (id: string) => Promise<void>;
  cancel: (id: string) => Promise<void>;
  remove: (id: string) => Promise<void>;
  importFiles: (id: string, paths: string[]) => Promise<void>;
}

const nameOf = (s: ModelsState, id: string) => [...s.models, ...s.speakerModels].find((m) => m.id === id)?.name ?? id;
const isSpeakerModel = (s: ModelsState, id: string) => s.speakerModels.some((m) => m.id === id);

export const useModels = create<ModelsState>((set, get) => ({
  models: [],
  speakerModels: [],
  loaded: false,
  progress: {},

  refresh: async () => {
    const all = await attempt("Couldn't load speech models", () => api.listModels());
    if (!all) return set({ loaded: true });
    set({ models: all.filter((m) => m.engine !== "speakers"), speakerModels: all.filter((m) => m.engine === "speakers"), loaded: true });
  },

  applyProgress: (p) => {
    const finished = p.stage === "done" || p.stage === "error" || p.stage === "cancelled";
    set((s) => {
      const progress = { ...s.progress };
      if (finished) delete progress[p.modelId];
      else progress[p.modelId] = p;
      const status: ModelInfo["status"] | null =
        p.stage === "downloading" ? "downloading" : p.stage === "converting" ? "converting" : null;
      const mark = (list: ModelInfo[]) =>
        status ? list.map((m) => (m.id === p.modelId && m.status !== status ? { ...m, status } : m)) : list;
      return { progress, models: mark(s.models), speakerModels: mark(s.speakerModels) };
    });
    if (!finished) return;
    const name = nameOf(get(), p.modelId);
    if (p.stage === "done")
      toast.success(
        `${name} is ready`,
        isSpeakerModel(get(), p.modelId)
          ? "Transcripts can show who speaks now: use “Detect speakers” on a transcript."
          : "You can transcribe recordings with it now.",
      );
    if (p.stage === "error") toast.error(`Couldn't install ${name}`, p.message ?? "Unknown error");
    void get().refresh();
    // estimates use the installed file's size (an F16 conversion needs more GPU memory)
    if (p.stage === "done") {
      void useHardware.getState().load();
      // a model that replaces the default one becomes the default
      void useSettings.getState().syncDefaultModel();
    }
  },

  applyReplaced: (r) => {
    toast.info(`${r.oldName} was removed`, `${r.newName} replaces it. This freed ${formatBytes(r.freedBytes)}.`);
    void get().refresh();
    void useSettings.getState().syncDefaultModel();
  },

  install: async (id) => {
    const mark = (list: ModelInfo[]) => list.map((m) => (m.id === id ? { ...m, status: "downloading" as const, error: null } : m));
    set((s) => ({ models: mark(s.models), speakerModels: mark(s.speakerModels) }));
    const ok = await attempt(`Couldn't start installing ${nameOf(get(), id)}`, async () => {
      await api.installModel(id);
      return true;
    });
    if (!ok) void get().refresh();
  },

  cancel: async (id) => {
    await attempt("Couldn't cancel the install", () => api.cancelModelInstall(id));
  },

  remove: async (id) => {
    const ok = await attempt("Couldn't delete the model", async () => {
      await api.deleteModel(id);
      return true;
    });
    if (ok) toast.success(`${nameOf(get(), id)} removed`);
    await get().refresh();
    if (ok) void useHardware.getState().load();
  },

  importFiles: async (id, paths) => {
    if (!paths.length) return;
    const ok = await attempt("Couldn't import the model files", async () => {
      await api.importModelFiles(id, paths);
      return true;
    });
    if (ok) toast.info("Importing model files…", "Progress is shown on the model card.");
    await get().refresh();
  },
}));

export const hasReadyModel = (models: ModelInfo[]) => models.some((m) => m.status === "ready");
