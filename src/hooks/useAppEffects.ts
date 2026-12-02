import { useEffect, useState } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import {
  api,
  onFixProgress,
  onLlmStream,
  onModelProgress,
  onRecordingDeleted,
  onRecordingUpdated,
  onSpeakerProgress,
  onTranscriptionProgress,
  onUpdateStatus,
} from "../lib/api";
import { listenFileDrop, isTypingTarget } from "../lib/platform";
import { useApp } from "../store/app";
import { useChats } from "../store/chat";
import { useHardware } from "../store/hardware";
import { useLibrary } from "../store/library";
import { useModels } from "../store/models";
import { useRecording } from "../store/recording";
import { invalidateSegmentTimes } from "../store/segmentTimes";
import { useSettings } from "../store/settings";
import { useStreams } from "../store/streams";
import { toast } from "../store/toasts";
import { useUpdates } from "../store/updates";
import { isOverlayOpen } from "../components/ui/Dialog";
import { chatScopeAt } from "../components/Chat";

/** Collect async unlisten functions and dispose them safely on unmount. */
function useSubscriptions(setup: () => Promise<UnlistenFn>[]): void {
  useEffect(() => {
    let disposed = false;
    const unsubs: UnlistenFn[] = [];
    for (const p of setup()) {
      p.then((u) => (disposed ? u() : unsubs.push(u))).catch((e) => {
        console.error("event subscription failed", e);
      });
    }
    return () => {
      disposed = true;
      unsubs.forEach((u) => u());
    };
  }, []);
}

/** Wire backend events into the stores. Mounted once by <App>. */
export function useBackendEvents(): void {
  useSubscriptions(() => [
    onRecordingUpdated((r) => {
      const prev = useLibrary.getState().recordings.find((x) => x.id === r.id);
      useLibrary.getState().upsert(r);
      useRecording.getState().applyRecording(r);
      if (prev && (prev.segmentCount !== r.segmentCount || prev.status !== r.status)) invalidateSegmentTimes(r.id);
      const route = useApp.getState().route;
      const viewing = route.name === "recording" && route.id === r.id;
      if (prev && prev.status !== "ready" && r.status === "ready" && (prev.status === "transcribing" || prev.status === "queued") && !viewing) {
        toast.success("Transcript ready", r.title, {
          label: "Open",
          onClick: () => useApp.getState().openRecording(r.id),
        });
      }
    }),
    onRecordingDeleted((id) => {
      useLibrary.getState().remove(id);
      const route = useApp.getState().route;
      if (route.name === "recording" && route.id === id) {
        useApp.getState().navigate({ name: "library" });
        useRecording.getState().close();
      }
    }),
    onTranscriptionProgress((p) => {
      useLibrary.getState().applyProgress(p);
      if (p.newSegments?.length) useRecording.getState().appendSegments(p.recordingId, p.newSegments);
      // a finished transcription measured how fast the model runs here
      if (p.stage === "done" && useHardware.getState().report) void useHardware.getState().load();
    }),
    onFixProgress((p) => {
      useLibrary.getState().applyFixProgress(p);
      useRecording.getState().updateSegments(p.recordingId, p.changed);
    }),
    onSpeakerProgress((p) => {
      useLibrary.getState().applySpeakerProgress(p);
      if (p.stage === "done" && useRecording.getState().id === p.recordingId) void useRecording.getState().reload();
    }),
    onModelProgress((p) => useModels.getState().applyProgress(p)),
    onLlmStream((e) => useStreams.getState().apply(e)),
    onUpdateStatus((s) => useUpdates.getState().apply(s)),
  ]);
}

/** Initial data load. */
export function useInitialLoad(): void {
  useEffect(() => {
    void useSettings.getState().load();
    void useSettings.getState().loadSystem();
    void useModels.getState().refresh();
    void useHardware.getState().load();
    void useLibrary.getState().refresh();
    void useUpdates.getState().load();
    // The UI is up, so a just-installed update works (it is rolled back otherwise).
    void api.markUpdateHealthy();
  }, []);
}

