import type { ReactNode } from "react";
import clsx from "clsx";
import { ArrowDownToLine, AudioLines, CircleHelp, History, Library, Link2, MessagesSquare, PanelLeftClose, PanelLeftOpen, Plus, Search, Settings } from "lucide-react";
import { formatDay, formatDuration } from "../lib/format";
import { isTauri } from "../lib/api";
import { MOD } from "../lib/platform";
import { selectSidebarCollapsed, useApp, type Route } from "../store/app";
import { useLibrary } from "../store/library";
import { hasReadyModel, useModels } from "../store/models";
import { useUpdates } from "../store/updates";
import { IconButton } from "./ui/Button";
import { Kbd } from "./ui/misc";
import { Menu } from "./ui/Menu";
import { importViaDialog } from "./LibraryHeader";
import { overallProgress } from "./RecordingStatus";
import type { Recording } from "../lib/types";

/** Shown once an update has downloaded; installs it on click. */
function UpdateReady({ collapsed }: { collapsed: boolean }) {
  const status = useUpdates((s) => s.status);
  const install = useUpdates((s) => s.install);
  if (status?.state !== "ready" || !status.available) return null;
  const label = status.available.restart ? "Restart to update" : "Reload to update";
  return (
    <button
      type="button"
      onClick={() => void install()}
      title={`Build ${status.available.build} is ready. ${label}.`}
      aria-label={label}
      className={clsx(
        "flex h-7 items-center gap-1.5 rounded-md bg-accent-soft text-[12px] font-medium text-accent transition-colors hover:bg-accent-solid hover:text-accent-fg",
        collapsed ? "w-7 justify-center" : "px-2",
      )}
    >
      <ArrowDownToLine className="size-3.5 shrink-0" />
      {!collapsed && label}
    </button>
  );
}

/** Library and Ask: the two places people start from. */
function MainAction({
  icon,
  label,
  route,
  active,
  collapsed,
}: {
  icon: ReactNode;
  label: string;
  route: Route;
  active: boolean;
  collapsed: boolean;
}) {
  const navigate = useApp((s) => s.navigate);
  if (collapsed) {
    // Collapsed rail: the same icon buttons as the quick actions below, the current one tinted.
    return (
      <button
        type="button"
        onClick={() => navigate(route)}
        aria-current={active ? "page" : undefined}
        aria-label={label}
        title={label}
        className={clsx(
          "flex size-10 items-center justify-center rounded-lg transition-colors [&_svg]:size-[18px]",
          active ? "bg-accent-soft text-accent" : "text-muted hover:bg-hover hover:text-fg",
        )}
      >
        {icon}
      </button>
    );
  }
  return (
    <button
      type="button"
      onClick={() => navigate(route)}
      aria-current={active ? "page" : undefined}
      className={clsx(
        "flex h-[60px] flex-1 flex-col items-center justify-center gap-1 rounded-xl border text-[13px] font-semibold transition-colors [&_svg]:size-[18px] [&_svg]:shrink-0",
        active
          ? "border-accent/40 bg-accent-soft text-accent"
          : "border-line bg-surface text-fg shadow-card hover:border-line-strong [&_svg]:text-muted",
      )}
    >
      {icon}
      {label}
    </button>
  );
}

