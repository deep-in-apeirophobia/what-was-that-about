import { create } from "zustand";
import { api } from "../lib/api";
import type { HardwareReport } from "../lib/types";
import { attempt } from "./toasts";

interface HardwareState {
  report: HardwareReport | null;
  loading: boolean;
  /** Load the hardware summary and speed estimates (the first call benchmarks the CPU briefly). */
  load: () => Promise<void>;
}

export const useHardware = create<HardwareState>((set, get) => ({
  report: null,
  loading: false,
  load: async () => {
    if (get().loading) return;
    set({ loading: true });
    const report = await attempt("Couldn't analyze this computer", () => api.getHardwareReport());
    set({ report: report ?? get().report, loading: false });
  },
}));
