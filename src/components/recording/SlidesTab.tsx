import { useEffect, useRef, useState } from "react";
import clsx from "clsx";
import {
  Camera,
  Crop as CropIcon,
  Download,
  Ellipsis,
  Eye,
  EyeOff,
  FolderSearch,
  Presentation,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { api } from "../../lib/api";
import { formatTime, pluralize } from "../../lib/format";
import { isMac, pickFfmpeg, pickMovedFile } from "../../lib/platform";
import type { Crop, PreviewFrame, Slide } from "../../lib/types";
import { useAssetUrl } from "../../hooks/useAssetUrl";
import { usePlayer } from "../../store/player";
import { useRecording } from "../../store/recording";
import { slideAt, useSlides } from "../../store/slides";
import { attempt, toast } from "../../store/toasts";
import { Banner } from "../ui/Banner";
import { Button, IconButton } from "../ui/Button";
import { Menu } from "../ui/Menu";
import { EmptyState, ProgressBar, Spinner, Switch, timePillClass } from "../ui/misc";

export function SlideImage({ slide, className }: { slide: Pick<Slide, "imagePath" | "width" | "height" | "idx">; className?: string }) {
  const url = useAssetUrl(slide.imagePath);
  const ratio = slide.width && slide.height ? `${slide.width} / ${slide.height}` : "16 / 9";
  return (
    <div className={clsx("overflow-hidden rounded-md bg-sunken", className)} style={{ aspectRatio: ratio }}>
      {url && <img src={url} alt={`Slide ${slide.idx + 1}`} className="size-full object-contain" draggable={false} />}
    </div>
  );
}

function installHint(): string {
  if (isMac) return "brew install ffmpeg";
  if (/Windows/i.test(navigator.userAgent)) return "winget install ffmpeg";
  return "sudo apt install ffmpeg";
}

function FfmpegMissing() {
  const loading = useSlides((s) => s.toolLoading);
  const custom = useSlides((s) => s.tool?.customPath);
  return (
    <EmptyState
      icon={<Presentation />}
      title="Finding slides needs ffmpeg"
      action={
        <div className="flex flex-col items-center gap-2">
          <div className="flex gap-2">
            <Button
              variant="primary"
              icon={<FolderSearch className="size-3.5" />}
              onClick={async () => {
                const p = await pickFfmpeg();
                if (p && (await useSlides.getState().setFfmpegPath(p))) toast.success("Using this ffmpeg", p);
              }}
            >
              Choose ffmpeg…
            </Button>
            <Button loading={loading} icon={<RefreshCw className="size-3.5" />} onClick={() => void useSlides.getState().loadTool()}>
              Check again
            </Button>
          </div>
          {custom && (
            <button
              type="button"
              className="text-[12px] text-muted underline-offset-2 hover:underline"
              onClick={() => void useSlides.getState().setFfmpegPath(null)}
            >
              Stop using {custom} and look again
            </button>
          )}
        </div>
      }
    >
      <p>
        The app reads the video with <b>ffmpeg</b>, a free program it doesn't include. Install it (on Linux, with your
        package manager), then press Check again:
      </p>
      <code className="mt-2 block rounded-md bg-sunken px-2 py-1 font-mono text-[12px] text-fg">{installHint()}</code>
      <p className="mt-2">If it's installed somewhere unusual, choose the ffmpeg program yourself.</p>
    </EmptyState>
  );
}

async function locateMovedFile(recordingId: string, title: string): Promise<void> {
  const p = await pickMovedFile(title);
  if (!p) return;
  const rec = await attempt("Couldn't use that file", () => api.relinkSource(recordingId, p));
  if (rec) await useSlides.getState().load(recordingId);
}

function SourceMissing({ recordingId }: { recordingId: string }) {
  const title = useRecording((s) => s.detail?.recording.title ?? "");
  return (
    <EmptyState
      icon={<FolderSearch />}
      title="The video file has moved"
      action={
        <Button variant="primary" icon={<FolderSearch className="size-3.5" />} onClick={() => void locateMovedFile(recordingId, title)}>
          Locate the file…
        </Button>
      }
    >
      This recording wasn't copied into the library, and the original isn't where it was imported from.
    </EmptyState>
  );
}