/** Search everything, or import files or an Adobe Connect recording, from any page. */
function QuickActions({ collapsed }: { collapsed: boolean }) {
  const openLink = () => useApp.getState().setLinkDialogOpen(true);
  const openSearch = () => useApp.getState().setSearchOpen(true);
  const item = clsx(
    "flex h-8 items-center gap-2 rounded-lg text-[13px] font-medium text-muted transition-colors hover:bg-hover hover:text-fg [&_svg]:size-4 [&_svg]:shrink-0",
    collapsed ? "w-10 justify-center" : "w-full px-2.5",
  );
  return (
    <div className={clsx("mt-3 flex flex-col gap-px", collapsed && "items-center")}>
      <button
        type="button"
        onClick={openSearch}
        title={collapsed ? `Search recordings (${MOD}+K)` : undefined}
        aria-label={collapsed ? "Search recordings" : undefined}
        aria-keyshortcuts="Control+K Meta+K"
        className={item}
      >
        <Search />
        {!collapsed && (
          <>
            <span className="flex-1 text-left">Search recordings</span>
            <Kbd>{MOD}K</Kbd>
          </>
        )}
      </button>
      {collapsed ? (
        // Collapsed: one Import button, with both sources in its menu.
        <Menu
          items={[
            { heading: "Import" },
            { key: "files", label: "Audio or video files…", icon: <Plus />, onSelect: () => void importViaDialog() },
            { key: "connect", label: "Adobe Connect link…", icon: <Link2 />, onSelect: openLink },
          ]}
          trigger={(p) => (
            <IconButton {...p} label="Import" size="md">
              <Plus className="size-4" />
            </IconButton>
          )}
        />
      ) : (
        // Both import sources, grouped under one label so they read as one action, not two places.
        <div role="group" aria-labelledby="sidebar-import" className="mt-2">
          <div id="sidebar-import" className="px-2.5 pb-0.5 text-[11px] font-semibold uppercase tracking-wide text-faint">
            Import
          </div>
          <button type="button" onClick={() => void importViaDialog()} className={item}>
            <Plus />
            Audio or video files…
          </button>
          <button type="button" onClick={openLink} className={item}>
            <Link2 />
            Adobe Connect link…
          </button>
        </div>
      )}
    </div>
  );
}

/** Said in words under a recent recording that isn't ready (instead of a colored dot). */
const STATUS_WORDS: Partial<Record<Recording["status"], string>> = {
  new: "Not transcribed",
  queued: "Queued",
  transcribing: "Transcribing",
  needsDecode: "Needs decoding",
  error: "Transcription failed",
};

/** Collapsed sidebar: the recent recordings in a popover. */
function RecentMenu() {
  const recordings = useLibrary((s) => s.recordings);
  const openRecording = useApp((s) => s.openRecording);
  if (!recordings.length) return null;
  return (
    <div className="mt-3">
      <Menu
        items={[
          { heading: "Recent" },
          ...recordings.slice(0, 15).map((r) => ({
            key: r.id,
            label: r.title,
            hint: r.status === "ready" ? formatDuration(r.durationSec) : (STATUS_WORDS[r.status] ?? ""),
            onSelect: () => openRecording(r.id),
          })),
        ]}
        trigger={(p) => (
          <IconButton {...p} label="Recent recordings" size="md">
            <History className="size-4" />
          </IconButton>
        )}
      />
    </div>
  );
}

