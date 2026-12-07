// Task list logic: categories, deadlines relative to today, ranking and grouping.
// Dates are local calendar days written as YYYY-MM-DD.

import type { ActionItem, Task, TaskCategory, TaskPriority } from "./types";
import { normalizeForMatch } from "./text";

export const CATEGORIES: { id: TaskCategory; label: string; plural: string }[] = [
  { id: "assignment", label: "Assignment", plural: "Assignments" },
  { id: "reading", label: "Reading", plural: "Reading" },
  { id: "project", label: "Project", plural: "Projects" },
  { id: "exam", label: "Exam prep", plural: "Exam prep" },
  { id: "follow-up", label: "Follow-up", plural: "Follow-ups" },
  // "Other" on the badge too: a "Task" badge on a task says nothing
  { id: "task", label: "Other", plural: "Other" },
];

export const PRIORITIES: { id: TaskPriority; label: string }[] = [
  { id: "high", label: "High" },
  { id: "medium", label: "Medium" },
  { id: "low", label: "Low" },
];

export function categoryLabel(c: TaskCategory): string {
  return CATEGORIES.find((x) => x.id === c)?.label ?? "Task";
}

/** Same key as the backend's `tasks::item_key`: case and spacing ignored. */
export function itemKey(text: string): string {
  return text.trim().split(/\s+/).join(" ").toLowerCase();
}

/** Keys of the action items of a recording that are already on the task list. */
export function addedKeys(tasks: readonly Task[], recordingId: string): Set<string> {
  const keys = new Set<string>();
  for (const t of tasks) {
    if (t.recordingId !== recordingId) continue;
    keys.add(itemKey(t.sourceText ?? t.title));
  }
  return keys;
}

/** One line for text exports and docs: `Read chapter 3 (Reza; due 2026-12-12, "by Friday")`. */
export function actionItemLine(i: ActionItem): string {
  const extra: string[] = [];
  if (i.owner) extra.push(i.owner);
  if (i.due && i.dueText) extra.push(`due ${i.due}, "${i.dueText}"`);
  else if (i.due) extra.push(`due ${i.due}`);
  else if (i.dueText) extra.push(`due "${i.dueText}"`);
  return extra.length ? `${i.text} (${extra.join("; ")})` : i.text;
}

// ---- dates

/** Today (or `d`) as a local YYYY-MM-DD. */
export function isoDay(d: Date = new Date()): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/** Local midnight of a YYYY-MM-DD day; null when it isn't one. */
export function parseDay(day: string | null | undefined): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day ?? "");
  if (!m) return null;
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  return d.getMonth() === Number(m[2]) - 1 ? d : null;
}

/** Whole days from `today` to `day` (negative = past); null without a valid day. */
export function daysUntil(day: string | null | undefined, today: string = isoDay()): number | null {
  const a = parseDay(today);
  const b = parseDay(day);
  if (!a || !b) return null;
  return Math.round((b.getTime() - a.getTime()) / 86_400_000);
}

export function addDays(day: string, n: number): string {
  const d = parseDay(day) ?? new Date();
  d.setDate(d.getDate() + n);
  return isoDay(d);
}

export type DueState = "overdue" | "today" | "soon" | "later" | "none";

/** How urgent a deadline is: past, today, within a week, later, or no deadline. */
export function dueState(due: string | null, today: string = isoDay()): DueState {
  const n = daysUntil(due, today);
  if (n == null) return "none";
  if (n < 0) return "overdue";
  if (n === 0) return "today";
  return n <= 7 ? "soon" : "later";
}

/** `"Today"`, `"Tomorrow"`, `"Yesterday"`, `"Fri"` within a week, else `"Dec 12"` (with the year when it differs). */
export function formatDue(due: string, today: string = isoDay()): string {
  const d = parseDay(due);
  const n = daysUntil(due, today);
  if (!d || n == null) return due;
  if (n === 0) return "Today";
  if (n === 1) return "Tomorrow";
  if (n === -1) return "Yesterday";
  if (n > 1 && n < 7) return d.toLocaleDateString(undefined, { weekday: "long" });
  const sameYear = d.getFullYear() === parseDay(today)?.getFullYear();
  return d.toLocaleDateString(undefined, sameYear ? { month: "short", day: "numeric" } : { month: "short", day: "numeric", year: "numeric" });
}

