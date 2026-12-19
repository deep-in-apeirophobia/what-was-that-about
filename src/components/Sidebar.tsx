import { forwardRef, useEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import clsx from "clsx";
import { AudioLines, GraduationCap, Import, RotateCw, CircleHelp, History, Library, Link2, ListTodo, LogIn, MessagesSquare, PanelLeftClose, PanelLeftOpen, Plus, Search, Settings } from "lucide-react";
import { formatDay, formatDuration } from "../lib/format";
import { api, isTauri } from "../lib/api";
import { shortcut } from "../lib/platform";
import { selectSidebarCollapsed, useApp, type Route } from "../store/app";
import { useMoodle } from "../store/moodle";
import { useLibrary } from "../store/library";
import { attempt } from "../store/toasts";
import { hasReadyModel, useModels } from "../store/models";
import { useUpdates } from "../store/updates";
import { useTasks } from "../store/tasks";
import { overdueCount, urgentCount } from "../lib/tasks";
import { useToday } from "../store/today";
import { IconButton } from "./ui/Button";
import { Kbd } from "./ui/misc";
import { Menu } from "./ui/Menu";
import { useScrollFade } from "./ui/scrollFade";
import { pushEscape } from "./ui/escapeStack";
import { holdPage } from "./ui/Dialog";
import { navigateWithArrows, typeAhead } from "./ui/Popover";
import { importViaDialog } from "./LibraryHeader";
import { STATUS_WORDS, overallProgress } from "./RecordingStatus";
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
        // an action, so the plain card style (the accent tint means "you are here")
        "flex items-center rounded-md border border-line bg-surface font-medium text-fg transition-colors hover:border-line-strong hover:bg-hover [&_svg]:text-accent",
        // expanded: its own row above Settings, so the two never fight for the footer's width
        collapsed ? "size-7 justify-center" : "mt-2 h-8 w-full gap-2 rounded-lg px-2.5 text-[13px]",
      )}
    >
      {/* restart, not a download arrow: the rail's Import icon already points down */}
      <RotateCw className={clsx("shrink-0", collapsed ? "size-3.5" : "size-4")} />
      {!collapsed && label}
    </button>
  );
}

/** A rail button with a short label under its icon: the places (Library, Ask, Recent) keep
 *  their rank over the icon-only actions when the sidebar is collapsed. */
const RailButton = forwardRef<HTMLButtonElement, ButtonHTMLAttributes<HTMLButtonElement> & { icon: ReactNode; label: string; current: boolean }>(
  function RailButton({ icon, label, current, className, children, ...rest }, ref) {
    return (
      <button
        ref={ref}
        type="button"
        {...rest}
        className={clsx(
          "relative flex h-12 w-11 flex-col items-center justify-center gap-0.5 rounded-lg text-[10.5px] font-medium transition-colors [&_svg]:size-[18px]",
          current ? "bg-accent-soft text-accent" : "text-muted hover:bg-hover hover:text-fg",
          className,
        )}
      >
        {icon}
        <span aria-hidden>{label}</span>
        {children}
      </button>
    );
  },
);

/** Tasks: a place below Library and Ask. Its badge says what's due (today or overdue), else
 *  how many are open; on the rail, a dot says something is due. */
