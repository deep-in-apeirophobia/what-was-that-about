import { useEffect, useMemo, useState } from "react";
import clsx from "clsx";
import { CalendarPlus, Check, ChevronDown, Ellipsis, FileAudio, ListTodo, Pencil, Plus, Search, Trash2, User } from "lucide-react";
import { formatTime } from "../lib/format";
import { CATEGORIES, PRIORITIES, addDays, categoryLabel, filterTasks, formatDue, groupTasks, type TaskShow } from "../lib/tasks";
import { detectDirection } from "../lib/text";
import type { Task, TaskCategory, TaskFields } from "../lib/types";
import { goToSettings, useApp } from "../store/app";
import { useLibrary } from "../store/library";
import { useTasks } from "../store/tasks";
import { useToday } from "../store/today";
import { toast } from "../store/toasts";
import { Button, IconButton } from "../components/ui/Button";
import { Menu, type MenuEntry } from "../components/ui/Menu";
import { EmptyState, Segmented, Spinner, inputClass, inputSmallClass } from "../components/ui/misc";
import { SelectMenu } from "../components/ui/SelectMenu";
import { CATEGORY_ICONS, DueChip, EMPTY_FIELDS, TaskDialog, dueChipParts } from "../components/tasks/TaskParts";

const fieldsOf = (t: Task): TaskFields => ({
  title: t.title,
  details: t.details,
  category: t.category,
  priority: t.priority,
  due: t.due,
  owner: t.owner,
});

/** The checkbox to move to when a row leaves the list (ticked or reopened, or deleted): the
 *  next one, else the one before, else the Show filter's current choice, else (the last task
 *  gone, and the filters with it) the New task field. */
function focusAfterLeaving(row: HTMLElement | null): void {
  const boxes = Array.from(document.querySelectorAll<HTMLElement>("[data-task-id] button[role=checkbox]"));
  const i = boxes.findIndex((b) => row?.contains(b));
  const next = boxes[i + 1] ?? boxes[i - 1];
  const id = next?.closest<HTMLElement>("[data-task-id]")?.dataset.taskId;
  requestAnimationFrame(() =>
    ((id && document.querySelector<HTMLElement>(`[data-task-id="${id}"] button[role=checkbox]`)) ||
      document.querySelector<HTMLElement>('[role=radiogroup][aria-label="Show"] [aria-checked=true]') ||
      document.querySelector<HTMLElement>('input[aria-label="New task"]'))?.focus(),
  );
}

