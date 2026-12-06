import { useEffect } from "react";
import { create } from "zustand";
import { isoDay } from "../lib/tasks";

/** Today's local date (YYYY-MM-DD), shared by everything that groups or counts by day: the
 *  Tasks page and the sidebar's due chip. It rolls over at midnight and when the app comes
 *  back (a desktop app can stay open overnight, or wake from sleep the next day). */
export const useToday = create<{ day: string }>(() => ({ day: isoDay() }));

const refresh = () => {
  const day = isoDay();
  if (useToday.getState().day !== day) useToday.setState({ day });
};

/** Keep `useToday` current; mount once, at the app's root. */
export function useTodayClock(): void {
  useEffect(() => {
    let timer = 0;
    const arm = () => {
      const now = new Date();
      const midnight = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
      timer = window.setTimeout(() => {
        refresh();
        arm();
      }, midnight.getTime() - now.getTime() + 1000);
    };
    arm();
    const onBack = () => document.visibilityState === "visible" && refresh();
    window.addEventListener("focus", refresh);
    document.addEventListener("visibilitychange", onBack);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("focus", refresh);
      document.removeEventListener("visibilitychange", onBack);
    };
  }, []);
}
