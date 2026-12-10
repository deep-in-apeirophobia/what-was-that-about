import { forwardRef, useEffect, useRef, useState } from "react";
import clsx from "clsx";
import { Maximize2, Minimize2, Minus, Pause, Play, VideoOff } from "lucide-react";
import { create } from "zustand";
import { formatTime } from "../../lib/format";
import { usePlayer } from "../../store/player";
import { pushEscape } from "../ui/escapeStack";

// A video recording plays in a small window that floats over the page. Its <video> element is
// the player's one media element, so sound and picture never drift apart; hiding the window
// keeps the sound playing.

const LS_KEY = "wwta.videoWindow";
const MIN_W = 240;
const DEFAULT_W = 360;
/** Room kept free at the window's edges, and above the player bar. */
const EDGE = 12;

interface Placement {
  hidden: boolean;
  /** Distance of the window's right and bottom edges from the viewport's. */
  right: number;
  bottom: number;
  width: number;
}

function load(): Placement {
  const fallback = { hidden: false, right: 20, bottom: 112, width: DEFAULT_W };
  try {
    const v = JSON.parse(localStorage.getItem(LS_KEY) ?? "null") as Partial<Placement> | null;
    return v ? { ...fallback, ...v } : fallback;
  } catch {
    return fallback;
  }
}

interface VideoWindowState extends Placement {
  setHidden: (hidden: boolean) => void;
  place: (p: Partial<Placement>) => void;
}

export const useVideoWindow = create<VideoWindowState>((set, get) => {
  const persist = () => {
    const { hidden, right, bottom, width } = get();
    try {
      localStorage.setItem(LS_KEY, JSON.stringify({ hidden, right, bottom, width }));
    } catch {
      // storage blocked: the window starts in its default place next time
    }
  };
  return {
    ...load(),
    setHidden: (hidden) => {
      set({ hidden });
      persist();
    },
    place: (p) => {
      set(p);
      persist();
    },
  };
});

/** Keep a window of `width` (16:9) inside a viewport of `vw`×`vh`. */
export function clampPlacement(p: Pick<Placement, "right" | "bottom" | "width">, vw: number, vh: number) {
  // no wider than fits the viewport's height either, so the top controls stay in view
  const width = Math.round(Math.max(MIN_W, Math.min(p.width, vw - 2 * EDGE, ((vh - 2 * EDGE) * 16) / 9, 960)));
  const height = (width * 9) / 16;
  return {
    width,
    right: Math.round(Math.max(EDGE, Math.min(p.right, vw - width - EDGE))),
    bottom: Math.round(Math.max(EDGE, Math.min(p.bottom, vh - height - EDGE))),
  };
}

function FullscreenControls({ onExit }: { onExit: () => void }) {
  const playing = usePlayer((s) => s.playing);
  // to the quarter second (the slider's step): the slider and clock don't need every playback tick
  const time = usePlayer((s) => Math.floor(s.time * 4) / 4);
  const duration = usePlayer((s) => s.duration);
  const { toggle, seek } = usePlayer.getState();
  return (
    <div className="absolute inset-x-0 bottom-0 flex items-center gap-3 bg-gradient-to-t from-black/80 to-transparent px-5 pt-10 pb-4 text-white">
      <button
        type="button"
        aria-label={playing ? "Pause" : "Play"}
        onClick={toggle}
        className="grid size-9 place-items-center rounded-full bg-white/15 hover:bg-white/25"
      >
        {playing ? <Pause className="size-4" fill="currentColor" /> : <Play className="size-4 translate-x-px" fill="currentColor" />}
      </button>
      <span className="text-[12.5px] tabular-nums" dir="ltr">
        {formatTime(time, duration >= 3600)} / {formatTime(duration)}
      </span>
      <input
        type="range"
        min={0}
        max={duration || 0}
        step={0.25}
        value={Math.min(time, duration || 0)}
        onChange={(e) => seek(Number(e.target.value))}
        aria-label="Position"
        className="h-1 flex-1 cursor-pointer accent-white"
      />
      <button
        type="button"
        aria-label="Exit full screen"
        title="Exit full screen (Esc)"
        onClick={onExit}
        className="grid size-9 place-items-center rounded-full hover:bg-white/15"
      >
        <Minimize2 className="size-4" />
      </button>
    </div>
  );
}

/**
 * The floating video. Drag it to move it, drag its top-left corner to resize it; click plays
 * or pauses, double-click goes full screen. Where the system's full screen isn't available it
 * fills the app's window instead.
 */
