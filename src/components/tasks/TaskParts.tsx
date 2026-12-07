import { useEffect, useRef, useState, type ReactNode } from "react";
import clsx from "clsx";
import { BookOpen, CalendarClock, Flag, FolderKanban, Forward, GraduationCap, ListChecks, NotebookPen } from "lucide-react";
import { CATEGORIES, PRIORITIES, categoryLabel, dueHint, dueState, formatDue, type DueState } from "../../lib/tasks";
import type { TaskCategory, TaskFields, TaskPriority } from "../../lib/types";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Segmented, inputClass, textareaClass } from "../ui/misc";
import { SelectMenu } from "../ui/SelectMenu";
import { useToday } from "../../store/today";

export const CATEGORY_ICONS: Record<TaskCategory, ReactNode> = {
  assignment: <NotebookPen />,
  reading: <BookOpen />,
  project: <FolderKanban />,
  exam: <GraduationCap />,
  "follow-up": <Forward />,
  task: <ListChecks />,
};

const chip = "inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[11.5px] font-medium leading-4 whitespace-nowrap [&>svg]:size-3";

export function CategoryBadge({ category }: { category: TaskCategory }) {
  return (
    <span className={clsx(chip, "bg-sunken text-muted")}>
      {CATEGORY_ICONS[category]}
      {categoryLabel(category)}
    </span>
  );
}

/** Shown for high and low priority; medium is the unmarked default. */
export function PriorityBadge({ priority }: { priority: TaskPriority }) {
  if (priority === "medium") return null;
  // neutral, not red: red is for what's overdue, and a flag says "high" without shouting
  return priority === "high" ? (
    <span className={clsx(chip, "bg-sunken text-fg")}>
      <Flag />
      High
    </span>
  ) : (
    <span className={clsx(chip, "text-faint")}>
      <Flag />
      Low
    </span>
  );
}

const DUE_TONES: Record<DueState, string> = {
  overdue: "bg-danger-soft text-danger",
  today: "bg-warn-soft text-warn",
  // only overdue and today are coloured; accent here read as "selected"
  soon: "bg-sunken text-muted",
  later: "bg-sunken text-muted",
  none: "bg-sunken text-muted",
};

/** A deadline chip's look, words and tooltip; `today` comes from the shared day (useToday),
 *  so chips roll over at midnight with the groups and the sidebar. */
export function dueChipParts(due: string | null, dueText: string | null, done: boolean | undefined, today: string) {
  const state = done ? "later" : dueState(due, today);
  const hint = due ? dueHint(due, today) : null;
  const said = dueText ? `Said in the recording: “${dueText}”` : null;
  return {
    title: [due && `Due ${due}`, hint, said].filter(Boolean).join(" · "),
    className: clsx(chip, DUE_TONES[state], done && "opacity-70"),
    body: (
      <>
        <CalendarClock />
        {due ? formatDue(due, today) : <span dir="auto">{dueText}</span>}
      </>
    ),
  };
}

/** The deadline: a date colored by urgency, or the words it was said in when there's no date. */
export function DueChip({ due, dueText, done }: { due: string | null; dueText: string | null; done?: boolean }) {
  const today = useToday((s) => s.day);
  if (!due && !dueText) return null;
  const p = dueChipParts(due, dueText, done, today);
  return (
    <span title={p.title} className={p.className}>
      {p.body}
    </span>
  );
}

export const EMPTY_FIELDS: TaskFields = { title: "", details: "", category: "task", priority: "medium", due: null, owner: null };

