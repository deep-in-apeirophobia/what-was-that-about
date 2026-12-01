import { useRef, type ReactNode } from "react";
import clsx from "clsx";
import { Check } from "lucide-react";
import { Popover, navigateWithArrows, type PopoverTriggerProps } from "./Popover";

export interface MenuItem {
  key: string;
  label: ReactNode;
  icon?: ReactNode;
  hint?: ReactNode;
  checked?: boolean;
  disabled?: boolean;
  danger?: boolean;
  onSelect: () => void;
}

export interface MenuProps {
  trigger: (props: PopoverTriggerProps & { "aria-haspopup": "menu" }) => ReactNode;
  items: (MenuItem | "separator" | { heading: string })[];
  align?: "start" | "end";
  side?: "bottom" | "top";
  className?: string;
}

/** A small dropdown menu with keyboard navigation and outside-click dismissal. */
export function Menu({ trigger, items, align = "start", side = "bottom", className }: MenuProps) {
  const list = useRef<HTMLDivElement>(null);
  return (
    <Popover
      role="menu"
      trigger={(p) => trigger({ ...p, "aria-haspopup": "menu" })}
      align={align}
      side={side}
      className={className}
      panelClassName="min-w-[200px] max-h-[60vh] overflow-y-auto"
      onKeyDown={(e) => navigateWithArrows(e, list.current, ITEM_SELECTOR)}
    >
      {(close) => (
        <div ref={list} className="contents">
          {items.map((item, i) => {
            if (item === "separator") return <MenuSeparator key={`sep-${i}`} />;
            if ("heading" in item) return <MenuHeading key={`h-${i}`}>{item.heading}</MenuHeading>;
            return (
              <MenuRow
                key={item.key}
                item={item}
                onSelect={() => {
                  close();
                  item.onSelect();
                }}
              />
            );
          })}
        </div>
      )}
    </Popover>
  );
}

/** Menu items that arrow keys move between. */
export const ITEM_SELECTOR = "[role=menuitem]:not([disabled]), [role=menuitemcheckbox]:not([disabled])";

export function MenuSeparator() {
  return <div className="my-1 h-px bg-line" role="separator" />;
}

export function MenuHeading({ children }: { children: ReactNode }) {
  return <div className="px-2.5 pt-2 pb-1 text-[11px] font-medium uppercase tracking-wide text-faint">{children}</div>;
}

export function MenuRow({ item, onSelect }: { item: Omit<MenuItem, "key" | "onSelect">; onSelect: () => void }) {
  return (
    <button
      type="button"
      role={item.checked !== undefined ? "menuitemcheckbox" : "menuitem"}
      aria-checked={item.checked}
      disabled={item.disabled}
      onClick={onSelect}
      className={clsx(
        "flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-[13px] outline-none disabled:opacity-40",
        item.danger ? "text-danger hover:bg-danger-soft focus:bg-danger-soft" : "text-fg hover:bg-hover focus:bg-hover",
      )}
    >
      {item.checked !== undefined ? (
        <Check className={clsx("size-3.5 shrink-0", !item.checked && "invisible")} />
      ) : (
        item.icon && <span className="shrink-0 text-muted [&>svg]:size-4">{item.icon}</span>
      )}
      <span className="min-w-0 flex-1 truncate">{item.label}</span>
      {item.hint && <span className="shrink-0 text-[11.5px] text-faint">{item.hint}</span>}
    </button>
  );
}
