import clsx from "clsx";
import { X } from "lucide-react";
import { scopeKey, useChats } from "../../store/chat";
import { useRecording, type PanelTab } from "../../store/recording";
import { AskTab } from "./AskTab";
import { DocsTab } from "./DocsTab";
import { NotesTab } from "./NotesTab";
import { OverviewTab } from "./OverviewTab";
import { RelatedTab } from "./RelatedTab";

const BASE_TABS: { id: PanelTab; label: string }[] = [
  { id: "ask", label: "Ask AI" },
  { id: "notes", label: "Notes" },
  { id: "overview", label: "Summary" },
  { id: "docs", label: "Docs" },
];
// "Related" only exists while the user is looking at related moments for a sentence.
const RELATED_TAB = { id: "related" as PanelTab, label: "Related" };

export function SidePanel() {
  const tab = useRecording((s) => s.tab);
  const setTab = useRecording((s) => s.setTab);
  const docCount = useRecording((s) => s.detail?.docs.length ?? 0);
  const recordingId = useRecording((s) => s.id);
  const loadedThreads = useChats((s) => (recordingId ? s.scopes[scopeKey(recordingId)]?.threads.length : undefined));
  const detailThreads = useRecording((s) => s.detail?.threads.length ?? 0);
  const threadCount = loadedThreads ?? detailThreads;
  const noteCount = useRecording((s) => s.detail?.notes.length ?? 0);
  const hasRelated = useRecording((s) => !!s.related);
  const closeRelated = useRecording((s) => s.closeRelated);
  const TABS = hasRelated ? [...BASE_TABS, RELATED_TAB] : BASE_TABS;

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
    <aside className="flex w-[340px] shrink-0 flex-col border-l border-line bg-surface/60 xl:w-[400px] 2xl:w-[440px]" aria-label="Recording details">
      <div
        role="tablist"
        aria-label="Panels"
        className="flex h-10 shrink-0 items-stretch overflow-x-auto border-b border-line px-2 [scrollbar-width:none] xl:gap-0.5"
        onKeyDown={onKeyDown}
      >
        {TABS.map((t) => {
          const selected = t.id === tab;
          const count = t.id === "docs" ? docCount : t.id === "ask" ? threadCount : t.id === "notes" ? noteCount : 0;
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
              {t.id === "related" && (
                // Mouse shortcut; the panel itself has a real "Close" button for keyboards.
                <span
                  aria-hidden
                  title="Close"
                  onClick={(e) => {
                    e.stopPropagation();
                    closeRelated();
                  }}
                  className="-mr-1 ml-0.5 rounded p-0.5 text-faint hover:bg-hover hover:text-fg"
                >
                  <X className="size-3" />
                </span>
              )}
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
        {tab === "ask" && <AskTab />}
        {tab === "docs" && <DocsTab />}
        {tab === "related" && hasRelated && <RelatedTab />}
      </div>
    </aside>
  );
}
