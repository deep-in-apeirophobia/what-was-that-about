import { create } from "zustand";
import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import type { Task, TaskFields } from "../lib/types";
import { attempt, toast } from "./toasts";

interface TasksState {
  tasks: Task[];
  loaded: boolean;
  error: string | null;
  load: () => Promise<void>;
  /** Put action items of a recording on the list (`texts` null = all). Returns how many were added. */
  addFromRecording: (recordingId: string, texts: string[] | null) => Promise<number | undefined>;
  create: (fields: TaskFields, recordingId?: string | null, start?: number | null) => Promise<Task | undefined>;
  update: (id: string, fields: TaskFields) => Promise<Task | undefined>;
  setDone: (id: string, done: boolean) => Promise<void>;
  /** Gone at once with an "Undo" toast, like a note; put back if deleting fails. */
  remove: (id: string) => Promise<void>;
}

const put = (tasks: Task[], t: Task) => (tasks.some((x) => x.id === t.id) ? tasks.map((x) => (x.id === t.id ? t : x)) : [...tasks, t]);

export const useTasks = create<TasksState>((set, get) => ({
  tasks: [],
  loaded: false,
  error: null,

  load: async () => {
    try {
      set({ tasks: await api.listTasks(), loaded: true, error: null });
    } catch (e) {
      set({ loaded: true, error: errorMessage(e) });
    }
  },

  addFromRecording: async (recordingId, texts) => {
    const added = await attempt("Couldn't add to your tasks", () => api.addActionItems(recordingId, texts));
    if (!added) return undefined;
    set({ tasks: [...get().tasks, ...added] });
    return added.length;
  },

  create: async (fields, recordingId = null, start = null) => {
    const t = await attempt("Couldn't add the task", () => api.createTask(fields, recordingId, start));
    if (t) set({ tasks: [...get().tasks, t] });
    return t;
  },

  update: async (id, fields) => {
    const t = await attempt("Couldn't save the task", () => api.updateTask(id, fields));
    if (t) set({ tasks: put(get().tasks, t) });
    return t;
  },

  setDone: async (id, done) => {
    const before = get().tasks;
    // tick at once; put it back if saving fails
    set({ tasks: before.map((t) => (t.id === id ? { ...t, done, doneAt: done ? new Date().toISOString() : null } : t)) });
    const t = await attempt("Couldn't update the task", () => api.setTaskDone(id, done));
    set({ tasks: t ? put(get().tasks, t) : before });
  },

  remove: async (id) => {
    const prev = get().tasks.find((t) => t.id === id);
    if (!prev) return;
    set({ tasks: get().tasks.filter((t) => t.id !== id) });
    const ok = await attempt("Couldn't delete the task", () => api.deleteTask(id).then(() => true));
    if (!ok) {
      set({ tasks: put(get().tasks, prev) });
      return;
    }
    toast.success("Task deleted", prev.title, { label: "Undo", onClick: () => void restore(prev) });
  },
}));

/** Undo a delete: add the task again (it gets a new id), done if it was. */
async function restore(t: Task): Promise<void> {
  const { title, details, category, priority, due, owner } = t;
  const again = await useTasks.getState().create({ title, details, category, priority, due, owner }, t.recordingId, t.start);
  if (again && t.done) await useTasks.getState().setDone(again.id, true);
}