/** Write or edit a task. */
export function TaskDialog({
  open,
  initial,
  heading,
  saveLabel,
  context,
  onClose,
  onSave,
  focus,
}: {
  open: boolean;
  initial: TaskFields;
  heading: string;
  saveLabel: string;
  /** Where the task came from, shown under the title. */
  context?: ReactNode;
  onClose: () => void;
  onSave: (f: TaskFields) => Promise<unknown>;
  /** "due": open on the Due field (from a date chip), not on the title. */
  focus?: "due";
}) {
  const [f, setF] = useState(initial);
  const dueRef = useRef<HTMLInputElement>(null);
  const today = useToday((s) => s.day);
  // opened from a date chip ("Pick a date…"): open the calendar too, where the webview can
  useEffect(() => {
    if (!open || focus !== "due") return;
    const t = window.setTimeout(() => {
      try {
        dueRef.current?.showPicker?.();
      } catch {
        // not allowed or not supported here: the field has focus, which is enough
      }
    }, 120);
    return () => window.clearTimeout(t);
  }, [open, focus]);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (open) setF(initial);
  }, [open, initial]);
  const set = (patch: Partial<TaskFields>) => setF((x) => ({ ...x, ...patch }));
  const ok = f.title.trim().length > 0;
  const submit = async () => {
    if (!ok || busy) return;
    setBusy(true);
    try {
      await onSave({ ...f, title: f.title.trim(), owner: f.owner?.trim() || null });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={heading}
      description={context}
      initialFocus={focus === "due" ? dueRef : undefined}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!ok} loading={busy} onClick={() => void submit()}>
            {saveLabel}
          </Button>
        </>
      }
    >
      <form
        className="space-y-3"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <Field label="Task" htmlFor="task-title">
          <input id="task-title" value={f.title} onChange={(e) => set({ title: e.target.value })} dir="auto" className={inputClass} />
        </Field>
        <Field label="Details" htmlFor="task-details">
          <textarea
            id="task-details"
            rows={3}
            value={f.details}
            onChange={(e) => set({ details: e.target.value })}
            dir="auto"
            placeholder="Pages, exercise numbers, where to hand it in…"
            className={textareaClass}
          />
        </Field>
        <div className="grid grid-cols-2 gap-3">
          <Field label="Kind" htmlFor="task-category">
            {/* the app's one picker, not a native <select> */}
            <SelectMenu<TaskCategory>
              id="task-category"
              ariaLabel="Kind"
              inDialog
              fill
              value={f.category}
              onChange={(category) => set({ category })}
              options={CATEGORIES.map((c) => ({ value: c.id, label: c.label, icon: CATEGORY_ICONS[c.id] }))}
            />
          </Field>
          <Field label="Priority">
            {/* the regular size: about the height of the fields beside it */}
            <Segmented<TaskPriority>
              fill
              label="Priority"
              value={f.priority}
              onChange={(priority) => set({ priority })}
              options={PRIORITIES.map((p) => ({ value: p.id, label: p.label }))}
            />
          </Field>
          <Field label="Due date" htmlFor="task-due">
            <input ref={dueRef} id="task-due" type="date" value={f.due ?? ""} onChange={(e) => set({ due: e.target.value || null })} className={inputClass} />
            {/* the native field's numbers ("12/04/2026") in the app's words, as on the chips */}
            {f.due && (
              // in the date's own tone, as on its chip: red overdue, amber today
              <p
                className={clsx(
                  "mt-1 text-[11.5px]",
                  dueState(f.due, today) === "overdue" ? "text-danger" : dueState(f.due, today) === "today" ? "text-warn" : "text-muted",
                )}
              >
                {[formatDue(f.due, today), dueHint(f.due, today)].filter(Boolean).join(" · ")}
              </p>
            )}
          </Field>
          <Field label="Who" htmlFor="task-owner">
            <input
              id="task-owner"
              value={f.owner ?? ""}
              onChange={(e) => set({ owner: e.target.value })}
              dir="auto"
              placeholder="Optional"
              className={inputClass}
            />
          </Field>
        </div>
        {/* Enter in a field submits */}
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}

function Field({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
  return (
    <div>
      <label htmlFor={htmlFor} className="mb-1 block text-[12px] font-medium text-muted">
        {label}
      </label>
      {children}
    </div>
  );
}
