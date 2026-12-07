import { create } from "zustand";

export type Route =
  | { name: "library" }
  | { name: "recording"; id: string }
  | { name: "topics"; tag?: string }
  | { name: "notes" }
  /** `focus`: a task to show (picked in Search). */
  | { name: "tasks"; focus?: string }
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
  panel: "wwta.recordingPanelHidden",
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
  /** Where Settings sends the user back to once they finish what they came for (e.g. adding a key). */
  returnFromSettings: Route | null;
  /** The user's choice for wide windows (persisted). */
  sidebarCollapsed: boolean;
  /** Window narrower than the breakpoint: the sidebar is collapsed unless opened. */
  narrow: boolean;
  narrowSidebarOpen: boolean;
  /** The recording's side panel (Ask AI, Notes, …) is hidden (persisted). */
  panelHidden: boolean;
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
  setNarrow: (narrow: boolean) => void;
  togglePanel: () => void;
  /** Show the side panel for something the user asked to see in it. Not remembered. */
  showPanel: () => void;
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
  returnFromSettings: null,
  sidebarCollapsed: readBool(LS.sidebar),
  narrow: false,
  narrowSidebarOpen: false,
  panelHidden: readBool(LS.panel),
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

  // going somewhere closes the sidebar opened over a narrow window
  navigate: (route) => set({ route, returnFromSettings: null, narrowSidebarOpen: false }),
  openRecording: (id, seek) =>
    set({
      route: { name: "recording", id },
      returnFromSettings: null,
      narrowSidebarOpen: false,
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
      if (s.narrow) return { narrowSidebarOpen: !s.narrowSidebarOpen };
      writeBool(LS.sidebar, !s.sidebarCollapsed);
      return { sidebarCollapsed: !s.sidebarCollapsed };
    }),
  setNarrow: (narrow) => set((s) => (s.narrow === narrow ? s : { narrow, narrowSidebarOpen: false })),
  showPanel: () => set({ panelHidden: false }),
  togglePanel: () =>
    set((s) => {
      writeBool(LS.panel, !s.panelHidden);
      return { panelHidden: !s.panelHidden };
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

/** Whether the sidebar is shown collapsed right now. */
export const selectSidebarCollapsed = (s: Pick<AppState, "narrow" | "narrowSidebarOpen" | "sidebarCollapsed">): boolean =>
  s.narrow ? !s.narrowSidebarOpen : s.sidebarCollapsed;

/** Open Settings at one element (a section or a field, by id), focusing it when asked. */
export function goToSettings(targetId: string, focus = false, comeBack = false): void {
  const from = useApp.getState().route;
  useApp.getState().navigate({ name: "settings" });
  if (comeBack && from.name !== "settings") useApp.setState({ returnFromSettings: from });
  // Settings may still be loading; try for a moment.
  let tries = 0;
  const go = () => {
    const el = document.getElementById(targetId);
    if (el) {
      el.scrollIntoView({ block: focus ? "center" : "start" });
      if (focus) el.focus();
    } else if (tries++ < 20) setTimeout(go, 50);
  };
  requestAnimationFrame(go);
}