function TasksEntry({ collapsed, active, urgent, overdue, open }: { collapsed: boolean; active: boolean; urgent: number; overdue: number; open: number }) {
  const navigate = useApp((s) => s.navigate);
  // the page's colours: red once something is overdue, amber while it's only today
  const tone = overdue ? "danger" : "warn";
  // all that's due (today and overdue), so ticking one always lowers it; red while any is overdue
  const status = urgent ? `${urgent} due${overdue ? `, ${overdue} overdue` : " today"}` : open ? `${open} open` : "";
  const label = status ? `Tasks (${status})` : "Tasks";
  if (collapsed)
    return (
      <RailButton icon={<ListTodo />} label="Tasks" current={active} onClick={() => navigate({ name: "tasks" })} aria-current={active ? "page" : undefined} aria-label={label} title={label}>
        {urgent > 0 && (
          <span
            className={clsx("absolute top-1.5 right-2 size-2 rounded-full ring-2", active ? "ring-accent-soft" : "ring-sunken", tone === "danger" ? "bg-danger" : "bg-warn")}
            aria-hidden
          />
        )}
      </RailButton>
    );
  return (
    <button
      type="button"
      onClick={() => navigate({ name: "tasks" })}
      aria-current={active ? "page" : undefined}
      aria-label={label}
      // the breakdown on hover too ("2 due, 1 overdue"), as on the rail
      title={label}
      className={clsx(
        "relative flex h-8 w-full items-center gap-2 rounded-lg px-2.5 text-[13px] font-medium transition-colors [&_svg]:size-4 [&_svg]:shrink-0",
        // current: the open recording's row style
        active
          ? "bg-accent-soft text-fg before:absolute before:inset-y-1.5 before:left-0 before:w-0.5 before:rounded-full before:bg-accent [&_svg]:text-accent"
          : "text-muted hover:bg-hover hover:text-fg",
      )}
    >
      <ListTodo />
      <span className="flex-1 text-left">Tasks</span>
      {urgent > 0 ? (
        <span
          aria-hidden
          className={clsx(
            "rounded px-1.5 py-px text-[10.5px] font-semibold tabular-nums",
            tone === "danger" ? "bg-danger-soft text-danger" : "bg-warn-soft text-warn",
          )}
        >
          {urgent} due
        </span>
      ) : open > 0 ? (
        <span aria-hidden className="text-[11.5px] tabular-nums text-faint">
          {open}
        </span>
      ) : null}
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
    // Collapsed rail: icon over a short label, the current one tinted.
    return <RailButton icon={icon} label={label} current={active} onClick={() => navigate(route)} aria-current={active ? "page" : undefined} aria-label={label} />;
  }
  return (
    <button
      type="button"
      onClick={() => navigate(route)}
      aria-current={active ? "page" : undefined}
      className={clsx(
        "flex h-[52px] flex-1 flex-col items-center justify-center gap-1 rounded-xl border text-[13px] font-semibold transition-colors [&_svg]:size-[18px] [&_svg]:shrink-0",
        active
          ? // the current place is the one that stands out
            "border-accent/50 bg-accent-soft text-accent shadow-card"
          : // in dark, the surface barely differs from the sidebar, so the border carries the shape
            "border-line bg-surface text-fg hover:border-line-strong hover:bg-hover dark:border-line-strong [&_svg]:text-muted",
      )}
    >
      {icon}
      {label}
    </button>
  );
}

/** Search everything, or import files, a recording from a link, a Moodle course or recordings
 *  from a site that needs a login (the sign-in window), from any page. */
function QuickActions({ collapsed }: { collapsed: boolean }) {
  const openLink = () => useApp.getState().setLinkDialogOpen(true);
  const openMoodle = () => void useMoodle.getState().openDialog();
  const openBrowser = () => void attempt("Couldn't open the sign-in window", () => api.openBrowser());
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
        title={collapsed ? `Search everything (${shortcut("K")})` : undefined}
        aria-label={collapsed ? "Search everything" : undefined}
        aria-keyshortcuts="Control+K Meta+K"
        // expanded, it looks like a search field: the fastest way to an older recording
        className={clsx(item, !collapsed && "border border-line bg-surface hover:border-line-strong hover:bg-surface dark:border-line-strong")}
      >
        <Search />
        {!collapsed && (
          <>
            {/* transcripts, notes and topics too, as the palette and Keyboard shortcuts say */}
            <span className="flex-1 text-left">Search everything</span>
            <Kbd>{shortcut("K")}</Kbd>
          </>
        )}
      </button>
      {collapsed ? (
        // Collapsed: one Import button, with both sources in its menu.
        <Menu
          side="right"
          // as wide as the rail's labelled buttons, so both menus open the same distance from the rail
          className="w-11 justify-center"
          items={[
            { heading: "Import" },
            { key: "files", label: "Audio or video files…", icon: <Plus />, onSelect: () => void importViaDialog() },
            { key: "link", label: "Import from link…", icon: <Link2 />, onSelect: openLink },
            { key: "moodle", label: "Moodle course…", icon: <GraduationCap />, onSelect: openMoodle },
            { key: "browser", label: "Sign in to a site…", icon: <LogIn />, onSelect: openBrowser },
          ]}
          trigger={(p) => (
            <IconButton {...p} label="Import" size="md">
              {/* "+" alone reads as "new"; this one says import */}
              <Import className="size-4" />
            </IconButton>
          )}
        />
      ) : (
        // Both import sources, grouped under one label so they read as one action, not two places.
        <div role="group" aria-labelledby="sidebar-import" className="mt-4">
          <div id="sidebar-import" className="px-2.5 pb-0.5 eyebrow">
            Import
          </div>
          <button type="button" onClick={() => void importViaDialog()} className={item}>
            <Plus />
            Audio or video files…
          </button>
          <button type="button" onClick={openLink} className={item}>
            <Link2 />
            Import from link…
          </button>
          <button type="button" onClick={openBrowser} className={item}>
            <LogIn />
            Sign in to a site…
          </button>
          <button type="button" onClick={openMoodle} className={item}>
            <GraduationCap />
            Moodle course…
          </button>
        </div>
      )}
    </div>
  );
}


