import { useEffect } from "react";
import clsx from "clsx";
import { scopeKey, useChats } from "../../store/chat";
import { useRecording, type PanelTab } from "../../store/recording";
import { AskTab } from "./AskTab";
import { DocsTab } from "./DocsTab";
import { NotesTab } from "./NotesTab";
import { OverviewTab } from "./OverviewTab";
import { mayHaveVideo } from "../../lib/platform";
import { useSlides } from "../../store/slides";
import { RelatedTab } from "./RelatedTab";
import { SlideExportDialog } from "./SlideExport";
import { SlidesTab } from "./SlidesTab";
import { TopicsTab } from "./TopicsTab";

const ALL_TABS: { id: PanelTab; label: string }[] = [
  { id: "overview", label: "Overview" },
  { id: "notes", label: "Notes" },
  { id: "topics", label: "Topics" },
  { id: "ask", label: "Ask" },
  { id: "docs", label: "Docs" },
  { id: "slides", label: "Slides" },
  { id: "related", label: "Related" },
];

export function SidePanel() {
  const chosenTab = useRecording((s) => s.tab);
  const setTab = useRecording((s) => s.setTab);
  const docCount = useRecording((s) => s.detail?.docs.length ?? 0);
  const recordingId = useRecording((s) => s.id);
  const loadedThreads = useChats((s) => (recordingId ? s.scopes[scopeKey(recordingId)]?.threads.length : undefined));
  const detailThreads = useRecording((s) => s.detail?.threads.length ?? 0);
  const threadCount = loadedThreads ?? detailThreads;
  const noteCount = useRecording((s) => s.detail?.notes.length ?? 0);
  const hasRelated = useRecording((s) => !!s.related);
  const video = useRecording((s) => (s.detail ? mayHaveVideo(s.detail.recording.sourcePath) : false));
  const slideCount = useSlides((s) => (recordingId ? (s.info[recordingId]?.slides.filter((x) => !x.hidden).length ?? 0) : 0));
  const TABS = video ? ALL_TABS : ALL_TABS.filter((t) => t.id !== "slides");
  // the Slides tab stays chosen when moving to an audio-only recording
  const tab = chosenTab === "slides" && !video ? "overview" : chosenTab;

  // slide counts for the tab and the Export menu, without waiting for the tab to open
  useEffect(() => {
    if (recordingId && video) void useSlides.getState().load(recordingId);
  }, [recordingId, video]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    e.stopPropagation();
    const i = TABS.findIndex((t) => t.id === tab);
    const next = TABS[(i + (e.key === "ArrowRight" ? 1 : -1) + TABS.length) % TABS.length];
    setTab(next.id);
    document.getElementById(`panel-tab-${next.id}`)?.focus();
  };

  return (
    <aside className="flex w-[400px] shrink-0 flex-col border-l border-line bg-surface/60 xl:w-[440px]" aria-label="Recording details">
      <div
        role="tablist"
        aria-label="Panels"
        className="flex h-10 shrink-0 items-stretch overflow-x-auto border-b border-line px-2 [scrollbar-width:none] xl:gap-0.5"
        onKeyDown={onKeyDown}
      >
        {TABS.map((t) => {
          const selected = t.id === tab;
          const count = t.id === "docs" ? docCount : t.id === "ask" ? threadCount : t.id === "notes" ? noteCount : t.id === "slides" ? slideCount : 0;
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
              {t.id === "related" && hasRelated && !selected && <span className="size-1.5 rounded-full bg-accent" />}
              {selected && <span className="absolute inset-x-2 -bottom-px h-0.5 rounded-full bg-accent" />}
            </button>
          );
        })}
      </div>
      <div
        id={`panel-${tab}`}
        role="tabpanel"
        aria-labelledby={`panel-tab-${tab}`}
        className={clsx("min-h-0 flex-1", tab === "ask" ? "flex flex-col" : "overflow-y-auto")}
      >
        {tab === "overview" && <OverviewTab />}
        {tab === "notes" && <NotesTab />}
        {tab === "topics" && <TopicsTab />}
        {tab === "ask" && <AskTab />}
        {tab === "docs" && <DocsTab />}
        {tab === "slides" && video && <SlidesTab />}
        {tab === "related" && <RelatedTab />}
      </div>
      <SlideExportDialog />
    </aside>
  );
}
