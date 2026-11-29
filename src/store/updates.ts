import { create } from "zustand";
import { api } from "../lib/api";
import type { UpdateStatus } from "../lib/types";
import { attempt } from "./toasts";

interface UpdatesState {
  status: UpdateStatus | null;
  load: () => Promise<void>;
  apply: (s: UpdateStatus) => void;
  /** Check now (downloads whatever the newest build needs). */
  check: () => Promise<void>;
  /** Install the downloaded update: reload the window or restart the app. */
  install: () => Promise<void>;
}

export const useUpdates = create<UpdatesState>((set) => ({
  status: null,

  load: async () => {
    const status = await api.getUpdateStatus().catch(() => null);
    if (status) set({ status });
  },

  apply: (status) => set({ status }),

  check: async () => {
    const status = await attempt("Couldn't check for updates", () => api.checkForUpdates());
    if (status) set({ status });
  },

  install: async () => {
    const reload = await attempt("Couldn't install the update", () => api.applyUpdate());
    if (reload) window.location.reload();
  },
}));

/** "1.2 MB" */
export function formatBytes(n: number): string {
  if (n < 1000) return `${n} B`;
  if (n < 1e6) return `${Math.round(n / 1e3)} KB`;
  return `${(n / 1e6).toFixed(n < 1e7 ? 1 : 0)} MB`;
}
