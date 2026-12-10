import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal, flushSync } from "react-dom";
import { ChevronDown, ChevronLeft, ChevronUp, Crosshair, Highlighter, PanelRight, Search, StickyNote, Tag as TagIcon, X } from "lucide-react";
import { api } from "../../lib/api";
import { formatTime, formatTimeRange, pluralize } from "../../lib/format";
import { layoutNotes, spanOfSegments } from "../../lib/notes";
import { findActiveIndex } from "../../lib/segments";
import { nextAllowedTime, otherSpeakersIn, passesFilter } from "../../lib/speakers";
import { segmentIdsInRange } from "../../lib/selection";
import { detectDirection, findMatches } from "../../lib/text";
import type { Chapter, Note, Segment, Speaker } from "../../lib/types";
import { isTypingTarget, shortcut } from "../../lib/platform";
import { useApp } from "../../store/app";
import { useLibrary } from "../../store/library";
import { usePlayer } from "../../store/player";
import { FONT_SIZES, useRecording } from "../../store/recording";
import { attempt, toast } from "../../store/toasts";
import { Button, IconButton } from "../ui/Button";
import { Spinner } from "../ui/misc";
import { isPageCovered } from "../ui/Dialog";
import { NoteComposer } from "../notes/NoteComposer";
import { NoteCard } from "../notes/NoteCard";
import { NO_RANGES, SegmentRow, speakerItems, type SegmentHandlers } from "./SegmentRow";
import {
  cancelFixTranscript,
  changeSpeakers,
  copyMomentLink,
  goToNote,
  revertTranscriptFixes,
  seekToSegment,
} from "./actions";
import { DecodePanel, TranscribeCta, TranscriptionErrorCard, TranscriptionProgressCard } from "./StatusPanels";
import {
  RenameSpeakerDialog,
  SpeakerFilterBar,
  SpeakersPanel,
  SpeakersToggle,
  sentenceMenu,
  startDetection,
  useAutoDetectSpeakers,
  useSpeakerModelReady,
} from "./SpeakersBar";
import { ContextMenu, type MenuPoint } from "../ui/Menu";
import { CHUNK, scrollBehaviorFor, useChunkWindow } from "./chunkWindow";

function FindBar({
  query,
  setQuery,
  count,
  index,
  step,
  onClose,
}: {
  query: string;
  setQuery: (q: string) => void;
  count: number;
  index: number;
  step: (d: 1 | -1) => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLInputElement>(null);
  const focusNonce = useRecording((s) => s.findOpen);
  useEffect(() => {
    ref.current?.focus();
    ref.current?.select();
  }, [focusNonce]);
  return (
    <div className="flex items-center gap-2 border-b border-line bg-surface px-4 py-2" role="search">
      <Search className="size-3.5 shrink-0 text-faint" />
      <input
        ref={ref}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            step(e.shiftKey ? -1 : 1);
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onClose();
          }
        }}
        placeholder="Find in transcript…"
        aria-label="Find in transcript"
        dir="auto"
        className="h-7 min-w-0 flex-1 bg-transparent font-fa text-[13.5px] outline-none placeholder:font-sans placeholder:text-faint"
      />
      <span className="shrink-0 text-[12px] text-muted tabular-nums" aria-live="polite">
        {query.trim() ? (count ? `${index + 1} / ${count}` : "No matches") : ""}
      </span>
      <IconButton label="Previous match (Shift+Enter)" size="xs" onClick={() => step(-1)} disabled={!count}>
        <ChevronUp className="size-4" />
      </IconButton>
      <IconButton label="Next match (Enter)" size="xs" onClick={() => step(1)} disabled={!count}>
        <ChevronDown className="size-4" />
      </IconButton>
      <IconButton label="Close find (Esc)" size="xs" onClick={onClose}>
        <X className="size-4" />
      </IconButton>
    </div>
  );
}

function TagBar({ name, ids, onClose }: { name: string; ids: number[]; onClose: () => void }) {
  const [pos, setPos] = useState(-1);
  useEffect(() => setPos(-1), [name]);
  const step = (d: 1 | -1) => {
    if (!ids.length) return;
    const next = pos < 0 ? (d === 1 ? 0 : ids.length - 1) : (pos + d + ids.length) % ids.length;
    setPos(next);
    seekToSegment(ids[next], true);
  };
  return (
    <div className="flex items-center gap-2 border-b border-line bg-ok-soft/60 px-4 py-2 text-[12.5px]">
      <TagIcon className="size-3.5 shrink-0 text-ok" />
      <span className="text-muted">Topic</span>
      <span className="truncate font-medium" dir="auto">
        {name}
      </span>
      <span className="text-muted tabular-nums">
        · {pos >= 0 ? `${pos + 1} of ${ids.length}` : pluralize(ids.length, "moment")}
      </span>
      <div className="ml-auto flex items-center gap-1">
        <IconButton label="Previous moment" size="xs" onClick={() => step(-1)} disabled={!ids.length}>
          <ChevronUp className="size-4" />
        </IconButton>
        <IconButton label="Next moment" size="xs" onClick={() => step(1)} disabled={!ids.length}>
          <ChevronDown className="size-4" />
        </IconButton>
        <IconButton label="Clear topic" size="xs" onClick={onClose}>
          <X className="size-4" />
        </IconButton>
      </div>
    </div>
  );
}

