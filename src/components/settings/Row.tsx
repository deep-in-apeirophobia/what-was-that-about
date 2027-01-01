import type { ReactNode } from "react";
import clsx from "clsx";

/** One setting in a Settings section: label and description, the control beside or below. */
export function Row({
  id,
  label,
  description,
  htmlFor,
  children,
  stacked,
}: {
  /** For links straight to this setting (`goToSettings`). */
  id?: string;
  label: string;
  description?: ReactNode;
  htmlFor?: string;
  children: ReactNode;
  stacked?: boolean;
}) {
  return (
    <div id={id} className={clsx("px-5 py-3.5", stacked ? "space-y-2.5" : "flex items-center gap-6")}>
      <div className="min-w-0 flex-1">
        <label htmlFor={htmlFor} className="block text-[13px] font-medium">
          {label}
        </label>
        {description && <div className="mt-0.5 text-[12.5px] text-muted">{description}</div>}
      </div>
      <div className={clsx(!stacked && "shrink-0")}>{children}</div>
    </div>
  );
}
