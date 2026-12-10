import { Fragment, memo, useEffect, useMemo, useRef, useState } from "react";
import clsx from "clsx";
import { Check, MoreHorizontal, Pencil, StickyNote, UserPlus, X } from "lucide-react";
import { diffFix, segmentWordRanges, type FixPiece } from "../../lib/fixes";
import { formatTime } from "../../lib/format";
import { noteColor } from "../../lib/notes";
import { findContainingIndex } from "../../lib/segments";
import { textRange } from "../../lib/selection";
import { speakerColor, speakerLabel, speakerName } from "../../lib/speakers";
import { splitByRanges } from "../../lib/text";
import type { Note, Segment, Speaker } from "../../lib/types";
import { usePlayer } from "../../store/player";
import { Menu, type MenuEntry, type MenuPoint } from "../ui/Menu";
import { textareaClass } from "../ui/misc";

export const NO_RANGES: [number, number][] = [];

export interface SegmentHandlers {
  play: (seg: Segment) => void;
  copy: (seg: Segment) => void;
  related: (seg: Segment) => void;
  save: (seg: Segment, text: string) => Promise<boolean>;
  addNote: (seg: Segment) => void;
  copyLink: (seg: Segment) => void;
  /** Put back the recognized text of an AI-fixed sentence. */
  restoreOriginal: (seg: Segment) => void;
  /** The sentence got keyboard focus (it becomes the transcript's Tab stop). */
  focus: (seg: Segment) => void;
  /** Open the rename dialog for a speaker. */
  renameSpeaker: (speaker: Speaker) => void;
  /** Give the sentence to another speaker (null = a new one). */
  setSpeaker: (seg: Segment, speaker: number | null) => void;
  /** Open the sentence's menu: right-click, its "⋯" button, or Shift+F10 (`fromKeyboard`
   *  returns focus to the sentence when the menu closes). */
  contextMenu: (seg: Segment, at: MenuPoint, fromKeyboard?: boolean) => void;
}

/** Menu items that move a sentence to another speaker. */
export function speakerItems(seg: Segment, speakers: Speaker[], handlers: Pick<SegmentHandlers, "setSpeaker">): MenuEntry[] {
  return [
    { heading: "This sentence is by" },
    ...speakers.map((s) => ({
      key: `s${s.id}`,
      label: (
        <span className="flex items-center gap-2">
          <span className="size-2 shrink-0 rounded-full" style={{ background: speakerColor(s.id) }} aria-hidden />
          <span dir="auto" className="truncate font-fa">
            {speakerLabel(s)}
          </span>
        </span>
      ),
      checked: seg.speaker === s.id,
      onSelect: () => seg.speaker !== s.id && handlers.setSpeaker(seg, s.id),
    })),
    "separator",
    { key: "new", label: "Someone else (new speaker)", icon: <UserPlus />, onSelect: () => handlers.setSpeaker(seg, null) },
  ];
}

/** The speaker's name above a sentence where the speaker changes; opens the reassign menu. */
function SpeakerTag({
  seg,
  speaker,
  speakers,
  alsoSpeaking,
  handlers,
}: {
  seg: Segment;
  speaker: Speaker;
  speakers: Speaker[];
  alsoSpeaking: number[];
  handlers: SegmentHandlers;
}) {
  return (
    <div className="flex items-center gap-2 pt-1 font-sans text-[12px] leading-5">
      <Menu
        trigger={(p) => (
          <button
            type="button"
            {...p}
            title="Rename, or change who says this sentence"
            className="inline-flex items-center gap-1.5 rounded-md px-1 -mx-1 font-semibold text-muted hover:bg-hover hover:text-fg"
          >
            {/* the color is a dot, the name stays in a readable text color */}
            <span className="size-2 shrink-0 rounded-full" style={{ background: speakerColor(speaker.id) }} aria-hidden />
            <span dir="auto" className="font-fa">
              {speakerLabel(speaker)}
            </span>
          </button>
        )}
        items={[
          { key: "rename", label: `Rename ${speakerLabel(speaker)}…`, icon: <Pencil />, onSelect: () => handlers.renameSpeaker(speaker) },
          "separator",
          ...speakerItems(seg, speakers, handlers),
        ]}
      />
      {alsoSpeaking.length > 0 && (
        <span
          dir="ltr"
          className="rounded px-1 text-[11px] leading-4 text-faint ring-1 ring-line"
          title={`Also heard in this sentence: ${alsoSpeaking.map((id) => speakerName(speakers, id)).join(", ")}`}
        >
          +{alsoSpeaking.length}
        </span>
      )}
    </div>
  );
}