/** `"3 days overdue"`, `"in 5 days"`, or null for today/tomorrow/yesterday and no date. */
export function dueHint(due: string | null, today: string = isoDay()): string | null {
  const n = daysUntil(due, today);
  if (n == null || Math.abs(n) <= 1) return null;
  return n < 0 ? `${-n} days overdue` : `in ${n} days`;
}

// ---- ranking and grouping

const PRIORITY_RANK: Record<TaskPriority, number> = { high: 0, medium: 1, low: 2 };

/** Open before done; then the nearest deadline (none last), priority, oldest first.
 *  Done tasks: most recently finished first. */
export function compareTasks(a: Task, b: Task): number {
  if (a.done !== b.done) return a.done ? 1 : -1;
  if (a.done) return (b.doneAt ?? "").localeCompare(a.doneAt ?? "");
  if (!a.due !== !b.due) return a.due ? -1 : 1;
  if (a.due && b.due && a.due !== b.due) return a.due < b.due ? -1 : 1;
  const p = PRIORITY_RANK[a.priority] - PRIORITY_RANK[b.priority];
  if (p) return p;
  return a.createdAt.localeCompare(b.createdAt);
}

export type TaskGroupId = "overdue" | "today" | "week" | "later" | "none" | "done";

export interface TaskGroup {
  id: TaskGroupId;
  title: string;
  tasks: Task[];
}

const GROUP_TITLES: Record<TaskGroupId, string> = {
  overdue: "Overdue",
  today: "Today",
  week: "Next 7 days",
  later: "Later",
  // "due date" everywhere (Due, Add due date, No due date): one word for one idea; and a task
  // can have a deadline in words without a date
  none: "No due date",
  done: "Done",
};

/** Tasks in deadline groups, each ranked; empty groups left out. */
export function groupTasks(tasks: readonly Task[], today: string = isoDay()): TaskGroup[] {
  const by: Record<TaskGroupId, Task[]> = { overdue: [], today: [], week: [], later: [], none: [], done: [] };
  for (const t of [...tasks].sort(compareTasks)) {
    if (t.done) {
      by.done.push(t);
      continue;
    }
    const s = dueState(t.due, today);
    by[s === "soon" ? "week" : s].push(t);
  }
  return (Object.keys(by) as TaskGroupId[])
    .filter((id) => by[id].length)
    .map((id) => ({ id, title: GROUP_TITLES[id], tasks: by[id] }));
}

export type TaskShow = "open" | "done" | "all";

export interface TaskFilter {
  show: TaskShow;
  category: TaskCategory | "all";
  query: string;
}

/** The filter's text matches the way the Library's does: Arabic and Persian letter and digit
 *  forms count as the same (ي/ی, ك/ک, ۳/3…), and case doesn't matter. */
export function filterTasks(tasks: readonly Task[], f: TaskFilter): Task[] {
  const q = normalizeForMatch(f.query.trim()).toLowerCase();
  return tasks.filter(
    (t) =>
      (f.show === "all" || (f.show === "done") === t.done) &&
      (f.category === "all" || t.category === f.category) &&
      (!q ||
        [t.title, t.details, t.owner ?? "", t.recordingTitle ?? "", t.dueText ?? ""].some((s) =>
          normalizeForMatch(s).toLowerCase().includes(q),
        )),
  );
}

/** Open tasks past their day: the sidebar badge turns red for these (amber for today only). */
export function overdueCount(tasks: readonly Task[], today: string = isoDay()): number {
  return tasks.filter((t) => !t.done && t.due != null && t.due < today).length;
}

/** Open tasks due today or earlier: what the sidebar badge counts. */
export function urgentCount(tasks: readonly Task[], today: string = isoDay()): number {
  return tasks.filter((t) => !t.done && t.due != null && t.due <= today).length;
}
