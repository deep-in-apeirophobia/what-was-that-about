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
  /** Ticks at once; true once saved (only that task is put back if saving fails). */
  setDone: (id: string, done: boolean) => Promise<boolean>;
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
    const prev = get().tasks.find((t) => t.id === id);
    if (!prev) return false;
    // tick at once; if saving fails, put back only this task (others may have changed meanwhile)
    set({ tasks: put(get().tasks, { ...prev, done, doneAt: done ? new Date().toISOString() : null }) });
    const t = await attempt("Couldn't update the task", () => api.setTaskDone(id, done));
    set({ tasks: put(get().tasks, t ?? prev) });
    return !!t;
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

/** Undo a delete: the same task back (id, spoken deadline, source), not a copy. */
async function restore(t: Task): Promise<void> {
  const back = await attempt("Couldn't restore the task", () => api.restoreTask(t));
  if (back) useTasks.setState({ tasks: put(useTasks.getState().tasks, back) });
}