/** Over slides already found, when new ones can't be: ffmpeg is gone, or the video moved. */
function CantReadVideo({ recordingId, missing }: { recordingId: string; missing: "ffmpeg" | "source" }) {
  const title = useRecording((s) => s.detail?.recording.title ?? "");
  const loading = useSlides((s) => s.toolLoading);
  const custom = useSlides((s) => s.tool?.customPath);
  return missing === "source" ? (
    <Banner
      tone="warn"
      icon={<FolderSearch />}
      title="The video file has moved."
      className="m-3 mb-0"
      action={
        <Button size="sm" onClick={() => void locateMovedFile(recordingId, title)}>
          Locate…
        </Button>
      }
    >
      These slides stay; finding or adding more needs it.
    </Banner>
  ) : (
    <Banner
      tone="warn"
      icon={<Presentation />}
      title="ffmpeg wasn't found."
      className="m-3 mb-0"
      action={
        <div className="flex shrink-0 gap-1.5">
          <Button
            size="sm"
            onClick={async () => {
              const p = await pickFfmpeg();
              if (p && (await useSlides.getState().setFfmpegPath(p))) toast.success("Using this ffmpeg", p);
            }}
          >
            Choose…
          </Button>
          {custom ? (
            // the chosen one moved: look in the usual places instead
            <Button size="sm" onClick={() => void useSlides.getState().setFfmpegPath(null)}>
              Look again
            </Button>
          ) : (
            <Button size="sm" loading={loading} onClick={() => void useSlides.getState().loadTool()}>
              Check again
            </Button>
          )}
        </div>
      }
    >
      These slides stay; finding or adding more needs it.
    </Banner>
  );
}

const FULL: Crop = { x: 0, y: 0, w: 1, h: 1 };

/** A frame of the video; drag on it to choose the part that shows the slides. */
export function CropPicker({ frame, crop, onChange }: { frame: PreviewFrame; crop: Crop; onChange: (c: Crop) => void }) {
  const url = useAssetUrl(frame.path);
  const box = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number } | null>(null);
  const point = (e: React.PointerEvent) => {
    const r = box.current!.getBoundingClientRect();
    return {
      x: Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)),
      y: Math.max(0, Math.min(1, (e.clientY - r.top) / r.height)),
    };
  };
  const full = crop.w >= 0.999 && crop.h >= 0.999;
  return (
    <div
      ref={box}
      className="relative cursor-crosshair touch-none select-none overflow-hidden rounded-md bg-sunken"
      style={{ aspectRatio: frame.width && frame.height ? `${frame.width} / ${frame.height}` : "16 / 9" }}
      onPointerDown={(e) => {
        (e.target as HTMLElement).setPointerCapture(e.pointerId);
        drag.current = point(e);
      }}
      onPointerMove={(e) => {
        if (!drag.current) return;
        const p = point(e);
        const a = drag.current;
        onChange({ x: Math.min(a.x, p.x), y: Math.min(a.y, p.y), w: Math.abs(p.x - a.x), h: Math.abs(p.y - a.y) });
      }}
      onPointerUp={() => {
        drag.current = null;
        if (crop.w < 0.05 || crop.h < 0.05) onChange(FULL);
      }}
      aria-label="Video frame. Drag to choose where the slides are."
    >
      {url ? <img src={url} alt="" className="size-full object-contain" draggable={false} /> : <div className="grid size-full place-items-center"><Spinner /></div>}
      {!full && (
        <div
          className="pointer-events-none absolute rounded-sm border-2 border-accent shadow-[0_0_0_9999px_rgba(0,0,0,0.45)]"
          style={{ left: `${crop.x * 100}%`, top: `${crop.y * 100}%`, width: `${crop.w * 100}%`, height: `${crop.h * 100}%` }}
        />
      )}
    </div>
  );
}