export const VideoWindow = forwardRef<HTMLVideoElement, { src: string | undefined; title: string }>(function VideoWindow(
  { src, title },
  ref,
) {
  const { hidden, right, bottom, width, place, setHidden } = useVideoWindow();
  const box = useRef<HTMLDivElement>(null);
  const video = useRef<HTMLVideoElement | null>(null);
  // "native": the system's full screen; "window": filling the app's window
  const [full, setFull] = useState<null | "native" | "window">(null);
  const [noPicture, setNoPicture] = useState(false);
  const [idle, setIdle] = useState(false);
  const playing = usePlayer((s) => s.playing);
  const drag = useRef<{ x: number; y: number; right: number; bottom: number; width: number; mode: "move" | "resize"; moved: boolean } | null>(
    null,
  );

  // keep it on screen when the window shrinks
  useEffect(() => {
    const fit = () => {
      const s = useVideoWindow.getState();
      const c = clampPlacement(s, window.innerWidth, window.innerHeight);
      if (c.width !== s.width || c.right !== s.right || c.bottom !== s.bottom) s.place(c);
    };
    fit();
    window.addEventListener("resize", fit);
    return () => window.removeEventListener("resize", fit);
  }, []);

  // the picture: none when the file has only sound, or its video can't be decoded here
  useEffect(() => {
    const v = video.current;
    if (!v) return;
    const check = () => setNoPicture(v.readyState >= 1 && v.videoWidth === 0);
    setNoPicture(false);
    v.addEventListener("loadedmetadata", check);
    v.addEventListener("resize", check);
    return () => {
      v.removeEventListener("loadedmetadata", check);
      v.removeEventListener("resize", check);
    };
  }, [src]);

  useEffect(() => {
    const onChange = () => {
      if (!document.fullscreenElement) setFull((f) => (f === "native" ? null : f));
    };
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, []);

  // Escape leaves the in-window full screen (the system's handles its own)
  useEffect(() => {
    if (full !== "window") return;
    return pushEscape(() => setFull(null));
  }, [full]);

  // in full screen, the controls fade while the video plays and the mouse rests
  useEffect(() => {
    if (!full) return;
    setIdle(false);
    let t = 0;
    const wake = () => {
      setIdle(false);
      clearTimeout(t);
      t = window.setTimeout(() => setIdle(true), 2500);
    };
    wake();
    window.addEventListener("mousemove", wake);
    window.addEventListener("keydown", wake);
    return () => {
      clearTimeout(t);
      window.removeEventListener("mousemove", wake);
      window.removeEventListener("keydown", wake);
    };
  }, [full]);

  const enterFull = async () => {
    const el = box.current;
    try {
      if (!el?.requestFullscreen) throw new Error("no full screen");
      await el.requestFullscreen();
      setFull("native");
    } catch {
      setFull("window");
    }
  };
  const exitFull = () => {
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    setFull(null);
  };

  const onPointerDown = (e: React.PointerEvent, mode: "move" | "resize") => {
    if (full || e.button !== 0) return;
    if (mode === "move" && (e.target as HTMLElement).closest("button")) return;
    e.preventDefault();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, y: e.clientY, right, bottom, width, mode, moved: false };
  };
  const onPointerMove = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.x;
    const dy = e.clientY - d.y;
    if (!d.moved && Math.hypot(dx, dy) < 4) return;
    d.moved = true;
    const next =
      d.mode === "move"
        ? { width: d.width, right: d.right - dx, bottom: d.bottom - dy }
        : // the bottom-right corner stays put; dragging the top-left one left or up grows it
          { width: d.width - dx, right: d.right, bottom: d.bottom };
    useVideoWindow.setState(clampPlacement(next, window.innerWidth, window.innerHeight));
  };
  const onPointerUp = () => {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    if (d.moved) {
      const s = useVideoWindow.getState();
      place({ right: s.right, bottom: s.bottom, width: s.width });
    } else if (d.mode === "move") usePlayer.getState().toggle();
  };

  const setRefs = (el: HTMLVideoElement | null) => {
    video.current = el;
    if (typeof ref === "function") ref(el);
    else if (ref) ref.current = el;
  };

  return (
    <div
      ref={box}
      role="region"
      aria-label={`Video: ${title}`}
      className={clsx(
        "group overflow-hidden bg-black",
        hidden && !full && "hidden",
        full === "native" && "fixed inset-0",
        full === "window" && "fixed inset-0 z-[45]",
        !full && "fixed z-20 rounded-xl shadow-pop ring-1 ring-black/10 dark:ring-white/10",
        full && idle && playing && "cursor-none",
      )}
      style={full ? undefined : { right, bottom, width, aspectRatio: "16 / 9" }}
    >
      <video
        ref={setRefs}
        src={src}
        preload="metadata"
        playsInline
        className={clsx("size-full object-contain", !full && "cursor-grab active:cursor-grabbing")}
        onPointerDown={(e) => onPointerDown(e, "move")}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onClick={() => full && usePlayer.getState().toggle()}
        onDoubleClick={() => (full ? exitFull() : void enterFull())}
      />
      {noPicture && (
        <div className="pointer-events-none absolute inset-0 grid place-items-center px-6 text-center text-white/80">
          <div>
            <VideoOff className="mx-auto mb-2 size-5" />
            <p className="text-[12.5px]">The picture can't be shown here. The sound plays.</p>
          </div>
        </div>
      )}
      {!full && (
        <>
          <div className="pointer-events-none absolute inset-x-0 top-0 flex items-center justify-end gap-1 bg-gradient-to-b from-black/60 to-transparent p-1.5 opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100">
            <button
              type="button"
              aria-label="Hide video"
              title="Hide video (the sound keeps playing)"
              onClick={() => setHidden(true)}
              className="pointer-events-auto grid size-7 place-items-center rounded-md text-white hover:bg-white/20"
            >
              <Minus className="size-4" />
            </button>
            <button
              type="button"
              aria-label="Full screen"
              title="Full screen (double-click)"
              onClick={() => void enterFull()}
              className="pointer-events-auto grid size-7 place-items-center rounded-md text-white hover:bg-white/20"
            >
              <Maximize2 className="size-3.5" />
            </button>
          </div>
          <div
            aria-hidden
            title="Drag to resize"
            onPointerDown={(e) => onPointerDown(e, "resize")}
            onPointerMove={onPointerMove}
            onPointerUp={onPointerUp}
            className="absolute top-0 left-0 size-4 cursor-nwse-resize opacity-0 group-hover:opacity-100"
          >
            <span className="absolute top-1 left-1 size-2 rounded-tl-sm border-t-2 border-l-2 border-white/80" />
          </div>
        </>
      )}
      {full && (
        <div className={clsx("transition-opacity focus-within:opacity-100", idle && playing && "opacity-0")}>
          <FullscreenControls onExit={exitFull} />
        </div>
      )}
    </div>
  );
});
