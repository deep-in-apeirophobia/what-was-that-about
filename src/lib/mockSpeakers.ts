// Speaker detection for the in-memory mock backend. Each mock recording has a fixed "voice"
// per sentence (global ids, so one voice can appear in several recordings); detection groups
// sentences by voice, and the commands edit the labels the way the Rust backend does.

import type { Segment, Speaker, SpeakerProfile, SpeakerTurn, SpeakerUpdate } from "./types";

export interface MockSpeakerState {
  /** Voice of each sentence of the full transcript, by segment id. */
  voices: number[];
  speakers: Speaker[];
}

/** Who "really" speaks in the mock banks: the meeting has three voices, the podcast's host
 *  is the meeting's first voice (so a named voice is recognized there), the lecture one. */
export function mockVoices(bank: "meeting" | "hafez" | "podcast", n: number): number[] {
  return Array.from({ length: n }, (_, i) => {
    if (bank === "hafez") return 4;
    if (bank === "podcast") return Math.floor(i / 2) % 2 === 0 ? 0 : 3;
    return [0, 0, 0, 1, 1, 2, 0, 1, 2, 2][i % 10];
  });
}

export const profiles: (SpeakerProfile & { voice: number })[] = [];

function stats(segments: Segment[], speakers: Speaker[]): Speaker[] {
  return speakers.map((s) => {
    const mine = segments.filter((x) => x.speaker === s.id);
    return { ...s, segmentCount: mine.length, speechSec: mine.reduce((a, x) => a + x.end - x.start, 0) };
  });
}

export function turnsOf(segments: Segment[]): SpeakerTurn[] {
  const out: SpeakerTurn[] = [];
  for (const s of segments) {
    if (s.speaker == null) continue;
    const last = out[out.length - 1];
    if (last && last.speaker === s.speaker && s.start - last.end < 1.5) last.end = s.end;
    else out.push({ start: s.start, end: s.end, speaker: s.speaker });
  }
  return out;
}

export function update(segments: Segment[], st: MockSpeakerState): SpeakerUpdate {
  st.speakers = stats(segments, st.speakers).filter((s) => s.segmentCount > 0 || s.name);
  return {
    speakers: st.speakers.map((s) => ({ ...s })),
    speakerTurns: turnsOf(segments),
    segmentSpeakers: segments.map((s) => [s.id, s.speaker ?? null]),
  };
}

/** Group sentences into `count` speakers (null = one per voice), keeping names by overlap. */
export function cluster(segments: Segment[], st: MockSpeakerState, count: number | null): void {
  const order: number[] = [];
  for (const s of segments) {
    const v = st.voices[s.id];
    if (!order.includes(v)) order.push(v);
  }
  const n = count ?? order.length;
  const label = (v: number) => order.indexOf(v) % Math.max(1, n);
  const old = new Map(st.speakers.map((s) => [s.id, s]));
  for (const s of segments) s.speaker = label(st.voices[s.id]);
  st.speakers = Array.from({ length: Math.min(n, order.length) }, (_, id) => {
    const prev = old.get(id);
    return {
      id,
      name: prev?.name ?? "",
      profileId: prev?.profileId ?? null,
      autoNamed: prev?.autoNamed ?? false,
      aiNamed: prev?.aiNamed ?? false,
      nameReason: prev?.nameReason,
      speechSec: 0,
      segmentCount: 0,
    };
  });
  nameFromProfiles(segments, st);
}

/** Main voice of a speaker. */
function voiceOf(segments: Segment[], st: MockSpeakerState, id: number): number | null {
  const counts = new Map<number, number>();
  for (const s of segments) if (s.speaker === id) counts.set(st.voices[s.id], (counts.get(st.voices[s.id]) ?? 0) + 1);
  let best: number | null = null;
  for (const [v, c] of counts) if (best === null || c > (counts.get(best) ?? 0)) best = v;
  return best;
}

export function nameFromProfiles(segments: Segment[], st: MockSpeakerState): void {
  for (const sp of st.speakers) {
    if (sp.name && !sp.aiNamed) continue;
    const v = voiceOf(segments, st, sp.id);
    const p = profiles.find((x) => x.voice === v && !st.speakers.some((o) => o.profileId === x.id));
    if (p) Object.assign(sp, { name: p.name, profileId: p.id, autoNamed: true, aiNamed: false, nameReason: undefined });
  }
}

export function merge(segments: Segment[], st: MockSpeakerState, from: number, into: number): void {
  for (const s of segments) if (s.speaker === from) s.speaker = into;
  const gone = st.speakers.find((s) => s.id === from);
  const keep = st.speakers.find((s) => s.id === into);
  if (gone && keep && !keep.name && gone.name)
    Object.assign(keep, {
      name: gone.name,
      profileId: gone.profileId,
      autoNamed: gone.autoNamed,
      aiNamed: gone.aiNamed,
      nameReason: gone.nameReason,
    });
  st.speakers = st.speakers.filter((s) => s.id !== from);
}

export function nextId(st: MockSpeakerState): number {
  return st.speakers.reduce((m, s) => Math.max(m, s.id + 1), 0);
}

export function split(segments: Segment[], st: MockSpeakerState, id: number): void {
  const mine = segments.filter((s) => s.speaker === id);
  if (mine.length < 2) throw new Error("This speaker has too little speech to split.");
  const fresh = nextId(st);
  mine.forEach((s, i) => {
    if (i % 2 === 1) s.speaker = fresh;
  });
  st.speakers.push({ id: fresh, name: "", profileId: null, autoNamed: false, aiNamed: false, speechSec: 0, segmentCount: 0 });
}

export function rename(segments: Segment[], st: MockSpeakerState, id: number, name: string, remember: boolean, created: string): void {
  const sp = st.speakers.find((s) => s.id === id);
  if (!sp) throw new Error("Unknown speaker.");
  let profileId: string | null = null;
  const voice = voiceOf(segments, st, id);
  if (remember && name && voice !== null) {
    let p = profiles.find((x) => x.name.toLowerCase() === name.toLowerCase());
    if (!p) {
      p = { id: `profile-${profiles.length + 1}`, name, model: "mock-voices", recordingCount: 0, createdAt: created, voice };
      profiles.push(p);
    }
    profileId = p.id;
  }
  Object.assign(sp, { name, profileId, autoNamed: false, aiNamed: false, nameReason: undefined });
}

/** Mock AI naming: the speaker with the most sentences is the teacher, the next one is
 *  named in the conversation. Never touches names the user typed or a saved voice gave. */
export function aiName(segments: Segment[], st: MockSpeakerState): number {
  const open = st.speakers.filter((s) => !s.name || s.aiNamed);
  for (const s of open) Object.assign(s, { name: "", aiNamed: false, nameReason: undefined });
  const count = (id: number) => segments.filter((s) => s.speaker === id).length;
  const byTalk = [...open].filter((s) => count(s.id) > 0).sort((a, b) => count(b.id) - count(a.id));
  const first = (id: number) => segments.find((s) => s.speaker === id)?.id ?? 0;
  const picks: [string, (id: number) => string][] = [
    ["استاد", (id) => `Gives the class and answers the questions, from segment ${first(id)} on.`],
    ["سارا", (id) => `The teacher calls her "Sara" right before she speaks in segment ${first(id)}.`],
  ];
  picks.forEach(([name, reason], i) => {
    const sp = byTalk[i];
    if (sp) Object.assign(sp, { name, aiNamed: true, nameReason: reason(sp.id) });
  });
  return Math.min(picks.length, byTalk.length);
}