function TaskRow({
  task,
  onEdit,
  onDelete,
  onMoved,
  leavesWhenToggled,
  flash,
}: {
  task: Task;
  /** `"due"`: open the dialog on the Due field (from a date chip). */
  onEdit: (focus?: "due") => void;
  onDelete: () => void;
  /** Its date changed: the row may have moved to another group. */
  onMoved: (t: Task) => void;
  /** Ticking or reopening it removes the row (the Open and Done views). */
  leavesWhenToggled: boolean;
  flash?: boolean;
}) {
  const openRecording = useApp((s) => s.openRecording);
  const inLibrary = useLibrary((s) => !!task.recordingId && s.recordings.some((r) => r.id === task.recordingId));
  const { setDone, update } = useTasks.getState();
  // a new date can move the row to another group: show it there
  const reschedule = (due: string | null) => void update(task.id, { ...fieldsOf(task), due }).then((t) => t && onMoved(t));
  const today = useToday((s) => s.day);
  const dueChoices = (withNone: boolean): MenuEntry[] => [
    { key: "today", label: "Today", checked: task.due === today, onSelect: () => reschedule(today) },
    { key: "tomorrow", label: "Tomorrow", checked: task.due === addDays(today, 1), onSelect: () => reschedule(addDays(today, 1)) },
    { key: "week", label: "In a week", checked: task.due === addDays(today, 7), onSelect: () => reschedule(addDays(today, 7)) },
    // a choice like the others, so it lines up (only offered when there is a date)
    ...(withNone ? [{ key: "nodate", label: "No due date", checked: false, onSelect: () => reschedule(null) }] : []),
  ];
  // the due date has one control, its chip; the ⋯ menu keeps the rest
  const items: MenuEntry[] = [
    { key: "edit", label: "Edit…", icon: <Pencil />, onSelect: () => onEdit() },
    { heading: "Priority" },
    ...PRIORITIES.map((p) => ({
      key: `p-${p.id}`,
      label: p.label,
      checked: task.priority === p.id,
      onSelect: () => void update(task.id, { ...fieldsOf(task), priority: p.id }),
    })),
    "separator",
    // no confirmation: it goes with an Undo toast, like a note
    { key: "delete", label: "Delete task", icon: <Trash2 />, danger: true, onSelect: onDelete },
  ];
  return (
    // scroll margin: a row scrolled or moved to stops clear of the sticky New task field
    <li data-task-id={task.id} className={clsx("group flex scroll-mt-16 items-start gap-3 px-4 py-3 transition-colors last:rounded-b-xl", flash && "bg-active-row")}>
      {/* a 24px target around an 18px circle */}
      <button
        type="button"
        role="checkbox"
        aria-checked={task.done}
        aria-label={task.done ? `Mark “${task.title}” as not done` : `Mark “${task.title}” as done`}
        onClick={(e) => {
          const row = e.currentTarget.closest<HTMLElement>("li");
          // in Open a ticked row leaves, in Done a reopened one does: keep the keyboard's place
          if (leavesWhenToggled) focusAfterLeaving(row);
          const fromKeyboard = e.detail === 0;
          void setDone(task.id, !task.done).then((ok) => {
            // in All the row moves between groups (it's remounted): the keyboard follows it
            if (ok && !leavesWhenToggled && fromKeyboard)
              requestAnimationFrame(() => document.querySelector<HTMLElement>(`[data-task-id="${task.id}"] button[role=checkbox]`)?.focus());
            // only when the row leaves (otherwise it's in view), only once saved, and named;
            // either way: done in Open, reopened in Done
            if (ok && leavesWhenToggled)
              toast.success(task.done ? "Reopened" : "Marked done", task.title, { label: "Undo", onClick: () => void setDone(task.id, task.done) });
          });
        }}
        className="group/check -m-[3px] flex size-6 shrink-0 items-center justify-center rounded-full"
      >
        <span
          className={clsx(
            "flex size-[18px] items-center justify-center rounded-full border-[1.5px] transition-colors",
            task.done ? "border-ok bg-ok text-white" : "border-faint group-hover/check:border-accent group-hover/check:bg-accent-soft",
          )}
        >
          {task.done && <Check className="size-3" strokeWidth={3} />}
        </span>
      </button>
      <div className="min-w-0 flex-1" dir={detectDirection(task.title)}>
        <button
          type="button"
          onClick={() => onEdit()}
          dir="auto"
          className={clsx("block max-w-full text-start text-[13.5px] leading-snug hover:underline", task.done ? "text-faint line-through" : "font-medium")}
        >
          {task.title}
        </button>
        {task.details && !task.done && (
          <p className="mt-0.5 line-clamp-2 text-[12.5px] text-muted" dir="auto">
            {task.details}
          </p>
        )}
        {/* on the reveal tint, faint falls under 4.5:1 in dark: muted while it's tinted */}
        <div className={clsx("mt-1.5 flex flex-wrap items-center gap-1.5 text-[12px]", flash ? "text-muted" : "text-faint")}>
          {/* one due-date control: the chip (or "Add due date") opens the quick choices and
              "Pick a date…"; a done task's chip just shows when it was due */}
          {task.done ? (
            <DueChip due={task.due} dueText={task.dueText} done />
          ) : (
            <Menu
              items={[
                // the current date in the heading (a hint on "Pick a date…" cut its label)
                { heading: task.due ? `Due ${formatDue(task.due, today)}` : "Due date" },
                ...dueChoices(!!task.due),
                "separator",
                { key: "pick", label: "Pick a date…", icon: <CalendarPlus />, onSelect: () => onEdit("due") },
              ]}
              trigger={(p) => {
                if (!task.due && !task.dueText)
                  return (
                    <button
                      {...p}
                      type="button"
                      data-due-control
                      className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[11.5px] font-medium text-muted hover:bg-hover hover:text-fg"
                    >
                      <CalendarPlus className="size-3" />
                      Add due date
                    </button>
                  );
                const chip = dueChipParts(task.due, task.dueText, false, today);
                return (
                  // a control, not a badge: a chevron, and a name that says what it does
                  <button
                    {...p}
                    type="button"
                    data-due-control
                    title={chip.title}
                    aria-label={`Change due date: ${chip.title}`}
                    className={clsx(chip.className, "hover:brightness-95 dark:hover:brightness-125")}
                  >
                    {chip.body}
                    <ChevronDown className="!size-2.5 opacity-70" />
                  </button>
                );
              }}
            />
          )}
          {/* kind and priority as plain text, as in the Summary: the date is the one pill, and the
              one control, on the row */}
          <span className="inline-flex items-center gap-1 [&>svg]:size-3">
            {CATEGORY_ICONS[task.category]}
            {categoryLabel(task.category)}
            {/* plain text, but High still stands out */}
            {!task.done && task.priority === "high" && <span className="font-medium text-fg">· High</span>}
            {!task.done && task.priority === "low" && <span>· Low</span>}
          </span>
          {task.owner && (
            <span className="inline-flex items-center gap-1" title="Who should do it">
              <User className="size-3 shrink-0" />
              <span dir="auto">{task.owner}</span>
            </span>
          )}
          {task.recordingTitle && (
            <button
              type="button"
              disabled={!inLibrary}
              title={!inLibrary ? "The recording was deleted" : task.start != null ? "Play where it was said" : "Open the recording"}
              onClick={() => task.recordingId && openRecording(task.recordingId, task.start != null ? { time: task.start + 0.001, play: true } : undefined)}
              className="inline-flex min-w-0 items-center gap-1 rounded px-1 hover:bg-hover hover:text-fg disabled:pointer-events-none"
            >
              <FileAudio className="size-3 shrink-0" />
              <span className="max-w-[240px] truncate" dir="auto">
                {task.recordingTitle}
              </span>
              {/* the moment in accent: this plays (as the Summary's time pill says) */}
              {task.start != null && inLibrary && <span className="font-medium text-accent tabular-nums">{formatTime(task.start)}</span>}
            </button>
          )}
        </div>
      </div>
      <Menu
        align="end"
        items={items}
        trigger={(p) => (
          // full strength: dimmed it fell under 3:1 against the card
          // named with its task: a screen reader lists many of these
          <IconButton {...p} label={`Task actions: ${task.title}`} title="Task actions" size="sm">
            <Ellipsis className="size-4" />
          </IconButton>
        )}
      />
    </li>
  );
}

