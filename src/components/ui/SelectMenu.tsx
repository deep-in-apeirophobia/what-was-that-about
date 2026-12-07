import type { ReactNode } from "react";
import clsx from "clsx";
import { ChevronDown } from "lucide-react";
import { Menu, type MenuEntry } from "./Menu";
import { inputBaseClass, inputSmallClass } from "./misc";

export interface SelectOption<T extends string> {
  value: T;
  label: string;
  /** Options with the same group sit under one heading, in the order given. */
  group?: string;
  /** Shown before the label, in the list and on the field (e.g. a task kind's icon). */
  icon?: ReactNode;
  /** Small text at the row's end (e.g. a count). */
  hint?: string;
}

/**
 * The app's single-choice picker (instead of a native <select>): a field-styled button that
 * opens a menu of radio rows, with type-ahead, opening on the current choice.
 */
export function SelectMenu<T extends string>({
  id,
  value,
  options,
  onChange,
  ariaLabel,
  icon,
  align = "start",
  inDialog = false,
  fill = false,
  size = "md",
  className,
}: {
  id?: string;
  value: T;
  options: SelectOption<T>[];
  onChange: (value: T) => void;
  /** Names the field for screen readers; the current choice is appended. */
  ariaLabel: string;
  icon?: ReactNode;
  align?: "start" | "end";
  /** Inside a scrolling dialog: a shorter list that stays within it. */
  inDialog?: boolean;
  /** As wide as its container (a form column), instead of the usual fixed width. */
  fill?: boolean;
  /** "sm": the small field, beside small segmented controls (a filter row). */
  size?: "sm" | "md";
  className?: string;
}) {
  const current = options.find((o) => o.value === value);
  const items: MenuEntry[] = [];
  let group: string | undefined;
  for (const o of options) {
    if (o.group && o.group !== group) items.push({ heading: o.group });
    group = o.group;
    items.push({
      key: o.value,
      label: o.icon ? (
        <span className="inline-flex items-center gap-2 [&>svg]:size-3.5 [&>svg]:text-muted">
          {o.icon}
          {o.label}
        </span>
      ) : (
        o.label
      ),
      hint: o.hint,
      checked: o.value === value,
      onSelect: () => o.value !== value && onChange(o.value),
    });
  }
  return (
    <Menu
      align={align}
      className={fill ? "w-full" : undefined}
      maxHeightClass={inDialog ? "max-h-[min(60vh,300px)]" : undefined}
      items={items}
      trigger={(p) => (
        <button
          {...p}
          id={id}
          type="button"
          aria-label={`${ariaLabel}: ${current?.label ?? ""}`}
          className={clsx(size === "sm" ? inputSmallClass : inputBaseClass, "flex items-center gap-2 text-left", fill ? "w-full" : !/(^|\s)w-/.test(className ?? "") && "w-60", className)}
        >
          {(current?.icon ?? icon) && <span className="shrink-0 text-faint [&>svg]:size-3.5">{current?.icon ?? icon}</span>}
          <span className="min-w-0 flex-1 truncate">{current?.label}</span>
          <ChevronDown className="size-3.5 shrink-0 text-faint" aria-hidden />
        </button>
      )}
    />
  );
}
