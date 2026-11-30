// Speakers found by speaker detection: labels, colors, the transcript's speaker filter and
// "play only these speakers".

import type { Segment, Speaker, SpeakerEdit } from "./types";

/** Distinct hues that read on light and dark backgrounds. */
const COLORS = ["#2f7fd8", "#d9622b", "#2c9a6a", "#a855c7", "#c93f6b", "#b08a12", "#178f9e", "#6b6fd9"];

export function speakerColor(id: number | null | undefined): string {
  if (id == null) return "var(--faint)";
  return COLORS[(id - 1 + COLORS.length * 8) % COLORS.length];
}

/** The name shown for a speaker; unnamed speakers are "Speaker 1", "Speaker 2"… */
export function speakerLabel(s: Pick<Speaker, "id" | "name">): string {
  return s.name.trim() || `Speaker ${s.id}`;
}

export function labelOf(speakers: readonly Speaker[], id: number | null | undefined): string | null {
  if (id == null) return null;
  const s = speakers.find((x) => x.id === id);
  return s ? speakerLabel(s) : `Speaker ${id}`;
}

/** Whether a sentence passes the speaker filter (empty = everyone). */
export function passesFilter(seg: Pick<Segment, "speaker">, filter: readonly number[]): boolean {
  return !filter.length || (seg.speaker != null && filter.includes(seg.speaker));
}

/**
 * Where "play only these speakers" should continue from `time`: null while a sentence of
 * a selected speaker is playing (or no filter is set), otherwise the start of the next such
 * sentence, or `Infinity` when none is left. Segments must be sorted by start.
 */
export function nextAudibleTime(segments: readonly Segment[], filter: readonly number[], time: number): number | null {
  if (!filter.length) return null;
  for (const s of segments) {
    if (!passesFilter(s, filter)) continue;
    if (time < s.start - 0.05) return s.start;
    if (time < s.end) return null;
  }
  return Number.POSITIVE_INFINITY;
}

/** Consecutive sentences of one speaker as time ranges (for the waveform). */
export function speakerRuns(segments: readonly Segment[]): { start: number; end: number; speaker: number }[] {
  const out: { start: number; end: number; speaker: number }[] = [];
  for (const s of segments) {
    if (s.speaker == null) continue;
    const last = out[out.length - 1];
    if (last && last.speaker === s.speaker && s.start - last.end < 2) last.end = Math.max(last.end, s.end);
    else out.push({ start: s.start, end: s.end, speaker: s.speaker });
  }
  return out;
}

/** Apply a speaker edit to a transcript: changed sentences replace their old versions. */
export function applySpeakerEdit(segments: readonly Segment[], edit: SpeakerEdit): Segment[] {
  if (!edit.changed.length) return segments as Segment[];
  const byId = new Map(edit.changed.map((s) => [s.id, s]));
  return segments.map((s) => byId.get(s.id) ?? s);
}

/** Drop speakers that no longer exist from a selection. */
export function pruneSelection(selection: readonly number[], speakers: readonly Speaker[]): number[] {
  return selection.filter((id) => speakers.some((s) => s.id === id));
}
