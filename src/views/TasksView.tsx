import { useMemo, useState } from "react";
import clsx from "clsx";
import { CalendarX, Check, Ellipsis, FileAudio, ListTodo, Pencil, Plus, Search, Trash2 } from "lucide-react";
import { formatTime, pluralize } from "../lib/format";
import { CATEGORIES, PRIORITIES, addDays, filterTasks, groupTasks, isoDay, type TaskShow } from "../lib/tasks";
import { detectDirection } from "../lib/text";
import type { Task, TaskCategory, TaskFields } from "../lib/types";
import { useApp } from "../store/app";
import { useLibrary } from "../store/library";
import { useTasks } from "../store/tasks";
import { toast } from "../store/toasts";
import { Button, IconButton } from "../components/ui/Button";
import { ConfirmDialog } from "../components/ui/Dialog";
import { Menu, type MenuEntry } from "../components/ui/Menu";
import { EmptyState, Segmented, Spinner, inputClass } from "../components/ui/misc";
import { CATEGORY_ICONS, CategoryBadge, DueChip, EMPTY_FIELDS, PriorityBadge, TaskDialog } from "../components/tasks/TaskParts";

const fieldsOf = (t: Task): TaskFields => ({
  title: t.title,
  details: t.details,
  category: t.category,
  priority: t.priority,
  due: t.due,
  owner: t.owner,
});

function TaskRow({ task, onEdit, onDelete }: { task: Task; onEdit: () => void; onDelete: () => void }) {
  const openRecording = useApp((s) => s.openRecording);
  const inLibrary = useLibrary((s) => !!task.recordingId && s.recordings.some((r) => r.id === task.recordingId));
  const { setDone, update } = useTasks.getState();
  const reschedule = (due: string | null) => void update(task.id, { ...fieldsOf(task), due });
  const today = isoDay();
  const items: MenuEntry[] = [
    { key: "edit", label: "Edit…", icon: <Pencil />, onSelect: onEdit },
    { heading: "Due" },
    { key: "today", label: "Today", checked: task.due === today, onSelect: () => reschedule(today) },
    { key: "tomorrow", label: "Tomorrow", checked: task.due === addDays(today, 1), onSelect: () => reschedule(addDays(today, 1)) },
    { key: "week", label: "In a week", checked: task.due === addDays(today, 7), onSelect: () => reschedule(addDays(today, 7)) },
    ...(task.due ? [{ key: "nodate", label: "No deadline", icon: <CalendarX />, onSelect: () => reschedule(null) }] : []),
    { heading: "Priority" },
    ...PRIORITIES.map((p) => ({
      key: `p-${p.id}`,
      label: p.label,
      checked: task.priority === p.id,
      onSelect: () => void update(task.id, { ...fieldsOf(task), priority: p.id }),
    })),
    "separator",
    { key: "delete", label: "Delete task", icon: <Trash2 />, danger: true, onSelect: onDelete },
  ];
  return (
    <li className="group flex items-start gap-3 px-4 py-3">
      <button
        type="button"
        role="checkbox"
        aria-checked={task.done}
        aria-label={task.done ? `Mark “${task.title}” as not done` : `Mark “${task.title}” as done`}
        onClick={() => void setDone(task.id, !task.done)}
        className={clsx(
          "mt-0.5 flex size-[18px] shrink-0 items-center justify-center rounded-full border transition-colors",
          task.done ? "border-ok bg-ok text-white" : "border-line-strong hover:border-accent hover:bg-accent-soft",
        )}
      >
        {task.done && <Check className="size-3" strokeWidth={3} />}
      </button>
      <div className="min-w-0 flex-1" dir={detectDirection(task.title)}>
        <button
          type="button"
          onClick={onEdit}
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
        <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-[12px] text-faint">
          <DueChip due={task.due} dueText={task.dueText} done={task.done} onClick={onEdit} />
          <CategoryBadge category={task.category} />
          {!task.done && <PriorityBadge priority={task.priority} />}
          {task.owner && (
            <span dir="auto" title="Who should do it">
              · {task.owner}
            </span>
          )}
          {task.recordingTitle && (
            <button
              type="button"
              disabled={!inLibrary}
              title={inLibrary ? "Play where it was said" : "The recording was deleted"}
              onClick={() => task.recordingId && openRecording(task.recordingId, task.start != null ? { time: task.start + 0.001, play: true } : undefined)}
              className="inline-flex min-w-0 items-center gap-1 rounded px-1 hover:bg-hover hover:text-fg disabled:pointer-events-none"
            >
              <FileAudio className="size-3 shrink-0" />
              <span className="max-w-[240px] truncate" dir="auto">
                {task.recordingTitle}
              </span>
              {task.start != null && inLibrary && <span className="tabular-nums">{formatTime(task.start)}</span>}
            </button>
          )}
        </div>
      </div>
      <Menu
        align="end"
        items={items}
        trigger={(p) => (
          <IconButton {...p} label="Task actions" size="sm" className="opacity-60 group-hover:opacity-100 focus-visible:opacity-100">
            <Ellipsis className="size-4" />
          </IconButton>
        )}
      />
    </li>
  );
}

