import { useEffect } from "react";
import clsx from "clsx";
import { ArrowLeft } from "lucide-react";
import { mayHaveVideo } from "../../lib/platform";
import { useRecording, type PanelTab } from "../../store/recording";
import { useSlides } from "../../store/slides";
import { AskTab } from "./AskTab";
import { DocsTab } from "./DocsTab";
import { NotesTab } from "./NotesTab";
import { OverviewTab } from "./OverviewTab";
import { RelatedTab } from "./RelatedTab";
import { SlidesTab } from "./SlidesTab";

const ALL_TABS: { id: PanelTab; label: string }[] = [
  { id: "ask", label: "Ask AI" },
  { id: "notes", label: "Notes" },
  { id: "overview", label: "Summary" },
  { id: "docs", label: "Docs" },
  { id: "slides", label: "Slides" },
];
/** Slides only make sense for recordings that may have a picture. */
const tabsFor = (video: boolean) => (video ? ALL_TABS : ALL_TABS.filter((t) => t.id !== "slides"));

const ASIDE = "flex w-[340px] shrink-0 flex-col border-l border-line bg-surface/60 xl:w-[400px] 2xl:w-[440px]";

/** "Find related" takes over the panel until the user goes back; it is not a tab. */
function RelatedView() {
  const closeRelated = useRecording((s) => s.closeRelated);
  const back = useRecording((s) => ALL_TABS.find((t) => t.id === s.relatedReturnTab)?.label ?? "Ask AI");
  return (
    <aside className={ASIDE} aria-label="Related moments">
      <div className="flex h-10 shrink-0 items-center gap-2 border-b border-line px-2">
        <button
          type="button"
          onClick={closeRelated}
          className="flex h-7 items-center gap-1.5 rounded-md px-2 text-[12.5px] font-medium text-muted transition-colors hover:bg-hover hover:text-fg"
        >
          <ArrowLeft className="size-3.5" />
          Back to {back}
        </button>
        <span className="ml-auto pr-2 text-[12.5px] font-semibold">Related moments</span>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <RelatedTab />
      </div>
    </aside>
  );
}

export function SidePanel() {
  const tab = useRecording((s) => s.tab);
  const setTab = useRecording((s) => s.setTab);
  const noteCount = useRecording((s) => s.detail?.notes.length ?? 0);
  const hasRelated = useRecording((s) => !!s.related);
  const recordingId = useRecording((s) => s.id);
  const video = useRecording((s) => (s.detail ? mayHaveVideo(s.detail.recording.sourcePath) : false));
  const TABS = tabsFor(video);

  // Loaded up front so the Export dialog knows whether there are slides to offer.
  useEffect(() => {
    if (recordingId && video) void useSlides.getState().load(recordingId);
  }, [recordingId, video]);

  if (tab === "related" && hasRelated) return <RelatedView />;
  // "related" without results, or Slides chosen on another recording that had video
  const current = tab === "related" || (tab === "slides" && !video) ? "ask" : tab;

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    e.stopPropagation();
    const i = TABS.findIndex((t) => t.id === current);
    const next = TABS[(i + (e.key === "ArrowRight" ? 1 : -1) + TABS.length) % TABS.length];
    setTab(next.id);
    document.getElementById(`panel-tab-${next.id}`)?.focus();
  };

  return (
    <aside className={ASIDE} aria-label="Recording details">
      <div
        role="tablist"
        aria-label="Panels"
        className="flex h-10 shrink-0 items-stretch border-b border-line px-2 xl:gap-0.5"
        onKeyDown={onKeyDown}
      >
        {TABS.map((t) => {
          const selected = t.id === current;
          // Only the notes count means something at a glance.
          const count = t.id === "notes" ? noteCount : 0;
          return (
            <button
              key={t.id}
              id={`panel-tab-${t.id}`}
              type="button"
              role="tab"
              aria-selected={selected}
              aria-controls={`panel-${t.id}`}
              tabIndex={selected ? 0 : -1}
              onClick={() => setTab(t.id)}
              className={clsx(
                "relative flex shrink-0 items-center gap-1 px-2 text-[12.5px] font-medium transition-colors xl:gap-1.5 xl:px-2.5",
                selected ? "text-fg" : "text-muted hover:text-fg",
              )}
            >
              {t.label}
              {count > 0 && <span className="rounded bg-sunken px-1 text-[10.5px] text-faint tabular-nums">{count}</span>}
              {selected && <span className="absolute inset-x-2 -bottom-px h-0.5 rounded-full bg-accent" />}
            </button>
          );
        })}
      </div>
      <div
        id={`panel-${current}`}
        role="tabpanel"
        aria-labelledby={`panel-tab-${current}`}
        className={clsx("min-h-0 flex-1", current === "ask" ? "flex flex-col" : "overflow-y-auto")}
      >
        {current === "overview" && <OverviewTab />}
        {current === "notes" && <NotesTab />}
        {current === "ask" && <AskTab />}
        {current === "docs" && <DocsTab />}
        {current === "slides" && <SlidesTab />}
      </div>
    </aside>
  );
}
