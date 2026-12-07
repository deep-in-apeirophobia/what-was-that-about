import { describe, expect, it } from "vitest";
import { analysisForDocs } from "./docBridge";
import {
  actionItemLine,
  addDays,
  addedKeys,
  daysUntil,
  dueHint,
  dueState,
  filterTasks,
  formatDue,
  groupTasks,
  itemKey,
  parseDay,
  urgentCount,
} from "./tasks";
import type { ActionItem, Analysis, Task } from "./types";

const TODAY = "2026-12-05"; // a Saturday

function task(title: string, f: Partial<Task> = {}): Task {
  return {
    id: title,
    recordingId: null,
    recordingTitle: null,
    start: null,
    title,
    details: "",
    category: "task",
    priority: "medium",
    due: null,
    dueText: null,
    owner: null,
    sourceText: null,
    done: false,
    doneAt: null,
    createdAt: "2026-12-01T10:00:00Z",
    updatedAt: "2026-12-01T10:00:00Z",
    ...f,
  };
}

const item = (text: string, f: Partial<ActionItem> = {}): ActionItem => ({
  text,
  details: "",
  category: "task",
  priority: "medium",
  owner: null,
  due: null,
  dueText: null,
  segments: [],
  start: null,
  ...f,
});

describe("dates", () => {
  it("parses only real days", () => {
    expect(parseDay("2026-02-30")).toBeNull();
    expect(parseDay("12/05/2026")).toBeNull();
    expect(parseDay("2026-12-31")?.getDate()).toBe(31);
  });

  it("counts days across months and years", () => {
    expect(daysUntil("2027-01-02", TODAY)).toBe(28);
    expect(daysUntil("2026-12-01", TODAY)).toBe(-4);
    expect(daysUntil(null, TODAY)).toBeNull();
    expect(addDays("2026-12-30", 3)).toBe("2027-01-02");
  });

  it("rates deadlines by urgency", () => {
    expect(dueState("2026-12-04", TODAY)).toBe("overdue");
    expect(dueState(TODAY, TODAY)).toBe("today");
    expect(dueState("2026-12-12", TODAY)).toBe("soon");
    expect(dueState("2026-12-13", TODAY)).toBe("later");
    expect(dueState(null, TODAY)).toBe("none");
  });

  it("names near days and hints at distance", () => {
    expect(formatDue(TODAY, TODAY)).toBe("Today");
    expect(formatDue("2026-12-06", TODAY)).toBe("Tomorrow");
    expect(formatDue("2026-12-04", TODAY)).toBe("Yesterday");
    expect(formatDue("2026-12-08", TODAY)).toBe(new Date(2026, 11, 8).toLocaleDateString(undefined, { weekday: "long" }));
    expect(formatDue("2027-03-01", TODAY)).toContain("2027");
    expect(dueHint("2026-12-02", TODAY)).toBe("3 days overdue");
    expect(dueHint("2026-12-06", TODAY)).toBeNull();
    expect(dueHint("2026-12-15", TODAY)).toBe("in 10 days");
  });
});

describe("grouping and filtering", () => {
  const tasks = [
    task("later", { due: "2027-01-10" }),
    task("no date low", { priority: "low" }),
    task("no date high", { priority: "high" }),
    task("overdue", { due: "2026-12-01", category: "assignment" }),
    task("this week", { due: "2026-12-09", category: "reading", owner: "Sara" }),
    task("today", { due: TODAY }),
    task("done old", { done: true, doneAt: "2026-12-02T10:00:00Z" }),
    task("done new", { done: true, doneAt: "2026-12-04T10:00:00Z", due: "2026-11-01" }),
  ];

  it("groups by deadline and ranks within a group", () => {
    const groups = groupTasks(tasks, TODAY);
    expect(groups.map((g) => [g.id, g.tasks.map((t) => t.title)])).toEqual([
      ["overdue", ["overdue"]],
      ["today", ["today"]],
      ["week", ["this week"]],
      ["later", ["later"]],
      ["none", ["no date high", "no date low"]],
      ["done", ["done new", "done old"]],
    ]);
  });

  it("filters by state, kind and text", () => {
    const titles = (show: "open" | "done" | "all", category: Task["category"] | "all", query = "") =>
      filterTasks(tasks, { show, category, query }).map((t) => t.title);
    expect(titles("done", "all")).toEqual(["done old", "done new"]);
    expect(titles("open", "reading")).toEqual(["this week"]);
    expect(titles("all", "all", "sara")).toEqual(["this week"]);
    // Arabic and Persian forms match each other, like the Library's search
    const fa = [task("کتاب ۳ را بخوان"), task("other")];
    expect(filterTasks(fa, { show: "all", category: "all", query: "كتاب 3" }).map((t) => t.title)).toEqual(["کتاب ۳ را بخوان"]);
    expect(urgentCount(tasks, TODAY)).toBe(2);
  });
});

describe("action items", () => {
  it("knows which items are already tasks, ignoring case and spacing", () => {
    const tasks = [
      task("Edited title", { recordingId: "r1", sourceText: "Read  chapter 3" }),
      task("Call Sara", { recordingId: "r1" }),
      task("Read chapter 3", { recordingId: "r2" }),
    ];
    const keys = addedKeys(tasks, "r1");
    expect(keys.has(itemKey("read chapter 3"))).toBe(true);
    expect(keys.has(itemKey("call sara "))).toBe(true);
    expect(addedKeys(tasks, "r3").size).toBe(0);
  });

  it("writes one line per item, and docs keep getting strings", () => {
    expect(actionItemLine(item("Read chapter 3"))).toBe("Read chapter 3");
    const hw = item("Solve 1-5", { owner: "everyone", due: "2026-12-12", dueText: "by Friday" });
    expect(actionItemLine(hw)).toBe('Solve 1-5 (everyone; due 2026-12-12, "by Friday")');
    expect(actionItemLine(item("Prepare", { dueText: "next session" }))).toBe('Prepare (due "next session")');
    const a = { actionItems: [hw] } as unknown as Analysis;
    const d = analysisForDocs(a);
    expect(d.actionItems).toEqual([actionItemLine(hw)]);
    expect(d.actionItemDetails).toEqual([hw]);
  });
});