/** A recording's second line, the same in the list and the rail's menu: progress while it
 *  transcribes, its status if it isn't transcribed, else its length and date. `plain` drops the
 *  colours (on the open row's tint they fall under 4.5:1; the page itself shows the status). */
function RecentMeta({ r, pct, plain }: { r: Recording; pct: number | null; plain?: boolean }) {
  if (pct != null) return <span className={plain ? undefined : "text-accent"}>Transcribing · {Math.round(pct * 100)}%</span>;
  // a status keeps the date beside it: several untranscribed imports can share a name
  if (r.status !== "ready")
    return (
      <>
        <span className={r.status === "error" && !plain ? "text-danger" : undefined}>{STATUS_WORDS[r.status]}</span> · {formatDay(r.createdAt)}
      </>
    );
  return <>{[r.durationSec != null ? formatDuration(r.durationSec) : null, formatDay(r.createdAt)].filter(Boolean).join(" · ")}</>;
}

/** What's transcribing, for the rail's Recent button: null when nothing is. */
function useRunning(): string | null {
  const recordings = useLibrary((s) => s.recordings);
  const progress = useLibrary((s) => s.progress);
  const running = recordings.filter((r) => r.status === "queued" || r.status === "transcribing");
  if (!running.length) return null;
  if (running.length === 1 && running[0].status === "transcribing") {
    const pct = overallProgress(progress[running[0].id]);
    return pct != null ? `Transcribing · ${Math.round(pct * 100)}%` : "Transcribing";
  }
  const active = running.filter((r) => r.status === "transcribing").length;
  const queued = running.length - active;
  return [active && `${active} transcribing`, queued && `${queued} queued`].filter(Boolean).join(", ");
}

