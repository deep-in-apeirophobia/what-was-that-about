import { useEffect, useRef } from "react";
import WaveSurfer from "wavesurfer.js";
import RegionsPlugin from "wavesurfer.js/dist/plugins/regions.esm.js";
import { formatTime, formatTimeRange } from "../../lib/format";
import { noteColor, notePreview } from "../../lib/notes";
import { speakerColor, speakerName } from "../../lib/speakers";
import type { Chapter, Note, Speaker, SpeakerTurn, Waveform as WaveformData } from "../../lib/types";
import { usePlayer } from "../../store/player";
import { useApp } from "../../store/app";
import { useRecording } from "../../store/recording";
import { goToNote } from "./actions";

// Chapters alternate two neutral shades: color on the waveform belongs to notes and speakers.
// (Custom properties inherit into wavesurfer's shadow root.)
const CHAPTER_TINTS = ["color-mix(in srgb, var(--fg) 7%, transparent)", "color-mix(in srgb, var(--fg) 2.5%, transparent)"];

const LABEL_STYLE = [
  'font: 500 10.5px/1.5 "Inter Variable", "Vazirmatn", system-ui, sans-serif',
  // ~22px tall: a comfortable target without hiding much of the wave.
  "padding: 3px 7px",
  "margin: 2px",
  "border-radius: 4px",
  "background: var(--surface)",
  "color: var(--muted)",
  "box-shadow: 0 0 0 1px var(--line)",
  "white-space: nowrap",
  "overflow: hidden",
  "text-overflow: ellipsis",
  "max-width: calc(100% - 4px)",
  "width: fit-content",
  "pointer-events: auto",
  "cursor: pointer",
  "display: block",
  "border: 0",
  "text-align: start",
  // Above the note markers' lines.
  "position: relative",
  "z-index: 3",
].join(";");

// A 22px transparent hit area at the bottom of the waveform (chapter labels sit at the
// top), centered on the 2px marker line, with the visible 10px dot inside it. Region
// content is positioned against the line's padding box.
const PIN_STYLE = [
  "position: absolute",
  "bottom: -5px",
  "left: -12px",
  "width: 22px",
  "height: 22px",
  "border-radius: 50%",
  "display: flex",
  "align-items: center",
  "justify-content: center",
  "background: transparent",
  "pointer-events: auto",
  "cursor: pointer",
  "border: 0",
  "padding: 0",
].join(";");
// a diamond, so a note never reads as a speaker's round dot of the same color
const DOT_STYLE = [
  "width: 9px",
  "height: 9px",
  "border-radius: 2px",
  "transform: rotate(45deg)",
  "box-shadow: 0 0 0 1.5px var(--surface), 0 1px 2px rgb(0 0 0 / 0.25)",
  "pointer-events: none",
].join(";");

/** Page CSS doesn't reach wavesurfer's shadow root; give its buttons a visible focus ring. */
const FOCUS_CSS = "button:focus-visible{outline:2px solid var(--accent);outline-offset:1px}";
function addFocusStyle(container: HTMLElement): void {
  const host = container.firstElementChild;
  const root = host?.shadowRoot;
  if (!root || root.querySelector("style[data-wwta-focus]")) return;
  const style = document.createElement("style");
  style.dataset.wwtaFocus = "";
  style.textContent = FOCUS_CSS;
  root.appendChild(style);
}

