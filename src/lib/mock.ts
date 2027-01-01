// In-memory backend used when the UI runs in a plain browser (`pnpm dev`).
// Mirrors the Tauri commands in api.ts closely enough to exercise every screen:
// model installs, transcription with live segments, AI analysis, streaming chat,
// interactive docs, notes, search, tags, related segments and AI transcript fixes.

import type {
  AgentInfo,
  AgentProbe,
  AgentSettings,
  Analysis,
  AskResult,
  AttachmentUpload,
  ChatAttachment,
  ChatMessage,
  ChatThread,
  Doc,
  ExportBlock,
  ExportFormat,
  ExportOptions,
  ExportPreview,
  ExportRun,
  FixProgress,
  FixSummary,
  ModelInfo,
  ModelProgress,
  Note,
  NoteColor,
  NoteWithRecording,
  PresetStatus,
  Recording,
  RecordingDetail,
  SearchHit,
  Segment,
  McpStatus,
  Settings,
  Slide,
  SlideScan,
  SlideToolStatus,
  SpeakerProgress,
  SpeakerScope,
  SpeakerUpdate,
  TagSummary,
  Task,
  TaskFields,
  TranscriptionProgress,
  UpdateStatus,
  Waveform,
} from "./types";
import { NOTE_COLORS } from "./types";
import {
  HAFEZ_LINES,
  MEETING_LINES,
  MOCK_LLM_MODELS,
  MOCK_SYSTEM,
  PODCAST_LINES,
  buildPeaks,
  buildSegments,
  docKindFromPrompt,
  docTitle,
  hafezAnalysis,
  initialModels,
  meetingAnalysis,
  mockDocHtml,
  mockHardwareReport,
  podcastAnalysis,
} from "./mockData";
import { resolveDefaultModel } from "./modelRanking";
import { containsPersian, findMatches, normalizeForMatch } from "./text";
import { formatTime } from "./format";
import { compareNotes } from "./notes";
import { linkKind } from "./links";
import { findActiveIndex } from "./segments";
import { actionItemLine, addDays, CATEGORIES, isoDay, itemKey, parseDay, PRIORITIES } from "./tasks";
import * as mockSpeakers from "./mockSpeakers";
import { moodleHandlers } from "./mockMoodle";
import { passesFilter, speakerName } from "./speakers";

const EV = {
  model: "model://progress",
  transcription: "transcription://progress",
  llm: "llm://stream",
  fix: "transcript://fix-progress",
  speakers: "speakers://progress",
  updated: "library://recording-updated",
  deleted: "library://recording-deleted",
  slides: "slides://progress",
};

// ---- event bus ----------------------------------------------------------------------

type Listener = (payload: unknown) => void;
const listeners = new Map<string, Set<Listener>>();

export function subscribe(event: string, cb: (payload: unknown) => void): () => void {
  let set = listeners.get(event);
  if (!set) listeners.set(event, (set = new Set()));
  set.add(cb);
  return () => {
    set.delete(cb);
  };
}

function emit(event: string, payload: unknown): void {
  const set = listeners.get(event);
  if (!set) return;
  for (const cb of [...set]) setTimeout(() => cb(payload), 0);
}

// ---- helpers ------------------------------------------------------------------------

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const nowIso = () => new Date().toISOString();
const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
let counter = 0;
const uid = (prefix: string) => `${prefix}-${Date.now().toString(36)}${(counter++).toString(36)}`;

function str(args: Record<string, unknown>, key: string): string {
  const v = args[key];
  if (typeof v !== "string") throw new Error(`mock: expected string argument "${key}"`);
  return v;
}
function optStr(args: Record<string, unknown>, key: string): string | null {
  const v = args[key];
  return typeof v === "string" ? v : null;
}
function num(args: Record<string, unknown>, key: string, fallback?: number): number {
  const v = args[key];
  if (typeof v === "number" && Number.isFinite(v)) return v;
  if (fallback !== undefined) return fallback;
  throw new Error(`mock: expected number argument "${key}"`);
}
function strArray(args: Record<string, unknown>, key: string): string[] {
  const v = args[key];
  if (!Array.isArray(v) || !v.every((x) => typeof x === "string")) throw new Error(`mock: expected string[] "${key}"`);
  return v;
}