// The spoken word is marked with the CSS Custom Highlight API where the webview has it: the
// text isn't touched, so a new word only repaints it. Changing the text (the span below) makes
// the webview lay out and repaint the transcript a few times a second during playback.
const wordHighlight: Highlight | null =
  typeof CSS !== "undefined" && "highlights" in CSS && typeof Highlight === "function" ? new Highlight() : null;
if (wordHighlight) CSS.highlights.set("spoken-word", wordHighlight);

/** Follow the spoken word of `seg` (shown in `textRef`) with the highlight, while `on`. */
function useSpokenWord(textRef: React.RefObject<HTMLElement | null>, seg: Segment, on: boolean, textKey: unknown) {
  useEffect(() => {
    const el = textRef.current;
    if (!on || !wordHighlight || !el) return;
    const hl = wordHighlight;
    const ranges = segmentWordRanges(seg);
    let shown: Range | null = null;
    let last = -2;
    const apply = (time: number) => {
      const wi = findContainingIndex(seg.words, time);
      if (wi === last) return;
      last = wi;
      if (shown) hl.delete(shown);
      const r = wi >= 0 ? ranges[wi] : null;
      shown = r ? textRange(el, r[0], r[1]) : null;
      if (shown) hl.add(shown);
    };
    apply(usePlayer.getState().time);
    const unsub = usePlayer.subscribe((s, prev) => {
      if (s.time !== prev.time) apply(s.time);
    });
    return () => {
      unsub();
      if (shown) hl.delete(shown);
    };
  }, [textRef, seg, on, textKey]);
}

/** Active-row text with the word being spoken highlighted (only this row re-renders per word). */
function KaraokeText({ seg }: { seg: Segment }) {
  const ranges = useMemo(() => segmentWordRanges(seg), [seg]);
  const wi = usePlayer((s) => findContainingIndex(seg.words, s.time));
  const r = wi >= 0 ? ranges[wi] : null;
  if (!r) return <>{seg.text}</>;
  return (
    <>
      {seg.text.slice(0, r[0])}
      <span className="word-active">{seg.text.slice(r[0], r[1])}</span>
      {seg.text.slice(r[1])}
    </>
  );
}

/** `text` (starting at `offset` in the sentence) with the part inside `word` highlighted. */
function withActiveWord(text: string, offset: number, word: [number, number] | null): React.ReactNode {
  const s = word ? Math.max(word[0] - offset, 0) : 0;
  const e = word ? Math.min(word[1] - offset, text.length) : 0;
  if (e <= s) return text;
  return (
    <>
      {text.slice(0, s)}
      <span className="word-active">{text.slice(s, e)}</span>
      {text.slice(e)}
    </>
  );
}

/** Sentence text with AI corrections marked; the transcript shows what was heard on hover. */
function FixText({ pieces, word = null }: { pieces: FixPiece[]; word?: [number, number] | null }) {
  let offset = 0;
  return (
    <>
      {pieces.map((p, i) => {
        const at = offset;
        offset += p.text.length;
        if (p.original === null) return <Fragment key={i}>{withActiveWord(p.text, at, word)}</Fragment>;
        return (
          <mark key={i} className={clsx(p.text ? "fix-hit" : "fix-removed", p.minor && "fix-minor")} data-fix-original={p.original}>
            {withActiveWord(p.text, at, word)}
          </mark>
        );
      })}
    </>
  );
}