function cssVar(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

type Regions = ReturnType<typeof RegionsPlugin.create>;
type Region = ReturnType<Regions["addRegion"]>;

/**
 * Hide labels too narrow for their title rather than truncating them. The chapter stays
 * reachable from the Summary tab and the transcript's headings.
 */
function fitChapterLabels(root: HTMLElement | null): void {
  const shadow = root?.firstElementChild?.shadowRoot;
  shadow?.querySelectorAll<HTMLElement>("button[data-full]").forEach((label) => {
    label.style.visibility = "";
    if (label.scrollWidth > label.clientWidth + 1) label.style.visibility = "hidden";
  });
}

/** Replace the previous chapter bands with new ones; returns the regions it added. */
function drawChapters(regions: Regions, chapters: readonly Chapter[], previous: readonly Region[]): Region[] {
  previous.forEach((r) => r.remove());
  const out: Region[] = [];
  chapters.forEach((c, i) => {
    if (!(c.end > c.start)) return;
    // Wavesurfer renders inside a shadow root, so page CSS doesn't reach these.
    // Buttons, so chapters can be reached and opened with the keyboard.
    const label = document.createElement("button");
    label.type = "button";
    label.style.cssText = LABEL_STYLE;
    label.textContent = c.title;
    label.title = c.title;
    label.dataset.full = c.title;
    label.setAttribute("aria-label", `Chapter: ${c.title}, ${formatTime(c.start)}`);
    label.dir = "auto";
    label.addEventListener("click", (e) => {
      e.stopPropagation();
      usePlayer.getState().seek(c.start);
    });
    const region = regions.addRegion({
      start: c.start,
      end: c.end,
      color: CHAPTER_TINTS[i % CHAPTER_TINTS.length],
      content: label,
      drag: false,
      resize: false,
    });
    // Let clicks on the band reach the waveform (seek); only the label is clickable.
    if (region.element) region.element.style.pointerEvents = "none";
    out.push(region);
  });
  return out;
}

/** Replace the previous note pins with new ones; returns the regions it added. */
function drawNotes(regions: Regions, notes: readonly Note[], previous: readonly Region[]): Region[] {
  previous.forEach((r) => r.remove());
  return notes.map((n) => {
    const color = noteColor(n.color);
    const pin = document.createElement("button");
    pin.type = "button";
    pin.style.cssText = PIN_STYLE;
    const dot = document.createElement("span");
    dot.style.cssText = `${DOT_STYLE};background:${color}`;
    pin.appendChild(dot);
    pin.title = `${formatTimeRange(n.start, n.end)} · ${notePreview(n.body, 90)}`;
    pin.setAttribute("aria-label", `Note at ${formatTimeRange(n.start, n.end)}: ${notePreview(n.body, 90)}`);
    // Keep wavesurfer's drag-to-seek from starting under the pin.
    pin.addEventListener("pointerdown", (e) => e.stopPropagation());
    pin.addEventListener("click", (e) => {
      e.stopPropagation();
      goToNote(n);
    });
    const region = regions.addRegion({
      start: n.start,
      end: n.start,
      color: `color-mix(in srgb, ${color} 60%, transparent)`,
      content: pin,
      drag: false,
      resize: false,
      avoidOverlapping: false,
    });
    if (region.element) region.element.style.pointerEvents = "none";
    return region;
  });
}

/**
 * Waveform drawn from backend peaks (wavesurfer never fetches or decodes the file),
 * bound to the shared <audio> element so clicks/drags seek it directly.
 */
/** Who speaks when, as a thin colored strip under the waveform; click to seek. */
function SpeakerStrip({ turns, speakers, duration }: { turns: readonly SpeakerTurn[]; speakers: Speaker[]; duration: number }) {
  if (!turns.length || !(duration > 0)) return null;
  return (
    <div className="relative mt-0.5 h-1.5 w-full overflow-hidden rounded-full bg-sunken" aria-hidden="true">
      {turns.map((t, i) => (
        <button
          key={i}
          type="button"
          tabIndex={-1}
          title={speakerName(speakers, t.speaker)}
          onClick={() => usePlayer.getState().seek(t.start)}
          className="absolute inset-y-0 opacity-80 hover:opacity-100"
          style={{
            left: `${(t.start / duration) * 100}%`,
            width: `${(Math.max(t.end - t.start, 0.5) / duration) * 100}%`,
            background: speakerColor(t.speaker),
          }}
        />
      ))}
    </div>
  );
}

export function Waveform({
  media,
  data,
  chapters,
  notes,
  turns = [],
  speakers = [],
}: {
  media: HTMLMediaElement | null;
  data: WaveformData;
  chapters: readonly Chapter[];
  notes: readonly Note[];
  turns?: readonly SpeakerTurn[];
  speakers?: Speaker[];
}) {
  const container = useRef<HTMLDivElement>(null);
  const showSpeakers = useRecording((s) => s.speakersPanel || s.speakerFilter != null);
  const ws = useRef<WaveSurfer | null>(null);
  const regions = useRef<Regions | null>(null);
  const chapterRegions = useRef<Region[]>([]);
  const noteRegions = useRef<Region[]>([]);
  const chaptersRef = useRef(chapters);
  chaptersRef.current = chapters;
  const notesRef = useRef(notes);
  notesRef.current = notes;
  const dark = useApp((s) => s.dark);

  useEffect(() => {
    if (!media || !container.current) return;
    const plugin = RegionsPlugin.create();
    const instance = WaveSurfer.create({
      container: container.current,
      media,
      peaks: [data.peaks],
      duration: data.durationSec,
      height: 44,
      barWidth: 2,
      barGap: 1,
      barRadius: 2,
      cursorWidth: 2,
      normalize: true,
      dragToSeek: true,
      hideScrollbar: true,
      autoScroll: false,
      waveColor: cssVar("--wave"),
      progressColor: cssVar("--wave-progress"),
      cursorColor: cssVar("--accent"),
      plugins: [plugin],
    });
    ws.current = instance;
    regions.current = plugin;
    addFocusStyle(container.current);
    instance.on("interaction", (t) => usePlayer.setState({ time: t }));
    // wavesurfer moves its cursor on every animation frame while playing (and on each of the
    // media's ~4 time updates a second), each a fraction of a pixel, which keeps the page
    // repainting. Here it moves only when it crosses a pixel, from the player's time.
    // (Its internals: left alone if they change.)
    const inner = instance as unknown as {
      frameScheduler?: { start?: unknown; stop?: unknown };
      updateProgress?: (time?: number) => number;
    };
    let unsubProgress = () => {};
    if (typeof inner.frameScheduler?.start === "function" && typeof inner.updateProgress === "function") {
      const update = inner.updateProgress.bind(instance);
      // (already running when the media was playing before the waveform loaded)
      if (typeof inner.frameScheduler.stop === "function") inner.frameScheduler.stop();
      inner.frameScheduler.start = () => {};
      let lastPx = -1;
      inner.updateProgress = (time = instance.getCurrentTime()) => {
        const width = container.current?.clientWidth ?? 0;
        const duration = instance.getDuration();
        const px = width && duration ? Math.round((time / duration) * width) : -1;
        if (px < 0 || px !== lastPx) {
          lastPx = px;
          update(time);
        }
        return time;
      };
      const move = inner.updateProgress;
      unsubProgress = usePlayer.subscribe((s, prev) => {
        if (s.time !== prev.time) move(s.time);
      });
    }
    const draw = () => {
      chapterRegions.current = drawChapters(plugin, chaptersRef.current, chapterRegions.current);
      noteRegions.current = drawNotes(plugin, notesRef.current, noteRegions.current);
      requestAnimationFrame(() => fitChapterLabels(container.current));
    };
    // Chapter bands change width with the window; refit their labels.
    const resize = new ResizeObserver(() => fitChapterLabels(container.current));
    resize.observe(container.current);
    instance.on("decode", draw);
    // Region widths are only known once wavesurfer has laid the waveform out.
    instance.on("redrawcomplete", () => fitChapterLabels(container.current));
    instance.on("error", (e) => console.warn("waveform:", e));
    return () => {
      unsubProgress();
      resize.disconnect();
      instance.destroy();
      ws.current = null;
      regions.current = null;
      chapterRegions.current = [];
      noteRegions.current = [];
    };
  }, [media, data]);

  // Redraw chapter bands when the analysis changes.
  useEffect(() => {
    if (regions.current && ws.current && ws.current.getDuration() > 0)
      chapterRegions.current = drawChapters(regions.current, chapters, chapterRegions.current);
    requestAnimationFrame(() => fitChapterLabels(container.current));
  }, [chapters]);

  // Redraw note pins when notes are added, moved, recolored or deleted.
  useEffect(() => {
    if (regions.current && ws.current && ws.current.getDuration() > 0)
      noteRegions.current = drawNotes(regions.current, notes, noteRegions.current);
  }, [notes]);

  // Recolor on theme change.
  useEffect(() => {
    const id = requestAnimationFrame(() =>
      ws.current?.setOptions({
        waveColor: cssVar("--wave"),
        progressColor: cssVar("--wave-progress"),
        cursorColor: cssVar("--accent"),
      }),
    );
    return () => cancelAnimationFrame(id);
  }, [dark]);

  // Seeking by clicking the wave is mouse-only (keyboard users have the arrow keys), but the
  // chapter labels and note pins inside are real buttons, so the group stays exposed.
  return (
    <div className="w-full">
      <div ref={container} className="w-full" role="group" aria-label="Waveform: chapters and notes" />
      {/* Who-speaks-when only while speakers are in focus (their panel, or a speaker filter): the
          player already carries chapters and notes, and the names sit above the transcript. */}
      {showSpeakers && <SpeakerStrip turns={turns} speakers={speakers} duration={data.durationSec} />}
    </div>
  );
}