function ChapterHeading({ chapter, first }: { chapter: Chapter; first: boolean }) {
  return (
    <div className={first ? "px-3 pt-2 pb-1.5" : "px-3 pt-7 pb-1.5"} dir={detectDirection(chapter.title)}>
      <button
        type="button"
        onClick={() => usePlayer.getState().seek(chapter.start, true)}
        className="group flex w-full items-baseline gap-2 text-start"
        title="Play this chapter"
        // Chapters are reachable from the waveform and Summary; keep the transcript one Tab stop.
        tabIndex={-1}
      >
        <span className="text-[15px] font-semibold group-hover:text-accent">{chapter.title}</span>
        <span className="shrink-0 text-[11.5px] text-faint tabular-nums" dir="ltr">
          {formatTime(chapter.start)}
        </span>
      </button>
      {chapter.summary && (
        <p className="mt-0.5 text-[12.5px] text-muted">{chapter.summary}</p>
      )}
    </div>
  );
}

interface FixHover {
  original: string;
  removed: boolean;
  x: number;
  top: number;
  bottom: number;
}

/** What speech recognition heard, shown while hovering an AI-fixed word inside `container`. */
function FixTooltip({ container }: { container: React.RefObject<HTMLElement | null> }) {
  const [hover, setHover] = useState<FixHover | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const el = container.current;
    if (!el) return;
    let current: HTMLElement | null = null;
    const show = (mark: HTMLElement | null) => {
      if (mark === current) return;
      current = mark;
      if (!mark) return setHover(null);
      const r = mark.getBoundingClientRect();
      setHover({
        original: mark.dataset.fixOriginal ?? "",
        removed: mark.classList.contains("fix-removed"),
        x: r.left + r.width / 2,
        top: r.top,
        bottom: r.bottom,
      });
    };
    const over = (e: MouseEvent) => show((e.target as Element).closest<HTMLElement>("[data-fix-original]"));
    const hide = () => show(null);
    el.addEventListener("mouseover", over);
    el.addEventListener("mouseleave", hide);
    el.addEventListener("scroll", hide, { passive: true });
    return () => {
      el.removeEventListener("mouseover", over);
      el.removeEventListener("mouseleave", hide);
      el.removeEventListener("scroll", hide);
    };
  }, [container]);

  // Center on the word, kept inside the window.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || !hover) return;
    const w = el.offsetWidth;
    el.style.left = `${Math.min(Math.max(hover.x - w / 2, 8), window.innerWidth - w - 8)}px`;
  }, [hover]);

  if (!hover) return null;
  const above = hover.top > 80;
  const label = hover.removed
    ? "Removed by the AI fix"
    : hover.original
      ? "Speech recognition heard"
      : "Added by the AI fix";
  return createPortal(
    <div
      ref={ref}
      role="tooltip"
      className="pointer-events-none fixed z-50 max-w-sm rounded-lg border border-line bg-surface px-2.5 py-1.5 shadow-pop"
      style={{ top: above ? hover.top - 6 : hover.bottom + 6, transform: above ? "translateY(-100%)" : undefined }}
    >
      <div className="text-[11px] font-medium text-faint">{label}</div>
      {hover.original && (
        <div dir="auto" className="font-fa text-[14px] leading-relaxed text-fg">
          {hover.original}
        </div>
      )}
    </div>,
    document.body,
  );
}

/** Progress of a running AI fix, with a stop button. Fixes start from the Analyze button. */
function FixProgress({ recordingId }: { recordingId: string }) {
  const fixing = useLibrary((s) => s.fixing[recordingId]);
  if (!fixing) return null;
  return (
    <span className="flex items-center gap-1 text-[12px] text-muted" aria-live="polite">
      <Spinner className="size-3.5" />
      <span className="tabular-nums">Fixing{fixing.total ? ` ${fixing.done}/${fixing.total}` : "…"}</span>
      <IconButton label="Stop fixing (keeps the corrections made so far)" size="xs" onClick={() => void cancelFixTranscript(recordingId)}>
        <X className="size-3.5" />
      </IconButton>
    </span>
  );
}

/** Scroll so the span from `top` to `bottom` is visible: centered when it fits, else its start near the top. */
function scrollSpanIntoView(container: HTMLElement, top: Element, bottom: Element): void {
  const cr = container.getBoundingClientRect();
  const t = top.getBoundingClientRect().top;
  const b = bottom.getBoundingClientRect().bottom;
  const span = b - t;
  const offset = span < cr.height * 0.8 ? (cr.height - span) / 2 : cr.height * 0.12;
  container.scrollTo({ top: container.scrollTop + (t - cr.top) - offset, behavior: scrollBehaviorFor(container, top) });
}

/** Wraps note cards and composers so they line up with the sentence text column. */
function NoteSlot({ children }: { children: React.ReactNode }) {
  return <div className="ps-[4.25rem] pe-3 pt-1 pb-2">{children}</div>;
}

interface SelectionAction {
  /** Sentences the selection touches. */
  ids: number[];
}

const NO_IDS: number[] = [];