/** Choose the slide area (optional) and start a scan. */
function ScanSetup({ recordingId, initialCrop, onCancel }: { recordingId: string; initialCrop: Crop | null; onCancel?: () => void }) {
  const [frame, setFrame] = useState<PreviewFrame | null>(null);
  const [loadingFrame, setLoadingFrame] = useState(false);
  const [useCrop, setUseCrop] = useState(!!initialCrop);
  const [crop, setCrop] = useState<Crop>(initialCrop ?? FULL);
  const duration = usePlayer((s) => s.duration);

  const loadFrame = async (time: number) => {
    setLoadingFrame(true);
    const f = await attempt("Couldn't read a frame of the video", () => api.slidePreviewFrame(recordingId, time));
    setLoadingFrame(false);
    if (f) setFrame(f);
  };

  useEffect(() => {
    if (!useCrop || frame) return;
    const t = usePlayer.getState().time;
    void loadFrame(t > 1 ? t : (duration || 60) / 3);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [useCrop]);

  const start = () => {
    const c = useCrop && !(crop.w >= 0.999 && crop.h >= 0.999) ? crop : null;
    void useSlides.getState().scan(recordingId, c);
    onCancel?.();
  };

  return (
    <div className="space-y-3 p-4">
      <div className="flex items-start gap-3">
        <div className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
          <Presentation className="size-4.5" />
        </div>
        <div className="text-[13px]">
          <div className="font-semibold">Find the slides in this video</div>
          <p className="mt-0.5 text-muted">
            Anything that stays on screen for a few seconds becomes a slide. Bullets added one at a time stay one slide, and a
            slide shown again is listed once, with each time it was up.
          </p>
        </div>
      </div>
      <div className="flex items-start gap-2.5 rounded-lg border border-line px-3 py-2.5">
        <Switch id="slides-crop" checked={useCrop} onChange={setUseCrop} label="Only part of the screen" />
        <label htmlFor="slides-crop" className="min-w-0 flex-1 cursor-pointer text-[13px] leading-5">
          Only part of the screen
          <span className="block text-[11.5px] leading-4 text-faint">Leaves out webcams, chat and meeting controls</span>
        </label>
        <CropIcon className="size-4 shrink-0 text-faint" />
      </div>
      {useCrop && (
        <div className="space-y-2">
          {frame ? <CropPicker frame={frame} crop={crop} onChange={setCrop} /> : <div className="grid aspect-video place-items-center rounded-md bg-sunken"><Spinner /></div>}
          <div className="flex items-center gap-2 text-[12px] text-muted">
            <span className="flex-1">Drag over the area that shows the slides.</span>
            <Button size="sm" variant="ghost" onClick={() => setCrop(FULL)}>
              Reset
            </Button>
            <Button
              size="sm"
              variant="ghost"
              loading={loadingFrame}
              onClick={() => void loadFrame(Math.random() * Math.max(1, (duration || 60) - 1))}
            >
              Another frame
            </Button>
          </div>
        </div>
      )}
      <div className="flex justify-end gap-2">
        {onCancel && (
          <Button variant="ghost" onClick={onCancel}>
            Cancel
          </Button>
        )}
        <Button variant="primary" icon={<Presentation className="size-3.5" />} onClick={start}>
          Find slides
        </Button>
      </div>
    </div>
  );
}

function SlideCard({ slide, active }: { slide: Slide; active: boolean }) {
  const seek = usePlayer((s) => s.seek);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (active && usePlayer.getState().follow) ref.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [active]);
  return (
    <div
      ref={ref}
      // scroll margin: following the playhead stops a card clear of the sticky header
      className={clsx(
        "group scroll-mt-14 rounded-lg border p-2 transition-colors",
        active ? "border-accent bg-accent-soft/40" : "border-line hover:border-line-strong",
        slide.hidden && "opacity-55",
      )}
    >
      <button type="button" className="block w-full" onClick={() => seek(slide.appearances[0]?.start ?? 0, true)} title="Play from here">
        <SlideImage slide={slide} />
      </button>
      <div className="mt-1.5 flex items-center gap-1.5">
        <span className="text-[12.5px] font-medium">Slide {slide.idx + 1}</span>
        {slide.origin === "manual" && <span className="text-[11px] text-faint">Added by you</span>}
        {slide.origin === "imported" && (
          <span className="text-[11px] text-faint" title="Came with the recording, with the times it was shown">
            Imported
          </span>
        )}
        {slide.hidden && <span className="text-[11px] text-faint">Hidden</span>}
        <div className="ms-auto opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
          <Menu
            align="end"
            items={[
              {
                key: "hide",
                label: slide.hidden ? "Show again" : "Hide",
                icon: slide.hidden ? <Eye /> : <EyeOff />,
                onSelect: () => void useSlides.getState().setHidden(slide, !slide.hidden),
              },
              {
                key: "delete",
                label: "Delete",
                icon: <Trash2 />,
                danger: true,
                onSelect: () => void useSlides.getState().remove(slide),
              },
            ]}
            trigger={(p) => <IconButton {...p} size="xs" label={`Slide ${slide.idx + 1} options`}><Ellipsis className="size-3.5" /></IconButton>}
          />
        </div>
      </div>
      <div className="mt-1 flex flex-wrap gap-1">
        {slide.appearances.map((a) => (
          <button
            key={a.start}
            type="button"
            onClick={() => seek(a.start, true)}
            className={timePillClass}
            title={`Shown ${formatTime(a.start)}–${formatTime(a.end)}. Play from here`}
            dir="ltr"
          >
            {formatTime(a.start)}
          </button>
        ))}
      </div>
    </div>
  );
}

