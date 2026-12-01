import { create } from "zustand";
import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import type { LlmEffort, LlmModelInfo } from "../lib/types";

interface LlmModelsState {
  /** OpenRouter's model list; null until loaded (or while reloading after an error). */
  models: LlmModelInfo[] | null;
  error: string | null;
  /** Fetch the list once per session; `retry` fetches again after an error. */
  load: (retry?: boolean) => void;
}

let inFlight = false;

export const useLlmModels = create<LlmModelsState>((set, get) => ({
  models: null,
  error: null,
  load: (retry = false) => {
    if (inFlight || (get().models && !(retry && get().error))) return;
    inFlight = true;
    set({ models: null, error: null });
    api
      .listLlmModels()
      .then((models) => set({ models }))
      .catch((e) => set({ models: [], error: errorMessage(e) }))
      .finally(() => (inFlight = false));
  },
}));

export const EFFORTS: { value: LlmEffort; label: string }[] = [
  { value: "default", label: "Default" },
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
];

/** Models whose name or id contains the query (all of them for an empty query), at most `limit`. */
export function filterLlmModels(models: LlmModelInfo[], query: string, limit = 200): LlmModelInfo[] {
  const q = query.trim().toLowerCase();
  return (q ? models.filter((m) => m.id.toLowerCase().includes(q) || m.name.toLowerCase().includes(q)) : models).slice(0, limit);
}

/** A model's display name, or the id's last part when it isn't in the list. */
export function llmModelName(models: LlmModelInfo[] | null, id: string): string {
  return models?.find((m) => m.id === id)?.name ?? id.split("/").pop() ?? id;
}