function RecentList() {
  const recordings = useLibrary((s) => s.recordings);
  const loaded = useLibrary((s) => s.loaded);
  const progress = useLibrary((s) => s.progress);
  const route = useApp((s) => s.route);
  const openRecording = useApp((s) => s.openRecording);
  return (
    <div className="mt-5 flex min-h-0 flex-1 flex-col">
      <h2 className="px-2.5 pb-1.5 text-[11px] font-semibold uppercase tracking-wide text-faint">Recent</h2>
      {loaded && !recordings.length ? (
        <p className="px-2.5 text-[12.5px] text-muted">Recordings you import show up here.</p>
      ) : (
        <ul className="-mx-1 min-h-0 flex-1 space-y-px overflow-y-auto px-1">
          {recordings.map((r) => {
            const active = route.name === "recording" && route.id === r.id;
            const pct = overallProgress(progress[r.id]);
            return (
              <li key={r.id}>
                <button
                  type="button"
                  onClick={() => openRecording(r.id)}
                  aria-current={active ? "page" : undefined}
                  className={clsx(
                    "flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors",
                    active ? "bg-hover" : "hover:bg-hover",
                  )}
                >
                  <span className="min-w-0 flex-1">
                    <span className={clsx("block truncate text-[13px]", active ? "font-medium text-fg" : "text-fg/90")} dir="auto">
                      {r.title}
                    </span>
                    <span className="block truncate text-[11.5px] text-faint tabular-nums">
                      {pct != null ? (
                        <span className="text-accent">Transcribing · {Math.round(pct * 100)}%</span>
                      ) : r.status !== "ready" ? (
                        <span className={r.status === "error" ? "text-danger" : r.status === "needsDecode" ? "text-warn" : undefined}>
                          {STATUS_WORDS[r.status] ?? "Not transcribed"}
                        </span>
                      ) : (
                        [r.durationSec != null ? formatDuration(r.durationSec) : null, formatDay(r.createdAt)].filter(Boolean).join(" · ")
                      )}
                    </span>
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

export function Sidebar() {
  const collapsed = useApp(selectSidebarCollapsed);
  const toggle = useApp((s) => s.toggleSidebar);
  const route = useApp((s) => s.route);
  const navigate = useApp((s) => s.navigate);
  const setShortcutsOpen = useApp((s) => s.setShortcutsOpen);
  const models = useModels((s) => s.models);
  const modelsLoaded = useModels((s) => s.loaded);
  const installing = useModels((s) => Object.keys(s.progress).length > 0);
  const needsSetup = modelsLoaded && !hasReadyModel(models);

  const inLibrary = route.name === "library" || route.name === "notes" || route.name === "topics";
  const inSettings = route.name === "settings" || route.name === "models";

  return (
    <aside
      className={clsx(
        "flex h-full shrink-0 flex-col border-r border-line bg-sunken/60 py-3 transition-[width] duration-200",
        collapsed ? "w-[60px] items-center px-2" : "w-[248px] px-3",
      )}
    >
      <div className={clsx("mb-4 flex items-center", collapsed ? "flex-col gap-2" : "gap-2 px-1")}>
        <div className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-accent-solid text-accent-fg shadow-sm">
          <AudioLines className="size-4" />
        </div>
        {!collapsed && (
          <div className="min-w-0 flex-1 leading-tight">
            <div className="truncate text-[13.5px] font-semibold">What Was That About</div>
            {!isTauri() && <div className="text-[11px] text-faint">Browser preview (mock)</div>}
          </div>
        )}
        <IconButton label={collapsed ? "Expand sidebar" : "Collapse sidebar"} onClick={toggle} size="xs">
          {collapsed ? <PanelLeftOpen className="size-4" /> : <PanelLeftClose className="size-4" />}
        </IconButton>
      </div>

      <nav aria-label="Main" className={clsx("flex gap-2", collapsed && "flex-col")}>
        <MainAction icon={<Library />} label="Library" route={{ name: "library" }} active={inLibrary} collapsed={collapsed} />
        <MainAction icon={<MessagesSquare />} label="Ask" route={{ name: "ask" }} active={route.name === "ask"} collapsed={collapsed} />
      </nav>

      {collapsed && <div className="mt-3 h-px w-8 bg-line" aria-hidden />}
      <QuickActions collapsed={collapsed} />

      {!collapsed ? (
        <RecentList />
      ) : (
        <>
          <RecentMenu />
          <div className="flex-1" />
        </>
      )}

      <div className={clsx("mt-2 flex items-center gap-1", collapsed && "flex-col")}>
        <button
          type="button"
          onClick={() => navigate({ name: "settings" })}
          aria-current={inSettings ? "page" : undefined}
          title={collapsed ? "Settings" : undefined}
          aria-label={collapsed ? (needsSetup ? "Settings (speech model needed)" : "Settings") : undefined}
          className={clsx(
            "relative flex h-8 items-center gap-2 rounded-lg text-[13px] font-medium transition-colors",
            collapsed ? "w-10 justify-center" : "px-2.5",
            inSettings ? "bg-hover text-fg" : "text-muted hover:bg-hover hover:text-fg",
          )}
        >
          <Settings className={clsx("size-4 shrink-0", inSettings && "text-accent")} />
          {!collapsed && "Settings"}
          {(needsSetup || installing) &&
            (collapsed ? (
              <span
                className={clsx("absolute top-1.5 right-2 size-1.5 rounded-full", installing ? "animate-pulse bg-accent" : "bg-warn")}
                title={installing ? "Installing a speech model" : "Install a speech model to transcribe"}
              />
            ) : (
              // Expanded: say it in words.
              <span
                className={clsx(
                  "rounded px-1.5 text-[10.5px] font-semibold",
                  installing ? "bg-accent-soft text-accent" : "bg-warn-soft text-warn",
                )}
              >
                {installing ? "Installing…" : "Set up"}
              </span>
            ))}
        </button>
        <div className={clsx("flex items-center gap-1", collapsed ? "flex-col" : "ml-auto")}>
          <UpdateReady collapsed={collapsed} />
          <IconButton label="Keyboard shortcuts (?)" onClick={() => setShortcutsOpen(true)} size="sm">
            <CircleHelp className="size-4" />
          </IconButton>
        </div>
      </div>
    </aside>
  );
}
