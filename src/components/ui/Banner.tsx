import type { ReactNode } from "react";
import clsx from "clsx";
import { X } from "lucide-react";

const TONES = {
  warn: { box: "border-warn/30 bg-warn-soft", icon: "text-warn" },
  info: { box: "border-line bg-surface", icon: "text-accent" },
};

/** A notice across the top of a page: a heading, a sentence, an optional action and close button. */
export function Banner({
  tone = "info",
  icon,
  title,
  children,
  action,
  onDismiss,
  className,
}: {
  tone?: keyof typeof TONES;
  icon: ReactNode;
  title: ReactNode;
  children?: ReactNode;
  action?: ReactNode;
  onDismiss?: () => void;
  className?: string;
}) {
  const t = TONES[tone];
  return (
    <div role="status" className={clsx("flex items-center gap-3 rounded-xl border px-4 py-3", t.box, className)}>
      <span className={clsx("shrink-0 [&>svg]:size-4", t.icon)}>{icon}</span>
      <div className="min-w-0 flex-1 text-[13px]">
        <span className="font-medium">{title}</span> {children && <span className="text-muted">{children}</span>}
      </div>
      {action}
      {onDismiss && (
        <button type="button" aria-label="Dismiss" onClick={onDismiss} className="-me-1.5 inline-flex size-7 items-center justify-center rounded-md text-faint hover:bg-hover hover:text-fg">
          <X className="size-3.5" />
        </button>
      )}
    </div>
  );
}