/** `FixText` on the active row, following the spoken word like `KaraokeText`. */
function FixKaraokeText({ seg, pieces }: { seg: Segment; pieces: FixPiece[] }) {
  const ranges = useMemo(() => segmentWordRanges(seg), [seg]);
  const wi = usePlayer((s) => findContainingIndex(seg.words, s.time));
  return <FixText pieces={pieces} word={wi >= 0 ? ranges[wi] : null} />;
}

function FindText({ text, ranges, current }: { text: string; ranges: [number, number][]; current: number }) {
  const pieces = useMemo(() => splitByRanges(text, ranges), [text, ranges]);
  return (
    <>
      {pieces.map((p, i) =>
        p.highlighted ? (
          <mark key={i} className="find-hit" data-current={p.rangeIndex === current ? "true" : undefined}>
            {p.text}
          </mark>
        ) : (
          <span key={i}>{p.text}</span>
        ),
      )}
    </>
  );
}

function EditBox({ seg, onDone, save }: { seg: Segment; onDone: () => void; save: SegmentHandlers["save"] }) {
  const [text, setText] = useState(seg.text);
  const [busy, setBusy] = useState(false);
  const ref = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, []);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight + 2}px`;
  }, [text]);
  const commit = async () => {
    const t = text.trim();
    if (!t || t === seg.text) return onDone();
    setBusy(true);
    const ok = await save(seg, t);
    setBusy(false);
    if (ok) onDone();
  };
  return (
    <div className="flex-1">
      <textarea
        ref={ref}
        value={text}
        dir="auto"
        disabled={busy}
        aria-label="Edit sentence"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            void commit();
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onDone();
          }
        }}
        className={clsx(textareaClass, "font-fa leading-[1.9]")}
        style={{ fontSize: "inherit" }}
      />
      <div className="mt-1.5 flex items-center gap-2 text-[11.5px] text-faint">
        <button
          type="button"
          onClick={() => void commit()}
          className="inline-flex items-center gap-1 rounded-md bg-accent-solid px-2 py-1 font-medium text-accent-fg"
        >
          <Check className="size-3" /> Save
        </button>
        <button type="button" onClick={onDone} className="inline-flex items-center gap-1 rounded-md px-2 py-1 hover:bg-hover">
          <X className="size-3" /> Cancel
        </button>
        <span>Enter to save · Shift+Enter for a new line · Esc to cancel</span>
      </div>
    </div>
  );
}

export interface SegmentRowProps {
  seg: Segment;
  index: number;
  active: boolean;
  tagged: boolean;
  flash: boolean;
  findRanges: [number, number][];
  currentFind: number;
  editing: boolean;
  setEditing: (id: number | null) => void;
  handlers: SegmentHandlers;
  /** Notes covering this sentence. */
  notes?: Note[];
  /** Mark the words an AI fix changed. */
  highlightFixes: boolean;
  /** The transcript's single Tab stop (roving tabindex); ↑/↓ move between sentences. */
  tabbable: boolean;
  /** Right-to-left transcript: the row toolbar goes at the line's end (left), off the first words. */
  rtl?: boolean;
  /** Its menu is open (the menu is portalled, so hover/focus-within can't mark the row). */
  menuOpen?: boolean;
  /** Who says it (null until speakers are detected). */
  speaker?: Speaker | null;
  /** Name the speaker above the text (it changes here). */
  showSpeaker?: boolean;
  /** Speakers of the recording, for reassigning the sentence. */
  speakers?: Speaker[];
  /** Other voices heard inside the sentence. */
  alsoSpeaking?: number[];
}

/** Colored bars in the margin, one per note (up to three). */
function NoteMarkers({ notes }: { notes: Note[] }) {
  return (
    <span aria-hidden className="pointer-events-none absolute inset-y-0.5 -start-2.5 flex gap-[2px]">
      {notes.slice(0, 3).map((n) => (
        <span key={n.id} className="w-[3px] rounded-full opacity-80" style={{ background: noteColor(n.color) }} />
      ))}
    </span>
  );
}

function SegmentRowImpl({
  seg,
  index,
  active,
  tagged,
  flash,
  findRanges,
  currentFind,
  editing,
  setEditing,
  handlers,
  notes,
  highlightFixes,
  tabbable,
  rtl,
  menuOpen = false,
  speaker = null,
  showSpeaker = false,
  speakers = [],
  alsoSpeaking = [],
}: SegmentRowProps) {
  const moreRef = useRef<HTMLButtonElement | null>(null);
  const rowRef = useRef<HTMLDivElement | null>(null);
  /** The hover actions are only mounted once the row is hovered or focused: a long transcript
   *  has thousands of rows, and those buttons were most of each row's elements. */
  const [hot, setHot] = useState(false);
  const warm = () => {
    if (!hot) setHot(true);
  };
  /** The same menu as a right-click, opened under the "⋯" button. */
  const openMenu = (fromKeyboard: boolean) => {
    // (the row's corner until the actions are mounted)
    const r = (moreRef.current ?? rowRef.current)?.getBoundingClientRect();
    if (!r) return;
    // flipped up, it ends above the whole row, so the speaker name and text stay visible
    const row = rowRef.current?.getBoundingClientRect();
    // the menu is at least 220px wide; in a right-to-left row it grows leftward from the button
    handlers.contextMenu(seg, { x: rtl ? r.right - 220 : r.left, y: r.bottom + 4, flipY: (row?.top ?? r.top) - 4 }, fromKeyboard);
  };
  const hasWords = seg.words.length > 0;
  const fixPieces = useMemo(
    () => (highlightFixes && seg.originalText != null ? diffFix(seg.originalText, seg.text) : null),
    [highlightFixes, seg.originalText, seg.text],
  );
  const textRef = useRef<HTMLDivElement | null>(null);
  const karaoke = active && hasWords && !findRanges.length && !editing;
  useSpokenWord(textRef, seg, karaoke, fixPieces);
  /** The word highlight is drawn by wrapping the word (no highlight API). */
  const wrapWord = karaoke && !wordHighlight;
  const clickText = () => {
    // Don't hijack a text selection.
    const sel = window.getSelection();
    if (sel && !sel.isCollapsed && sel.toString().trim()) return;
    handlers.play(seg);
  };

  return (
    <div
      ref={rowRef}
      data-seg-index={index}
      data-seg-id={seg.id}
      onPointerEnter={warm}
      onFocus={warm}
      onContextMenu={(e) => {
        if (editing) return; // the edit box keeps the system menu (paste)
        e.preventDefault();
        handlers.contextMenu(seg, { x: e.clientX, y: e.clientY });
      }}
      className={clsx(
        "group relative flex gap-3 rounded-xl px-3 py-1.5 transition-colors duration-200",
        active ? "bg-active-row" : tagged ? "bg-ok-soft/50 hover:bg-ok-soft/80" : menuOpen ? "bg-hover/70" : "hover:bg-hover/50",
        tagged && "shadow-[inset_3px_0_0_var(--ok)] rtl:shadow-[inset_-3px_0_0_var(--ok)]",
        flash && "ring-2 ring-accent/50",
      )}
    >
      {notes && <NoteMarkers notes={notes} />}
      {/* The gutter holds everything about the sentence that isn't its text. At rest it shows the
          time; on hover or focus the time gives way, in the same spot, to note / more (clicking the
          sentence plays it), so the actions never float over the words or into the next row. */}
      <div
        className={clsx(
          "relative flex h-fit w-16 shrink-0 flex-col items-start",
          showSpeaker && speaker ? "mt-[calc(0.55em+1.5rem)]" : "mt-[0.55em]",
        )}
      >
        <button
          type="button"
          onClick={() => handlers.play(seg)}
          className={clsx(
            "text-start text-[11.5px] tabular-nums transition-opacity",
            active ? "font-medium text-accent" : "text-faint",
            !editing && "group-focus-within:opacity-0 group-hover:opacity-0 in-[[data-selecting]]:opacity-100",
            menuOpen && "opacity-0",
          )}
          aria-label={`Play from ${formatTime(seg.start)}`}
          tabIndex={-1}
          data-player-keys
          dir="ltr"
        >
          {formatTime(seg.start)}
        </button>
        {!editing && (hot || menuOpen) && (
          <div
            dir="ltr"
            className={clsx(
              "pointer-events-none absolute -top-[7px] flex items-center rounded-lg border border-line bg-surface opacity-0 shadow-card transition-opacity",
              "z-[1] group-focus-within:pointer-events-auto group-focus-within:opacity-100 group-hover:pointer-events-auto group-hover:opacity-100 in-[[data-selecting]]:hidden",
              // the open menu hangs from these actions, so they stay while it's open
              menuOpen && "pointer-events-auto opacity-100",
              rtl ? "right-0" : "left-0",
            )}
          >
            <button
              type="button"
              tabIndex={-1}
              onClick={() => handlers.addNote(seg)}
                aria-label="Add note"
                title="Add note (N)"
                className="inline-flex size-7 items-center justify-center rounded-md text-muted hover:bg-hover hover:text-fg"
              >
                <StickyNote className="size-3.5" />
              </button>
              <button
                ref={moreRef}
                type="button"
                tabIndex={-1}
                aria-haspopup="menu"
                aria-label="More actions for this sentence"
                title="More actions"
                onClick={(e) => openMenu(e.detail === 0)}
                className="inline-flex size-7 items-center justify-center rounded-md text-muted hover:bg-hover hover:text-fg"
              >
                <MoreHorizontal className="size-4" />
              </button>
          </div>
        )}
      </div>

      {editing ? (
        <EditBox seg={seg} save={handlers.save} onDone={() => setEditing(null)} />
      ) : (
        <div className="min-w-0 flex-1">
          {showSpeaker && speaker && (
            <SpeakerTag seg={seg} speaker={speaker} speakers={speakers} alsoSpeaking={alsoSpeaking} handlers={handlers} />
          )}
          <div
            role="button"
            tabIndex={tabbable ? 0 : -1}
            aria-keyshortcuts="Enter N Shift+F10"
            dir="auto"
            data-seg-text
            ref={textRef}
            data-player-keys
            onClick={clickText}
            onFocus={() => handlers.focus(seg)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                handlers.play(seg);
              } else if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
                // Sentence actions without leaving the sentence.
                e.preventDefault();
                openMenu(true);
              }
            }}
            className={clsx(
              // Focus shows as an underline-like inset bar plus tint, which hugs the row instead of boxing empty space.
              "min-w-0 flex-1 cursor-pointer font-fa leading-[1.9] outline-none focus-visible:rounded-md focus-visible:bg-accent-soft/60 focus-visible:shadow-[inset_0_-2px_0_var(--accent)]",
              active ? "text-fg" : "text-fg/85",
            )}
          >
            {findRanges.length ? (
              <FindText text={seg.text} ranges={findRanges} current={currentFind} />
            ) : fixPieces ? (
              wrapWord ? <FixKaraokeText seg={seg} pieces={fixPieces} /> : <FixText pieces={fixPieces} />
            ) : wrapWord ? (
              <KaraokeText seg={seg} />
            ) : (
              seg.text
            )}
          </div>
        </div>
      )}

    </div>
  );
}

export const SegmentRow = memo(SegmentRowImpl);
