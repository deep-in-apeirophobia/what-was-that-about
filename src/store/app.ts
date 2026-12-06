import { create } from "zustand";

export type Route =
  | { name: "library" }
  | { name: "recording"; id: string }
  | { name: "topics"; tag?: string }
  | { name: "notes" }
  | { name: "tasks" }
  | { name: "ask" }
  | { name: "models" }
  | { name: "settings" };

export interface SeekRequest {
  recordingId: string;
  segmentId?: number;
  time?: number;
  /** Scroll the transcript to this note (and flash it). */
  noteId?: string;
  play?: boolean;
  nonce: number;
}

const LS = {
  sidebar: "wwta.sidebarCollapsed",
  onboarding: "wwta.onboardingDismissed",
  statsNotice: "wwta.statsNoticeSeen",
};

function readBool(key: string): boolean {
  try {
    return localStorage.getItem(key) === "1";
  } catch {
    return false;
  }
}
function writeBool(key: string, v: boolean): void {
  try {
    localStorage.setItem(key, v ? "1" : "0");
  } catch {
    /* storage unavailable */
  }
}

interface AppState {
  route: Route;
  sidebarCollapsed: boolean;
  searchOpen: boolean;
  shortcutsOpen: boolean;
  linkDialogOpen: boolean;
  onboardingDismissed: boolean;
  /** The user has been shown the usage-statistics notice (first-run screen or a one-time toast). */
  statsNoticeSeen: boolean;
  /** …and that was in an earlier session, so they had time to turn statistics off. */
  statsNoticeSeenBefore: boolean;
  markStatsNoticeSeen: () => void;
  /** The user set the statistics switch in Settings this session (an explicit choice). */
  statsChoiceMade: boolean;
  markStatsChoice: () => void;
  /** Seek to apply once the target recording's view is ready. */
  pendingSeek: SeekRequest | null;
  dragging: boolean;
  /** Files dragged over an Ask chat get attached instead of imported. */
  dragOverChat: boolean;
  /** Resolved theme (settings.theme with "system" applied). */
  dark: boolean;

  navigate: (route: Route) => void;
  openRecording: (id: string, seek?: Omit<SeekRequest, "recordingId" | "nonce">) => void;
  takeSeek: (recordingId: string) => SeekRequest | null;
  toggleSidebar: () => void;
  setSearchOpen: (open: boolean) => void;
  setLinkDialogOpen: (open: boolean) => void;
  setShortcutsOpen: (open: boolean) => void;
  dismissOnboarding: () => void;
  reopenOnboarding: () => void;
  setDragging: (v: boolean) => void;
  setDragOverChat: (v: boolean) => void;
  setDark: (v: boolean) => void;
}

let nonce = 0;

export const useApp = create<AppState>((set, get) => ({
  route: { name: "library" },
  sidebarCollapsed: readBool(LS.sidebar),
  searchOpen: false,
  linkDialogOpen: false,
  shortcutsOpen: false,
  onboardingDismissed: readBool(LS.onboarding),
  statsNoticeSeen: readBool(LS.statsNotice),
  statsNoticeSeenBefore: readBool(LS.statsNotice),
  markStatsNoticeSeen: () => {
    if (useApp.getState().statsNoticeSeen) return;
    writeBool(LS.statsNotice, true);
    set({ statsNoticeSeen: true });
  },
  statsChoiceMade: false,
  markStatsChoice: () => {
    useApp.getState().markStatsNoticeSeen();
    set({ statsChoiceMade: true });
  },
  pendingSeek: null,
  dragging: false,
  dragOverChat: false,
  dark: false,

  navigate: (route) => set({ route }),
  openRecording: (id, seek) =>
    set({
      route: { name: "recording", id },
      pendingSeek: seek ? { ...seek, recordingId: id, nonce: ++nonce } : get().pendingSeek,
    }),
  takeSeek: (recordingId) => {
    const s = get().pendingSeek;
    if (!s || s.recordingId !== recordingId) return null;
    set({ pendingSeek: null });
    return s;
  },
  toggleSidebar: () =>
    set((s) => {
      writeBool(LS.sidebar, !s.sidebarCollapsed);
      return { sidebarCollapsed: !s.sidebarCollapsed };
    }),
  setSearchOpen: (searchOpen) => set({ searchOpen }),
  setLinkDialogOpen: (linkDialogOpen) => set({ linkDialogOpen }),
  setShortcutsOpen: (shortcutsOpen) => set({ shortcutsOpen }),
  dismissOnboarding: () => {
    writeBool(LS.onboarding, true);
    set({ onboardingDismissed: true });
  },
  reopenOnboarding: () => {
    writeBool(LS.onboarding, false);
    set({ onboardingDismissed: false });
  },
  setDragging: (dragging) => set(dragging ? { dragging } : { dragging, dragOverChat: false }),
  setDragOverChat: (dragOverChat) => {
    if (useApp.getState().dragOverChat !== dragOverChat) set({ dragOverChat });
  },
  setDark: (dark) => set({ dark }),
}));