function QuickAdd() {
  const [title, setTitle] = useState("");
  const [busy, setBusy] = useState(false);
  const add = async () => {
    const t = title.trim();
    if (!t || busy) return;
    setBusy(true);
    const created = await useTasks.getState().create({ ...EMPTY_FIELDS, title: t });
    setBusy(false);
    if (created) setTitle("");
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

export function TasksView() {
  const { tasks, loaded, error } = useTasks();
  const navigate = useApp((s) => s.navigate);
  const [show, setShow] = useState<TaskShow>("open");
  const [category, setCategory] = useState<TaskCategory | "all">("all");
  const [query, setQuery] = useState("");
  const [editing, setEditing] = useState<Task | null>(null);
  const [deleting, setDeleting] = useState<Task | null>(null);

  const openCount = tasks.filter((t) => !t.done).length;
  const doneCount = tasks.length - openCount;
  const inShow = useMemo(() => filterTasks(tasks, { show, category: "all", query: "" }), [tasks, show]);
  const shown = useMemo(() => filterTasks(tasks, { show, category, query }), [tasks, show, category, query]);
  const groups = useMemo(() => groupTasks(shown), [shown]);
  const counts = useMemo(() => {
    const c = new Map<TaskCategory, number>();
    for (const t of inShow) c.set(t.category, (c.get(t.category) ?? 0) + 1);
    return c;
  }, [inShow]);

  const editingFields = useMemo(() => (editing ? fieldsOf(editing) : EMPTY_FIELDS), [editing]);

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center gap-3 border-b border-line px-6 py-3.5">
        <div className="mr-auto">
          <h1 className="text-[17px] font-semibold">Tasks</h1>
          <p className="text-[12.5px] text-muted">Assignments, readings and follow-ups from your recordings, and anything you add yourself.</p>
        </div>
        {tasks.length > 0 && (
          <div className="relative w-64">
            <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-faint" />
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Filter tasks…"
              aria-label="Filter tasks"
              dir="auto"
              className={clsx(inputClass, "pl-8")}
            />
          </div>
        )}
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto p-6">
        <div className="mx-auto max-w-3xl">
          <QuickAdd />
          {error ? (
            <div className="mt-4 rounded-lg bg-danger-soft px-3 py-2 text-[13px] text-danger">Couldn't load tasks: {error}</div>
          ) : !loaded ? (
            <div className="flex justify-center py-10">
              <Spinner />
            </div>
          ) : tasks.length === 0 ? (
            <EmptyState icon={<ListTodo />} title="No tasks yet" className="pt-14">
              Analyze a recording and its action items (homework, readings, deadlines, follow-ups) show up in its{" "}
              <b className="font-medium text-fg">Overview</b>, ready to add here. To add them without asking, turn on{" "}
              <button type="button" className="text-accent hover:underline" onClick={() => navigate({ name: "settings" })}>
                Add action items to Tasks
              </button>{" "}
              in Settings.
            </EmptyState>
          ) : (
            <>
              <div className="mt-4 flex flex-wrap items-center gap-2">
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
                <div role="radiogroup" aria-label="Kind" className="flex flex-wrap gap-1">
                  {[{ id: "all" as const, plural: "All kinds" }, ...CATEGORIES.filter((c) => counts.get(c.id) || category === c.id)].map((c) => (
                    <button
                      key={c.id}
                      type="button"
                      role="radio"
                      aria-checked={category === c.id}
                      onClick={() => setCategory(c.id)}
                      className={clsx(
                        "inline-flex h-6 items-center gap-1 rounded-full border px-2 text-[12px] transition-colors [&>svg]:size-3",
                        category === c.id ? "border-accent bg-accent-soft text-accent" : "border-line text-muted hover:border-line-strong hover:text-fg",
                      )}
                    >
                      {c.id !== "all" && CATEGORY_ICONS[c.id]}
                      {c.plural}
                      {c.id !== "all" && <span className="tabular-nums text-faint">{counts.get(c.id) ?? 0}</span>}
                    </button>
                  ))}
                </div>
              </div>

              {groups.length === 0 ? (
                <div className="py-10 text-center text-[13px] text-muted">
                  {query.trim() ? (
                    <>
                      No task matches “<span dir="auto">{query}</span>”.
                    </>
                  ) : show === "open" ? (
                    "Nothing left to do here."
                  ) : (
                    "No tasks here."
                  )}
                </div>
              ) : (
                <div className="mt-4 space-y-4">
                  {groups.map((g) => (
                    <section key={g.id} className="overflow-hidden rounded-xl border border-line bg-surface shadow-card">
                      <h2
                        className={clsx(
                          "flex items-center gap-2 border-b border-line bg-sunken/50 px-4 py-2 text-[12.5px] font-semibold",
                          g.id === "overdue" ? "text-danger" : g.id === "today" ? "text-warn" : "text-muted",
                        )}
                      >
                        {g.title}
                        <span className="font-normal text-faint">{g.tasks.length}</span>
                      </h2>
                      <ul className="divide-y divide-line">
                        {g.tasks.map((t) => (
                          <TaskRow key={t.id} task={t} onEdit={() => setEditing(t)} onDelete={() => setDeleting(t)} />
                        ))}
                      </ul>
                    </section>
                  ))}
                  <p className="text-center text-[12px] text-faint">{pluralize(shown.length, "task")}</p>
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
        onClose={() => setEditing(null)}
        onSave={async (f) => {
          if (editing && (await useTasks.getState().update(editing.id, f))) setEditing(null);
        }}
      />
      <ConfirmDialog
        open={!!deleting}
        title="Delete task?"
        message={<span dir="auto">“{deleting?.title}” will be removed from your task list.</span>}
        confirmLabel="Delete"
        danger
        onCancel={() => setDeleting(null)}
        onConfirm={() => {
          const t = deleting;
          setDeleting(null);
          if (t) void useTasks.getState().remove(t.id).then(() => toast.success("Task deleted"));
        }}
      />
    </div>
  );
}
