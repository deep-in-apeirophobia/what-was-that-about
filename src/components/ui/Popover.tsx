import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import clsx from "clsx";
import { pushEscape } from "./escapeStack";
import { overflowEdges, type Edges } from "./scrollFade";

export interface PopoverTriggerProps {
  ref: React.Ref<HTMLButtonElement>;
  onClick: () => void;
  "aria-haspopup": "menu" | "dialog";
  "aria-expanded": boolean;
  "aria-controls": string;
}

export interface PopoverProps {
  trigger: (props: PopoverTriggerProps) => ReactNode;
  /** The panel's content; `close` hides it and returns focus to the trigger. */
  children: (close: () => void) => ReactNode;
  role?: "menu" | "dialog";
  label?: string;
  align?: "start" | "end";
  side?: "bottom" | "top";
  className?: string;
  panelClassName?: string;
  /** Escape normally closes; return true to keep the panel open (e.g. to leave a sub-view). */
  onEscape?: () => boolean;
  onOpenChange?: (open: boolean) => void;
  onKeyDown?: (e: React.KeyboardEvent) => void;
}

/** Focus the element marked `data-autofocus`, else the first enabled menu item, button or field. */
export function focusFirst(root: HTMLElement | null): void {
  const el =
    root?.querySelector<HTMLElement>("[data-autofocus]") ??
    root?.querySelector<HTMLElement>("[role^=menuitem]:not([disabled]), button:not([disabled]), input:not([disabled])");
  el?.focus();
}

/** Move focus among `selector` matches inside `root` with the arrow, Home and End keys. */
export function navigateWithArrows(e: React.KeyboardEvent, root: HTMLElement | null, selector: string): void {
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && e.key !== "Home" && e.key !== "End") return;
  const els = Array.from(root?.querySelectorAll<HTMLElement>(selector) ?? []);
  if (!els.length) return;
  e.preventDefault();
  const i = els.indexOf(document.activeElement as HTMLElement);
  const next =
    e.key === "Home" ? 0 : e.key === "End" ? els.length - 1 : e.key === "ArrowDown" ? (i + 1) % els.length : (i - 1 + els.length) % els.length;
  els[next].focus();
}

/** Type-ahead: a printable key moves focus to the next match of `selector` whose text starts
 *  with the letters typed in the last half second (like a native select). */
let typed = "";
let typedAt = 0;
export function typeAhead(e: React.KeyboardEvent, root: HTMLElement | null, selector: string): void {
  if (e.key.length !== 1 || e.ctrlKey || e.metaKey || e.altKey || e.key === " ") return;
  const now = Date.now();
  typed = now - typedAt > 500 ? e.key.toLowerCase() : typed + e.key.toLowerCase();
  typedAt = now;
  const els = Array.from(root?.querySelectorAll<HTMLElement>(selector) ?? []);
  const start = els.indexOf(document.activeElement as HTMLElement);
  // a repeated single letter cycles through its matches
  const from = typed.length === 1 ? start + 1 : Math.max(start, 0);
  for (let k = 0; k < els.length; k++) {
    const el = els[(from + k) % els.length];
    // "Persian · فارسی" matches typing either name
    const parts = (el.textContent ?? "").toLowerCase().split("·").map((t) => t.trim());
    if (parts.some((t) => t.startsWith(typed))) {
      e.preventDefault();
      el.focus();
      return;
    }
  }
}