/** Collapsed sidebar: the recent recordings in a popover, all of them, as in the expanded list. */
function RecentMenu() {
  const recordings = useLibrary((s) => s.recordings);
  const progress = useLibrary((s) => s.progress);
  const openRecording = useApp((s) => s.openRecording);
  const currentId = useApp((s) => (s.route.name === "recording" ? s.route.id : null));
  const running = useRunning();
  if (!recordings.length) return null;
  const label = running ? `Recent recordings (${running})` : "Recent recordings";
  return (
    <div className="mt-2">
      <Menu
        // beside the rail, so it never covers Search and Import below
        side="right"
        panelClassName="w-[min(340px,calc(100vw-80px))]"
        items={[
          { heading: "Recent" },
          ...recordings.map((r) => ({
            key: r.id,
            label: r.title,
            title: r.title,
            description: <RecentMeta r={r} pct={overallProgress(progress[r.id])} plain={r.id === currentId} />,
            current: r.id === currentId,
            onSelect: () => openRecording(r.id),
          })),
        ]}
        trigger={(p) => (
          // On a recording page the open recording lives in this menu, so the button carries the "you are here" tint.
          <RailButton {...p} icon={<History />} label="Recent" current={!!currentId} aria-label={label} title={label}>
            {/* something is transcribing: the dot the Settings button uses while a model installs, ringed so it shows on the tint */}
            {/* ringed in the button's own colour: the tint when current */}
            {running && (
              // smaller than the Tasks dot just above: "working" is quieter than "due"
              <span className={clsx("absolute top-2 right-2.5 size-1.5 animate-pulse rounded-full bg-accent ring-2", currentId ? "ring-accent-soft" : "ring-sunken")} aria-hidden />
            )}
          </RailButton>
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
  const currentId = route.name === "recording" ? route.id : null;
  // the Tab stop: the row last moved to with the arrows, else the open recording, else the first
  const [lastFocused, setLastFocused] = useState<string | null>(null);
  const [hintFor, setHintFor] = useState<string | null>(null);
  // a row's tooltip carries its full title only when two lines cut it off (hover or focus)
  const fullTitleIfCut = (e: React.SyntheticEvent<HTMLButtonElement>) => {
    const t = e.currentTarget.querySelector<HTMLElement>("[data-title]");
    e.currentTarget.title = t && t.scrollHeight > t.clientHeight + 1 ? (t.textContent ?? "") : "";
  };
  const has = (id: string | null) => !!id && recordings.some((r) => r.id === id);
  const tabStop = has(lastFocused) ? lastFocused : has(currentId) ? currentId : recordings[0]?.id;
  const list = useRef<HTMLUListElement>(null);
  const fade = useScrollFade(list);
  // Bring the open recording into view when it changes (not on progress ticks), without moving a row that's already visible.
  useEffect(() => {
    setLastFocused(null);
    if (currentId) list.current?.querySelector('[aria-current="page"]')?.scrollIntoView({ block: "nearest" });
  }, [currentId, loaded]);
  return (
    <div className="mt-4 flex min-h-0 flex-1 flex-col">
      <h2 className="px-2.5 pb-1.5 eyebrow">Recent</h2>
      <p id="recent-keys" className="sr-only">
        Arrows move, letters jump to a title, Enter opens.
      </p>
      {loaded && !recordings.length ? (
        <p className="px-2.5 text-[12.5px] text-muted">Recordings you import show up here.</p>
      ) : (
        // One Tab stop: Tab lands on the open recording (or the first), arrows move along the list.
        <ul
          ref={list}
          aria-label="Recent recordings"
          onKeyDown={(e) => {
            navigateWithArrows(e, list.current, "button");
            // type a title's first letters to jump to it, as in the rail's menu; Recent keeps every
            // letter typed here, matched or not, so N doesn't start a note on the page behind
            typeAhead(e, list.current, "button");
            if (e.key.length === 1 && e.key !== " " && !e.ctrlKey && !e.metaKey && !e.altKey) e.preventDefault();
          }}
          onScroll={fade.onScroll}
          style={fade.style}
          className="-mx-1 min-h-0 flex-1 space-y-px overflow-y-auto px-1"
        >
          {recordings.map((r) => {
            const active = r.id === currentId;
            const pct = overallProgress(progress[r.id]);
            return (
              <li key={r.id}>
                <button
                  type="button"
                  onClick={() => openRecording(r.id)}
                  aria-current={active ? "page" : undefined}
                  data-typeahead={r.title}
                  tabIndex={r.id === tabStop ? 0 : -1}
                  onFocus={(e) => {
                    setLastFocused(r.id);
                    // the key hint is read once, on entering the list, not on every arrow press
                    setHintFor(list.current?.contains(e.relatedTarget as Node | null) ? null : r.id);
                    fullTitleIfCut(e);
                  }}
                  aria-describedby={r.id === hintFor ? "recent-keys" : undefined}
                  onMouseEnter={fullTitleIfCut}
                  className={clsx(
                    // scroll-margin: a row scrolled or arrowed to stops clear of the list's edge fades
                    "group relative flex w-full scroll-my-8 items-center gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors",
                    // the open recording: tint plus a bar on the sidebar's left edge (also for Persian titles); hover never changes it
                    active
                      ? "bg-accent-soft before:absolute before:inset-y-1.5 before:left-0 before:w-0.5 before:rounded-full before:bg-accent"
                      : "hover:bg-hover",
                  )}
                >
                  <span className="min-w-0 flex-1">
                    {/* two lines before cutting off, so "… episode 12" and "… episode 13" stay apart */}
                    <span data-title className={clsx("line-clamp-2 text-[13px] break-words", active ? "font-medium text-fg" : "text-fg/90")} dir="auto">
                      {r.title}
                    </span>
                    {/* faint falls under 4.5:1 on the hover grey in dark, so a hovered row's second line is muted */}
                    <span className={clsx("block truncate text-[11.5px] tabular-nums", active ? "text-muted" : "text-faint group-hover:text-muted")}>
                      <RecentMeta r={r} pct={pct} plain={active} />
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
  // shown on every page, the Library's banner included, so the footer doesn't change as you move around
  const needsSetup = modelsLoaded && !hasReadyModel(models);
  const today = useToday((s) => s.day);
  const urgent = useTasks((s) => urgentCount(s.tasks, today));
  const overdue = useTasks((s) => overdueCount(s.tasks, today));
  const openTasks = useTasks((s) => s.tasks.filter((t) => !t.done).length);

  // collapsed, the dot's meaning is in the button's own name and tooltip
  const settingsLabel = installing ? "Settings (installing a speech model)" : needsSetup ? "Settings (speech model needed)" : "Settings";

  const inLibrary = route.name === "library" || route.name === "notes" || route.name === "topics";
  const inSettings = route.name === "settings" || route.name === "models";
  // below 1280px, an opened sidebar lies over the page (the rail keeps its place), and Esc,
  // a click beside it or going somewhere closes it
  const overlay = useApp((s) => s.narrow && s.narrowSidebarOpen);
  useEffect(() => (overlay ? pushEscape(toggle) : undefined), [overlay, toggle]);
  // and while it's open, the recording behind it doesn't take keys (arrows seek, N adds a note)
  useEffect(() => (overlay ? holdPage() : undefined), [overlay]);
  // focus: into the list when it opens over the page; back to the rail's toggle when it closes,
  // unless something else already took focus (a recording opened from it keeps the page's focus)
  const aside = useRef<HTMLElement>(null);
  const wasOverlay = useRef(false);
  useEffect(() => {
    const el = aside.current;
    // (with no recordings yet, the toggle that closes it)
    if (overlay)
      requestAnimationFrame(() =>
        (el?.querySelector<HTMLElement>('ul button[tabindex="0"]') ?? el?.querySelector<HTMLElement>('button[aria-keyshortcuts="Control+B Meta+B"]'))?.focus(),
      );
    else if (wasOverlay.current && (document.activeElement === document.body || el?.contains(document.activeElement)))
      el?.querySelector<HTMLElement>('button[aria-keyshortcuts="Control+B Meta+B"]')?.focus();
    wasOverlay.current = overlay;
  }, [overlay]);

  return (
    <>
    {overlay && (
      <>
        <div className="w-[60px] shrink-0 border-r border-line bg-sunken/60" aria-hidden />
        <div className="fixed inset-0 z-30 bg-black/20 animate-fade-in" onClick={toggle} aria-hidden />
      </>
    )}
    <aside
      ref={aside}
      className={clsx(
        "flex h-full shrink-0 flex-col border-r border-line py-3 transition-[width] duration-200",
        // over the page it needs the same colour, opaque
        overlay ? "fixed inset-y-0 left-0 z-40 bg-[color-mix(in_srgb,var(--sunken)_60%,var(--canvas))] shadow-pop" : "bg-sunken/60",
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
        <IconButton
          label={`${collapsed ? "Expand" : "Collapse"} sidebar (${shortcut("B")})`}
          onClick={toggle}
          size="xs"
          aria-keyshortcuts="Control+B Meta+B"
          // on the rail it sits above the logo, so expanding never puts Library under the pointer
          // (a second click then lands on the logo, not on a place)
          className={collapsed ? "order-first" : undefined}
        >
          {collapsed ? <PanelLeftOpen className="size-4" /> : <PanelLeftClose className="size-4" />}
        </IconButton>
      </div>

      <nav aria-label="Main" className="flex flex-col gap-2">
        <div className={clsx("flex gap-2", collapsed && "flex-col")}>
          <MainAction icon={<Library />} label="Library" route={{ name: "library" }} active={inLibrary} collapsed={collapsed} />
          <MainAction icon={<MessagesSquare />} label="Ask" route={{ name: "ask" }} active={route.name === "ask"} collapsed={collapsed} />
        </div>
        <TasksEntry collapsed={collapsed} active={route.name === "tasks"} urgent={urgent} overdue={overdue} open={openTasks} />
      </nav>

      {/* rail: the places (Library, Ask, Recent, labelled) above the line, the actions below */}
      {collapsed && <RecentMenu />}
      {collapsed && <div className="mt-3 h-px w-8 bg-line" aria-hidden />}
      <QuickActions collapsed={collapsed} />

      {!collapsed ? <RecentList /> : <div className="flex-1" />}

      {/* a hairline between the scrolling list and the fixed footer */}
      {!collapsed && <div className="mt-2 border-t border-line" aria-hidden />}
      {!collapsed && <UpdateReady collapsed={false} />}
      {/* in a landmark of its own, like Library and Ask */}
      <nav aria-label="Settings and help" className={clsx("mt-2 flex items-center gap-1", collapsed && "flex-col")}>
        <button
          type="button"
          onClick={() => navigate({ name: "settings" })}
          aria-current={inSettings ? "page" : undefined}
          title={collapsed ? settingsLabel : undefined}
          aria-label={collapsed ? settingsLabel : undefined}
          className={clsx(
            "relative flex h-8 items-center gap-2 rounded-lg text-[13px] font-medium transition-colors",
            // expanded, it fills the row up to the chip and "?", so its current tint is a full row of
            // its own and those two stay separate targets
            collapsed ? "w-10 justify-center" : "min-w-0 flex-1 px-2.5",
            // current: the open recording's row style (collapsed: the rail's other current icons)
            inSettings
              ? collapsed
                ? "bg-accent-soft text-accent"
                : "bg-accent-soft text-fg before:absolute before:inset-y-1.5 before:left-0 before:w-0.5 before:rounded-full before:bg-accent"
              : "text-muted hover:bg-hover hover:text-fg",
          )}
        >
          <Settings className={clsx("size-4 shrink-0", inSettings && "text-accent")} />
          {!collapsed && "Settings"}
          {(needsSetup || installing) && collapsed && (
            <span
              aria-hidden
              className={clsx("absolute top-1 right-1.5 size-2 rounded-full ring-2", inSettings ? "ring-accent-soft" : "ring-sunken", installing ? "animate-pulse bg-accent" : "bg-warn")}
            />
          )}
        </button>
        {/* not on Speech models itself, which says it in full */}
        {(needsSetup || installing) && !collapsed && route.name !== "models" && (
          // Expanded: say it in words, and go straight to Speech models (one hop, not two)
          <button
            type="button"
            onClick={() => navigate({ name: "models" })}
            title={installing ? "See the speech model's progress" : "Install a speech model to transcribe"}
            aria-label={installing ? "See the speech model's progress" : "Install a speech model"}
            className={clsx(
              // a gap from the Settings row, so the chip doesn't read as part of its tint
              "ml-1 rounded px-1.5 py-0.5 text-[10.5px] font-semibold transition-colors",
              installing ? "bg-accent-soft text-accent hover:bg-accent-soft/70" : "bg-warn-soft text-warn hover:bg-warn-soft/70",
            )}
          >
            {installing ? "Installing…" : "Needs a model"}
          </button>
        )}
        <div className={clsx("flex items-center gap-1", collapsed ? "flex-col" : "ml-auto")}>
          {collapsed && <UpdateReady collapsed />}
          <IconButton label="Keyboard shortcuts (?)" onClick={() => setShortcutsOpen(true)} size="sm">
            <CircleHelp className="size-4" />
          </IconButton>
        </div>
      </nav>
    </aside>
    </>
  );
}
