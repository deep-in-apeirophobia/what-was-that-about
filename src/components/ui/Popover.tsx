import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import clsx from "clsx";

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
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      e.preventDefault();
      if (latest.current.onEscape?.()) return;
      setOpenState(false);
      latest.current.onOpenChange?.(false);
      button.current?.focus();
    };
    document.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey, true);
    requestAnimationFrame(() => focusFirst(panel.current));
    return () => {
      document.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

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
          onKeyDown={onKeyDown}
          className={clsx(
            "absolute z-40 rounded-lg border border-line bg-surface p-1 shadow-pop animate-pop-in",
            align === "end" ? "right-0" : "left-0",
            side === "bottom" ? "top-full mt-1" : "bottom-full mb-1",
            panelClassName,
          )}
        >
          {children(close)}
        </div>
      )}
    </div>
  );
}
