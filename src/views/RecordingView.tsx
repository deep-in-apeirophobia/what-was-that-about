import { useEffect } from "react";
import { AlertCircle, ArrowLeft } from "lucide-react";
import { isTypingTarget } from "../lib/platform";
import { indexOfSegmentId, nextSegmentTime, previousSegmentTime } from "../lib/segments";
import { useApp } from "../store/app";
import { usePlayer } from "../store/player";
import { useRecording } from "../store/recording";
import { Button } from "../components/ui/Button";
import { isPageCovered } from "../components/ui/Dialog";
import { Spinner } from "../components/ui/misc";
import { PlayerBar } from "../components/recording/PlayerBar";
import { RecordingHeader } from "../components/recording/RecordingHeader";
import { SidePanel } from "../components/recording/SidePanel";
import { Transcript } from "../components/recording/Transcript";

function hasTextSelection(): boolean {
  const sel = window.getSelection();
  return !!sel && !sel.isCollapsed && sel.toString().trim().length > 0;
}

const CONTROLS =
  "button, a[href], select, input, [role=button], [role=menuitem], [role=menuitemcheckbox], [role=switch], [role=radio], [role=option], [role=checkbox], [role=tab]";

/** Space, arrows and Ctrl/Cmd+F while a recording is open. */
function usePlayerShortcuts() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || isPageCovered()) return;
      const mod = e.metaKey || e.ctrlKey;
      if (mod && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "f") {
        const rec = useRecording.getState();
        if (!rec.detail?.segments.length) return;
        e.preventDefault();
        // Toggle off/on so the find input re-focuses even if already open.
        rec.setFindOpen(false);
        requestAnimationFrame(() => useRecording.getState().setFindOpen(true));
        return;
      }
      if (mod || e.altKey || isTypingTarget(e.target)) return;
      const player = usePlayer.getState();
      const segments = useRecording.getState().detail?.segments ?? [];
      // Waveform labels live in a shadow root; look at the element that really has focus.
      const t = (e.composedPath()[0] ?? e.target) as HTMLElement | null;
      if (e.key === " " || e.code === "Space") {
        // A focused control owns Space, except the Play button and transcript sentences,
        // where Space still means play/pause.
        if (t instanceof HTMLElement && t.closest(CONTROLS) && (!t.closest("[data-player-keys]") || t.closest("[role=menu]"))) return;
        e.preventDefault();
        player.toggle();
      } else if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        if (t instanceof HTMLElement && t.closest("[role=tablist], [role=radiogroup], [role=menu], [role=slider], input[type=range]")) return;
        // Shift+Left/Right extend a text selection that's already started (caret browsing);
        // Shift+Up/Down on a focused sentence starts one (see Transcript).
        if (e.shiftKey && hasTextSelection()) return;
        e.preventDefault();
        const forward = e.key === "ArrowRight";
        if (e.shiftKey) {
          if (forward) {
            const next = nextSegmentTime(segments, player.time);
            if (next != null) player.seek(next);
          } else player.seek(previousSegmentTime(segments, player.time));
        } else player.skip(forward ? 5 : -5);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/** Apply seeks requested before/while navigating here (search, citations, topics). */
function usePendingSeek(id: string, ready: boolean) {
  const pending = useApp((s) => s.pendingSeek);
  useEffect(() => {
    if (!ready || !pending || pending.recordingId !== id) return;
    const req = useApp.getState().takeSeek(id);
    if (!req) return;
    const segments = useRecording.getState().detail?.segments ?? [];
    let time = req.time;
    if (req.segmentId != null) {
      const i = indexOfSegmentId(segments, req.segmentId);
      if (i >= 0) time = segments[i].start + 0.001;
      useRecording.getState().revealSegment(req.segmentId);
    }
    if (time != null || req.noteId) {
      // Wait a frame so the transcript rows exist before scrolling/highlighting.
      requestAnimationFrame(() => {
        if (time != null) usePlayer.getState().seek(time, req.play);
        if (req.noteId) useRecording.getState().revealNote(req.noteId);
      });
    }
  }, [id, ready, pending]);
}

export function RecordingView({ id }: { id: string }) {
  const open = useRecording((s) => s.open);
  const detail = useRecording((s) => (s.id === id ? s.detail : null));
  const loading = useRecording((s) => s.loading);
  const error = useRecording((s) => s.error);
  const waveform = useRecording((s) => s.waveform);
  const waveformError = useRecording((s) => s.waveformError);
  const navigate = useApp((s) => s.navigate);
  const panelHidden = useApp((s) => s.panelHidden);

  useEffect(() => {
    void open(id);
  }, [id, open]);
  // Leaving the page: let the transcript, waveform and notes go (a long lecture is tens of MB in
  // the webview); opening it again reloads them. Kept while a note save or doc request runs.
  useEffect(() => () => useRecording.getState().release(), []);

  usePlayerShortcuts();
  usePendingSeek(id, !!detail);

  if (!detail) {
    if (error && !loading) {
      return (
        <div className="flex h-full flex-col items-center justify-center gap-3 p-8 text-center">
          <AlertCircle className="size-8 text-danger" />
          <div className="text-[15px] font-semibold">Couldn't open this recording</div>
          <div className="max-w-md text-[13px] text-muted">{error}</div>
          <div className="mt-2 flex gap-2">
            <Button icon={<ArrowLeft className="size-3.5" />} onClick={() => navigate({ name: "library" })}>
              Back to library
            </Button>
            <Button variant="primary" onClick={() => void useRecording.getState().reload()}>
              Try again
            </Button>
          </div>
        </div>
      );
    }
    return (
      <div className="flex h-full items-center justify-center">
        <Spinner />
      </div>
    );
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      <RecordingHeader detail={detail} />
      <div className="flex min-h-0 flex-1">
        <section className="flex min-w-0 flex-1 flex-col" aria-label="Transcript">
          <Transcript />
        </section>
        {!panelHidden && <SidePanel />}
      </div>
      <PlayerBar
        recording={detail.recording}
        segments={detail.segments}
        waveform={waveform}
        waveformError={waveformError}
        chapters={detail.analysis?.chapters ?? []}
        notes={detail.notes}
        speakers={detail.speakers}
        turns={detail.speakerTurns}
      />
    </div>
  );
}
