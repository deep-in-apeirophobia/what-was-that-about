import { useEffect, useLayoutEffect, useState, type CSSProperties, type RefObject } from "react";

/** Which edges of a scrolling box have more content past them. */
export interface Edges {
  top: boolean;
  bottom: boolean;
}

export function overflowEdges(el: HTMLElement | null): Edges {
  if (!el) return { top: false, bottom: false };
  return { top: el.scrollTop > 2, bottom: el.scrollHeight - el.scrollTop - el.clientHeight > 2 };
}

/** Fade the edges that have more past them, so a scrolling list shows it scrolls at any height.
 *  A mask makes the faded part see-through, so it suits lists on the page's own background;
 *  popovers draw the fade in their own colour instead. Give rows a scroll margin (`scroll-my-8`)
 *  so a row scrolled to never stops inside a fade. */
export function fadeMask({ top, bottom }: Edges): CSSProperties | undefined {
  if (!top && !bottom) return undefined;
  const g = `linear-gradient(to bottom, ${top ? "transparent, #000 24px" : "#000"}, ${bottom ? "#000 calc(100% - 32px), transparent" : "#000"})`;
  return { maskImage: g, WebkitMaskImage: g };
}

/** Edge fades for an always-mounted scrolling list: rechecked on scroll, resize and every render. */
export function useScrollFade(ref: RefObject<HTMLElement | null>): { style: CSSProperties | undefined; onScroll: () => void } {
  const [edges, setEdges] = useState<Edges>({ top: false, bottom: false });
  const check = () => {
    const next = overflowEdges(ref.current);
    setEdges((e) => (e.top === next.top && e.bottom === next.bottom ? e : next));
  };
  // content changes (rows added, titles wrapping) show up as a new render
  useLayoutEffect(check);
  useEffect(() => {
    if (!ref.current || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(check);
    ro.observe(ref.current);
    return () => ro.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return { style: fadeMask(edges), onScroll: check };
}
