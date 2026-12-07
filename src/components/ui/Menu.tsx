import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import clsx from "clsx";
import { Check } from "lucide-react";
import { pushEscape } from "./escapeStack";
import { Popover, focusFirst, navigateWithArrows, typeAhead, type PopoverTriggerProps } from "./Popover";

export interface MenuItem {
  key: string;
  label: ReactNode;
  icon?: ReactNode;
  hint?: ReactNode;
  /** A second, smaller line under the label (e.g. a recording's length and date). */
  description?: ReactNode;
  /** Native tooltip, e.g. the full text of a label that may be cut off. */
  title?: string;
  checked?: boolean;
  /** The place you are now, in a menu of places (e.g. the open recording): marked like the
   *  sidebar's open row (tint and a left bar) rather than with a check. */
  current?: boolean;
  /** With `checked`: an independent toggle in a multi-select list (a checkbox). Otherwise a
   *  checked row is one choice among its menu (a radio). */
  multi?: boolean;
  disabled?: boolean;
  danger?: boolean;
  /** Leave the menu open after selecting (multi-select lists). */
  keepOpen?: boolean;
  onSelect: () => void;
}

export type MenuEntry = MenuItem | "separator" | { heading: string };

export interface MenuProps {
  trigger: (props: PopoverTriggerProps & { "aria-haspopup": "menu" }) => ReactNode;
  items: MenuEntry[];
  align?: "start" | "end";
  side?: "bottom" | "top" | "right";
  className?: string;
  /** Height limit of the list (it scrolls past it); long lists inside dialogs want less. */
  maxHeightClass?: string;
  /** Extra classes for the panel, e.g. a fixed width for two-line rows. */
  panelClassName?: string;
}

/** A small dropdown menu with keyboard navigation and outside-click dismissal. */
export function Menu({ trigger, items, align = "start", side = "bottom", className, maxHeightClass = "max-h-[60vh]", panelClassName }: MenuProps) {
  const list = useRef<HTMLDivElement>(null);
  // a menu that opens with a heading is named by it, for screen readers
  const first = items[0];
  const label = first && first !== "separator" && "heading" in first ? first.heading : undefined;
  return (
    <Popover
      role="menu"
      label={label}
      trigger={(p) => trigger({ ...p, "aria-haspopup": "menu" })}
      align={align}
      side={side}
      className={className}
      panelClassName={clsx("min-w-[200px] overflow-y-auto", maxHeightClass, panelClassName)}
      onKeyDown={(e) => {
        navigateWithArrows(e, list.current, ITEM_SELECTOR);
        typeAhead(e, list.current, ITEM_SELECTOR);
      }}
    >
      {(close) => (
        <div ref={list} className="contents">
          <MenuEntries items={items} close={close} />
        </div>
      )}
    </Popover>
  );
}

function MenuEntries({ items, close }: { items: MenuEntry[]; close: () => void }) {
  // A menu of choices opens on the current one; a menu that mixes actions with choices
  // (Edit…, then Due: Today ✓) opens on its first item, like any action menu.
  const choicesOnly = items.every((i) => i === "separator" || "heading" in i || i.checked !== undefined || i.current !== undefined);
  return (
    <>
      {items.map((item, i) => {
        if (item === "separator") return <MenuSeparator key={`sep-${i}`} />;
        if ("heading" in item) return <MenuHeading key={`h-${i}`}>{item.heading}</MenuHeading>;
        return (
          <MenuRow
            key={item.key}
            item={item}
            autofocus={choicesOnly && (!!item.checked || !!item.current)}
            onSelect={() => {
              if (!item.keepOpen) close();
              item.onSelect();
            }}
          />
        );
      })}
    </>
  );
}

/** Where a context menu opens: below `y`, or when it doesn't fit there, ending at `flipY`
 *  (a button's top, so the menu never covers what opened it; the pointer for right-clicks). */
export interface MenuPoint {
  x: number;
  y: number;
  flipY?: number;
}