export function SlidesTab() {
  const recordingId = useRecording((s) => s.id)!;
  const tool = useSlides((s) => s.tool);
  const info = useSlides((s) => s.info[recordingId]);
  const progress = useSlides((s) => s.progress[recordingId]);
  const [rescan, setRescan] = useState(false);
  const [showHidden, setShowHidden] = useState(false);
  const [adding, setAdding] = useState(false);
  // what the tab shows of the time, so a playback tick doesn't re-render it
  const nowLabel = usePlayer((s) => formatTime(s.time));
  const active = usePlayer((s) => (info ? slideAt(info.slides, s.time) : null));

  useEffect(() => {
    if (!useSlides.getState().tool) void useSlides.getState().loadTool();
    void useSlides.getState().load(recordingId);
  }, [recordingId]);

  if (!tool || !info) {
    return (
      <div className="grid place-items-center py-16">
        <Spinner />
      </div>
    );
  }
  const running = progress?.stage === "running" || info.running;
  if (running) {
    const pct = Math.round((progress?.fraction ?? 0) * 100);
    return (
      <div className="space-y-3 p-4">
        <div className="flex items-center gap-2 text-[13px]">
          <Spinner />
          <span className="font-medium">Looking for slides…</span>
          <span className="ms-auto text-muted tabular-nums">{pct}%</span>
        </div>
        <ProgressBar value={progress?.fraction ?? 0} label="Finding slides" />
        <p className="text-[12px] text-muted">This reads the whole video once. You can keep listening or open other recordings meanwhile.</p>
        <div className="flex justify-end">
          <Button size="sm" onClick={() => void useSlides.getState().cancel(recordingId)}>
            Cancel
          </Button>
        </div>
      </div>
    );
  }
  // slides already found stay usable without ffmpeg or the video; finding more needs both
  const cantRead = !tool.ffmpeg ? "ffmpeg" : info.sourceMissing ? "source" : null;
  if (cantRead && !info.slides.length) return cantRead === "ffmpeg" ? <FfmpegMissing /> : <SourceMissing recordingId={recordingId} />;
  if (!cantRead && (rescan || (!info.scan && info.slides.length === 0))) {
    return <ScanSetup recordingId={recordingId} initialCrop={info.scan?.crop ?? null} onCancel={rescan ? () => setRescan(false) : undefined} />;
  }

  const visible = info.slides.filter((s) => showHidden || !s.hidden);
  const hiddenCount = info.slides.filter((s) => s.hidden).length;
  const appearances = info.slides.reduce((n, s) => n + (s.hidden ? 0 : s.appearances.length), 0);

  return (
    <div>
      {/* stays in view while the slides scroll, so a missed slide can be added from anywhere in the list;
          opaque, in the colour the see-through panel shows over the canvas */}
      <div className="sticky top-0 z-10 flex items-center gap-1 border-b border-line bg-[color-mix(in_srgb,var(--surface)_60%,var(--canvas))] px-3 py-2">
        <span className="ps-1 text-[12px] text-muted">
          {pluralize(info.slides.length - hiddenCount, "slide")}, shown {pluralize(appearances, "time")}
        </span>
        <div className="ms-auto flex items-center gap-1">
          <Button
            size="sm"
            variant="ghost"
            icon={<Camera className="size-3.5" />}
            loading={adding}
            disabled={!!cantRead}
            title="Add the frame at the playhead as a slide"
            onClick={async () => {
              setAdding(true);
              const s = await useSlides.getState().addAt(recordingId, usePlayer.getState().time);
              setAdding(false);
              if (s) toast.success(`Added slide ${s.idx + 1}`);
            }}
          >
            Add {nowLabel}
          </Button>
          <Button size="sm" variant="soft" icon={<Download className="size-3.5" />} disabled={!visible.length} onClick={() => useSlides.getState().openExport(recordingId)}>
            Export…
          </Button>
          <Menu
            align="end"
            items={[
              { key: "rescan", label: "Find slides again…", icon: <RefreshCw />, disabled: !!cantRead, onSelect: () => setRescan(true) },
              {
                key: "hidden",
                label: showHidden ? "Don't show hidden slides" : `Show hidden slides (${hiddenCount})`,
                icon: showHidden ? <EyeOff /> : <Eye />,
                disabled: !hiddenCount,
                onSelect: () => setShowHidden(!showHidden),
              },
            ]}
            trigger={(p) => <IconButton {...p} size="sm" label="More slide options"><Ellipsis className="size-4" /></IconButton>}
          />
        </div>
      </div>
      {cantRead && <CantReadVideo recordingId={recordingId} missing={cantRead} />}
      {visible.length === 0 ? (
        <EmptyState icon={<Presentation />} title="No slides found">
          Nothing stayed on screen long enough. Try choosing the part of the screen with the slides (Find slides again), or add
          frames yourself with Add.
        </EmptyState>
      ) : (
        <div className="grid grid-cols-2 gap-2 p-3">
          {visible.map((s) => (
            <SlideCard key={s.id} slide={s} active={active?.id === s.id} />
          ))}
        </div>
      )}
    </div>
  );
}