export function Transcript() {
  const detail = useRecording((s) => s.detail);
  const fontSize = useRecording((s) => s.fontSize);
  const setFontSize = useRecording((s) => s.setFontSize);
  const findOpen = useRecording((s) => s.findOpen);
  const setFindOpen = useRecording((s) => s.setFindOpen);
  const selectedTag = useRecording((s) => s.selectedTag);
  const selectTag = useRecording((s) => s.selectTag);
  const reveal = useRecording((s) => s.reveal);
  const noteDraft = useRecording((s) => s.noteDraft);
  const noteEditor = useRecording((s) => s.noteEditor);
  const noteReveal = useRecording((s) => s.noteReveal);
  const highlightFixes = useRecording((s) => s.highlightFixes);
  const setHighlightFixes = useRecording((s) => s.setHighlightFixes);
  const speakerFilter = useRecording((s) => s.speakerFilter);
  const skipHidden = useRecording((s) => s.skipHidden);
  const speakersPanel = useRecording((s) => s.speakersPanel);
  const follow = usePlayer((s) => s.follow);
  const playing = usePlayer((s) => s.playing);

  const recording = detail!.recording;
  const segments = detail!.segments;
  const analysis = detail!.analysis;
  const notes = detail!.notes;
  const speakers = detail!.speakers;
  const turns = detail!.speakerTurns;

  const activeIndex = usePlayer((s) => findActiveIndex(segments, s.time));
  const scrollRef = useRef<HTMLDivElement>(null);
  const [editingId, setEditingId] = useState<number | null>(null);
  /** The open sentence menu; `speakers` swaps it for the list of speakers to reassign to. */
  const [rowMenu, setRowMenu] = useState<{ seg: Segment; at: MenuPoint; fromKeyboard: boolean; speakers?: boolean } | null>(null);
  const rowMenuRef = useRef(rowMenu);
  rowMenuRef.current = rowMenu;
  const [renamingSpeaker, setRenamingSpeaker] = useState<Speaker | null>(null);
  const speakerModelReady = useSpeakerModelReady();
  const [suspended, setSuspended] = useState(false);
  const [flashId, setFlashId] = useState<number | null>(null);
  const [query, setQuery] = useState("");
  const [findIdx, setFindIdx] = useState(0);
  const contentRef = useRef<HTMLDivElement>(null);
  const [flashNoteId, setFlashNoteId] = useState<string | null>(null);
  const [selAction, setSelAction] = useState<SelectionAction | null>(null);
  /** Sentence that holds the transcript's single Tab stop (the last one focused). */
  const [rovingId, setRovingId] = useState<number | null>(null);

  const noteLayout = useMemo(() => layoutNotes(segments, notes), [segments, notes]);
  const noteLayoutRef = useRef(noteLayout);
  noteLayoutRef.current = noteLayout;
  // Typing a note while follow-along scrolls the composer away would be maddening. A ref, so
  // closing the composer doesn't itself trigger a jump back to the playhead.
  const composing = useRef(false);
  composing.current = (noteDraft != null && noteDraft.anchorSegmentId != null) || noteEditor?.where === "transcript";

  const hasText = segments.length > 0;
  useAutoDetectSpeakers(recording.id, recording.status === "ready" && hasText, speakers.length > 0);
  const fixedCount = useMemo(() => segments.filter((s) => s.originalText != null).length, [segments]);
  const dir = useMemo(
    () => (hasText ? detectDirection(segments.slice(0, 8).map((s) => s.text).join(" ")) : "ltr"),
    // Direction only needs to be computed once, when text first appears.
    [hasText],
  );

  const chapterById = useMemo(() => {
    const m = new Map<number, Chapter>();
    for (const c of analysis?.chapters ?? []) m.set(c.startSegment, c);
    return m;
  }, [analysis]);

  const tag = analysis?.tags.find((t) => t.name === selectedTag) ?? null;
  const tagged = useMemo(() => new Set(tag?.segments ?? []), [tag]);
  const tagIds = useMemo(() => [...tagged].sort((a, b) => a - b), [tagged]);

  // ---- speaker filter
  const shown = useMemo(() => {
    if (!speakerFilter) return null;
    return new Set(segments.filter((s) => passesFilter(s, speakerFilter)).map((s) => s.id));
  }, [segments, speakerFilter]);
  const speakerById = useMemo(() => new Map(speakers.map((s) => [s.id, s])), [speakers]);
  const alsoSpeaking = useMemo(() => {
    const m = new Map<number, number[]>();
    if (!turns.length) return m;
    for (const seg of segments) {
      const other = otherSpeakersIn(seg, turns);
      if (other.length) m.set(seg.id, other);
    }
    return m;
  }, [segments, turns]);

  // play only the sentences shown: jump over the hidden ones
  useEffect(() => {
    if (!shown || !skipHidden) return;
    return usePlayer.subscribe((p, prev) => {
      if (!p.playing || p.time === prev.time) return;
      const next = nextAllowedTime(segments, (s) => shown.has(s.id), p.time);
      if (next === null) p.pause();
      else if (next > p.time + 0.25) p.seek(next);
    });
  }, [segments, shown, skipHidden]);

  // ---- find in transcript (within the speakers shown)
  const q = findOpen ? query.trim() : "";
  const matches = useMemo(() => {
    const perSeg = new Map<number, [number, number][]>();
    const flat: { segId: number; range: number }[] = [];
    if (!q) return { perSeg, flat };
    for (const seg of segments) {
      if (shown && !shown.has(seg.id)) continue;
      const m = findMatches(seg.text, q);
      if (!m.length) continue;
      perSeg.set(seg.id, m);
      m.forEach((_, range) => flat.push({ segId: seg.id, range }));
    }
    return { perSeg, flat };
  }, [segments, q, shown]);

  useEffect(() => setFindIdx(0), [q]);
  const current = matches.flat[Math.min(findIdx, matches.flat.length - 1)];

  useEffect(() => {
    const c = scrollRef.current;
    const row = current && c?.querySelector(`[data-seg-id="${current.segId}"]`);
    if (c && row) row.scrollIntoView({ block: "center", behavior: scrollBehaviorFor(c, row) });
  }, [current]);

  const stepFind = useCallback(
    (d: 1 | -1) => {
      const n = matches.flat.length;
      if (n) setFindIdx((i) => (i + d + n) % n);
    },
    [matches.flat.length],
  );

  // ---- follow along
  useEffect(() => {
    if (!follow || suspended || composing.current || activeIndex < 0) return;
    const c = scrollRef.current;
    const row = c?.querySelector<HTMLElement>(`[data-seg-index="${activeIndex}"]`);
    if (!c || !row) return;
    const cr = c.getBoundingClientRect();
    const rr = row.getBoundingClientRect();
    if (rr.top < cr.top + cr.height * 0.12 || rr.bottom > cr.top + cr.height * 0.72) {
      c.scrollTo({ top: c.scrollTop + (rr.top - cr.top) - cr.height * 0.3, behavior: scrollBehaviorFor(c, row) });
    }
  }, [activeIndex, follow, suspended]);

  const onUserScroll = () => {
    if (follow && playing && !suspended) setSuspended(true);
  };

  // ---- reveal requests (citations, search results, topics)
  useEffect(() => {
    if (!reveal) return;
    const c = scrollRef.current;
    const row = c?.querySelector(`[data-seg-id="${reveal.segmentId}"]`);
    if (c && row) row.scrollIntoView({ block: "center", behavior: scrollBehaviorFor(c, row) });
    setSuspended(false);
    setFlashId(reveal.segmentId);
    const t = setTimeout(() => setFlashId(null), 1400);
    return () => clearTimeout(t);
  }, [reveal]);

  // ---- note reveal requests (Notes tab, waveform pins, library Notes page)
  useEffect(() => {
    if (!noteReveal) return;
    const c = scrollRef.current;
    if (!c) return;
    const card = c.querySelector(`[data-note-id="${CSS.escape(noteReveal.noteId)}"]`);
    const firstId = noteLayoutRef.current.firstSegment.get(noteReveal.noteId);
    const first = firstId != null ? c.querySelector(`[data-seg-id="${firstId}"]`) : null;
    const top = first ?? card;
    if (top) scrollSpanIntoView(c, top, card ?? top);
    setSuspended(false);
    setFlashNoteId(noteReveal.noteId);
    const t = setTimeout(() => setFlashNoteId(null), 1400);
    return () => clearTimeout(t);
  }, [noteReveal]);

  // ---- "Add note" for a text selection (mouse or keyboard)
  /** Show the "Add note" bar for the current text selection (or hide it). */
  const updateSelAction = useCallback(() => {
    // Let the browser settle the selection first.
    requestAnimationFrame(() => {
      const content = contentRef.current;
      const sel = window.getSelection();
      if (!content || !sel || sel.isCollapsed || !sel.rangeCount) return setSelAction(null);
      const range = sel.getRangeAt(0);
      if (!content.contains(range.commonAncestorContainer)) return setSelAction(null);
      const ids = segmentIdsInRange(range, content);
      if (!ids.length) return setSelAction(null);
      setSelAction({ ids });
    });
  }, []);
  // Keyboard steps go by the transcript's order, not the page's: the sentences in between may
  // not be mounted (see chunkWindow.ts).
  const [navId, setNavId] = useState<number | null>(null);
  const idOfText = (el: HTMLElement) => Number(el.closest<HTMLElement>("[data-seg-id]")?.dataset.segId);
  const orderOf = (el: HTMLElement) => indexById.get(idOfText(el)) ?? -1;
  /** The text of the sentence shown `step` after the one of `from` (mounting it), if any. */
  const sentenceNextTo = (from: HTMLElement, step: 1 | -1): HTMLElement | null => {
    let i = orderOf(from);
    if (i < 0) return null;
    do i += step;
    while (i >= 0 && i < segments.length && shown && !shown.has(segments[i].id));
    const seg = segments[i];
    if (!seg) return null;
    flushSync(() => setNavId(seg.id));
    return contentRef.current?.querySelector<HTMLElement>(`[data-seg-id="${seg.id}"] [data-seg-text]`) ?? null;
  };
  /** On a focused sentence: Up/Down move between sentences, Shift+Up/Down select whole ones. */
  const onContentKeyDown = (e: React.KeyboardEvent) => {
    if (e.ctrlKey || e.metaKey || e.altKey || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
    const content = contentRef.current;
    const here = (e.target as HTMLElement).closest<HTMLElement>("[data-seg-text]");
    const sel = window.getSelection();
    if (!content || !here || !sel) return;
    e.preventDefault();
    const down = e.key === "ArrowDown";
    if (!e.shiftKey) {
      // Up/Down move between sentences; the transcript is a single Tab stop.
      const next = sentenceNextTo(here, down ? 1 : -1);
      if (next) {
        next.focus({ preventScroll: true });
        next.scrollIntoView({ block: "nearest" });
      }
      return;
    }
    const textOf = (n: Node | null) => (n instanceof Element ? n : n?.parentElement)?.closest<HTMLElement>("[data-seg-text]") ?? null;
    const end = (el: HTMLElement) => [el, el.childNodes.length] as const;
    const anchor = textOf(sel.anchorNode);
    const focus = textOf(sel.focusNode);
    let target: HTMLElement;
    if (sel.isCollapsed || !anchor || !focus || !content.contains(anchor)) {
      // Start by selecting the focused sentence itself.
      target = here;
      sel.setBaseAndExtent(here, 0, ...end(here));
    } else {
      target = sentenceNextTo(focus, down ? 1 : -1) ?? focus;
      if (orderOf(target) >= orderOf(anchor)) sel.setBaseAndExtent(anchor, 0, ...end(target));
      else sel.setBaseAndExtent(anchor, anchor.childNodes.length, target, 0);
    }
    target.focus({ preventScroll: true });
    target.scrollIntoView({ block: "nearest" });
    updateSelAction();
  };

  const onContentMouseUp = (e: React.MouseEvent) => {
    if ((e.target as HTMLElement).closest("[data-note-ui], [data-selection-action]")) return;
    updateSelAction();
  };
  useEffect(() => {
    const onKeyUp = (e: KeyboardEvent) => {
      const selecting = e.shiftKey || e.key === "Shift" || ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a");
      if (selecting && !isTypingTarget(e.target)) updateSelAction();
    };
    window.addEventListener("keyup", onKeyUp);
    return () => window.removeEventListener("keyup", onKeyUp);
  }, [updateSelAction]);

  useEffect(() => {
    if (!selAction) return;
    const onChange = () => {
      const sel = window.getSelection();
      if (!sel || sel.isCollapsed) setSelAction(null);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setSelAction(null);
    };
    document.addEventListener("selectionchange", onChange);
    window.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("selectionchange", onChange);
      window.removeEventListener("keydown", onKey);
    };
  }, [selAction]);

  useEffect(() => setSelAction(null), [segments]);

  // While text is selected in the transcript (also mid-drag, before there is a selection
  // action), chunks stay mounted, and so does every chunk between the selection's ends (a
  // Shift+click after a scrollbar jump skips them), so the selection keeps all its text.
  const [selecting, setSelecting] = useState(false);
  /** First and last chunk the selection covers. */
  const [selChunks, setSelChunks] = useState<readonly [number, number] | null>(null);
  /** Every chunk mounted, for select all (until the selection goes). */
  const [mountAll, setMountAll] = useState(false);
  const chunkCountRef = useRef(0);
  useEffect(() => {
    const chunkAt = (n: Node) => {
      const c = (n instanceof Element ? n : n.parentElement)?.closest<HTMLElement>("[data-chunk]");
      return c ? Number(c.dataset.chunk) : null;
    };
    const onChange = () => {
      const sel = window.getSelection();
      const content = contentRef.current;
      const range = sel && !sel.isCollapsed && sel.rangeCount > 0 ? sel.getRangeAt(0) : null;
      const on = !!range && !!content && range.intersectsNode(content);
      setSelecting(on);
      if (!on) {
        setMountAll(false);
        setSelChunks(null);
        return;
      }
      // An end outside the chunks (in a note around them, or outside the transcript) covers the
      // chunks on its inner side, if any.
      const chunks = content.querySelectorAll("[data-chunk]");
      const first = chunks[0];
      const last = chunks[chunks.length - 1];
      const ahead = (n: Node, el: Node | undefined) => !!el && (n === el || !!(n.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING));
      const behind = (n: Node, el: Node | undefined) =>
        !!el && (n === el || !!(n.compareDocumentPosition(el) & (Node.DOCUMENT_POSITION_PRECEDING | Node.DOCUMENT_POSITION_CONTAINED_BY)));
      const lo = chunkAt(range.startContainer) ?? (ahead(range.startContainer, first) ? 0 : null);
      const hi = chunkAt(range.endContainer) ?? (behind(range.endContainer, last) ? chunkCountRef.current - 1 : null);
      const next = lo != null && hi != null && lo <= hi ? ([lo, hi] as const) : null;
      setSelChunks((prev) => (prev && next && prev[0] === next[0] && prev[1] === next[1] ? prev : next));
    };
    // Select all would leave out the sentences that aren't mounted: mount them all first.
    const onKeyDown = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.key.toLowerCase() !== "a" || !contentRef.current) return;
      if (isTypingTarget(e.target) || isPageCovered()) return;
      e.preventDefault();
      flushSync(() => setMountAll(true));
      window.getSelection()?.selectAllChildren(document.body);
    };
    document.addEventListener("selectionchange", onChange);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("selectionchange", onChange);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  const tabStopId =
    rovingId != null && segments.some((x) => x.id === rovingId) ? rovingId : segments[Math.max(0, activeIndex)]?.id;
  const selSpan = selAction && spanOfSegments(segments, selAction.ids);

  // ---- mount only the chunks of sentences near the view (see chunkWindow.ts)
  const indexById = useMemo(() => new Map(segments.map((s, i) => [s.id, i])), [segments]);
  /** Note id → the sentence its card follows. */
  const noteAnchor = useMemo(() => {
    const m = new Map<string, number>();
    for (const [segId, list] of noteLayout.after) for (const n of list) m.set(n.id, segId);
    return m;
  }, [noteLayout]);
  const chunkOf = (segId: number | null | undefined) => {
    const i = segId == null ? undefined : indexById.get(segId);
    return i == null ? -1 : Math.floor(i / CHUNK);
  };
  const chunkCount = Math.ceil(segments.length / CHUNK);
  chunkCountRef.current = chunkCount;
  const chunkRows = useMemo(() => {
    const rows = new Array<number>(Math.ceil(segments.length / CHUNK)).fill(0);
    segments.forEach((seg, i) => {
      if (!shown || shown.has(seg.id)) rows[Math.floor(i / CHUNK)]++;
    });
    return rows;
  }, [segments, shown]);
  const chunks = useChunkWindow(
    scrollRef,
    chunkCount,
    [
      activeIndex >= 0 ? Math.floor(activeIndex / CHUNK) : -1,
      chunkOf(tabStopId),
      chunkOf(editingId),
      chunkOf(rowMenu?.seg.id),
      chunkOf(flashId),
      chunkOf(current?.segId),
      chunkOf(reveal?.segmentId),
      chunkOf(noteDraft?.anchorSegmentId),
      noteReveal ? chunkOf(noteLayout.firstSegment.get(noteReveal.noteId)) : -1,
      noteReveal ? chunkOf(noteAnchor.get(noteReveal.noteId)) : -1,
      noteEditor?.where === "transcript" ? chunkOf(noteAnchor.get(noteEditor.id)) : -1,
      chunkOf(selAction?.ids[0]),
      chunkOf(selAction?.ids[selAction.ids.length - 1]),
      chunkOf(navId),
      ...(selChunks ? Array.from({ length: selChunks[1] - selChunks[0] + 1 }, (_, j) => selChunks[0] + j) : []),
    ],
    !!selAction || selecting,
    mountAll,
    `${fontSize}|${speakerFilter ? JSON.stringify(speakerFilter) : ""}|${highlightFixes}`,
    fontSize / 16,
  );
  const renderRow = (seg: Segment, i: number) => {
    if (shown && !shown.has(seg.id)) return null;
    const chapter = chapterById.get(seg.id);
    const ranges = matches.perSeg.get(seg.id) ?? NO_RANGES;
    const speaker = seg.speaker != null ? (speakerById.get(seg.speaker) ?? null) : null;
    // name the speaker when it changes (or a chapter starts)
    let prev = i - 1;
    while (shown && prev >= 0 && !shown.has(segments[prev].id)) prev--;
    const newSpeaker = !!speaker && (!!chapter || prev < 0 || segments[prev].speaker !== seg.speaker);
    return (
      <Fragment key={seg.id}>
        {chapter && <ChapterHeading chapter={chapter} first={prev < 0 && !noteLayout.before.length} />}
        <SegmentRow
          seg={seg}
          index={i}
          speaker={speaker}
          showSpeaker={newSpeaker}
          speakers={speakers}
          alsoSpeaking={alsoSpeaking.get(seg.id) ?? NO_IDS}
          active={i === activeIndex}
          tagged={tagged.has(seg.id)}
          flash={flashId === seg.id}
          findRanges={ranges}
          currentFind={current && current.segId === seg.id ? current.range : -1}
          editing={editingId === seg.id}
          setEditing={setEditingId}
          handlers={handlers}
          notes={noteLayout.bySegment.get(seg.id)}
          highlightFixes={highlightFixes}
          tabbable={seg.id === tabStopId}
          rtl={dir === "rtl"}
          menuOpen={rowMenu?.seg.id === seg.id}
        />
        {noteLayout.after.get(seg.id)?.map(renderNote)}
        {noteDraft?.anchorSegmentId === seg.id && draftComposer}
      </Fragment>
    );
  };
  const addNoteFromSelection = () => {
    const span = selAction && spanOfSegments(segments, selAction.ids);
    setSelAction(null);
    window.getSelection()?.removeAllRanges();
    if (span) useRecording.getState().startNote({ start: span.start, end: span.end, anchorSegmentId: span.lastId });
  };

  // N: add a note to the selected text, or else to the sentence that's playing.
  const noteKey = useRef<() => void>(() => {});
  noteKey.current = () => {
    if (selAction) return addNoteFromSelection();
    const focused = (document.activeElement as HTMLElement | null)?.closest?.("[data-seg-id]")?.getAttribute("data-seg-id");
    const seg =
      (focused != null ? segments.find((x) => String(x.id) === focused) : undefined) ?? segments[activeIndex >= 0 ? activeIndex : 0];
    if (seg) useRecording.getState().startNote({ start: seg.start, end: seg.end, anchorSegmentId: seg.id });
  };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.key.toLowerCase() !== "n" || e.ctrlKey || e.metaKey || e.altKey) return;
      if (isTypingTarget(e.target) || isPageCovered()) return;
      e.preventDefault();
      noteKey.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const handlers = useMemo<SegmentHandlers>(
    () => ({
      play: (seg: Segment) => {
        setSuspended(false);
        usePlayer.getState().seek(seg.start + 0.001, true);
      },
      copy: (seg: Segment) => {
        const sel = window.getSelection()?.toString().trim();
        const text = sel || seg.text;
        navigator.clipboard
          .writeText(text)
          .then(() => toast.success("Copied to clipboard"))
          .catch((e) => toast.error("Couldn't copy", e));
      },
      related: (seg: Segment) => void useRecording.getState().findRelated(seg),
      save: async (seg: Segment, text: string) => {
        const id = useRecording.getState().id;
        if (!id) return false;
        const updated = await attempt("Couldn't save the edit", () => api.updateSegmentText(id, seg.id, text));
        if (!updated) return false;
        useRecording.getState().replaceSegment(updated);
        toast.success("Sentence updated");
        return true;
      },
      addNote: (seg: Segment) =>
        useRecording.getState().startNote({ start: seg.start, end: seg.end, anchorSegmentId: seg.id }),
      copyLink: (seg: Segment) => {
        const id = useRecording.getState().id;
        if (id) copyMomentLink(id, seg.id);
      },
      restoreOriginal: (seg: Segment) => {
        const id = useRecording.getState().id;
        if (id) void revertTranscriptFixes(id, [seg.id]);
      },
      focus: (seg: Segment) => setRovingId(seg.id),
      renameSpeaker: (speaker: Speaker) => setRenamingSpeaker(speaker),
      setSpeaker: (seg: Segment, speaker: number | null) => {
        const id = useRecording.getState().id;
        if (id)
          void changeSpeakers(id, "Couldn't change the speaker", () => api.setSegmentSpeaker(id, seg.id, speaker));
      },
      contextMenu: (seg: Segment, at: MenuPoint, fromKeyboard = false) => setRowMenu({ seg, at, fromKeyboard }),
    }),
    [],
  );
  /** From the speaker list back to the sentence menu (a new `at` re-measures and re-focuses it). */
  // (read from the ref: choosing "Back" closes the menu first, in the same tick)
  const rowMenuBack = () => {
    const m = rowMenuRef.current;
    if (m) setRowMenu({ ...m, at: { ...m.at }, speakers: false });
  };
  const closeRowMenu = useCallback((reason?: "tab") => {
    const m = rowMenuRef.current;
    setRowMenu(null);
    // Opened from the keyboard, or left with Tab: give focus back to the sentence (an action may move it on).
    if (m && (m.fromKeyboard || reason === "tab")) document.querySelector<HTMLElement>(`[data-seg-id="${m.seg.id}"] [data-seg-text]`)?.focus();
  }, []);

  const renderNote = (note: Note) => {
    const store = useRecording.getState();
    if (noteEditor?.id === note.id && noteEditor.where === "transcript") {
      return (
        <NoteSlot key={note.id}>
          <NoteComposer
            editing
            start={note.start}
            end={note.end}
            initialBody={noteEditor.body ?? note.body}
            initialColor={noteEditor.color !== undefined ? noteEditor.color : note.color}
            onSave={(body, color) => void store.saveEdit(note.id, { start: note.start, end: note.end, body, color })}
            onCancel={() => store.editNote(null)}
          />
        </NoteSlot>
      );
    }
    return (
      <NoteSlot key={note.id}>
        <NoteCard
          note={note}
          clamp="line"
          flash={flashNoteId === note.id}
          onPlay={() => goToNote(note)}
          onEdit={() => store.editNote({ id: note.id, where: "transcript" })}
          onDelete={() => void store.deleteNote(note.id)}
        />
      </NoteSlot>
    );
  };

  const draftComposer = noteDraft && noteDraft.anchorSegmentId != null && (
    <NoteSlot>
      <NoteComposer
        start={noteDraft.start}
        end={noteDraft.end}
        initialBody={noteDraft.body}
        initialColor={noteDraft.color ?? null}
        onSave={(body, color) => void useRecording.getState().saveDraft(body, color)}
        onCancel={() => useRecording.getState().cancelNote()}
      />
    </NoteSlot>
  );

  const panelHidden = useApp((s) => s.panelHidden);
  const togglePanel = useApp((s) => s.togglePanel);
  const fontIdx = FONT_SIZES.indexOf(fontSize as (typeof FONT_SIZES)[number]);
  const running = recording.status === "queued" || recording.status === "transcribing";

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <div className="flex h-10 shrink-0 items-center gap-2 border-b border-line px-4">
        <span className="text-[12.5px] font-medium">Transcript</span>
        {hasText && <span className="text-[12px] text-faint">{pluralize(segments.length, "sentence")}</span>}
        {fixedCount > 0 && (
          <span className="text-[12px] text-faint" title="Sentences corrected by the AI fix">
            · {fixedCount} fixed
          </span>
        )}
        <div className="ml-auto flex items-center gap-0.5">
          {hasText && recording.status === "ready" && (
            <SpeakersToggle recordingId={recording.id} count={speakers.filter((s) => s.segmentCount > 0).length} />
          )}
          {hasText && <FixProgress recordingId={recording.id} />}
          {fixedCount > 0 && (
            <IconButton
              label={highlightFixes ? "Hide AI fix highlights" : "Highlight AI fixes"}
              size="sm"
              active={highlightFixes}
              onClick={() => setHighlightFixes(!highlightFixes)}
            >
              <Highlighter className="size-3.5" />
            </IconButton>
          )}
          {hasText && <div className="mx-1 h-4 w-px bg-line" />}
          <IconButton
            label={`Find in transcript (${shortcut("F")})`}
            size="sm"
            active={findOpen}
            onClick={() => setFindOpen(!findOpen)}
            disabled={!hasText}
          >
            <Search className="size-3.5" />
          </IconButton>
          <div className="mx-1 h-4 w-px bg-line" />
          <IconButton
            label="Smaller text"
            size="sm"
            onClick={() => setFontSize(FONT_SIZES[Math.max(0, fontIdx - 1)])}
            disabled={fontIdx <= 0}
          >
            <span className="text-[11px] font-semibold">A−</span>
          </IconButton>
          <IconButton
            label="Larger text"
            size="sm"
            onClick={() => setFontSize(FONT_SIZES[Math.min(FONT_SIZES.length - 1, fontIdx + 1)])}
            disabled={fontIdx >= FONT_SIZES.length - 1}
          >
            <span className="text-[13px] font-semibold">A+</span>
          </IconButton>
          <div className="mx-1 h-4 w-px bg-line" />
          <IconButton label={panelHidden ? "Show side panel" : "Hide side panel"} size="sm" active={!panelHidden} onClick={togglePanel}>
            <PanelRight className="size-3.5" />
          </IconButton>
        </div>
      </div>

      {hasText && speakersPanel && recording.status === "ready" && <SpeakersPanel recordingId={recording.id} speakers={speakers} />}
      {hasText && <SpeakerFilterBar speakers={speakers} />}
      <ContextMenu
        at={rowMenu?.at ?? null}
        onClose={closeRowMenu}
        onBack={rowMenu?.speakers ? rowMenuBack : undefined}
        label="Sentence"
        items={
          rowMenu?.speakers
            ? [
                { key: "back", label: "Back", icon: <ChevronLeft />, onSelect: rowMenuBack },
                "separator" as const,
                ...speakerItems(rowMenu.seg, speakers.filter((s) => s.segmentCount > 0), handlers),
              ]
            : rowMenu
            ? sentenceMenu({
                seg: rowMenu.seg,
                speakers: speakers.filter((s) => s.segmentCount > 0),
                filter: speakerFilter,
                handlers,
                edit: () => setEditingId(rowMenu.seg.id),
                // a new `at` object re-measures and re-focuses the menu for its new contents
                reassign: () => setRowMenu({ ...rowMenu, at: { ...rowMenu.at }, speakers: true }),
                detect:
                  recording.status === "ready" && !useLibrary.getState().speakerProgress[recording.id]
                    ? () => startDetection(recording.id, speakerModelReady)
                    : null,
              })
            : []
        }
      />
      <RenameSpeakerDialog recordingId={recording.id} speaker={renamingSpeaker} onClose={() => setRenamingSpeaker(null)} />
      {findOpen && hasText && (
        <FindBar
          query={query}
          setQuery={setQuery}
          count={matches.flat.length}
          index={Math.min(findIdx, Math.max(0, matches.flat.length - 1))}
          step={stepFind}
          onClose={() => setFindOpen(false)}
        />
      )}
      {tag && <TagBar name={tag.name} ids={tagIds} onClose={() => selectTag(null)} />}

      <div
        ref={scrollRef}
        className="min-h-0 flex-1 overflow-y-auto"
        onWheel={onUserScroll}
        onTouchMove={onUserScroll}
      >
        {running && <TranscriptionProgressCard recording={recording} />}
        {recording.status === "new" && <TranscribeCta recording={recording} />}
        {recording.status === "needsDecode" && <DecodePanel recording={recording} />}
        {recording.status === "error" && !hasText && <TranscriptionErrorCard recording={recording} />}
        {recording.status === "ready" && !hasText && (
          <div className="py-16 text-center text-[13px] text-muted">No speech was detected in this recording.</div>
        )}

        {hasText && (
          <div
            ref={contentRef}
            dir={dir}
            data-selecting={selAction ? "" : undefined}
            className="relative mx-auto max-w-3xl px-4 pt-3 pb-28"
            style={{ fontSize }}
            onMouseUp={onContentMouseUp}
            onKeyDown={onContentKeyDown}
          >
            {noteLayout.before.map(renderNote)}
            {Array.from({ length: chunkCount }, (_, k) => {
              const rows = chunkRows[k];
              if (!chunks.live.has(k)) {
                return (
                  <div key={k} ref={chunks.ref(k)} data-chunk={k} data-rows={rows} style={{ height: chunks.placeholderHeight(k, rows) }} />
                );
              }
              const from = k * CHUNK;
              return (
                <div key={k} ref={chunks.ref(k)} data-chunk={k} data-rows={rows} data-live="1">
                  {segments.slice(from, from + CHUNK).map((seg, j) => renderRow(seg, from + j))}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* A footer that takes its own space while text is selected, so it never covers the text. */}
      {selAction && (
        <div
          data-selection-action
          className="flex shrink-0 items-center gap-3 border-t border-line bg-surface px-4 py-2 text-[12.5px] animate-slide-up"
        >
          <span className="min-w-0 flex-1 truncate text-muted">
            Selected {pluralize(selAction.ids.length, "sentence")}
            {selSpan && <span className="tabular-nums"> · {formatTimeRange(selSpan.start, selSpan.end)}</span>}
          </span>
          <Button
            size="sm"
            variant="primary"
            icon={<StickyNote className="size-3.5" />}
            onMouseDown={(e) => e.preventDefault()}
            onClick={addNoteFromSelection}
          >
            Add note
            <kbd className="ms-1 rounded border border-accent-fg/40 px-1 font-sans text-[11px] leading-4 text-accent-fg">N</kbd>
          </Button>
        </div>
      )}
      {suspended && follow && !selAction && (
        <button
          type="button"
          onClick={() => setSuspended(false)}
          className="absolute bottom-4 left-1/2 z-10 flex -translate-x-1/2 items-center gap-1.5 rounded-full border border-line bg-surface px-3.5 py-1.5 text-[12.5px] font-medium shadow-pop animate-slide-up hover:bg-hover"
        >
          <Crosshair className="size-3.5 text-accent" /> Back to the current sentence
        </button>
      )}
      {fixedCount > 0 && highlightFixes && <FixTooltip container={scrollRef} />}
    </div>
  );
}