/** A menu at the pointer, for right-clicks. `at` null = closed. */
export function ContextMenu({
  at,
  items,
  onClose,
  onBack,
  label,
}: {
  at: MenuPoint | null;
  items: MenuEntry[];
  /** `"tab"`: closed by Tab, so the caller should put focus back where Tab continues from. */
  onClose: (reason?: "tab") => void;
  /** A sub-menu: Left arrow or Backspace goes back to the menu it came from. */
  onBack?: () => void;
  label?: string;
}) {
  const list = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);
  // what had focus when the menu opened, for Tab to continue from
  const opener = useRef<HTMLElement | null>(null);

  // keep it inside the window: open up and/or left of the pointer near the edges
  useLayoutEffect(() => {
    if (!at || !list.current) return setPos(null);
    const r = list.current.getBoundingClientRect();
    setPos({
      x: Math.max(4, Math.min(at.x, window.innerWidth - r.width - 4)),
      y: at.y + r.height + 4 > window.innerHeight ? Math.max(4, (at.flipY ?? at.y) - r.height) : at.y,
    });
  }, [at]);

  useEffect(() => {
    if (!at) return;
    if (!list.current?.contains(document.activeElement)) opener.current = document.activeElement as HTMLElement | null;
    const onDown = (e: MouseEvent) => {
      if (!list.current?.contains(e.target as Node)) onClose();
    };
    const popEscape = pushEscape(() => onClose());
    // not closed on scroll: the transcript scrolls by itself while it plays
    const close = () => onClose();
    document.addEventListener("mousedown", onDown);
    window.addEventListener("blur", close);
    window.addEventListener("resize", close);
    requestAnimationFrame(() => focusFirst(list.current));
    return () => {
      document.removeEventListener("mousedown", onDown);
      popEscape();
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
    };
  }, [at, onClose]);

  if (!at) return null;
  return createPortal(
    <div
      ref={list}
      role="menu"
      aria-label={label}
      onKeyDown={(e) => {
        if (e.key === "Tab") {
          onClose("tab");
          // the caller didn't place focus: go back to the opener, and Tab moves on from there
          if (list.current?.contains(document.activeElement) || document.activeElement === document.body) opener.current?.focus();
        }
        else if (onBack && (e.key === "ArrowLeft" || e.key === "Backspace")) {
          e.preventDefault();
          onBack();
        } else {
          navigateWithArrows(e, list.current, ITEM_SELECTOR);
          typeAhead(e, list.current, ITEM_SELECTOR);
        }
      }}
      onContextMenu={(e) => e.preventDefault()}
      style={{ left: (pos ?? at).x, top: (pos ?? at).y, visibility: pos ? "visible" : "hidden" }}
      className="fixed z-50 min-w-[220px] max-w-[320px] max-h-[70vh] overflow-y-auto rounded-lg border border-line bg-surface p-1 shadow-pop animate-pop-in"
    >
      <MenuEntries items={items} close={onClose} />
    </div>,
    document.body,
  );
}

/** Menu items that arrow keys move between. */
export const ITEM_SELECTOR = "[role=menuitem]:not([disabled]), [role=menuitemcheckbox]:not([disabled]), [role=menuitemradio]:not([disabled])";

export function MenuSeparator() {
  return <div className="my-1 h-px bg-line" role="separator" />;
}

export function MenuHeading({ children }: { children: ReactNode }) {
  return <div className="px-2.5 pt-2 pb-1 eyebrow">{children}</div>;
}

/** The pointer moves focus, as in native menus, so the pointer and the keys share one
 *  highlight (rows mark focus only; there is no separate hover tint). */
export const focusOnPointer = (e: React.MouseEvent<HTMLElement>): void => {
  if (document.activeElement !== e.currentTarget) e.currentTarget.focus({ preventScroll: true });
};

/** Layout of a menu row; menus built by hand (e.g. inside a popover) use it too. */
// scroll-margin: a row moved to with the keys stops clear of the panel's edge fades
export const menuRowClass = "flex w-full scroll-my-8 items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-[13px] outline-none disabled:opacity-40";

export function MenuRow({ item, onSelect, autofocus }: { item: Omit<MenuItem, "key" | "onSelect">; onSelect: () => void; autofocus?: boolean }) {
  return (
    <button
      type="button"
      role={item.checked === undefined ? "menuitem" : item.multi ? "menuitemcheckbox" : "menuitemradio"}
      aria-checked={item.checked}
      aria-current={item.current ? "page" : undefined}
      // a menu of choices opens on its current one (see MenuEntries)
      data-autofocus={autofocus ? "" : undefined}
      disabled={item.disabled}
      title={item.title}
      data-typeahead={item.description && typeof item.label === "string" ? item.label : undefined}
      onClick={onSelect}
      onMouseMove={focusOnPointer}
      className={clsx(
        // group: the second line reads muted on the focus grey (faint falls under 4.5:1 there in dark)
        "group",
        menuRowClass,
        item.danger
          ? "text-danger focus:bg-danger-soft"
          : item.current
            ? // focus on the current row: a thin accent outline over its tint
              "relative bg-accent-soft font-medium text-fg before:absolute before:inset-y-1.5 before:left-0 before:w-0.5 before:rounded-full before:bg-accent focus:shadow-[inset_0_0_0_1px_var(--accent)]"
            : "text-fg focus:bg-hover",
      )}
    >
      {item.checked !== undefined ? (
        <Check className={clsx("size-3.5 shrink-0", !item.checked && "invisible")} />
      ) : (
        item.icon && <span className="shrink-0 text-muted [&>svg]:size-4">{item.icon}</span>
      )}
      {/* the menu is LTR chrome; a Persian label still reads right to left */}
      {item.description ? (
        <span className="min-w-0 flex-1">
          {/* rows with a second line have room to wrap: a title's end often tells two items apart */}
          <span className="line-clamp-2 text-left break-words" dir="auto">
            {item.label}
          </span>
          {/* on the current row's tint, faint text falls under 4.5:1 in dark */}
          <span className={clsx("block truncate text-[11.5px] tabular-nums", item.current ? "text-muted" : "text-faint group-focus:text-muted")}>
            {item.description}
          </span>
        </span>
      ) : (
        <span className="min-w-0 flex-1 truncate text-left" dir="auto">
          {item.label}
        </span>
      )}
      {item.hint && <span className="shrink-0 text-[11.5px] text-faint">{item.hint}</span>}
    </button>
  );
}