/** A panel anchored to a trigger button, closed by Escape and outside clicks. */
export function Popover({
  trigger,
  children,
  role = "dialog",
  label,
  align = "start",
  side = "bottom",
  className,
  panelClassName,
  onEscape,
  onOpenChange,
  onKeyDown,
}: PopoverProps) {
  const [open, setOpenState] = useState(false);
  // the side the panel opens toward: as asked, unless the window has no room there
  const [side_, setSide] = useState(align);
  // and up or down the same way
  const [vside, setVside] = useState(side);
  // a panel is never narrower than its button
  const [minWidth, setMinWidth] = useState<number>();
  // more above or below: that edge fades, so a long list shows it scrolls at any window height
  const [edges, setEdges] = useState<Edges>({ top: false, bottom: false });
  const checkMore = () => setEdges(overflowEdges(panel.current));
  // a panel taller than the room on its side is cut to fit, and scrolls
  const [room, setRoom] = useState<number>();
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();
  const latest = useRef({ onEscape, onOpenChange });
  latest.current = { onEscape, onOpenChange };

  const setOpen = (o: boolean) => {
    setOpenState(o);
    latest.current.onOpenChange?.(o);
  };
  const close = () => {
    setOpen(false);
    button.current?.focus();
  };

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!root.current?.contains(e.target as Node)) {
        setOpenState(false);
        latest.current.onOpenChange?.(false);
      }
    };
    const popEscape = pushEscape(() => {
      if (latest.current.onEscape?.()) return;
      setOpenState(false);
      latest.current.onOpenChange?.(false);
      button.current?.focus();
    });
    // its place and height were measured for the window as it was; like a context menu, it closes
    const onResize = () => {
      setOpenState(false);
      latest.current.onOpenChange?.(false);
    };
    document.addEventListener("mousedown", onDown);
    window.addEventListener("resize", onResize);
    requestAnimationFrame(() => focusFirst(panel.current));
    return () => {
      document.removeEventListener("mousedown", onDown);
      window.removeEventListener("resize", onResize);
      popEscape();
    };
  }, [open]);

  useLayoutEffect(() => {
    if (!open || !panel.current || !root.current) {
      setSide(align);
      setVside(side);
      setRoom(undefined);
      return;
    }
    setMinWidth(root.current.offsetWidth);
    const w = Math.max(panel.current.offsetWidth, root.current.offsetWidth);
    const h = panel.current.offsetHeight;
    const r = root.current.getBoundingClientRect();
    const below = window.innerHeight - r.bottom - 8;
    const above = r.top - 8;
    const v = side === "bottom" ? (h <= below || below >= above ? "bottom" : "top") : h <= above || above >= below ? "top" : "bottom";
    setVside(v);
    const space = (v === "bottom" ? below : above) - 4;
    setRoom(h > space ? space : undefined);
    const fitsStart = r.left + w <= window.innerWidth - 8;
    const fitsEnd = r.right - w >= 8;
    setSide(align === "start" ? (fitsStart || !fitsEnd ? "start" : "end") : fitsEnd || !fitsStart ? "end" : "start");
  }, [open, align, side]);
  // after a cut, the fade needs the new height
  useLayoutEffect(() => {
    if (open) checkMore();
  }, [open, room]);

  return (
    <div ref={root} className={clsx("relative inline-flex", className)}>
      {trigger({
        ref: button,
        onClick: () => setOpen(!open),
        "aria-haspopup": role,
        "aria-expanded": open,
        "aria-controls": id,
      })}
      {open && (
        <div
          ref={panel}
          id={id}
          role={role}
          aria-label={label}
          // English chrome, even when opened from a right-to-left transcript row
          dir="ltr"
          style={{ minWidth, ...(room != null ? { maxHeight: room, overflowY: "auto" } : null) }}
          onScroll={checkMore}
          onKeyDown={(e) => {
            // a menu is one tab stop: Tab closes it and moves on from its button
            if (role === "menu" && e.key === "Tab") {
              setOpen(false);
              button.current?.focus();
              return;
            }
            onKeyDown?.(e);
          }}
          className={clsx(
            "absolute z-40 rounded-lg border border-line bg-surface p-1 shadow-pop animate-pop-in",
            side_ === "end" ? "right-0" : "left-0",
            vside === "bottom" ? "top-full mt-1" : "bottom-full mb-1",
            panelClassName,
          )}
        >
          {/* edge fades in the panel's own colour (a mask would let the page show through) */}
          {edges.top && <div aria-hidden className="pointer-events-none sticky -top-1 z-10 -mb-6 h-6 bg-gradient-to-b from-surface" />}
          {children(close)}
          {edges.bottom && <div aria-hidden className="pointer-events-none sticky -bottom-1 z-10 -mt-8 h-8 bg-gradient-to-t from-surface" />}
        </div>
      )}
    </div>
  );
}
