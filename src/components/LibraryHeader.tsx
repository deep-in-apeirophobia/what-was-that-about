import type { ReactNode } from "react";
import clsx from "clsx";
import { pickAudioFiles } from "../lib/platform";
import { useApp, type Route } from "../store/app";
import { useLibrary } from "../store/library";
import { attempt } from "../store/toasts";

export async function importViaDialog(): Promise<void> {
  const paths = await attempt("Couldn't open the file picker", () => pickAudioFiles());
  if (paths?.length) await useLibrary.getState().importPaths(paths);
}

const TABS: { route: Route["name"]; label: string }[] = [
  { route: "library", label: "Recordings" },
  { route: "notes", label: "Notes" },
  { route: "topics", label: "Topics" },
];

/** Header shared by the Library's tabs: Recordings, Notes and Topics. */
export function LibraryHeader({ actions }: { actions?: ReactNode }) {
  const route = useApp((s) => s.route);
  const navigate = useApp((s) => s.navigate);
  return (
    <header className="border-b border-line px-6 pt-3.5">
      {/* Import lives in the sidebar, on every page; it isn't repeated here. */}
      <h1 className="text-[17px] font-semibold">Library</h1>
      <div className="mt-2 flex flex-wrap items-end gap-3">
        <nav aria-label="Library sections" className="-mb-px flex gap-1">
          {TABS.map((t) => {
            const active = route.name === t.route;
            return (
              <button
                key={t.route}
                type="button"
                aria-current={active ? "page" : undefined}
                onClick={() => navigate({ name: t.route } as Route)}
                className={clsx(
                  "relative px-2.5 pt-1 pb-2.5 text-[13px] font-medium transition-colors",
                  active ? "text-fg" : "text-muted hover:text-fg",
                )}
              >
                {t.label}
                {active && <span className="absolute inset-x-2 bottom-0 h-0.5 rounded-full bg-accent" />}
              </button>
            );
          })}
        </nav>
        {actions && <div className="mb-2 ml-auto flex flex-wrap items-center gap-2">{actions}</div>}
      </div>
    </header>
  );
}
