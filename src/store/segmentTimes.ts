import { create } from "zustand";
import { api } from "../lib/api";
import { formatTime } from "../lib/format";
import { indexOfSegmentId } from "../lib/segments";
import { useRecording } from "./recording";

/**
 * Start times of the sentences of recordings other than the open one, so citations
 * like `[rec:abc#12]` can show "1:25" instead of a sentence number. Loaded on demand.
 */
interface SegmentTimesState {
  starts: Record<string, Map<number, number>>;
}

export const useSegmentTimes = create<SegmentTimesState>(() => ({ starts: {} }));

const requested = new Set<string>();

function load(recordingId: string): void {
  if (requested.has(recordingId)) return;
  requested.add(recordingId);
  // Deferred so it never updates a store while a component renders.
  queueMicrotask(async () => {
    try {
      const detail = await api.getRecording(recordingId);
      const map = new Map(detail.segments.map((s) => [s.id, s.start]));
      useSegmentTimes.setState((s) => ({ starts: { ...s.starts, [recordingId]: map } }));
    } catch {
      // Leave the sentence number in place.
    }
  });
}

/** Forget cached times (a recording was re-transcribed or edited). */
export function invalidateSegmentTimes(recordingId: string): void {
  requested.delete(recordingId);
  useSegmentTimes.setState((s) => {
    if (!(recordingId in s.starts)) return s;
    const { [recordingId]: _, ...rest } = s.starts;
    return { starts: rest };
  });
}

/**
 * "1:25" for a sentence of any recording, or null while unknown. Subscribe to
 * `useSegmentTimes` (and `useRecording` for the open one) to re-render when it loads.
 */
export function citationTime(recordingId: string, segmentId: number): string | null {
  const open = useRecording.getState();
  if (open.id === recordingId && open.detail) {
    const segs = open.detail.segments;
    const seg = segs[indexOfSegmentId(segs, segmentId)];
    return seg ? formatTime(seg.start) : null;
  }
  const start = useSegmentTimes.getState().starts[recordingId]?.get(segmentId);
  if (start == null) {
    load(recordingId);
    return null;
  }
  return formatTime(start);
}
