import { create } from "zustand";
import { api } from "../lib/api";
import type { McpStatus } from "../lib/types";

interface McpStoreState {
  /** null until the first `mcp_status` answers. */
  status: McpStatus | null;
  load: () => Promise<void>;
  /** From `mcp://status`. */
  apply: (s: McpStatus) => void;
}

export const useMcp = create<McpStoreState>((set) => ({
  status: null,
  load: async () => {
    const status = await api.mcpStatus().catch(() => null);
    if (status) set({ status });
  },
  apply: (status) => set({ status }),
}));
