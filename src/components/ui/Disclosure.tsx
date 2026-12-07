import clsx from "clsx";
import { ChevronRight } from "lucide-react";

/** The one chevron for show/hide: points right when closed, down when open. (Dropdown
 *  triggers use a down chevron that doesn't turn.) */
export function DisclosureChevron({ open, className }: { open: boolean; className?: string }) {
  return <ChevronRight aria-hidden className={clsx("size-3.5 shrink-0 transition-transform", open && "rotate-90", className)} />;
}
