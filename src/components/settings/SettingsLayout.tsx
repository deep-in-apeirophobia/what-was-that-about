// The card and row of the Settings page, for sections that live in their own file.
// Same markup and classes as `Section`/`Row` in SettingsView.tsx.

import type { ReactNode } from "react";
import clsx from "clsx";

export function SettingsSection({ id, title, description, children }: { id?: string; title: string; description?: string; children: ReactNode }) {
  return (
    <section id={id} className="scroll-mt-4 rounded-xl border border-line bg-surface shadow-card">
      <div className="border-b border-line px-5 py-3.5">
        <h2 className="text-[14px] font-semibold">{title}</h2>
        {description && <p className="mt-0.5 text-[12.5px] text-muted">{description}</p>}
      </div>
      <div className="divide-y divide-line">{children}</div>
    </section>
  );
}

export function SettingsRow({
  id,
  label,
  description,
  htmlFor,
  children,
  stacked,
}: {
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