/**
 * Share the hardware profile with usage statistics, with consent: statistics are on, and the
 * user either set the switch in Settings themselves or was shown the notice in an earlier
 * session (first-run screen, or a one-time toast for people who set the app up before hardware
 * was part of the statistics), so they had a chance to turn it off. Skipping setup doesn't
 * count. The backend sends it once per app version and computer.
 */
export function useHardwareProfile(): void {
  // past the first-run screen: dismissed, or skipped because a model was already installed when
  // the app started (one installed during setup leaves the screen open until it's closed)
  const onboardingDismissed = useApp((s) => s.onboardingDismissed);
  const loaded = useModels((s) => s.loaded);
  const hasModel = useModels((s) => s.models.some((m) => m.status === "ready"));
  const [modelAtLaunch, setModelAtLaunch] = useState<boolean | null>(null);
  useEffect(() => {
    if (loaded && modelAtLaunch === null) setModelAtLaunch(hasModel);
  }, [loaded, hasModel, modelAtLaunch]);
  const dismissed = onboardingDismissed || modelAtLaunch === true;
  const seen = useApp((s) => s.statsNoticeSeen);
  const seenBefore = useApp((s) => s.statsNoticeSeenBefore);
  const choice = useApp((s) => s.statsChoiceMade);
  const analytics = useSettings((s) => s.settings?.analyticsEnabled);
  useEffect(() => {
    if (!analytics) return;
    if (seenBefore || choice) {
      void api.sendHardwareProfile().catch((e) => console.warn("hardware profile", e));
    } else if (dismissed && !seen) {
      toast.info(
        "Usage statistics now include this computer's hardware",
        "CPU, memory and GPU, and how fast each speech model runs here, so we know which models people can use. Nothing about your recordings. You can turn statistics off in Settings → Privacy.",
        { label: "Settings", onClick: () => useApp.getState().navigate({ name: "settings" }) },
        // a privacy notice is read, not glimpsed: it stays until dismissed
        { sticky: true },
      );
      useApp.getState().markStatsNoticeSeen();
    }
  }, [analytics, seenBefore, choice, dismissed, seen]);
}

/** Apply settings.theme ("system" follows the OS) to <html>. */
export function useTheme(): void {
  const theme = useSettings((s) => s.settings?.theme ?? "system");
  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = theme === "dark" || (theme === "system" && mq.matches);
      document.documentElement.classList.toggle("dark", dark);
      useApp.getState().setDark(dark);
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [theme]);
}

/** Below this width the sidebar collapses on its own, to leave room for the transcript. */
const NARROW_QUERY = "(max-width: 1279px)";

export function useNarrowWindow(): void {
  useEffect(() => {
    const mq = window.matchMedia(NARROW_QUERY);
    const apply = () => useApp.getState().setNarrow(mq.matches);
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, []);
}

/** Whole-window file drag & drop → import, or attach when dropped on an Ask chat. */
export function useFileDrop(): void {
  useSubscriptions(() => [
    listenFileDrop((e) => {
      const app = useApp.getState();
      if (e.type === "enter") app.setDragging(true);
      else if (e.type === "leave") app.setDragging(false);
      else if (e.type === "over") app.setDragOverChat(chatScopeAt(e.x, e.y) !== undefined);
      else if (e.type === "drop") {
        app.setDragging(false);
        const scope = chatScopeAt(e.x, e.y);
        if (scope === undefined) void useLibrary.getState().importPaths(e.paths);
        else if (e.files.length) void useChats.getState().attachFiles(scope, e.files);
        else void useChats.getState().attachPaths(scope, e.paths);
      }
    }),
  ]);
}

/** App-wide shortcuts: Ctrl/Cmd+K search, ? help. Player keys live in the recording view. */
export function useGlobalShortcuts(): void {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (mod && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "k") {
        const app = useApp.getState();
        // Never stack search on top of another dialog (onboarding, confirmations…).
        if (!app.searchOpen && isOverlayOpen()) return;
        e.preventDefault();
        app.setSearchOpen(!app.searchOpen);
        return;
      }
      if (e.key === "?" && !mod && !isTypingTarget(e.target) && !isOverlayOpen()) {
        e.preventDefault();
        useApp.getState().setShortcutsOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
