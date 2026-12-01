// Speaker labels, colors and filters for the transcript, player and AI scope pickers.

import type { Segment, Speaker, SpeakerTurn, SpeakerUpdate } from "./types";

/** Distinct hues that read on light and dark backgrounds; speaker ids cycle through them. */
const PALETTE = ["#2f7de1", "#d9480f", "#2b9a66", "#9c36b5", "#c2255c", "#0c8599", "#e8590c", "#5c7cfa", "#74b816", "#a0522d"];

export function speakerColor(id: number): string {
  return PALETTE[((id % PALETTE.length) + PALETTE.length) % PALETTE.length];
}

export function speakerLabel(s: Pick<Speaker, "id" | "name">): string {
  return s.name.trim() || `Speaker ${s.id + 1}`;
}

/** Label of speaker `id` in `speakers` (falls back to "Speaker N" for unknown ids). */
export function speakerName(speakers: Speaker[], id: number): string {
  const s = speakers.find((x) => x.id === id);
  return s ? speakerLabel(s) : `Speaker ${id + 1}`;
}

/** "A", "A and B", "A, B and C". */
export function joinNames(names: string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** Which sentences the transcript shows: only some speakers, or all but some. */
export interface SpeakerFilter {
  mode: "only" | "hide";
  ids: number[];
}

/** Does `seg` pass the filter? Sentences without a speaker only show when nothing is
 *  filtered or when other speakers are hidden. */
export function passesFilter(seg: Segment, filter: SpeakerFilter | null): boolean {
  if (!filter || !filter.ids.length) return true;
  const s = seg.speaker ?? null;
  if (filter.mode === "only") return s !== null && filter.ids.includes(s);
  return s === null || !filter.ids.includes(s);
}

/** Other speakers heard inside a sentence (a change the sentence boundaries missed). */
export function otherSpeakersIn(seg: Segment, turns: SpeakerTurn[]): number[] {
  if (seg.speaker == null) return [];
  const out: number[] = [];
  for (const t of turns) {
    if (t.end <= seg.start + 0.3 || t.start >= seg.end - 0.3) continue;
    if (t.speaker !== seg.speaker && !out.includes(t.speaker) && Math.min(t.end, seg.end) - Math.max(t.start, seg.start) >= 1) {
      out.push(t.speaker);
    }
  }
  return out;
}

/** Where playback should continue when it reaches `time` while only `allowed` sentences
 *  should be heard: `time` itself, the start of the next allowed sentence, or null (none left). */
export function nextAllowedTime(segments: Segment[], allowed: (s: Segment) => boolean, time: number): number | null {
  for (const s of segments) {
    if (s.end <= time) continue;
    if (!allowed(s)) continue;
    return s.start > time ? s.start : time;
  }
  return null;
}

/** Apply a speaker change to the loaded segments. */
export function applySpeakerUpdate(segments: Segment[], u: SpeakerUpdate): Segment[] {
  const by = new Map(u.segmentSpeakers);
  return segments.map((s) => {
    if (!by.has(s.id)) return s;
    const speaker = by.get(s.id) ?? null;
    return (s.speaker ?? null) === speaker ? s : { ...s, speaker };
  });
}
