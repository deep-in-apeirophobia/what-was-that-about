import { create } from "zustand";
import { api } from "../lib/api";
import type { HardwareReport } from "../lib/types";
import { attempt } from "./toasts";

interface HardwareState {
  report: HardwareReport | null;
  loading: boolean;
  /** The last load failed (the UI then ranks by accuracy alone). */
  failed: boolean;
  /**
   * Load the hardware summary and speed estimates (the first call benchmarks the CPU briefly).
   * A call while a load is running loads once more afterwards, since the settings or installed
   * models it reflects may have changed meanwhile.
   */
  load: () => Promise<void>;
}

let again = false;

export const useHardware = create<HardwareState>((set, get) => ({
  report: null,
  loading: false,
  failed: false,
  load: async () => {
    if (get().loading) {
      again = true;
      return;
    }
    set({ loading: true });
    do {
      again = false;
      const report = await attempt("Couldn't analyze this computer", () => api.getHardwareReport());
      set({ report: report ?? get().report, failed: !report });
    } while (again);
    set({ loading: false });
  },
}));