function QuickAdd({ onAdded }: { onAdded: (t: Task) => void }) {
  const [title, setTitle] = useState("");
  const [busy, setBusy] = useState(false);
  const add = async () => {
    const t = title.trim();
    if (!t || busy) return;
    setBusy(true);
    const created = await useTasks.getState().create({ ...EMPTY_FIELDS, title: t });
    setBusy(false);
    if (created) {
      // clear what was saved, not the next task already being typed
      setTitle((now) => (now.trim() === t ? "" : now));
      onAdded(created);
    }
  };
  return (
    <form
      className="flex gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        void add();
      }}
    >
      <input
        value={title}
        onChange={(e) => setTitle(e.target.value)}
        placeholder="Add a task…"
        aria-label="New task"
        dir="auto"
        className={inputClass}
      />
      <Button type="submit" icon={<Plus className="size-3.5" />} disabled={!title.trim()} loading={busy}>
        Add
      </Button>
    </form>
  );
}

export function TasksView({ focus }: { focus?: string }) {
  const { tasks, loaded, error } = useTasks();
  const [show, setShow] = useState<TaskShow>("open");
  const [category, setCategory] = useState<TaskCategory | "all">("all");
  const [query, setQuery] = useState("");
  const [editing, setEditing] = useState<Task | null>(null);
  const [editFocus, setEditFocus] = useState<"due" | undefined>();
  const today = useToday((s) => s.day);

  // the Show counts follow the text filter too, like the kind counts: they match what's listed
  const matching = useMemo(() => filterTasks(tasks, { show: "all", category, query }), [tasks, category, query]);
  const openCount = matching.filter((t) => !t.done).length;
  const doneCount = matching.length - openCount;
  // kind counts follow the Show filter and the text, so they add up to what's listed
  const inShow = useMemo(() => filterTasks(tasks, { show, category: "all", query }), [tasks, show, query]);
  // the same kinds in every view (those the list has at all), so the control keeps its shape
  const kinds = useMemo(() => CATEGORIES.filter((c) => tasks.some((t) => t.category === c.id)), [tasks]);
  const shown = useMemo(() => filterTasks(tasks, { show, category, query }), [tasks, show, category, query]);
  // regrouped when the day changes (Today becomes Overdue at midnight)
  const groups = useMemo(() => groupTasks(shown, today), [shown, today]);
  const counts = useMemo(() => {
    const c = new Map<TaskCategory, number>();
    for (const t of inShow) c.set(t.category, (c.get(t.category) ?? 0) + 1);
    return c;
  }, [inShow]);

  const editingFields = useMemo(() => (editing ? fieldsOf(editing) : EMPTY_FIELDS), [editing]);

  // Show one task (a new one, or one picked in Search): clear any filter that hides it,
  // scroll to it and tint it for a moment.
  const [revealing, setRevealing] = useState<string | null>(null);
  // bumped per reveal, so a second move of the same task (within the tint) still refocuses
  const [revealN, setRevealN] = useState(0);
  // `focusOn`: which of the row's controls gets focus (it moved under the keyboard, or was
  // opened from Search or the Summary); none keeps focus where it is (quick add's input)
  const [focusRevealed, setFocusRevealed] = useState<"due" | "row" | null>(null);
  const reveal = (t: Task, focusOn: "due" | "row" | null = null) => {
    // clear only the filters that hide it; the rest of the user's place stays
    if (show !== "all" && (show === "done") !== t.done) setShow(t.done ? "done" : "open");
    if (category !== "all" && category !== t.category) setCategory("all");
    if (query.trim() && !filterTasks([t], { show: "all", category: "all", query }).length) setQuery("");
    setRevealing(t.id);
    setRevealN((n) => n + 1);
    setFocusRevealed(focusOn);
  };
  // a chosen kind that's gone (its last task deleted) or no longer shown mustn't keep filtering
  useEffect(() => {
    if (category !== "all" && (kinds.length < 2 || !kinds.some((k) => k.id === category))) setCategory("all");
  }, [category, kinds]);
  useEffect(() => {
    const t = focus ? tasks.find((x) => x.id === focus) : undefined;
    // picked in Search or "View task": the keyboard goes there too
    if (t) reveal(t, "row");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus, loaded]);
  useEffect(() => {
    if (!revealing) return;
    requestAnimationFrame(() => {
      const row = document.querySelector<HTMLElement>(`[data-task-id="${revealing}"]`);
      // nearest: rescheduling a few in a row shouldn't drag the page about
      row?.scrollIntoView({ block: "nearest", behavior: "smooth" });
      const target =
        focusRevealed === "due"
          ? row?.querySelector<HTMLElement>("[data-due-control]")
          : focusRevealed === "row"
            ? row?.querySelector<HTMLElement>("button[role=checkbox]")
            : null;
      target?.focus({ preventScroll: true });
    });
    const t = setTimeout(() => setRevealing(null), 1600);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [revealing, revealN]);
  const filtered = category !== "all" || !!query.trim();
  const clearFilters = () => {
    setCategory("all");
    setQuery("");
  };

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center gap-3 border-b border-line px-6 py-3.5">
        <div className="mr-auto">
          <h1 className="text-[17px] font-semibold">Tasks</h1>
          <p className="text-[12.5px] text-muted">Assignments, readings and follow-ups from your recordings, and anything you add yourself.</p>
        </div>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto p-6">
        <div className="mx-auto max-w-3xl">
          {/* stays at the top while the list scrolls, so revealing a new task never hides it */}
          <div className="sticky -top-6 z-10 -mx-6 -mt-6 bg-canvas px-6 pt-6 pb-3">
            <QuickAdd onAdded={reveal} />
          </div>
          {error ? (
            <div className="mt-4 flex items-center gap-3 rounded-lg bg-danger-soft px-3 py-2 text-[13px] text-danger">
              <span className="min-w-0 flex-1">Couldn't load tasks: {error}</span>
              <Button size="sm" onClick={() => void useTasks.getState().load()}>
                Try again
              </Button>
            </div>
          ) : !loaded ? (
            <div className="flex justify-center py-10">
              <Spinner />
            </div>
          ) : tasks.length === 0 ? (
            <EmptyState icon={<ListTodo />} title="No tasks yet" className="pt-14">
              Action items from a recording's <b className="font-medium text-fg">Summary</b> land here. Type one above, or turn on{" "}
              <button type="button" className="text-accent hover:underline" onClick={() => goToSettings("auto-add-tasks", true)}>
                Add action items to Tasks
              </button>
              .
            </EmptyState>
          ) : (
            <>
              {/* status, kind and text on one row: nothing jumps between views */}
              <div className="mt-4 flex items-center gap-2">
                <Segmented<TaskShow>
                  label="Show"
                  size="sm"
                  value={show}
                  onChange={setShow}
                  options={[
                    { value: "open", label: `Open ${openCount}` },
                    { value: "done", label: `Done ${doneCount}` },
                    { value: "all", label: "All" },
                  ]}
                />
                {/* the kinds as one picker beside the other filters: one row of controls, the
                    same shape in every view; kinds with nothing in view aren't offered */}
                {kinds.length > 1 && (
                  <SelectMenu<TaskCategory | "all">
                    size="sm"
                    ariaLabel="Kind"
                    className="w-36"
                    value={category}
                    onChange={setCategory}
                    options={[
                      { value: "all", label: "All kinds", hint: String(inShow.length) },
                      ...kinds
                        .filter((c) => counts.get(c.id) || c.id === category)
                        .map((c) => ({ value: c.id, label: c.plural, icon: CATEGORY_ICONS[c.id], hint: String(counts.get(c.id) ?? 0) })),
                    ]}
                  />
                )}
                <div className="relative ml-auto w-48">
                  <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-faint" />
                  <input
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    placeholder="Filter…"
                    aria-label="Filter tasks"
                    dir="auto"
                    // the small field: as tall as the segments beside it
                    className={clsx(inputSmallClass, "w-full pl-8")}
                  />
                </div>
              </div>

              {groups.length === 0 ? (
                <div className="py-10 text-center text-[13px] text-muted">
                  {/* filtered empty isn't "all done": say which, and offer the way out */}
                  {filtered ? (
                    <>
                      No {show === "all" ? "" : `${show} `}tasks match these filters.{" "}
                      <button type="button" onClick={clearFilters} className="text-accent hover:underline">
                        Clear filters
                      </button>
                    </>
                  ) : show === "open" ? (
                    "Nothing left to do."
                  ) : show === "done" ? (
                    "Nothing done yet."
                  ) : (
                    "No tasks here."
                  )}
                </div>
              ) : (
                <div className="mt-4 space-y-4">
                  {groups.map((g) => (
                    // no overflow-hidden: a row's ⋯ menu has to open past the card's edge
                    <section key={g.id} className="rounded-xl border border-line bg-surface shadow-card">
                      {/* in the Done view the one group's header would repeat "Done 1" from just above */}
                      {show !== "done" && <h2
                        className={clsx(
                          "flex items-center gap-2 rounded-t-xl border-b border-line bg-sunken/50 px-4 py-2 text-[12.5px] font-semibold",
                          g.id === "overdue" ? "text-danger" : g.id === "today" ? "text-warn" : "text-muted",
                        )}
                      >
                        {g.title}
                        <span className="font-normal text-faint">{g.tasks.length}</span>
                      </h2>}
                      <ul className="divide-y divide-line">
                        {g.tasks.map((t) => (
                          <TaskRow key={t.id} task={t} flash={t.id === revealing} onEdit={(focus) => {
                              setEditFocus(focus);
                              setEditing(t);
                            }}
                            onMoved={(moved) => reveal(moved, "due")}
                            leavesWhenToggled={show !== "all"}
                            onDelete={() => {
                              focusAfterLeaving(document.querySelector(`[data-task-id="${t.id}"]`));
                              void useTasks.getState().remove(t.id);
                            }} />
                        ))}
                      </ul>
                    </section>
                  ))}
                </div>
              )}
            </>
          )}
        </div>
      </div>

      <TaskDialog
        open={!!editing}
        initial={editingFields}
        heading="Edit task"
        saveLabel="Save"
        context={
          editing?.dueText ? (
            <span dir="auto">Deadline as it was said: “{editing.dueText}”</span>
          ) : editing?.recordingTitle ? (
            <span dir="auto">From {editing.recordingTitle}</span>
          ) : undefined
        }
        focus={editFocus}
        onClose={() => setEditing(null)}
        onSave={async (f) => {
          const saved = editing && (await useTasks.getState().update(editing.id, f));
          if (saved) {
            setEditing(null);
            // a new date may move it to another group, a new kind or wording may filter it out:
            // show it either way, with focus on its row (the dialog's opener may be gone)
            reveal(saved, "row");
          }
        }}
      />
    </div>
  );
}
