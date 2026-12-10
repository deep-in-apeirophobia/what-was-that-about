import { startTransition, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

// A long recording has thousands of sentences, and mounting them all (tens of thousands of
// elements) made opening the transcript take seconds and kept hundreds of MB in the webview.
// The transcript is cut into chunks of sentences; only chunks near the visible part are
// mounted, the others are empty boxes of the height they had (or an estimate until they were
// seen once). Chunks the page needs in the DOM (the sentence playing, the find match, a menu, an
// open editor, the Tab stop…) are pinned and always mounted.

/** Sentences per chunk. */
export const CHUNK = 25;
/** How far above and below the visible part chunks are mounted, in px. */
const MARGIN_PX = 1600;
/** Height of a sentence row before any was measured, at the default 16px text. */
const DEFAULT_ROW_PX = 46;

export interface ChunkWindow {
  /** Chunks to mount. */
  live: ReadonlySet<number>;
  /** Ref callback for chunk `k`'s box (stable per chunk). */
  ref: (k: number) => (el: HTMLDivElement | null) => void;
  /** Height for chunk `k` while it isn't mounted (`rows`: the sentences it shows). */
  placeholderHeight: (k: number, rows: number) => number;
}

const supported = () => typeof IntersectionObserver !== "undefined" && typeof ResizeObserver !== "undefined";

/**
 * Which of `count` chunks inside the scroll container `scrollRef` to mount.
 * `pinned`: chunks that must stay mounted. `freeze`: keep every mounted chunk (e.g. while text
 * is selected, so the selection isn't cut). `all`: mount every chunk. `layoutKey`: changes when every row's height may
 * change (text size, filters), dropping the remembered heights. `fontScale`: text size / 16px,
 * for the first estimates.
 */
export function useChunkWindow(
  scrollRef: React.RefObject<HTMLElement | null>,
  count: number,
  pinned: readonly number[],
  freeze: boolean,
  all: boolean,
  layoutKey: string,
  fontScale: number,
): ChunkWindow {
  const enabled = supported();
  const [near, setNear] = useState<ReadonlySet<number>>(() => new Set([0, 1]));
  const [, setVersion] = useState(0);
  /** Chunks the observer last reported inside the margin. */
  const intersecting = useRef(new Set<number>([0, 1]));
  /** Last measured height of each chunk while it was mounted. */
  const heights = useRef(new Map<number, number>());
  /** Measured mounted chunks: height and sentence count, for estimating the others. */
  const samples = useRef(new Map<number, [number, number]>());
  const lastHeight = useRef(new WeakMap<Element, number>());
  const elements = useRef(new Map<number, HTMLDivElement>());
  const refs = useRef(new Map<number, (el: HTMLDivElement | null) => void>());
  const io = useRef<IntersectionObserver | null>(null);
  const ro = useRef<ResizeObserver | null>(null);
  const freezeRef = useRef(freeze);
  freezeRef.current = freeze;

  // New text size or filter: every height changes.
  const prevKey = useRef(layoutKey);
  if (prevKey.current !== layoutKey) {
    prevKey.current = layoutKey;
    heights.current.clear();
    samples.current.clear();
  }

  // Unfrozen: drop the chunks that scrolled away meanwhile.
  useEffect(() => {
    if (!freeze) setNear((prev) => (sameSet(prev, intersecting.current) ? prev : new Set(intersecting.current)));
  }, [freeze]);

  useLayoutEffect(() => {
    const root = scrollRef.current;
    if (!enabled || !root) return;
    const observer = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          const k = Number((e.target as HTMLElement).dataset.chunk);
          if (e.isIntersecting) intersecting.current.add(k);
          else intersecting.current.delete(k);
        }
        // A transition: React renders the chunks coming into range in small slices between
        // frames, so scrolling doesn't stutter while they mount (they mount well before showing).
        startTransition(() =>
          setNear((prev) => {
            const next = new Set(freezeRef.current ? [...prev, ...intersecting.current] : intersecting.current);
            return sameSet(prev, next) ? prev : next;
          }),
        );
      },
      { root, rootMargin: `${MARGIN_PX}px 0px` },
    );
    const resize = new ResizeObserver((entries) => {
      for (const e of entries) {
        const el = e.target as HTMLElement;
        const h = e.borderBoxSize?.[0]?.blockSize ?? el.getBoundingClientRect().height;
        const prev = lastHeight.current.get(el);
        lastHeight.current.set(el, h);
        const k = Number(el.dataset.chunk);
        if (el.dataset.live) {
          heights.current.set(k, h);
          const rows = Number(el.dataset.rows);
          if (rows > 0) samples.current.set(k, [h, rows]);
        }
        // A chunk wholly above the view changed height (it was mounted and measured, or its
        // content changed): keep what's on screen where it was.
        if (prev != null && h !== prev) {
          const top = el.getBoundingClientRect().top;
          if (top + prev <= root.getBoundingClientRect().top + 1) root.scrollTop += h - prev;
        }
      }
    });
    io.current = observer;
    ro.current = resize;
    for (const el of elements.current.values()) {
      observer.observe(el);
      resize.observe(el);
    }
    // A new width rewraps every sentence: forget the heights of chunks that aren't mounted.
    let width = root.clientWidth;
    const container = new ResizeObserver(() => {
      if (Math.abs(root.clientWidth - width) < 1) return;
      width = root.clientWidth;
      for (const k of [...heights.current.keys()]) {
        if (!elements.current.get(k)?.dataset.live) heights.current.delete(k);
      }
      setVersion((v) => v + 1);
    });
    container.observe(root);
    return () => {
      observer.disconnect();
      resize.disconnect();
      container.disconnect();
      io.current = null;
      ro.current = null;
    };
  }, [enabled, scrollRef]);

  const ref = useCallback((k: number) => {
    let cb = refs.current.get(k);
    if (!cb) {
      cb = (el: HTMLDivElement | null) => {
        const old = elements.current.get(k);
        if (old && old !== el) {
          io.current?.unobserve(old);
          ro.current?.unobserve(old);
          elements.current.delete(k);
        }
        if (el && el !== old) {
          elements.current.set(k, el);
          io.current?.observe(el);
          ro.current?.observe(el);
        }
      };
      refs.current.set(k, cb);
    }
    return cb;
  }, []);

  const pinnedKey = pinned.join(",");
  const live = useMemo(() => {
    if (!enabled || all) return new Set(Array.from({ length: count }, (_, i) => i));
    const s = new Set<number>();
    for (const k of near) if (k < count) s.add(k);
    for (const k of pinned) if (k >= 0 && k < count) s.add(k);
    return s;
    // `pinned` is compared by value (pinnedKey)
  }, [enabled, all, near, count, pinnedKey]);

  const placeholderHeight = (k: number, rows: number) => {
    const known = heights.current.get(k);
    if (known != null) return known;
    let h = 0;
    let n = 0;
    for (const [sh, sn] of samples.current.values()) {
      h += sh;
      n += sn;
    }
    return rows * (n ? h / n : DEFAULT_ROW_PX * fontScale);
  };

  return { live, ref, placeholderHeight };
}

function sameSet(a: ReadonlySet<number>, b: ReadonlySet<number>): boolean {
  if (a.size !== b.size) return false;
  for (const x of a) if (!b.has(x)) return false;
  return true;
}

/** "smooth" for a short scroll, "auto" (a jump) for one across much of a long transcript, where a
 *  smooth scroll would mount every chunk on the way and could land off target as they size up. */
export function scrollBehaviorFor(container: HTMLElement, target: Element): ScrollBehavior {
  const d = Math.abs(target.getBoundingClientRect().top - container.getBoundingClientRect().top);
  return d > container.clientHeight * 3 ? "auto" : "smooth";
}