/** 8 kHz 8-bit mono silence, so the <audio> element behaves like the real thing. */
function silentWav(seconds: number): Blob {
  const rate = 8000;
  const n = Math.ceil(seconds * rate);
  const buf = new ArrayBuffer(44 + n);
  const v = new DataView(buf);
  const ascii = (o: number, s: string) => [...s].forEach((c, i) => v.setUint8(o + i, c.charCodeAt(0)));
  ascii(0, "RIFF");
  v.setUint32(4, 36 + n, true);
  ascii(8, "WAVE");
  ascii(12, "fmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true);
  v.setUint16(22, 1, true);
  v.setUint32(24, rate, true);
  v.setUint32(28, rate, true);
  v.setUint16(32, 1, true);
  v.setUint16(34, 8, true);
  ascii(36, "data");
  v.setUint32(40, n, true);
  new Uint8Array(buf, 44).fill(128);
  return new Blob([buf], { type: "audio/wav" });
}

// ---- state --------------------------------------------------------------------------

type Bank = "meeting" | "hafez" | "podcast";

interface RecState {
  rec: Recording;
  /** The "audio content": the full transcript this recording will produce. */
  bank: Bank;
  full: Segment[];
  segments: Segment[];
  analysis: Analysis | null;
  docs: Doc[];
  notes: Note[];
  embeddingsIndexed: boolean;
  job: { cancelled: boolean } | null;
  audioUrl: string | null;
  spk: mockSpeakers.MockSpeakerState;
}

const BANKS: Record<Bank, { lines: string[]; seed: number }> = {
  meeting: { lines: MEETING_LINES, seed: 11 },
  hafez: { lines: HAFEZ_LINES, seed: 23 },
  podcast: { lines: PODCAST_LINES, seed: 37 },
};

function bankSegments(bank: Bank): Segment[] {
  return buildSegments(BANKS[bank].lines, BANKS[bank].seed);
}

function bankAnalysis(bank: Bank, segments: Segment[]): Analysis {
  const at = nowIso();
  if (bank === "meeting") return meetingAnalysis(segments, at);
  if (bank === "hafez") return hafezAnalysis(segments, at);
  return podcastAnalysis(segments, at);
}

function durationOf(segments: Segment[]): number {
  return segments.length ? Math.ceil(segments[segments.length - 1].end + 1.5) : 0;
}

let updateStatus: UpdateStatus = {
  supported: true,
  channel: "nightly",
  build: 126,
  nativeBuild: 120,
  state: "idle",
  available: null,
  doneBytes: 0,
  totalBytes: 0,
  manualUrl: null,
  error: null,
  lastChecked: null,
  rolledBack: [],
};

function setUpdate(patch: Partial<UpdateStatus>): void {
  updateStatus = { ...updateStatus, ...patch };
  emit("update://status", { ...updateStatus });
}

let settings: Settings = {
  openrouterApiKey: "",
  llmModel: "deepseek/deepseek-v4-flash",
  llmEffort: "default",
  embeddingModel: "baai/bge-m3",
  aiLanguage: "auto",
  transcriptionLanguage: "en",
  defaultModelId: "",
  useGpu: true,
  threads: 0,
  copyIntoLibrary: true,
  theme: "system",
  whisperQuant: "q8_0",
  keepSourceWeights: false,
  persianDigits: true,
  preciseWordTimings: false,
  autoAnalyze: true,
  autoAddTasks: false,
  detectSpeakers: true,
  speakerModelId: "speakers-campplus-voxceleb",
  analyticsEnabled: true,
  crashReportsEnabled: true,
  autoUpdate: true,
  updateChannel: "",
  ffmpegPath: "",
  mcp: { enabled: false, port: 47821, token: "", allowWrite: true, allowAi: false },
  aiProvider: "openrouter",
  agent: { preset: "", command: "", args: [], env: [], allowNpx: false, model: "" },
};

const models: ModelInfo[] = initialModels(MOCK_SYSTEM.dataDir);
const installs = new Map<string, { cancelled: boolean }>();
const cancelledRequests = new Set<string>();
const fixJobs = new Set<string>();
const recs = new Map<string, RecState>();
interface MockThread {
  thread: ChatThread;
  messages: ChatMessage[];
}
const threads = new Map<string, MockThread>();
const pendingAttachments = new Map<string, ChatAttachment>();

function addMockThread(recordingId: string | null, title: string, messages: Omit<ChatMessage, "threadId" | "attachments" | "contextNote">[]): void {
  const id = uid("thread");
  const msgs = messages.map((m) => ({ ...m, threadId: id, attachments: [], contextNote: null }));
  threads.set(id, {
    thread: {
      id,
      recordingId,
      title,
      createdAt: msgs[0]?.createdAt ?? nowIso(),
      updatedAt: msgs[msgs.length - 1]?.createdAt ?? nowIso(),
      messageCount: msgs.length,
      summary: null,
      compactedCount: 0,
    },
    messages: msgs,
  });
}

function threadsOf(recordingId: string | null): ChatThread[] {
  return [...threads.values()]
    .filter((t) => t.thread.recordingId === recordingId)
    .map((t) => ({ ...t.thread, messageCount: t.messages.length }))
    .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
}

function getThread(id: string): MockThread {
  const t = threads.get(id);
  if (!t) throw new Error("This conversation no longer exists.");
  return t;
}

/** 16-bit mono WAV of float samples, for playing back mock voice messages. */
function wavOf(samples: Float32Array, rate: number): Blob {
  const buf = new ArrayBuffer(44 + samples.length * 2);
  const v = new DataView(buf);
  const ascii = (o: number, t: string) => [...t].forEach((c, i) => v.setUint8(o + i, c.charCodeAt(0)));
  ascii(0, "RIFF");
  v.setUint32(4, 36 + samples.length * 2, true);
  ascii(8, "WAVE");
  ascii(12, "fmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true);
  v.setUint16(22, 1, true);
  v.setUint32(24, rate, true);
  v.setUint32(28, rate * 2, true);
  v.setUint16(32, 2, true);
  v.setUint16(34, 16, true);
  ascii(36, "data");
  v.setUint32(40, samples.length * 2, true);
  samples.forEach((x, i) => v.setInt16(44 + i * 2, Math.max(-1, Math.min(1, x)) * 0x7fff, true));
  return new Blob([buf], { type: "audio/wav" });
}

function sniffImage(bytes: Uint8Array): string {
  const b = (i: number) => bytes[i] ?? 0;
  if (b(0) === 0x89 && b(1) === 0x50) return "image/png";
  if (b(0) === 0xff && b(1) === 0xd8) return "image/jpeg";
  if (b(0) === 0x47 && b(1) === 0x49) return "image/gif";
  if (b(8) === 0x57 && b(9) === 0x45) return "image/webp";
  return "image/jpeg";
}

const MOCK_LUNA = "openai/gpt-6-luna";

function makeRecording(partial: Partial<Recording> & Pick<Recording, "id" | "title" | "sourcePath">): Recording {
  return {
    audioPath: partial.sourcePath,
    playbackWavPath: null,
    durationSec: null,
    createdAt: nowIso(),
    updatedAt: nowIso(),
    status: "new",
    modelId: null,
    error: null,
    segmentCount: 0,
    hasAnalysis: false,
    tags: [],
    blurb: null,
    ...partial,
  };
}

function blurbOf(a: Analysis | null): string | null {
  if (!a) return null;
  const first = a.summary.split(/\n\s*\n/)[0] ?? "";
  return first.replace(/\*\*/g, "").trim() || null;
}

function syncSummary(s: RecState): void {
  s.rec.segmentCount = s.segments.length;
  s.rec.hasAnalysis = !!s.analysis;
  s.rec.tags = s.analysis ? s.analysis.tags.slice(0, 4).map((t) => t.name) : [];
  s.rec.blurb = blurbOf(s.analysis);
}

/** Lazily attach a playable (silent) audio URL once the duration is known. */
function withAudio(s: RecState): Recording {
  if (s.rec.durationSec && !s.audioUrl && typeof URL.createObjectURL === "function") {
    s.audioUrl = URL.createObjectURL(silentWav(s.rec.durationSec));
  }
  if (s.audioUrl) s.rec.audioPath = s.audioUrl;
  return { ...s.rec, tags: [...s.rec.tags] };
}

function touch(s: RecState): void {
  s.rec.updatedAt = nowIso();
  syncSummary(s);
  emit(EV.updated, withAudio(s));
}

function seed(): void {
  // 1. A fully processed meeting with analysis, a doc and a chat.
  const meetingFull = bankSegments("meeting");
  const meeting: RecState = {
    rec: makeRecording({
      id: "rec-meeting",
      title: "جلسهٔ برنامه‌ریزی محصول — پاییز",
      sourcePath: "/home/you/Recordings/meeting-2026-11-18.mp4",
      durationSec: durationOf(meetingFull),
      createdAt: ago(60 * 50),
      updatedAt: ago(60 * 49),
      status: "ready",
      modelId: "taraneh-wlarge",
    }),
    bank: "meeting",
    full: meetingFull,
    segments: meetingFull,
    analysis: meetingAnalysis(meetingFull, ago(60 * 49)),
    docs: [],
    notes: [],
    embeddingsIndexed: true,
    job: null,
    audioUrl: null,
    spk: { voices: mockSpeakers.mockVoices("meeting", meetingFull.length), speakers: [] },
  };
  mockSpeakers.cluster(meeting.segments, meeting.spk, null);
  mockSpeakers.rename(meeting.segments, meeting.spk, 0, "Reza", true, ago(60 * 49));
  mockSpeakers.rename(meeting.segments, meeting.spk, 1, "Sara", true, ago(60 * 49));
  meeting.docs.push({
    id: "doc-timeline",
    recordingId: meeting.rec.id,
    title: "Interactive timeline",
    prompt: "Create an interactive timeline of the chapters. Clicking a chapter plays it.",
    html: mockDocHtml("timeline"),
    model: settings.llmModel,
    createdAt: ago(60 * 48),
    updatedAt: ago(60 * 48),
    speakers: [],
  });
  addMockThread(meeting.rec.id, "What were the main findings from the user interviews?", [
    {
      id: "msg-1",
      recordingId: meeting.rec.id,
      role: "user",
      content: "What were the main findings from the user interviews?",
      createdAt: ago(60 * 47),
      model: null,
    },
    {
      id: "msg-2",
      recordingId: meeting.rec.id,
      role: "assistant",
      content:
        "Three themes came up in the interviews:\n\n" +
        "1. **Search** — users find it hard to search long recordings and forget who said what [4-5]. One user re-listens for about three hours a week [6].\n" +
        "2. **Accuracy** — Persian speech-to-text is still a concern, especially with overlapping speakers [7-8].\n" +
        "3. **Privacy** — many don't want to upload files to foreign servers, which makes on-device processing an advantage [9, 10].\n\n" +
        "Sara added that automatic summaries and action items were very appealing [12-13], though some worried about LLM costs [14].",
      createdAt: ago(60 * 47),
      model: settings.llmModel,
    },
  ]);

  // Notes: one with a URL, one linking to a moment in the lecture, one range note.
  const span = (from: number, to: number) => ({ start: meetingFull[from].start, end: meetingFull[to].end });
  meeting.notes.push(
    {
      id: "note-search",
      recordingId: meeting.rec.id,
      ...span(4, 6),
      body:
        "Strongest signal from the interviews: people can't **find things** in long recordings.\n\n" +
        "Background on meaning-based search: https://en.wikipedia.org/wiki/Semantic_search",
      color: "yellow",
      createdAt: ago(60 * 46),
      updatedAt: ago(60 * 46),
    },
    {
      id: "note-summaries",
      recordingId: meeting.rec.id,
      ...span(12, 13),
      body: "خلاصه‌سازی خودکار رو با درس حافظ امتحان کنیم — متن ادبی محک خوبیه [rec:rec-hafez#4]",
      color: "green",
      createdAt: ago(60 * 45),
      updatedAt: ago(60 * 30),
    },
    {
      id: "note-actions",
      recordingId: meeting.rec.id,
      ...span(36, 38),
      body:
        "**Action items**\n- رضا: نمونهٔ اولیهٔ جستجوی معنایی تا آخر هفته\n- سارا: پنج جلسهٔ تست کاربری\n- Me: update the roadmap doc [38]",
      color: "purple",
      createdAt: ago(60 * 44),
      updatedAt: ago(60 * 44),
    },
  );

  // 2. A Persian lecture with a Persian analysis.
  const hafezFull = bankSegments("hafez");
  const hafez: RecState = {
    rec: makeRecording({
      id: "rec-hafez",
      title: "درس‌گفتار ادبیات — حافظ",
      sourcePath: "/home/you/Recordings/lecture-hafez.mp3",
      durationSec: durationOf(hafezFull),
      createdAt: ago(60 * 24 * 5),
      updatedAt: ago(60 * 24 * 5),
      status: "ready",
      modelId: "tinyasr-fa",
    }),
    bank: "hafez",
    full: hafezFull,
    segments: hafezFull,
    analysis: hafezAnalysis(hafezFull, ago(60 * 24 * 5)),
    docs: [],
    notes: [
      {
        id: "note-goethe",
        recordingId: "rec-hafez",
        start: hafezFull[11].start,
        end: hafezFull[11].end,
        body: "Read Goethe's *West–östlicher Divan* before the next session.",
        color: "blue",
        createdAt: ago(60 * 24 * 4),
        updatedAt: ago(60 * 24 * 4),
      },
    ],
    embeddingsIndexed: false,
    job: null,
    audioUrl: null,
    spk: { voices: mockSpeakers.mockVoices("hafez", hafezFull.length), speakers: [] },
  };

  // 3. Imported but not transcribed yet.
  const podcastFull = bankSegments("podcast");
  const podcast: RecState = {
    rec: makeRecording({
      id: "rec-podcast",
      title: "Podcast — Zehn-e Aram, episode 12",
      sourcePath: "/home/you/Downloads/zehn-e-aram-12.opus",
      durationSec: durationOf(podcastFull),
      createdAt: ago(55),
      updatedAt: ago(55),
      status: "new",
    }),
    bank: "podcast",
    full: podcastFull,
    segments: [],
    analysis: null,
    docs: [],
    notes: [],
    embeddingsIndexed: false,
    job: null,
    audioUrl: null,
    spk: { voices: mockSpeakers.mockVoices("podcast", podcastFull.length), speakers: [] },
  };

  // 4. A format the backend can't decode: exercises the in-browser decode path.
  const memo: RecState = {
    rec: makeRecording({
      id: "rec-memo",
      title: "voice-memo",
      sourcePath: "/home/you/Recordings/voice-memo.amr",
      createdAt: ago(8),
      updatedAt: ago(8),
      status: "needsDecode",
    }),
    bank: "podcast",
    full: podcastFull,
    segments: [],
    analysis: null,
    docs: [],
    notes: [],
    embeddingsIndexed: false,
    job: null,
    audioUrl: null,
    spk: { voices: mockSpeakers.mockVoices("podcast", podcastFull.length), speakers: [] },
  };

  for (const s of [meeting, hafez, podcast, memo]) {
    syncSummary(s);
    recs.set(s.rec.id, s);
  }

  addMockThread(null, "Which recordings talk about privacy or cost?", [
    {
      id: "lmsg-1",
      recordingId: null,
      role: "user",
      content: "Which recordings talk about privacy or cost?",
      createdAt: ago(60 * 20),
      model: null,
    },
    {
      id: "lmsg-2",
      recordingId: null,
      role: "assistant",
      content:
        "Only the product planning meeting covers these topics:\n\n" +
        "- **Privacy**: users don't want to upload recordings to foreign servers, so on-device processing is an advantage [rec:rec-meeting#9-10].\n" +
        "- **Cost**: with cheaper models an AI summary costs less than a cent per meeting [rec:rec-meeting#30], and using a personal key keeps costs transparent [rec:rec-meeting#31].\n\n" +
        "The Hafez lecture doesn't mention either; it focuses on ghazals and ambiguity (*iham*) [rec:rec-hafez#4].",
      createdAt: ago(60 * 20),
      model: settings.llmModel,
    },
  ]);
}

seed();

// ---- slides -------------------------------------------------------------------------
// The product meeting is a screen-shared video call; scanning it "finds" this deck.

const DECK: { title: string; lines: string[] }[] = [
  { title: "Autumn product planning", lines: ["What Was That About? · November 2026"] },
  { title: "Where we are", lines: ["2,400 weekly users, 61% on Windows", "Median recording: 48 minutes", "Top request: search across recordings"] },
  { title: "What people asked for", lines: ["Keep recordings on my computer", "Find the part where we decided X", "Share notes with people who weren't there"] },
  { title: "On-device first", lines: ["Whisper runs locally, no upload", "AI features use your own key", "Nothing leaves the machine by default"] },
  { title: "Roadmap", lines: ["Dec  Slides from video recordings", "Jan  Speaker names", "Feb  Shared notebooks"] },
  { title: "Open questions", lines: ["Price for teams?", "Which languages next?"] },
];
// [slide, start, end] as fractions of the recording; the title slide comes back at the end
const DECK_TIMES: [number, number, number][] = [
  [0, 0, 0.06],
  [1, 0.06, 0.22],
  [2, 0.22, 0.41],
  [3, 0.41, 0.58],
  [4, 0.58, 0.79],
  [5, 0.79, 0.93],
  [0, 0.93, 1],
];

function svgUrl(svg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

function escapeXml(t: string): string {
  return t.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

const SVG_OPEN =
  '<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="720" viewBox="0 0 1280 720" font-family="Inter, Segoe UI, Helvetica, Arial, sans-serif">';

function slideBody(i: number): string {
  const d = DECK[i];
  const accent = "#4f6bed";
  const body =
    i === 0
      ? `<rect x="96" y="250" width="120" height="10" rx="5" fill="${accent}"/>
         <text x="96" y="330" font-size="64" font-weight="700" fill="#111827">${escapeXml(d.title)}</text>
         <text x="96" y="400" font-size="30" fill="#6b7280">${escapeXml(d.lines[0])}</text>`
      : `<text x="96" y="150" font-size="50" font-weight="700" fill="#111827">${escapeXml(d.title)}</text>
         <rect x="96" y="178" width="80" height="8" rx="4" fill="${accent}"/>
         ${d.lines
           .map(
             (l, j) =>
               `<circle cx="112" cy="${284 + j * 92}" r="8" fill="${accent}"/><text x="140" y="${296 + j * 92}" font-size="34" fill="#374151">${escapeXml(l)}</text>`,
           )
           .join("")}`;
  return `<rect width="1280" height="720" fill="#ffffff"/>${body}
    <text x="1184" y="680" font-size="20" fill="#9ca3af" text-anchor="end">${i + 1}</text>`;
}

function slideSvg(i: number): string {
  return `${SVG_OPEN}${slideBody(i)}</svg>`;
}

/** A frame of the call: the shared screen on the left, webcams on the right. */
function callFrameSvg(slide: number): string {
  const cams = ["#f59e0b", "#10b981", "#ef4444"]
    .map(
      (c, j) => `<g transform="translate(1000 ${40 + j * 220})"><rect width="260" height="200" rx="10" fill="#1f2937"/>
        <circle cx="130" cy="82" r="36" fill="${c}" opacity="0.85"/><rect x="74" y="128" width="112" height="56" rx="28" fill="${c}" opacity="0.6"/></g>`,
    )
    .join("");
  return `${SVG_OPEN}<rect width="1280" height="720" fill="#111827"/>
    <g transform="translate(20 120) scale(0.75)">${slideBody(slide)}</g>${cams}</svg>`;
}

const slideState = new Map<string, { scan: SlideScan | null; slides: Slide[]; job: { cancelled: boolean } | null }>();
let ffmpegCustom = "";

function slidesOf(id: string) {
  let st = slideState.get(id);
  if (!st) slideState.set(id, (st = { scan: null, slides: [], job: null }));
  return st;
}

function findSlide(slideId: string): { st: ReturnType<typeof slidesOf>; slide: Slide } {
  for (const st of slideState.values()) {
    const slide = st.slides.find((x) => x.id === slideId);
    if (slide) return { st, slide };
  }
  throw new Error("That slide no longer exists.");
}

function renumber(slides: Slide[]): void {
  slides.sort((a, b) => (a.appearances[0]?.start ?? 0) - (b.appearances[0]?.start ?? 0));
  slides.forEach((x, i) => (x.idx = i));
}

function toolStatus(): SlideToolStatus {
  return { ffmpeg: { path: ffmpegCustom || "/usr/bin/ffmpeg", version: "7.1.1" }, customPath: ffmpegCustom };
}

function isVideo(s: RecState): boolean {
  return /\.(mp4|mkv|mov|webm|avi|m4v|zip)$/i.test(s.rec.sourcePath) || !/\.[^./\\]+$/.test(s.rec.sourcePath);
}

function deckAt(s: RecState, time: number): number {
  const t = time / (s.rec.durationSec ?? 600);
  return (DECK_TIMES.find(([, a, b]) => t >= a && t < b) ?? DECK_TIMES[0])[0];
}

// ---- tasks ---------------------------------------------------------------------------

let tasks: Task[] = [];

function cleanTask(f: Partial<TaskFields>): TaskFields {
  const title = (f.title ?? "").trim().split(/\s+/).join(" ");
  if (!title) throw new Error("a task needs a title");
  const owner = (f.owner ?? "").trim();
  return {
    title,
    details: (f.details ?? "").trim(),
    category: CATEGORIES.some((c) => c.id === f.category) ? f.category! : "task",
    priority: PRIORITIES.some((p) => p.id === f.priority) ? f.priority! : "medium",
    due: parseDay(f.due) ? f.due! : null,
    owner: owner || null,
  };
}

function addActionItems(s: RecState, texts: string[] | null): Task[] {
  const have = new Set(tasks.filter((t) => t.recordingId === s.rec.id).map((t) => itemKey(t.sourceText ?? t.title)));
  const added: Task[] = [];
  for (const i of s.analysis?.actionItems ?? []) {
    if ((texts && !texts.includes(i.text)) || have.has(itemKey(i.text))) continue;
    have.add(itemKey(i.text));
    const at = nowIso();
    added.push({
      id: uid("task"),
      recordingId: s.rec.id,
      recordingTitle: s.rec.title,
      start: i.start,
      title: i.text,
      details: i.details,
      category: i.category,
      priority: i.priority,
      due: i.due,
      dueText: i.dueText,
      owner: i.owner,
      sourceText: i.text,
      done: false,
      doneAt: null,
      createdAt: at,
      updatedAt: at,
    });
  }
  tasks = [...tasks, ...added];
  return added;
}

function seedTasks(): void {
  const meeting = recs.get("rec-meeting");
  if (meeting?.analysis) addActionItems(meeting, meeting.analysis.actionItems.slice(0, 2).map((i) => i.text));
  const at = ago(60 * 24 * 6);
  const mine = (title: string, f: Partial<Task>): Task => ({
    id: uid("task"),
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
    createdAt: at,
    updatedAt: at,
    ...f,
  });
  tasks.push(
    mine("Send the interview notes to the design team", { category: "follow-up", due: addDays(isoDay(), -2), priority: "high" }),
    mine("Book a room for the user-testing sessions", { due: isoDay() }),
    mine("Renew the OpenRouter credit", { done: true, doneAt: ago(60 * 30) }),
  );
}
seedTasks();

function getTask(id: string): Task {
  const t = tasks.find((x) => x.id === id);
  if (!t) throw new Error("task not found");
  return t;
}

function saveTask(t: Task): Task {
  tasks = tasks.map((x) => (x.id === t.id ? t : x));
  return { ...t };
}

// ---- speakers ------------------------------------------------------------------------

function speakerModelReady(): boolean {
  return models.some((m) => m.engine === "speakers" && m.status === "ready");
}

function speakerState(s: RecState): Pick<RecordingDetail, "speakers" | "speakerTurns"> {
  const u = mockSpeakers.update(s.segments, s.spk);
  return { speakers: u.speakers, speakerTurns: u.speakerTurns };
}

const speakerJobs = new Map<string, { cancelled: boolean }>();

async function runSpeakers(s: RecState): Promise<void> {
  const id = s.rec.id;
  const job = { cancelled: false };
  speakerJobs.set(id, job);
  const sp = (stage: SpeakerProgress["stage"], progress: number) => emit(EV.speakers, { recordingId: id, stage, progress, message: null });
  try {
    sp("loadingModel", 0);
    await sleep(300);
    for (let i = 1; i <= 10; i++) {
      if (job.cancelled) return sp("cancelled", 0);
      sp("embedding", i / 10);
      await sleep(150);
    }
    sp("clustering", 1);
    await sleep(200);
    if (job.cancelled) return sp("cancelled", 0);
    mockSpeakers.cluster(s.segments, s.spk, null);
    sp("done", 1);
  } finally {
    speakerJobs.delete(id);
  }
}

function speakerChange(args: Record<string, unknown>, fn: (s: RecState) => void): SpeakerUpdate {
  const s = getRec(str(args, "id"));
  if (speakerJobs.has(s.rec.id)) throw new Error("Wait until speaker detection finishes.");
  fn(s);
  return mockSpeakers.update(s.segments, s.spk);
}

const EXPORT_FORMATS: ExportFormat[] = ["txt", "md", "docx", "pdf", "srt", "vtt", "csv", "json"];

/** A close-enough copy of `wwta_core::export` for the browser mock. */
function mockExportPreview(s: RecState, format: ExportFormat, o: ExportOptions, limit: number): ExportPreview {
  const segs = s.segments.slice(0, limit);
  const who = (g: Segment) => (o.speakers && g.speaker != null ? speakerName(s.spk.speakers, g.speaker) : null);
  const t = formatTime;
  const ts = (x: number, sep: string) => {
    const ms = Math.round(Math.max(0, x) * 1000);
    const p = (n: number, w = 2) => String(n).padStart(w, "0");
    return `${p(Math.floor(ms / 3_600_000))}:${p(Math.floor(ms / 60_000) % 60)}:${p(Math.floor(ms / 1000) % 60)}${sep}${p(ms % 1000, 3)}`;
  };
  const base = { shown: segs.length, total: s.segments.length };
  const text = (body: string): ExportPreview => ({ ...base, kind: "text", text: body });
  switch (format) {
    case "txt":
      return text(segs.map((g) => `${o.timestamps ? `[${t(g.start)}] ` : ""}${who(g) ? `${who(g)}: ` : ""}${g.text.trim()}`).join("\n") + "\n");
    case "srt":
      return text(segs.map((g, i) => `${i + 1}\n${ts(g.start, ",")} --> ${ts(g.end, ",")}\n${who(g) ? `${who(g)}: ` : ""}${g.text.trim()}\n\n`).join(""));
    case "vtt":
      return text("WEBVTT\n\n" + segs.map((g) => `${ts(g.start, ".")} --> ${ts(g.end, ".")}\n${who(g) ? `<v ${who(g)}>` : ""}${g.text.trim()}\n\n`).join(""));
    case "csv": {
      const q = (v: string) => (/[",\n\r]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v);
      const sp = o.speakers && s.spk.speakers.length > 0;
      const head = [...(o.timestamps ? ["start", "end"] : []), ...(sp ? ["speaker"] : []), "text"];
      const rows = segs.map((g) => [...(o.timestamps ? [ts(g.start, "."), ts(g.end, ".")] : []), ...(sp ? [q(who(g) ?? "")] : []), q(g.text.trim())]);
      return text([head, ...rows].map((r) => r.join(",")).join("\r\n") + "\r\n");
    }
    case "json":
      return text(
        JSON.stringify(
          {
            title: s.rec.title,
            segments: segs.map(({ start, end, words, speaker, ...rest }) => ({
              ...rest,
              ...(o.timestamps ? { start, end, words } : {}),
              ...(o.speakers && speaker != null ? { speaker } : {}),
            })),
            ...(o.analysis && s.analysis ? { analysis: s.analysis } : {}),
            ...(o.notes && s.notes.length ? { notes: s.notes } : {}),
          },
          null,
          2,
        ),
      );
  }
  const blocks: ExportBlock[] = [];
  const a = o.analysis ? s.analysis : null;
  // **bold** Markdown becomes bold runs
  const md = (x: string): ExportRun[] => x.split(/\*\*(\S(?:.*?\S)?)\*\*/).map((t, i) => ({ text: t, style: i % 2 ? "bold" : "plain" }));
  if (a?.summary) {
    blocks.push({ kind: "heading", level: 2, text: "Summary" });
    // a paragraph, then bullets, as the AI writes it
    for (const p of a.summary.split(/\n\s*\n/)) {
      const lines = p.split("\n").map((l) => l.trim()).filter(Boolean);
      const text = lines.filter((l) => !/^[-*•] /.test(l)).join(" ");
      if (text) blocks.push({ kind: "para", runs: md(text) });
      for (const l of lines.filter((l) => /^[-*•] /.test(l))) blocks.push({ kind: "item", task: false, runs: md(l.slice(2)) });
    }
  }
  if (a?.keyPoints.length) {
    blocks.push({ kind: "heading", level: 2, text: "Key points" });
    for (const k of a.keyPoints) blocks.push({ kind: "item", task: false, runs: md(k) });
  }
  if (a?.actionItems.length) {
    blocks.push({ kind: "heading", level: 2, text: "Action items" });
    for (const k of a.actionItems) blocks.push({ kind: "item", task: true, runs: md(actionItemLine(k)) });
  }
  if (o.notes && s.notes.length) {
    blocks.push({ kind: "heading", level: 2, text: "Notes" });
    for (const n of s.notes)
      blocks.push({
        kind: "item",
        task: false,
        runs: [...(o.timestamps ? [{ text: `${t(n.start)}\u200e–\u200e${t(n.end)}`, style: "muted" as const }, { text: " ", style: "plain" as const }] : []), ...md(n.body)],
      });
  }
  if (blocks.length) blocks.push({ kind: "heading", level: 2, text: "Transcript" });
  // each time a slide was shown, before what was said while it was up
  const showings = o.slides
    ? (slideState.get(s.rec.id)?.slides ?? [])
        .filter((x) => !x.hidden)
        .flatMap((x) => x.appearances.map((ap) => ({ start: ap.start, slide: x })))
        .sort((p, q) => p.start - q.start)
    : [];
  let nextSlide = 0;
  let last: number | null = null;
  for (const g of segs) {
    const c = a?.chapters.find((x) => x.startSegment === g.id);
    if (c) {
      blocks.push({ kind: "heading", level: 3, text: o.timestamps ? `${c.title} (${t(c.start)})` : c.title });
      last = null;
    }
    while (nextSlide < showings.length && showings[nextSlide].start < g.start + 0.5) {
      const { start, slide } = showings[nextSlide++];
      const n = slide.idx + 1;
      blocks.push({
        kind: "slide",
        number: n,
        image: slide.imagePath,
        width: slide.width,
        height: slide.height,
        caption: o.timestamps ? `Slide ${n} · ${t(start)}` : `Slide ${n}`,
      });
      last = null;
    }
    const name = who(g);
    if (name && g.speaker !== last) {
      blocks.push({ kind: "speaker", name });
      last = g.speaker ?? null;
    } else if (!name && last != null) {
      blocks.push({ kind: "speaker", name: "Unknown speaker" });
      last = null;
    }
    blocks.push({
      kind: "para",
      runs: [...(o.timestamps ? [{ text: t(g.start), style: "muted" as const }, { text: " ", style: "plain" as const }] : []), { text: g.text.trim(), style: "plain" }],
    });
  }
  const meta = [s.rec.durationSec ? t(s.rec.durationSec) : null, s.rec.createdAt.slice(0, 10)].filter(Boolean).join(" · ");
  const doc = { title: s.rec.title, meta, rtl: segs.filter((g) => containsPersian(g.text)).length * 2 > segs.length, blocks };
  if (format === "docx" || format === "pdf") return { ...base, kind: "document", doc };
  const out = [`# ${doc.title}`, `*${meta}*`];
  for (const b of blocks) {
    const runs = (r: ExportRun[]) => r.map((x) => (x.style === "muted" ? `[${x.text}]` : x.style === "bold" ? `**${x.text}**` : x.text)).join("");
    if (b.kind === "heading") out.push(`${"#".repeat(b.level)} ${b.text}`);
    else if (b.kind === "speaker") out.push(`**${b.name}:**`);
    else if (b.kind === "para") out.push(runs(b.runs));
    else if (b.kind === "slide")
      out.push(`![${b.caption}](${`${s.rec.title} slides`.replace(/[\s"#%<>?[\\\]^`{|}()']/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase().padStart(2, "0")}`)}/slide-${String(b.number).padStart(2, "0")}.jpg)\n\n*${b.caption}*`);
    else out.push(`- ${b.task ? "[ ] " : ""}${runs(b.runs)}`);
  }
  return text(out.join("\n\n") + "\n");
}

function getRec(id: string): RecState {
  const s = recs.get(id);
  if (!s) throw new Error("Recording not found. It may have been deleted.");
  return s;
}

function getModel(id: string): ModelInfo {
  const m = models.find((x) => x.id === id);
  if (!m) throw new Error(`Unknown model "${id}".`);
  return m;
}

/** Throws the error the real backend gives when the chosen AI provider can't run. */
function requireOpenRouterKey(): void {
  if (!settings.openrouterApiKey.trim()) throw new Error("No OpenRouter API key. Add one in Settings to use AI features.");
}

function requireAi(): void {
  if (settings.aiProvider !== "agent") return requireOpenRouterKey();
  const a = settings.agent;
  if (!a.preset) throw new Error("agent not installed: choose an agent in Settings");
  if (a.preset === "custom") {
    if (!a.command.trim()) throw new Error("agent not installed: enter the agent's command in Settings");
    return;
  }
  const st = MOCK_AGENTS.find((p) => p.id === a.preset);
  if (!st || (!st.found && !(a.allowNpx && st.npxAvailable))) throw new Error(`agent not installed: ${st?.installHint ?? "install it first"}`);
  if (a.preset === "codex" && !codexSignedIn) throw new Error(`agent needs sign-in: ${st.loginHint}`);
}

const aiAvailable = (): boolean => {
  try {
    requireAi();
    return true;
  } catch {
    return false;
  }
};

/** The model an AI result is credited to: the OpenRouter id, or "agent:<preset>[/<model>]". */
const aiModelLabel = (): string =>
  settings.aiProvider !== "agent"
    ? settings.llmModel
    : settings.agent.preset === "custom" || !settings.agent.model
      ? `agent:${settings.agent.preset}`
      : `agent:${settings.agent.preset}/${settings.agent.model}`;

// ---- local agents -------------------------------------------------------------------

// One preset installed, one that can run with npx (and needs sign-in), two missing.
const MOCK_AGENTS: PresetStatus[] = [
  {
    id: "claude",
    name: "Claude Code",
    found: "/home/you/.npm-global/bin/claude-agent-acp",
    npxAvailable: false,
    installHint:
      "Claude Code's ACP adapter isn't installed. Install it with `npm i -g @agentclientprotocol/claude-agent-acp`, or allow running it with npx.",
    loginHint: "Sign in to Claude Code first: run `claude` in a terminal and log in, then press Test again.",
  },
  {
    id: "codex",
    name: "Codex",
    found: null,
    npxAvailable: true,
    installHint: "Codex's ACP adapter isn't installed. Install it with `npm i -g @agentclientprotocol/codex-acp`, or allow running it with npx.",
    loginHint: "Sign in to Codex first: run `codex` in a terminal and log in, or press Sign in, then press Test again.",
  },
  {
    id: "gemini",
    name: "Gemini CLI",
    found: null,
    npxAvailable: false,
    installHint: "Gemini CLI isn't installed. Install it with `npm i -g @google/gemini-cli`.",
    loginHint: "Sign in to Gemini CLI first: run `gemini` in a terminal and log in, then press Test again.",
  },
  {
    id: "antigravity",
    name: "Antigravity",
    found: null,
    npxAvailable: false,
    installHint: "Antigravity isn't installed, or its `antigravity` command isn't on PATH.",
    loginHint: "Sign in to Antigravity first: open it and log in, then press Test again.",
  },
];
let codexSignedIn = false;

const MOCK_AGENT_INFO: Record<"claude" | "codex", AgentInfo> = {
  claude: {
    name: "Claude Code",
    version: "0.118.0",
    image: true,
    audio: false,
    systemPrompt: "append",
    models: [
      { id: "opus", name: "Opus" },
      { id: "sonnet", name: "Sonnet" },
      { id: "haiku", name: "Haiku" },
    ],
    currentModel: "sonnet",
    authMethods: [],
    contextSize: 200_000,
  },
  codex: {
    name: "Codex",
    version: "0.9.2",
    image: true,
    audio: false,
    systemPrompt: "none",
    models: [
      { id: "gpt-5.5-codex", name: "GPT-5.5 Codex" },
      { id: "gpt-5.5", name: "GPT-5.5" },
      { id: "gpt-5.5-mini", name: "GPT-5.5 mini" },
    ],
    currentModel: "gpt-5.5-codex",
    authMethods: [
      { id: "chatgpt", name: "Sign in with ChatGPT", description: "Opens your browser to log in to ChatGPT.", terminal: false },
      { id: "openai-api-key", name: "Use OPENAI_API_KEY", description: "Add OPENAI_API_KEY under Environment variables.", terminal: true },
    ],
    contextSize: 272_000,
  },
};

const probeFail = (errorKind: NonNullable<AgentProbe["errorKind"]>, message: string, info: AgentInfo | null = null, hint: string | null = null): AgentProbe => ({
  ok: false,
  info,
  errorKind,
  message,
  hint,
  replyMs: null,
});

// Shaped like the backend's `AgentProbe::failed`: `message` is the error text, `hint` the
// install or sign-in text for a missing agent or a needed sign-in.
const missingProbe = (hint: string): AgentProbe => probeFail("missing", `agent not installed: ${hint}`, null, hint);

async function probeMockAgent(a: AgentSettings): Promise<AgentProbe> {
  if (a.preset === "") return missingProbe("choose an agent in Settings");
  if (a.preset === "custom") {
    const program = a.command.trim();
    if (!program) return missingProbe("enter the agent's command in Settings");
    await sleep(900);
    if (/crash/i.test(program)) return probeFail("crashed", "agent stopped unexpectedly");
    if (/hang|slow/i.test(program)) return probeFail("timeout", "agent timed out: initialize");
    const name = program.split(/[\\/]/).pop() || program;
    return {
      ok: true,
      info: { name, version: "1.0.0", image: false, audio: false, systemPrompt: "none", models: [], currentModel: null, authMethods: [], contextSize: null },
      errorKind: null,
      message: null,
      hint: null,
      replyMs: 1650,
    };
  }
  const st = MOCK_AGENTS.find((p) => p.id === a.preset)!;
  const viaNpx = !st.found && a.allowNpx && st.npxAvailable;
  if (!st.found && !viaNpx) {
    await sleep(250);
    return missingProbe(st.installHint);
  }
  await sleep(viaNpx ? 2600 : 1400);
  if (st.id === "codex" && !codexSignedIn) {
    return probeFail("auth", `agent needs sign-in: ${st.loginHint}`, MOCK_AGENT_INFO.codex, st.loginHint);
  }
  const info = MOCK_AGENT_INFO[st.id as "claude" | "codex"];
  return { ok: true, info: { ...info, authMethods: [...info.authMethods] }, errorKind: null, message: null, hint: null, replyMs: viaNpx ? 4100 : 2380 };
}

// ---- model installs -----------------------------------------------------------------

function progress(p: ModelProgress): void {
  emit(EV.model, p);
}

async function runInstall(model: ModelInfo, files: { name: string; size: number }[]): Promise<void> {
  const job = { cancelled: false };
  installs.set(model.id, job);
  const total = files.reduce((a, f) => a + f.size, 0);
  let done = 0;
  const cancelled = () => {
    if (!job.cancelled) return false;
    model.status = "notInstalled";
    installs.delete(model.id);
    progress({ modelId: model.id, stage: "cancelled", file: null, doneBytes: done, totalBytes: total, message: "Cancelled" });
    return true;
  };
  try {
    model.status = "downloading";
    model.error = null;
    for (const f of files) {
      const steps = Math.max(4, Math.round((f.size / total) * 40));
      for (let i = 1; i <= steps; i++) {
        await sleep(130);
        if (cancelled()) return;
        const fileDone = (f.size * i) / steps;
        progress({
          modelId: model.id,
          stage: "downloading",
          file: f.name,
          doneBytes: Math.round(done + fileDone),
          totalBytes: total,
          message: null,
        });
      }
      done += f.size;
    }
    if (model.id === "taraneh-wlarge") {
      model.status = "converting";
      for (let i = 1; i <= 16; i++) {
        await sleep(150);
        if (cancelled()) return;
        progress({
          modelId: model.id,
          stage: "converting",
          file: "ggml-model-q8_0.bin",
          doneBytes: Math.round((model.diskBytes * i) / 16),
          totalBytes: model.diskBytes,
          message: `Converting for whisper.cpp (${settings.whisperQuant})…`,
        });
      }
    }
    progress({ modelId: model.id, stage: "verifying", file: null, doneBytes: total, totalBytes: total, message: "Verifying checksums…" });
    await sleep(500);
    if (cancelled()) return;
    model.status = "ready";
    installs.delete(model.id);
    progress({ modelId: model.id, stage: "done", file: null, doneBytes: total, totalBytes: total, message: null });
  } catch (e) {
    model.status = "error";
    model.error = String(e);
    installs.delete(model.id);
    progress({ modelId: model.id, stage: "error", file: null, doneBytes: done, totalBytes: total, message: model.error });
  }
}

// ---- transcription ------------------------------------------------------------------

function tprogress(p: TranscriptionProgress): void {
  emit(EV.transcription, p);
}

async function runTranscription(s: RecState, model: ModelInfo): Promise<void> {
  const job = { cancelled: false };
  s.job = job;
  const id = s.rec.id;
  const stop = () => {
    if (!job.cancelled) return false;
    s.job = null;
    s.segments = [];
    s.rec.status = "new";
    tprogress({ recordingId: id, stage: "cancelled", progress: 0, message: "Cancelled", newSegments: [] });
    touch(s);
    return true;
  };
  tprogress({ recordingId: id, stage: "queued", progress: 0, message: null, newSegments: [] });
  await sleep(500);
  if (stop()) return;
  s.rec.status = "transcribing";
  touch(s);
  for (let i = 1; i <= 5; i++) {
    tprogress({ recordingId: id, stage: "loadingModel", progress: i / 5, message: `Loading ${model.name}…`, newSegments: [] });
    await sleep(180);
    if (stop()) return;
  }
  const duration = s.rec.durationSec ?? durationOf(s.full);
  for (let i = 0; i < s.full.length; ) {
    const batch = s.full.slice(i, i + 1 + (i % 2));
    i += batch.length;
    await sleep(420);
    if (stop()) return;
    s.segments = [...s.segments, ...batch];
    s.rec.segmentCount = s.segments.length;
    const at = batch[batch.length - 1].end;
    tprogress({
      recordingId: id,
      stage: "transcribing",
      progress: Math.min(1, at / duration),
      message: `${formatTime(at)} / ${formatTime(duration)}`,
      newSegments: batch,
    });
  }
  tprogress({ recordingId: id, stage: "saving", progress: 1, message: "Saving transcript…", newSegments: [] });
  await sleep(300);
  if (stop()) return;
  s.job = null;
  s.rec.status = "ready";
  tprogress({ recordingId: id, stage: "done", progress: 1, message: null, newSegments: [] });
  touch(s);
  if (settings.detectSpeakers && speakerModelReady()) await runSpeakers(s);

  if (settings.autoAnalyze && aiAvailable()) {
    await sleep(1600);
    if (!recs.has(id) || s.rec.status !== "ready") return;
    s.analysis = bankAnalysis(s.bank, s.segments);
    s.analysis.model = aiModelLabel();
    if (settings.autoAddTasks && addActionItems(s, null).length) emit("tasks://changed", null);
    touch(s);
  }
}

// ---- search -------------------------------------------------------------------------

function tokens(text: string): string[] {
  return normalizeForMatch(text)
    .split(/[\s.,،؛;:!?؟«»"'()\-–—]+/)
    .filter((t) => t.length > 2);
}

function hit(s: RecState, seg: Segment, score: number, kind: SearchHit["kind"], highlights: [number, number][]): SearchHit {
  return {
    recordingId: s.rec.id,
    recordingTitle: s.rec.title,
    segmentId: seg.id,
    start: seg.start,
    end: seg.end,
    text: seg.text,
    score,
    kind,
    highlights,
  };
}

function noteHits(s: RecState, q: string): SearchHit[] {
  const out: SearchHit[] = [];
  for (const n of s.notes) {
    const m = findMatches(n.body, q);
    if (!m.length) continue;
    const seg = s.segments[Math.max(0, findActiveIndex(s.segments, n.start))];
    out.push({
      recordingId: s.rec.id,
      recordingTitle: s.rec.title,
      segmentId: seg?.id ?? 0,
      start: n.start,
      end: n.end,
      text: n.body,
      score: Math.min(1, 0.7 + m.length * 0.1),
      kind: "note",
      noteId: n.id,
      highlights: m,
    });
  }
  return out;
}

function searchLibrary(query: string, recordingId: string | null, limit: number): SearchHit[] {
  const q = query.trim();
  if (!q) return [];
  const scope = [...recs.values()].filter((s) => (recordingId ? s.rec.id === recordingId : true));
  const out: SearchHit[] = [];
  const seen = new Set<string>();
  const qTokens = new Set(tokens(q));
  for (const s of scope) {
    out.push(...noteHits(s, q));
    for (const seg of s.segments) {
      const m = findMatches(seg.text, q);
      if (m.length) {
        out.push(hit(s, seg, Math.min(1, 0.6 + m.length * 0.2), "lexical", m));
        seen.add(`${s.rec.id}#${seg.id}`);
      }
    }
    for (const tag of s.analysis?.tags ?? []) {
      if (!normalizeForMatch(tag.name).includes(normalizeForMatch(q))) continue;
      for (const id of tag.segments.slice(0, 5)) {
        const seg = s.segments[id];
        const key = `${s.rec.id}#${id}`;
        if (!seg || seen.has(key)) continue;
        seen.add(key);
        out.push(hit(s, seg, 0.55, "tag", []));
      }
    }
    if (s.embeddingsIndexed && qTokens.size) {
      for (const seg of s.segments) {
        const key = `${s.rec.id}#${seg.id}`;
        if (seen.has(key)) continue;
        const overlap = tokens(seg.text).filter((t) => [...qTokens].some((qt) => t.startsWith(qt) || qt.startsWith(t)));
        if (!overlap.length) continue;
        seen.add(key);
        out.push(hit(s, seg, 0.4 + Math.min(0.4, overlap.length * 0.1), "semantic", []));
      }
    }
  }
  return out.sort((a, b) => b.score - a.score).slice(0, limit);
}

function related(id: string, segmentId: number, limit: number): SearchHit[] {
  const src = getRec(id);
  const seg = src.segments.find((x) => x.id === segmentId);
  if (!seg) throw new Error("Segment not found.");
  const base = new Set(tokens(seg.text));
  const out: SearchHit[] = [];
  for (const s of recs.values()) {
    for (const other of s.segments) {
      if (s === src && other.id === segmentId) continue;
      const t = new Set(tokens(other.text));
      const inter = [...t].filter((x) => base.has(x)).length;
      const union = new Set([...t, ...base]).size || 1;
      let score = inter / union;
      if (s === src && Math.abs(other.id - segmentId) === 1) score += 0.08;
      if (score <= 0.02) continue;
      out.push(hit(s, other, Math.min(1, score + 0.3), src.embeddingsIndexed ? "semantic" : "lexical", []));
    }
  }
  return out.sort((a, b) => b.score - a.score).slice(0, limit);
}

// ---- notes --------------------------------------------------------------------------

function noteFields(args: Record<string, unknown>): Pick<Note, "start" | "end" | "body" | "color"> {
  const start = num(args, "start");
  const end = num(args, "end");
  const body = str(args, "body").trim();
  const color = (args.color ?? null) as NoteColor | null;
  if (!body) throw new Error("A note can't be empty.");
  if (start < 0 || end < start) throw new Error("The note's time range is invalid.");
  if (color !== null && !NOTE_COLORS.includes(color)) throw new Error(`Unknown note color "${String(color)}".`);
  // Lets the browser preview exercise the failure paths: put [fail] in a note.
  if (body.includes("[fail]")) throw new Error("Simulated failure (mock): the note contains [fail].");
  return { start, end, body, color };
}

function findNote(id: string): { s: RecState; note: Note } {
  for (const s of recs.values()) {
    const note = s.notes.find((n) => n.id === id);
    if (note) return { s, note };
  }
  throw new Error("Note not found. It may have been deleted.");
}

// ---- AI transcript fix --------------------------------------------------------------

/** The mock "fixes" a sentence by remembering how a recognizer without punctuation or
 *  half-spaces would have written it; the shown text stays the same. */
function asRecognized(seg: Segment): string {
  let n = seg.id;
  let out = seg.text
    .replace(/[،.؟!?,:]/g, "")
    .replace(/\u200c/g, () => (n++ % 2 ? " " : ""))
    .replace(/\s+/g, " ")
    .trim();
  if (seg.id % 4 === 0) out = out.replace(/ی(?=\s|$)/, "ي");
  return out;
}

async function runFix(s: RecState): Promise<FixSummary> {
  const id = s.rec.id;
  const size = 12;
  const total = Math.ceil(s.segments.length / size);
  let changed = 0;
  for (let b = 0; b < total; b++) {
    await sleep(600);
    if (cancelledRequests.delete(`fix:${id}`)) throw new Error("cancelled");
    const ids = new Set(s.segments.slice(b * size, (b + 1) * size).map((x) => x.id));
    const fixed: Segment[] = [];
    s.segments = s.segments.map((seg) => {
      const heard = asRecognized(seg);
      if (!ids.has(seg.id) || seg.id % 2 || seg.originalText != null || heard === seg.text) return seg;
      const out = { ...seg, originalText: heard };
      fixed.push(out);
      return out;
    });
    changed += fixed.length;
    if (fixed.length) s.embeddingsIndexed = false;
    const p: FixProgress = { recordingId: id, done: b + 1, total, changed: fixed.map((x) => ({ ...x })) };
    emit(EV.fix, p);
  }
  return { changed, batches: total, failed: 0, error: null };
}

// ---- LLM streaming ------------------------------------------------------------------

async function stream(requestId: string, chunks: string[], delay: number): Promise<void> {
  for (const delta of chunks) {
    if (cancelledRequests.has(requestId)) {
      cancelledRequests.delete(requestId);
      emit(EV.llm, { requestId, delta: null, done: true, error: "Cancelled" });
      throw new Error("Cancelled");
    }
    emit(EV.llm, { requestId, delta, done: false, error: null });
    await sleep(delay);
  }
  emit(EV.llm, { requestId, delta: null, done: true, error: null });
}

/** Mimic the agent's tool steps before the answer streams. */
async function agentSteps(requestId: string, labels: string[]): Promise<void> {
  for (const status of labels) {
    if (cancelledRequests.has(requestId)) {
      cancelledRequests.delete(requestId);
      emit(EV.llm, { requestId, delta: null, done: true, error: "Cancelled" });
      throw new Error("Cancelled");
    }
    emit(EV.llm, { requestId, delta: null, done: false, error: null, status });
    await sleep(450);
  }
}

function wordChunks(text: string): string[] {
  return text.match(/\S+\s*|\s+/g) ?? [text];
}

function bestSegments(segments: Segment[], question: string, n: number): Segment[] {
  const q = new Set(tokens(question));
  const scored = segments
    .map((s) => ({ s, score: tokens(s.text).filter((t) => [...q].some((x) => t.startsWith(x) || x.startsWith(t))).length }))
    .filter((x) => x.score > 0)
    .sort((a, b) => b.score - a.score)
    .slice(0, n)
    .map((x) => x.s);
  return (scored.length ? scored : segments.filter((_, i) => i % Math.max(1, Math.floor(segments.length / n)) === 0).slice(0, n)).sort(
    (a, b) => a.id - b.id,
  );
}

function shorten(text: string, words = 10): string {
  const w = text.split(/\s+/);
  return w.length > words ? `${w.slice(0, words).join(" ")}…` : text;
}

/** Segments of the first tag whose name appears in the question (lets English questions find Persian text). */
function tagSegments(states: RecState[], question: string): Segment[] {
  const q = normalizeForMatch(question);
  for (const s of states) {
    const tag = s.analysis?.tags.find((t) => q.includes(normalizeForMatch(t.name)));
    if (tag) return tag.segments.slice(0, 3).flatMap((id) => (s.segments[id] ? [s.segments[id]] : []));
  }
  return [];
}

function composeAnswer(segments: Segment[], question: string, cite: (s: Segment) => string, preferred: Segment[] = []): string {
  const picks = preferred.length ? preferred : bestSegments(segments, question, 3);
  if (!picks.length) return "I couldn't find anything about that in the transcript.";
  if (containsPersian(question)) {
    return (
      "بر اساس متن:\n\n" +
      picks.map((s, i) => `${i + 1}. در ${formatTime(s.start)} گفته می‌شود: «${shorten(s.text)}» ${cite(s)}`).join("\n") +
      "\n\nبرای شنیدن هر بخش روی شمارهٔ ارجاع کلیک کنید."
    );
  }
  return (
    "Here's what the transcript says about that:\n\n" +
    picks.map((s, i) => `${i + 1}. Around **${formatTime(s.start)}**: “${shorten(s.text)}” ${cite(s)}`).join("\n") +
    "\n\n_Click a citation to hear that moment._"
  );
}

// ---- handlers -----------------------------------------------------------------------

type Handler = (args: Record<string, unknown>) => unknown | Promise<unknown>;

const UNDECODABLE = new Set(["amr", "wma", "3gp"]);
const SUPPORTED = new Set(["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "oga", "webm", "mp4", "mkv", "mov", "wma", "amr", "3gp"]);

// ---- MCP server: no listener; the status follows the settings. Port 8080 plays "in use".
const MOCK_MCP_BUSY_PORT = 8080;

function mcpToken(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function mcpStatus(): McpStatus {
  const { enabled, port } = settings.mcp;
  const base = { exePath: "/usr/bin/what-was-that-about", recentRequests: 0, message: null, url: null };
  if (!enabled) return { ...base, state: "off" };
  if (port === MOCK_MCP_BUSY_PORT)
    return { ...base, state: "portInUse", message: `Port ${port} is used by another program. Pick another port.` };
  return { ...base, state: "listening", url: `http://127.0.0.1:${port}/mcp`, recentRequests: 2 };
}

/** As the backend does: the first enable creates the token; changes are announced. */
function mcpSettingsSaved(before: Settings): void {
  if (settings.mcp.enabled && !settings.mcp.token) settings = { ...settings, mcp: { ...settings.mcp, token: mcpToken() } };
  if (JSON.stringify(before.mcp) !== JSON.stringify(settings.mcp)) emit("mcp://status", mcpStatus());
}

export const handlers: Record<string, Handler> = {
  // ---- system & settings
  get_system_info: async () => {
    await sleep(120);
    return { ...MOCK_SYSTEM };
  },
  send_hardware_profile: async () => undefined,
  get_hardware_report: async () => {
    await sleep(400);
    return mockHardwareReport(settings.useGpu);
  },
  get_settings: async () => ({ ...settings }),
  save_settings: async (args) => {
    const next = args.settings as Settings;
    if (next.threads < 0 || next.threads > 256) throw new Error("Threads must be between 0 and 256.");
    const before = settings;
    settings = { ...next };
    mcpSettingsSaved(before);
    await sleep(120);
    return { ...settings };
  },

  // ---- updates (a UI-only nightly update is available)
  get_update_status: async () => ({ ...updateStatus }),
  check_for_updates: async () => {
    setUpdate({ state: "checking", error: null });
    await sleep(600);
    const available = { build: 128, version: "0.1.0", notesUrl: "https://github.com/", downloadBytes: 214_000, restart: false };
    setUpdate({ state: "downloading", available, doneBytes: 0, totalBytes: available.downloadBytes });
    for (let i = 1; i <= 5; i++) {
      await sleep(250);
      setUpdate({ doneBytes: (available.downloadBytes * i) / 5 });
    }
    setUpdate({ state: "ready", lastChecked: Date.now() });
    return { ...updateStatus };
  },
  apply_update: async () => {
    setUpdate({ state: "upToDate", build: 128, available: null });
    return false;
  },
  mark_update_healthy: async () => undefined,

  // ---- speech models
  list_models: async () => models.map((m) => ({ ...m, manualFiles: m.manualFiles.map((f) => ({ ...f })) })),
  install_model: async (args) => {
    const m = getModel(str(args, "modelId"));
    if (installs.has(m.id)) throw new Error(`${m.name} is already being installed.`);
    if (m.status === "ready") throw new Error(`${m.name} is already installed.`);
    void runInstall(
      m,
      m.manualFiles.map((f) => ({ name: f.name, size: f.sizeBytes ?? 1000 })),
    );
  },
  cancel_model_install: async (args) => {
    const job = installs.get(str(args, "modelId"));
    if (job) job.cancelled = true;
  },
  import_model_files: async (args) => {
    const m = getModel(str(args, "modelId"));
    const paths = strArray(args, "paths");
    if (!paths.length) throw new Error("No files selected.");
    if (installs.has(m.id)) throw new Error(`${m.name} is already being installed.`);
    void runInstall(m, [{ name: "importing files", size: 1 }]);
  },
  delete_model: async (args) => {
    const m = getModel(str(args, "modelId"));
    if (installs.has(m.id)) throw new Error("Cancel the install first.");
    m.status = "notInstalled";
    m.error = null;
  },

  // ---- library
  list_recordings: async () => {
    await sleep(80);
    return [...recs.values()].map(withAudio).sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  },
  get_recording: async (args) => {
    const s = getRec(str(args, "id"));
    await sleep(120);
    return {
      recording: withAudio(s),
      segments: s.segments.map((x) => ({ ...x })),
      notes: s.notes.map((n) => ({ ...n })).sort(compareNotes),
      analysis: s.analysis,
      docs: [...s.docs],
      threads: threadsOf(s.rec.id),
      embeddingsIndexed: s.embeddingsIndexed,
      ...speakerState(s),
    };
  },
  track_ui: () => undefined,

  browser_open: async () => {
    throw new Error("The sign-in window needs the desktop app.");
  },
  ...moodleHandlers({
    importAs: async (title, ext) => {
      const name = title.replace(/[\\/]/g, "-");
      const [rec] = (await handlers.import_files({ paths: [`/home/you/Downloads/${name}.${ext}`] })) as Recording[];
      return rec;
    },
    exists: (id) => recs.has(id),
    seededId: "rec-hafez",
  }),

  import_url: async (args) => {
    const url = String(args.url ?? "");
    const options = (args.options ?? {}) as { title?: string };
    const m = /^https?:\/\/[^/]+\/([^/?#]+)/i.exec(url);
    const kind = linkKind(url);
    if (!m || !kind) throw new Error("not a valid link");
    if (kind !== "bbb" && kind !== "moodle-bbb") {
      const [rec] = (await handlers.import_files({ paths: [`/home/you/Downloads/${m[1]}.mp3`] })) as Recording[];
      return rec;
    }
    // BigBlueButton: the server is asked first, then the audio and slides come in together
    if (kind === "moodle-bbb" && !/[?&]href=https?%3A/i.test(url))
      throw new Error(
        "this Moodle link doesn't contain the address of the BigBlueButton recording. Open the recording from Moodle and copy the address of the playback page instead",
      );
    await sleep(500);
    if (/protected/i.test(url))
      throw new Error(
        "the BigBlueButton server didn't share this recording (it answered with a login page). It protects its recordings and only shares them with someone who is signed in",
      );
    const [rec] = (await handlers.import_files({ paths: ["/library/bbb/source.webm"] })) as Recording[];
    const s = getRec(rec.id);
    s.rec.title = options.title?.trim() || "Week 3: Eigenvalues";
    const duration = s.rec.durationSec ?? 600;
    const st = slidesOf(rec.id);
    st.slides = DECK.map((_, i) => ({
      id: uid("slide"),
      recordingId: rec.id,
      idx: i,
      imagePath: svgUrl(slideSvg(i)),
      width: 1280,
      height: 720,
      hash: "",
      origin: "imported",
      hidden: false,
      appearances: DECK_TIMES.filter(([k]) => k === i).map(([, a, b]) => ({ start: a * duration, end: b * duration })),
      createdAt: nowIso(),
    }));
    renumber(st.slides);
    touch(s);
    return withAudio(s);
  },

  import_files: async (args) => {
    const paths = strArray(args, "paths");
    const out: Recording[] = [];
    const rejected: string[] = [];
    for (const path of paths) {
      const name = path.split(/[\\/]/).pop() ?? path;
      const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
      if (!SUPPORTED.has(ext)) {
        rejected.push(name);
        continue;
      }
      const full = bankSegments("podcast");
      const needsDecode = UNDECODABLE.has(ext);
      const s: RecState = {
        rec: makeRecording({
          id: uid("rec"),
          title: name.replace(/\.[^.]+$/, ""),
          sourcePath: path,
          status: needsDecode ? "needsDecode" : "new",
          durationSec: needsDecode ? null : durationOf(full),
        }),
        bank: "podcast",
        full,
        segments: [],
        analysis: null,
        docs: [],
        notes: [],
        embeddingsIndexed: false,
        job: null,
        audioUrl: null,
        spk: { voices: mockSpeakers.mockVoices("podcast", full.length), speakers: [] },
      };
      recs.set(s.rec.id, s);
      const r = withAudio(s);
      out.push(r);
      emit(EV.updated, r);
    }
    await sleep(200);
    if (rejected.length && !out.length) throw new Error(`Unsupported file type: ${rejected.join(", ")}`);
    return out;
  },
  submit_decoded_audio: async (args) => {
    const s = getRec(str(args, "id"));
    await sleep(500);
    s.rec.status = "new";
    s.rec.durationSec = durationOf(s.full);
    touch(s);
    return withAudio(s);
  },
  rename_recording: async (args) => {
    const s = getRec(str(args, "id"));
    const title = str(args, "title").trim();
    if (!title) throw new Error("The title can't be empty.");
    s.rec.title = title;
    touch(s);
    return withAudio(s);
  },
  delete_recording: async (args) => {
    const id = str(args, "id");
    const s = getRec(id);
    if (s.job) s.job.cancelled = true;
    recs.delete(id);
    for (const [tid, t] of threads) if (t.thread.recordingId === id) threads.delete(tid);
    tasks = tasks.map((t) => (t.recordingId === id ? { ...t, recordingId: null } : t));
    if (s.audioUrl) URL.revokeObjectURL(s.audioUrl);
    emit(EV.deleted, id);
  },
  transcribe: async (args) => {
    const s = getRec(str(args, "id"));
    const modelId = optStr(args, "modelId") ?? resolveDefaultModel(models, settings)?.id ?? "";
    if (!models.some((m) => m.status === "ready")) {
      throw new Error("No speech model is installed yet. Install one from Settings → Speech models.");
    }
    const model = getModel(modelId);
    if (model.status !== "ready") throw new Error(`${model.name} isn't installed. Pick another model or install it first.`);
    if (s.rec.status === "needsDecode") throw new Error("This file has to be decoded before it can be transcribed.");
    if (s.job) throw new Error("This recording is already being transcribed.");
    s.segments = [];
    s.analysis = null;
    s.embeddingsIndexed = false;
    s.rec.modelId = model.id;
    s.rec.status = "queued";
    s.rec.error = null;
    touch(s);
    void runTranscription(s, model);
  },
  cancel_transcription: async (args) => {
    const s = getRec(str(args, "id"));
    if (s.job) s.job.cancelled = true;
  },
  update_segment_text: async (args) => {
    const s = getRec(str(args, "id"));
    const segmentId = num(args, "segmentId");
    const text = str(args, "text").trim();
    if (!text) throw new Error("A sentence can't be empty.");
    const seg = s.segments.find((x) => x.id === segmentId);
    if (!seg) throw new Error("Segment not found.");
    const sameCount = text.split(/\s+/).length === seg.words.length;
    const updated: Segment = {
      ...seg,
      text,
      words: sameCount ? seg.words.map((w, i) => ({ ...w, text: text.split(/\s+/)[i] })) : [],
      originalText: seg.originalText === text ? null : seg.originalText,
    };
    s.segments = s.segments.map((x) => (x.id === segmentId ? updated : x));
    touch(s);
    return updated;
  },
  get_waveform: async (args) => {
    const s = getRec(str(args, "id"));
    if (!s.rec.durationSec) throw new Error("The waveform is available once the audio has been decoded.");
    await sleep(150);
    const perSecond = 20;
    const wf: Waveform = {
      peaks: buildPeaks(s.full, s.rec.durationSec, perSecond, s.rec.id.length * 7 + 3),
      peaksPerSecond: perSecond,
      durationSec: s.rec.durationSec,
    };
    return wf;
  },
  prepare_playback_wav: async (args) => {
    const s = getRec(str(args, "id"));
    if (!s.rec.durationSec) throw new Error("Playback isn't available until the audio has been decoded.");
    await sleep(300);
    withAudio(s);
    if (!s.audioUrl) throw new Error("Could not create a playable copy.");
    s.rec.playbackWavPath = s.audioUrl;
    return s.audioUrl;
  },
  export_transcript: async (args) => {
    const s = getRec(str(args, "id"));
    const format = str(args, "format") as ExportFormat;
    str(args, "path");
    if (!s.segments.length) throw new Error("There's no transcript to export yet.");
    if (!EXPORT_FORMATS.includes(format)) throw new Error(`Unknown format ${format}`);
    await sleep(format === "pdf" || format === "docx" ? 600 : 250);
  },
  pdf_unsupported: async (args) => {
    const s = getRec(str(args, "id"));
    // the mock's transcripts are Persian; flag Chinese/Japanese text like the real check would
    const cjk = s.segments.filter((x) => /[\u3040-\u30ff\u4e00-\u9fff]/.test(x.text)).length;
    return cjk * 2 > s.segments.length ? "字" : null;
  },
  preview_export: async (args) => {
    const s = getRec(str(args, "id"));
    const format = str(args, "format") as ExportFormat;
    if (!EXPORT_FORMATS.includes(format)) throw new Error(`Unknown format ${format}`);
    await sleep(60);
    return mockExportPreview(s, format, (args.options ?? {}) as ExportOptions, num(args, "limit", Infinity));
  },

  // ---- notes
  add_note: async (args) => {
    const s = getRec(str(args, "recordingId"));
    const fields = noteFields(args);
    await sleep(220);
    const at = nowIso();
    const note: Note = { id: uid("note"), recordingId: s.rec.id, ...fields, createdAt: at, updatedAt: at };
    s.notes.push(note);
    return { ...note };
  },
  update_note: async (args) => {
    const { s, note } = findNote(str(args, "id"));
    const fields = noteFields(args);
    await sleep(220);
    const updated: Note = { ...note, ...fields, updatedAt: nowIso() };
    s.notes = s.notes.map((n) => (n.id === note.id ? updated : n));
    return { ...updated };
  },
  delete_note: async (args) => {
    const { s, note } = findNote(str(args, "id"));
    await sleep(150);
    s.notes = s.notes.filter((n) => n.id !== note.id);
  },
  // ---- tasks
  list_tasks: async () => {
    await sleep(80);
    return tasks.map((t) => ({ ...t, recordingTitle: (t.recordingId && recs.get(t.recordingId)?.rec.title) || t.recordingTitle }));
  },
  add_action_items: async (args) => {
    const s = getRec(str(args, "recordingId"));
    if (!s.analysis) throw new Error("analyze the recording first");
    await sleep(150);
    const texts = Array.isArray(args.texts) ? (args.texts as string[]) : null;
    return addActionItems(s, texts).map((t) => ({ ...t }));
  },
  create_task: async (args) => {
    const f = cleanTask((args.fields ?? {}) as Partial<TaskFields>);
    const recordingId = optStr(args, "recordingId");
    const s = recordingId ? getRec(recordingId) : null;
    await sleep(120);
    const at = nowIso();
    const start = typeof args.start === "number" && args.start >= 0 ? args.start : null;
    const t: Task = {
      id: uid("task"),
      recordingId,
      recordingTitle: s?.rec.title ?? null,
      start,
      ...f,
      dueText: null,
      sourceText: null,
      done: false,
      doneAt: null,
      createdAt: at,
      updatedAt: at,
    };
    tasks = [...tasks, t];
    return { ...t };
  },
  update_task: async (args) => {
    const old = getTask(str(args, "id"));
    const f = cleanTask((args.fields ?? {}) as Partial<TaskFields>);
    await sleep(120);
    return saveTask({ ...old, ...f, dueText: old.due === f.due ? old.dueText : null, updatedAt: nowIso() });
  },
  set_task_done: async (args) => {
    const old = getTask(str(args, "id"));
    const done = args.done === true;
    await sleep(80);
    return saveTask({ ...old, done, doneAt: done ? nowIso() : null, updatedAt: nowIso() });
  },
  delete_task: async (args) => {
    getTask(str(args, "id"));
    await sleep(80);
    tasks = tasks.filter((t) => t.id !== args.id);
  },
  restore_task: async (args) => {
    const t = args.task as Task;
    await sleep(80);
    tasks = [...tasks.filter((x) => x.id !== t.id), t];
    return t;
  },

  list_all_notes: async () => {
    await sleep(120);
    const out: NoteWithRecording[] = [];
    const newestFirst = [...recs.values()].sort((a, b) => b.rec.createdAt.localeCompare(a.rec.createdAt));
    for (const s of newestFirst) {
      for (const n of [...s.notes].sort(compareNotes)) out.push({ ...n, recordingTitle: s.rec.title });
    }
    return out;
  },

  // ---- search
  search: async (args) => {
    await sleep(90);
    return searchLibrary(str(args, "query"), optStr(args, "recordingId"), num(args, "limit", 50));
  },
  related_segments: async (args) => {
    await sleep(250);
    return related(str(args, "id"), num(args, "segmentId"), num(args, "limit", 10));
  },
  list_tags: async () => {
    const map = new Map<string, TagSummary>();
    for (const s of recs.values()) {
      for (const t of s.analysis?.tags ?? []) {
        const cur = map.get(t.name) ?? { name: t.name, recordingCount: 0, segmentCount: 0 };
        cur.recordingCount += 1;
        cur.segmentCount += t.segments.length;
        map.set(t.name, cur);
      }
    }
    return [...map.values()].sort((a, b) => b.segmentCount - a.segmentCount);
  },
  segments_for_tag: async (args) => {
    const tag = str(args, "tag");
    const out: SearchHit[] = [];
    for (const s of recs.values()) {
      const t = s.analysis?.tags.find((x) => x.name === tag);
      if (!t) continue;
      for (const id of t.segments) {
        const seg = s.segments[id];
        if (seg) out.push(hit(s, seg, 1, "tag", []));
      }
    }
    return out;
  },

  // ---- AI
  list_llm_models: async () => {
    await sleep(350);
    return MOCK_LLM_MODELS.map((m) => ({ ...m }));
  },
  test_api_key: async (args) => {
    const key = str(args, "apiKey").trim();
    await sleep(600);
    if (!key) throw new Error("Enter a key first.");
    if (key.length < 8) throw new Error("OpenRouter rejected this key (401 Unauthorized).");
    return "Key works — $4.82 of credit remaining (mock).";
  },
  analyze: async (args) => {
    requireAi();
    const s = getRec(str(args, "id"));
    if (!s.segments.length) throw new Error("Transcribe the recording before analyzing it.");
    await sleep(1800);
    s.analysis = bankAnalysis(s.bank, s.segments);
    s.analysis.model = aiModelLabel();
    if (s.spk.speakers.length) mockSpeakers.aiName(s.segments, s.spk);
    if (settings.autoAddTasks && addActionItems(s, null).length) emit("tasks://changed", null);
    touch(s);
    return s.analysis;
  },
  fix_transcript: async (args) => {
    requireAi();
    const s = getRec(str(args, "id"));
    if (!s.segments.length) throw new Error("Transcribe the recording before fixing it.");
    if (fixJobs.has(s.rec.id)) throw new Error("This transcript is already being fixed.");
    fixJobs.add(s.rec.id);
    cancelledRequests.delete(`fix:${s.rec.id}`);
    try {
      return await runFix(s);
    } finally {
      fixJobs.delete(s.rec.id);
    }
  },
  revert_transcript_fixes: async (args) => {
    const s = getRec(str(args, "id"));
    const only = Array.isArray(args.segmentIds) ? (args.segmentIds as number[]) : null;
    const reverted: Segment[] = [];
    s.segments = s.segments.map((seg) => {
      if (seg.originalText == null || (only && !only.includes(seg.id))) return seg;
      const out = { ...seg, text: seg.originalText, originalText: null };
      reverted.push(out);
      return out;
    });
    if (reverted.length) s.embeddingsIndexed = false;
    await sleep(150);
    return reverted.map((x) => ({ ...x }));
  },
  index_embeddings: async (args) => {
    // embeddings always use OpenRouter, whatever runs the other AI features
    requireOpenRouterKey();
    const s = getRec(str(args, "id"));
    if (!s.segments.length) throw new Error("Nothing to index yet.");
    await sleep(1400);
    s.embeddingsIndexed = true;
    touch(s);
  },
  ask: async (args) => {
    requireAi();
    const recordingId = optStr(args, "recordingId");
    const threadId = optStr(args, "threadId");
    const question = str(args, "question").trim();
    const requestId = str(args, "requestId");
    const attachmentIds = Array.isArray(args.attachmentIds) ? (args.attachmentIds as string[]) : [];
    const attachments = attachmentIds.map((id) => {
      const a = pendingAttachments.get(id);
      if (!a) throw new Error("The attachment is gone; attach the file again.");
      return { ...a };
    });
    if (!question && !attachments.length) throw new Error("Type a question first.");
    const existing = threadId ? getThread(threadId) : null;
    if (existing && existing.thread.recordingId !== recordingId) throw new Error("This conversation belongs to another recording.");
    const s = recordingId ? getRec(recordingId) : null;
    if (s && !s.segments.length) throw new Error("This recording has no transcript yet.");
    const agent = settings.aiProvider === "agent";
    const agentInfo = agent && (settings.agent.preset === "claude" || settings.agent.preset === "codex") ? MOCK_AGENT_INFO[settings.agent.preset] : null;
    const model = agent
      ? { inputModalities: [agentInfo?.image ? "image" : "", agentInfo?.audio ? "audio" : ""] }
      : MOCK_LLM_MODELS.find((m) => m.id === settings.llmModel);
    const status = (text: string) => emit(EV.llm, { requestId, delta: null, done: false, error: null, status: text });
    const askedAt = nowIso();
    await sleep(300);

    // files the model can't take become text first, like the real backend
    for (const a of attachments) {
      // on a local agent no other model is called: an image it can't see goes as its stand-in line
      if (a.kind === "image" && !model?.inputModalities.includes("image") && !agent) {
        status(`Describing the image with ${MOCK_LUNA}…`);
        await sleep(900);
        a.text = `A screenshot of a slide titled “Roadmap”, with three bullet points and a bar chart (mock description of ${a.name}).`;
        a.textModel = MOCK_LUNA;
      } else if (a.kind === "audio" && !model?.inputModalities.includes("audio")) {
        status("Transcribing the voice message…");
        await sleep(900);
        a.text = "در این جلسه دربارهٔ چه چیزهایی تصمیم گرفته شد؟";
        a.textModel = "tinyasr-fa";
      }
    }
    // fold older turns into a summary once the thread gets long
    if (existing && existing.messages.length - existing.thread.compactedCount >= 8) {
      status("Summarizing earlier messages to fit the model's context…");
      await sleep(700);
      const folded = existing.messages.slice(0, existing.messages.length - 2);
      existing.thread.summary = folded
        .filter((m) => m.role === "user")
        .map((m) => `- The user asked: ${shorten(m.content || "(voice message)", 14)}`)
        .join("\n");
      existing.thread.compactedCount = folded.length;
    }
    const spoken = attachments.find((a) => a.kind === "audio")?.text ?? "";
    const query = question || spoken || "summary";
    await agentSteps(
      requestId,
      recordingId ? ["Reading the overview…", `Searching for “${shorten(query, 4)}”…`] : [`Searching for “${shorten(query, 4)}”…`],
    );
    // a speaker scope is a hard filter: only those speakers' sentences are read
    const scope = (args.speakerScope ?? null) as SpeakerScope | null;
    const inScope = (r: RecState, seg: Segment) => {
      if (r === s && scope?.speakers.length) return passesFilter(seg, { mode: "only", ids: scope.speakers });
      if (!s && scope?.profiles.length) {
        const ids = r.spk.speakers.filter((x) => x.profileId && scope.profiles.includes(x.profileId)).map((x) => x.id);
        return passesFilter(seg, { mode: "only", ids });
      }
      return true;
    };
    let answer: string;
    if (s) {
      const segs = s.segments.filter((seg) => inScope(s, seg));
      answer = composeAnswer(segs, query, (seg) => `[${seg.id}]`, tagSegments([s], query).filter((seg) => inScope(s, seg)));
    } else {
      const all = [...recs.values()].flatMap((r) => r.segments.filter((seg) => inScope(r, seg)).map((seg) => ({ seg, r })));
      const preferred = tagSegments([...recs.values()], query).filter((seg) => all.some((x) => x.seg === seg));
      const picks = preferred.length ? preferred : bestSegments(all.map((x) => x.seg), query, 3);
      const owner = (seg: Segment) => all.find((x) => x.seg === seg)!.r;
      answer = composeAnswer(picks, query, (seg) => `[rec:${owner(seg).rec.id}#${seg.id}]`, picks);
    }
    // like the backend: an agent that can't see images only knew that one was attached
    const unseenImage = agent && !model?.inputModalities.includes("image") && attachments.some((a) => a.kind === "image" && !a.text?.trim());
    if (attachments.some((a) => a.kind === "image") && !unseenImage) answer = `Looking at the image you attached as well:\n\n${answer}`;
    await stream(requestId, wordChunks(answer), 35);

    const t =
      existing ??
      (() => {
        addMockThread(recordingId, (question || spoken).split("\n")[0].slice(0, 60) || (attachments[0]?.kind === "image" ? "Image" : "Voice message"), []);
        return [...threads.values()].pop()!;
      })();
    for (const a of attachments) pendingAttachments.delete(a.id);
    const q: ChatMessage = { id: uid("msg"), recordingId, threadId: t.thread.id, role: "user", content: question, createdAt: askedAt, model: null, attachments, contextNote: null };
    const msg: ChatMessage = {
      id: uid("msg"),
      recordingId,
      threadId: t.thread.id,
      role: "assistant",
      content: answer,
      createdAt: nowIso(),
      model: aiModelLabel(),
      attachments: [],
      contextNote: unseenImage ? "The agent can't see images, so it only knew that an image was attached." : null,
    };
    t.messages.push(q, msg);
    t.thread.updatedAt = msg.createdAt;
    const result: AskResult = { thread: { ...t.thread, messageCount: t.messages.length }, question: q, answer: msg };
    return result;
  },
  list_chat_threads: async (args) => {
    await sleep(60);
    return threadsOf(optStr(args, "recordingId"));
  },
  list_chat_messages: async (args) => {
    await sleep(80);
    return getThread(str(args, "threadId")).messages.map((m) => ({ ...m, attachments: [...m.attachments] }));
  },
  rename_chat_thread: async (args) => {
    const t = getThread(str(args, "threadId"));
    const title = str(args, "title").trim();
    if (!title) throw new Error("A conversation needs a name.");
    t.thread.title = title.slice(0, 120);
    return { ...t.thread, messageCount: t.messages.length };
  },
  delete_chat_thread: async (args) => {
    threads.delete(str(args, "threadId"));
  },
  add_chat_attachment_file: async (args) => {
    const path = str(args, "path");
    const name = path.split(/[\\/]/).pop() ?? path;
    const image = /\.(png|jpe?g|gif|webp|bmp|avif|heic|heif|tiff?)$/i.test(name);
    await sleep(250);
    const attachment: ChatAttachment = {
      id: uid("att"),
      kind: image ? "image" : "audio",
      name,
      mime: image ? "image/png" : "audio/wav",
      sizeBytes: 120_000,
      durationSec: image ? null : 12,
      path: "",
      text: null,
      textModel: null,
    };
    pendingAttachments.set(attachment.id, attachment);
    const up: AttachmentUpload = { status: "ready", attachment };
    return up;
  },
  add_chat_attachment: async (args) => {
    const kind = str(args, "kind");
    const name = str(args, "name");
    if (name.includes("[fail]")) throw new Error("Simulated failure (mock): the file name contains [fail].");
    await sleep(200);
    let attachment: ChatAttachment;
    if (kind === "image") {
      const bytes = args.bytes as Uint8Array;
      const mime = sniffImage(bytes);
      attachment = {
        id: uid("att"),
        kind: "image",
        name,
        mime,
        sizeBytes: bytes.length,
        durationSec: null,
        path: URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: mime })),
        text: null,
        textModel: null,
      };
    } else {
      const samples = args.samples as Float32Array;
      const rate = num(args, "sampleRate");
      if (samples.length < rate * 0.3) throw new Error("The voice message is empty.");
      attachment = {
        id: uid("att"),
        kind: "audio",
        name,
        mime: "audio/wav",
        sizeBytes: samples.length * 2 + 44,
        durationSec: Math.round((samples.length / rate) * 10) / 10,
        path: URL.createObjectURL(wavOf(samples, rate)),
        text: null,
        textModel: null,
      };
    }
    pendingAttachments.set(attachment.id, attachment);
    return attachment;
  },
  discard_chat_attachment: async (args) => {
    pendingAttachments.delete(str(args, "id"));
  },
  generate_doc: async (args) => {
    requireAi();
    const s = getRec(str(args, "id"));
    const prompt = str(args, "prompt").trim();
    const requestId = str(args, "requestId");
    if (!prompt) throw new Error("Describe the doc you want first.");
    if (!s.segments.length) throw new Error("Transcribe the recording first.");
    const kind = docKindFromPrompt(prompt);
    const html = mockDocHtml(kind, 200 + Math.floor(Math.random() * 120));
    const skill = optStr(args, "skill");
    await agentSteps(requestId, [
      ...(skill ? [] : [`Loading the ${kind} guide…`]),
      "Reading the overview…",
      "Reading the transcript…",
      "Writing the draft…",
      "Reading segments 41–80…",
      "Adding to the draft (6 KB so far)…",
      "Reading segments 81–120…",
      "Adding to the draft (9 KB so far)…",
      "Checking the doc…",
    ]);
    await stream(requestId, ["Done."], 10);
    const doc: Doc = {
      id: uid("doc"),
      recordingId: s.rec.id,
      title: docTitle(kind),
      prompt,
      html,
      model: aiModelLabel(),
      createdAt: nowIso(),
      updatedAt: nowIso(),
      speakers: Array.isArray(args.speakers) ? (args.speakers as number[]) : [],
    };
    s.docs.unshift(doc);
    return doc;
  },
  revise_doc: async (args) => {
    requireAi();
    const docId = str(args, "docId");
    const instruction = str(args, "instruction").trim();
    const requestId = str(args, "requestId");
    if (!instruction) throw new Error("Describe the change first.");
    const owner = [...recs.values()].find((s) => s.docs.some((d) => d.id === docId));
    const doc = owner?.docs.find((d) => d.id === docId);
    if (!owner || !doc) throw new Error("Doc not found.");
    const hue = Math.floor(Math.random() * 360);
    const html = doc.html.replace(/--accent: hsl\(\d+/, `--accent: hsl(${hue}`) + `\n<!-- revised: ${instruction.replace(/-->/g, "")} -->`;
    await agentSteps(requestId, ["Reading the draft (lines 1–200)…", "Editing the draft…", "Checking the doc…"]);
    await stream(requestId, ["Done."], 10);
    const updated: Doc = { ...doc, html, updatedAt: nowIso(), model: aiModelLabel() };
    owner.docs = owner.docs.map((d) => (d.id === docId ? updated : d));
    return updated;
  },
  // ---- speakers
  detect_speakers: async (args) => {
    const s = getRec(str(args, "id"));
    if (!speakerModelReady()) throw new Error("Install a speaker model from Settings → Speech models to detect speakers.");
    if (!s.segments.length) throw new Error("Transcribe the recording before detecting speakers.");
    if (speakerJobs.has(s.rec.id)) throw new Error("Speakers are already being detected.");
    emit(EV.speakers, { recordingId: s.rec.id, stage: "queued", progress: 0, message: null });
    void runSpeakers(s);
  },
  cancel_speakers: async (args) => {
    const job = speakerJobs.get(str(args, "id"));
    if (job) job.cancelled = true;
  },
  set_speaker_count: async (args) =>
    speakerChange(args, (s) => mockSpeakers.cluster(s.segments, s.spk, typeof args.count === "number" ? args.count : null)),
  merge_speakers: async (args) => speakerChange(args, (s) => mockSpeakers.merge(s.segments, s.spk, num(args, "from"), num(args, "into"))),
  split_speaker: async (args) => speakerChange(args, (s) => mockSpeakers.split(s.segments, s.spk, num(args, "speaker"))),
  set_segment_speaker: async (args) =>
    speakerChange(args, (s) => {
      const seg = s.segments.find((x) => x.id === num(args, "segmentId"));
      if (!seg) throw new Error("Segment not found.");
      let to = typeof args.speaker === "number" ? args.speaker : null;
      if (to === null) {
        to = mockSpeakers.nextId(s.spk);
        s.spk.speakers.push({ id: to, name: "", profileId: null, autoNamed: false, aiNamed: false, speechSec: 0, segmentCount: 0 });
      }
      seg.speaker = to;
    }),
  rename_speaker: async (args) =>
    speakerChange(args, (s) => {
      mockSpeakers.rename(s.segments, s.spk, num(args, "speaker"), str(args, "name").trim(), args.remember === true, nowIso());
      for (const other of recs.values()) mockSpeakers.nameFromProfiles(other.segments, other.spk);
    }),
  name_speakers: async (args) => {
    requireAi();
    await sleep(900);
    return speakerChange(args, (s) => {
      if (!s.spk.speakers.length) throw new Error("Detect speakers before naming them.");
      mockSpeakers.aiName(s.segments, s.spk);
    });
  },
  clear_speakers: async (args) =>
    speakerChange(args, (s) => {
      for (const seg of s.segments) seg.speaker = null;
      s.spk.speakers = [];
    }),
  list_speaker_profiles: async () =>
    mockSpeakers.profiles.map(({ voice: _voice, ...p }) => ({
      ...p,
      recordingCount: [...recs.values()].filter((s) => s.spk.speakers.some((x) => x.profileId === p.id)).length,
    })),
  rename_speaker_profile: async (args) => {
    const p = mockSpeakers.profiles.find((x) => x.id === str(args, "profileId"));
    if (!p) throw new Error("That voice is no longer saved.");
    p.name = str(args, "name").trim();
    for (const s of recs.values()) for (const sp of s.spk.speakers) if (sp.profileId === p.id) sp.name = p.name;
  },
  delete_speaker_profile: async (args) => {
    const id = str(args, "profileId");
    const i = mockSpeakers.profiles.findIndex((x) => x.id === id);
    if (i >= 0) mockSpeakers.profiles.splice(i, 1);
    for (const s of recs.values())
      for (const sp of s.spk.speakers)
        if (sp.profileId === id) Object.assign(sp, { profileId: null, ...(sp.autoNamed ? { name: "", autoNamed: false } : {}) });
  },
  delete_doc: async (args) => {
    const docId = str(args, "docId");
    for (const s of recs.values()) s.docs = s.docs.filter((d) => d.id !== docId);
  },
  cancel_llm: async (args) => {
    cancelledRequests.add(str(args, "requestId"));
  },

  // ---- slides
  slides_tool_status: async () => {
    await sleep(60);
    return toolStatus();
  },
  set_ffmpeg_path: async (args) => {
    ffmpegCustom = optStr(args, "path") ?? "";
    settings = { ...settings, ffmpegPath: ffmpegCustom };
    await sleep(120);
    return toolStatus();
  },
  get_slides: async (args) => {
    const id = str(args, "id");
    getRec(id);
    const st = slidesOf(id);
    await sleep(60);
    return {
      scan: st.scan,
      slides: st.slides.map((x) => ({ ...x, appearances: [...x.appearances] })),
      running: !!st.job,
      sourceMissing: false,
    };
  },
  slide_preview_frame: async (args) => {
    const s = getRec(str(args, "id"));
    if (!isVideo(s)) throw new Error("This recording has no video.");
    await sleep(150);
    return { path: svgUrl(callFrameSvg(deckAt(s, num(args, "time", 0)))), width: 1280, height: 720, duration: s.rec.durationSec };
  },
  scan_slides: async (args) => {
    const id = str(args, "id");
    const s = getRec(id);
    if (!isVideo(s)) throw new Error("This recording has no video.");
    const st = slidesOf(id);
    if (st.job) throw new Error("Already looking for slides in this recording.");
    const job = { cancelled: false };
    st.job = job;
    const crop = (args.crop as SlideScan["crop"]) ?? null;
    const duration = s.rec.durationSec ?? 600;
    void (async () => {
      const steps = 24;
      for (let i = 1; i <= steps; i++) {
        await sleep(160);
        if (job.cancelled) {
          st.job = null;
          emit(EV.slides, { recordingId: id, stage: "cancelled", fraction: i / steps, message: null, slideCount: null });
          return;
        }
        const found = new Set(DECK_TIMES.filter(([, a]) => a < i / steps).map(([k]) => k)).size;
        emit(EV.slides, { recordingId: id, stage: "running", fraction: i / steps, message: null, slideCount: found });
      }
      // slides added by hand, and those that came with the recording, stay
      const manual = st.slides.filter((x) => x.origin !== "detected");
      const detected: Slide[] = DECK.map((_, i) => ({
        id: uid("slide"),
        recordingId: id,
        idx: i,
        imagePath: svgUrl(slideSvg(i)),
        width: 1280,
        height: 720,
        hash: `mock${i}`,
        origin: "detected",
        hidden: false,
        appearances: DECK_TIMES.filter(([k]) => k === i).map(([, a, b]) => ({ start: a * duration, end: b * duration })),
        createdAt: nowIso(),
      }));
      st.slides = [...detected, ...manual];
      renumber(st.slides);
      st.scan = { recordingId: id, crop, source: "video", frames: Math.round(duration), createdAt: nowIso() };
      st.job = null;
      emit(EV.slides, { recordingId: id, stage: "done", fraction: 1, message: null, slideCount: detected.length });
    })();
  },
  cancel_slide_scan: async (args) => {
    const job = slideState.get(str(args, "id"))?.job;
    if (job) job.cancelled = true;
  },
  add_slide_at: async (args) => {
    const id = str(args, "id");
    const s = getRec(id);
    const time = num(args, "time");
    const duration = s.rec.durationSec ?? 600;
    const st = slidesOf(id);
    const slide: Slide = {
      id: uid("slide"),
      recordingId: id,
      idx: 0,
      imagePath: svgUrl(callFrameSvg(deckAt(s, time))),
      width: 1280,
      height: 720,
      hash: `manual${time}`,
      origin: "manual",
      hidden: false,
      appearances: [{ start: time, end: Math.min(duration, time + 1) }],
      createdAt: nowIso(),
    };
    st.slides.push(slide);
    renumber(st.slides);
    await sleep(200);
    return { ...slide };
  },
  set_slide_hidden: async (args) => {
    const { slide } = findSlide(str(args, "slideId"));
    slide.hidden = !!args.hidden;
    return { ...slide, appearances: [...slide.appearances] };
  },
  delete_slide: async (args) => {
    const { st, slide } = findSlide(str(args, "slideId"));
    st.slides = st.slides.filter((x) => x !== slide);
    renumber(st.slides);
  },
  export_slides: async (args) => {
    const st = slidesOf(str(args, "id"));
    const ids = strArray(args, "slideIds");
    str(args, "path");
    if (!ids.length) throw new Error("Choose at least one slide.");
    if (ids.some((x) => !st.slides.some((y) => y.id === x))) throw new Error("A chosen slide no longer exists.");
    await sleep(400);
  },
  relink_source: async (args) => {
    const s = getRec(str(args, "id"));
    s.rec = { ...s.rec, sourcePath: str(args, "path") };
    return withAudio(s);
  },

  // ---- MCP server
  mcp_status: async (): Promise<McpStatus> => mcpStatus(),
  mcp_regenerate_token: async () => {
    settings = { ...settings, mcp: { ...settings.mcp, token: mcpToken() } };
    emit("mcp://status", mcpStatus());
    return { ...settings };
  },

  // ---- local agents
  detect_agents: async (): Promise<PresetStatus[]> => {
    await sleep(400);
    return MOCK_AGENTS.map((p) => ({ ...p }));
  },
  probe_agent: async (args): Promise<AgentProbe> => probeMockAgent(args.agent as AgentSettings),
  authenticate_agent: async (args) => {
    const method = str(args, "methodId");
    await sleep(1200);
    if (settings.agent.preset !== "codex" || method !== "chatgpt") throw new Error("This agent signs in from a terminal.");
    codexSignedIn = true;
  },
};
