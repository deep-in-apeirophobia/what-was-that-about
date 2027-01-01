// Shared data contract between the Rust backend (src-tauri) and the UI.
// Field names are camelCase on the wire (serde `rename_all = "camelCase"`).
// Keep this file in sync with `crates/wwta-core/src/types.rs`.

/** whisper.cpp (GPU or CPU) or sherpa-onnx (CPU); "speakers": a voice embedding model for
 *  speaker detection, not a speech recognizer. */
export type EngineKind = "whisper" | "onnx" | "tinyAsr" | "speakers";

export type ModelStatus =
  | "notInstalled"
  | "downloading"
  | "converting"
  | "ready"
  | "error";

/** A speech-to-text model the app knows how to install and run. */
export interface ModelInfo {
  id: string; // "taraneh-wlarge" | "shenava-koochik" | ...
  name: string;
  engine: EngineKind;
  description: string;
  license: string;
  /** Attribution or terms worth knowing (e.g. CC-BY credit). */
  licenseNote: string | null;
  /** Short hint shown as a badge, e.g. "Best accuracy, GPU" */
  recommendedFor: string;
  /** Parameter count, e.g. "600M". */
  params: string;
  /** Supported languages; ones with a published error rate first. */
  languages: ModelLanguage[];
  /** Can run on a GPU (whisper.cpp); otherwise CPU only. */
  gpu: boolean;
  /** Approximate bytes downloaded when installing. */
  downloadBytes: number;
  /** Approximate bytes on disk once installed. */
  diskBytes: number;
  homepage: string;
  status: ModelStatus;
  /** Set when status is "error". */
  error: string | null;
  /** Absolute directory holding the model files once installed. */
  installDir: string;
  /** Files the user can download by hand and then import with `importModelFiles`. */
  manualFiles: ManualFile[];
  /** Human-readable instructions for manual install (markdown). */
  manualInstructions: string;
}

export interface ModelLanguage {
  /** ISO 639-1 code ("yue" for Cantonese). */
  code: string;
  /** Word error rate in percent (character error rate for Chinese and Japanese). */
  errorRate: number | null;
  /** Test set the error rate comes from, e.g. "FLEURS". */
  benchmark: string | null;
}

export type Fit = "fast" | "good" | "slow" | "tooBig" | "unavailable";

/** How fast a model transcribes on this computer. */
export interface ModelEstimate {
  modelId: string;
  /** Multiples of real time (2 = an hour of audio in 30 minutes). 0 when unavailable. */
  speed: number;
  device: "gpu" | "cpu";
  /** Measured on this computer (true) or estimated from the hardware (false). */
  measured: boolean;
  fit: Fit;
  note: string | null;
}

export interface Hardware {
  cpuName: string | null;
  cpuThreads: number;
  /** CPU benchmark score (GFLOP/s) with `benchThreads` threads. */
  cpuScore: number;
  benchThreads: number;
  ramBytes: number;
  /** GPUs whisper.cpp can use, the one it picks first. */
  gpus: GpuDevice[];
  whisperRuntime: boolean;
}

export interface HardwareReport {
  hardware: Hardware;
  estimates: ModelEstimate[];
  /** The computer catalog speeds were measured on. */
  reference: string;
}

export interface ManualFile {
  name: string; // file name expected by the importer, e.g. "model.onnx"
  url: string; // direct download URL
  sizeBytes: number | null;
  required: boolean;
}

export type ModelProgressStage =
  | "downloading"
  | "converting"
  | "verifying"
  | "done"
  | "error"
  | "cancelled";

/** Event `model://replaced`: an old speech model was deleted after its replacement worked. */
export interface ModelReplaced {
  oldName: string;
  newName: string;
  freedBytes: number;
}

/** Event `model://progress` */
export interface ModelProgress {
  modelId: string;
  stage: ModelProgressStage;
  /** File currently being processed (download or conversion step). */
  file: string | null;
  doneBytes: number;
  totalBytes: number;
  message: string | null;
}

export type RecordingStatus =
  | "new" // imported, not transcribed yet
  | "needsDecode" // backend could not decode the format; UI should try `decodeInBrowser`
  | "queued"
  | "transcribing"
  | "ready"
  | "error";

export interface Recording {
  id: string;
  title: string;
  /** Original path the user imported. */
  sourcePath: string;
  /** File the UI should play (inside the library when copied). */
  audioPath: string;
  /** Lossless 16-bit WAV fallback for playback, created on demand. */
  playbackWavPath: string | null;
  durationSec: number | null;
  createdAt: string; // ISO 8601
  updatedAt: string; // ISO 8601
  status: RecordingStatus;
  modelId: string | null;
  /** Language the transcript was made in (ISO 639-1), when known. */
  language?: string | null;
  error: string | null;
  segmentCount: number;
  hasAnalysis: boolean;
  /** Top tags from the AI analysis, for library chips. */
  tags: string[];
  /** Short AI summary (first paragraph), or null. */
  blurb: string | null;
}

export interface Word {
  start: number; // seconds
  end: number; // seconds
  text: string;
}

export interface Segment {
  /** 0-based index within the recording; stable id used for citations. */
  id: number;
  start: number; // seconds
  end: number; // seconds
  text: string;
  /** Word timings when the engine provides them. */
  words: Word[];
  /** What speech recognition produced, when an AI fix changed `text`. */
  originalText?: string | null;
  /** Who speaks (a `Speaker.id` of the recording), once speakers were detected. */
  speaker?: number | null;
}

/** A voice in one recording. Ids are stable ("Speaker 3" stays 3 when others are merged). */
export interface Speaker {
  id: number;
  /** Empty when unnamed; shown as "Speaker {id + 1}". */
  name: string;
  /** The saved voice this speaker is linked to. */
  profileId: string | null;
  /** Named from a saved voice, not by the user. */
  autoNamed: boolean;
  /** Named by the AI from what is said in the recording ("I'm Dr. Ahmadi"). */
  aiNamed: boolean;
  /** Why the AI chose the name. */
  nameReason?: string;
  speechSec: number;
  segmentCount: number;
}

/** Who speaks when (finer than segments: a segment can hold a change). */
export interface SpeakerTurn {
  start: number;
  end: number;
  speaker: number;
}

/** A voice the user named, recognized again in other recordings. */
export interface SpeakerProfile {
  id: string;
  name: string;
  /** Speaker model the voice print was made with. */
  model: string;
  recordingCount: number;
  createdAt: string;
}

/** Limits what Ask and Docs may read to some speakers. Empty lists = no limit. */
export interface SpeakerScope {
  /** Speakers of the recording (Ask about a recording, Docs). */
  speakers: number[];
  /** Saved voices (Ask your library). */
  profiles: string[];
}

/** Result of a speaker change (rename, merge, count…), for the open transcript. */
export interface SpeakerUpdate {
  speakers: Speaker[];
  speakerTurns: SpeakerTurn[];
  /** [segment id, speaker] for every segment. */
  segmentSpeakers: [number, number | null][];
}

export interface Chapter {
  title: string;
  startSegment: number;
  endSegment: number; // inclusive
  start: number; // seconds (filled by backend from segments)
  end: number; // seconds
  summary: string;
  tags: string[];
}

export interface Tag {
  name: string;
  description: string;
  /** Segment ids where this topic is discussed. */
  segments: number[];
}

export interface Analysis {
  title: string | null;
  summary: string; // markdown
  keyPoints: string[];
  chapters: Chapter[];
  tags: Tag[];
  /** Things to do, most important first. */
  actionItems: ActionItem[];
  /** Suggested follow-up questions the user can click in the chat. */
  questions: string[];
  model: string;
  language: string;
  createdAt: string;
}

export interface ChatMessage {
  id: string;
  /** null = library-wide conversation */
  recordingId: string | null;
  threadId: string;
  role: "user" | "assistant";
  /** Markdown. Citations look like [12] or [12-15] (segment ids), or
   *  [rec:<recordingId>#12] in library-wide chats. May be empty when only files were sent. */
  content: string;
  createdAt: string;
  model: string | null;
  /** Images and voice clips sent with a user message. */
  attachments: ChatAttachment[];
  /** Set on answers whose context had to be reduced (e.g. a condensed transcript). */
  contextNote: string | null;
}

/** An image or voice clip attached to a chat message (stored in the app's data dir). */
export interface ChatAttachment {
  id: string;
  kind: "image" | "audio";
  name: string;
  mime: string;
  sizeBytes: number;
  durationSec: number | null;
  path: string;
  /** Text stand-in for models that can't take the file: a voice transcript or an image
   *  description, made the first time such a model needs it. */
  text: string | null;
  /** Model that produced `text` (a speech model id or an OpenRouter model id). */
  textModel: string | null;
}

/** One conversation in an Ask view. */
export interface ChatThread {
  id: string;
  /** null = Ask your library */
  recordingId: string | null;
  title: string;
  createdAt: string;
  updatedAt: string;
  messageCount: number;
  /** Summary of the first `compactedCount` messages, which the model gets instead of them. */
  summary: string | null;
  compactedCount: number;
}

export interface AskResult {
  thread: ChatThread;
  question: ChatMessage;
  answer: ChatMessage;
}

/** Result of attaching a file from disk. "convert": the webview must decode the audio /
 *  shrink the image itself and upload the result (the path is readable via mediaUrl). */
export type AttachmentUpload =
  | { status: "ready"; attachment: ChatAttachment }
  | { status: "convert"; path: string; kind: "image" | "audio" };

export interface Doc {
  id: string;
  recordingId: string;
  title: string;
  prompt: string;
  /** Full self-contained HTML document produced by the LLM. */
  html: string;
  model: string;
  createdAt: string;
  updatedAt: string;
  /** Speakers the doc was limited to (empty = everyone). */
  speakers: number[];
}

/** Palette keys for note colors (the UI maps them to theme colors). */
export const NOTE_COLORS = ["yellow", "green", "blue", "purple", "red"] as const;
export type NoteColor = (typeof NOTE_COLORS)[number];

/** A user note/comment attached to a stretch of a recording. Anchored by time (not
 *  segment ids) so it survives re-transcription and transcript edits. */
export interface Note {
  id: string;
  recordingId: string;
  start: number; // seconds
  end: number; // seconds
  /** Markdown. Plain URLs and [text](url) become links; [rec:<id>#12], [12] chips work like in chat. */
  body: string;
  color: NoteColor | null;
  createdAt: string;
  updatedAt: string;
}

export interface NoteWithRecording extends Note {
  recordingTitle: string;
}

/** Kinds of task, in display order; "task" is the catch-all. */
export type TaskCategory = "assignment" | "reading" | "project" | "exam" | "follow-up" | "task";
export type TaskPriority = "high" | "medium" | "low";

/** Something to do that the AI analysis found in a recording. */
export interface ActionItem {
  /** The task as a short imperative. */
  text: string;
  /** Context that helps doing it (pages, numbers, where to hand it in); may be "". */
  details: string;
  category: TaskCategory;
  priority: TaskPriority;
  /** Who should do it, as named in the recording. */
  owner: string | null;
  /** Deadline as YYYY-MM-DD, when it could be worked out. */
  due: string | null;
  /** The deadline as it was said ("before next session"). */
  dueText: string | null;
  /** Segments where it is mentioned. */
  segments: number[];
  /** Start of the first of those segments, in seconds. */
  start: number | null;
}

/** An entry of the library-wide task list. */
export interface Task {
  id: string;
  /** The recording it came from; null for tasks the user wrote, or once it was deleted. */
  recordingId: string | null;
  recordingTitle: string | null;
  /** Where in the recording it was said, in seconds. */
  start: number | null;
  title: string;
  details: string;
  category: TaskCategory;
  priority: TaskPriority;
  /** YYYY-MM-DD */
  due: string | null;
  dueText: string | null;
  owner: string | null;
  /** The action item's text it was added from. */
  sourceText: string | null;
  done: boolean;
  doneAt: string | null;
  createdAt: string;
  updatedAt: string;
}

/** The fields of a task the user writes or edits. */
export type TaskFields = Pick<Task, "title" | "details" | "category" | "priority" | "due" | "owner">;

export interface RecordingDetail {
  recording: Recording;
  segments: Segment[];
  /** User notes, sorted by start time. */
  notes: Note[];
  analysis: Analysis | null;
  docs: Doc[];
  /** Ask conversations about this recording, most recent first. */
  threads: ChatThread[];
  /** True when semantic (embedding) search is available for this recording. */
  embeddingsIndexed: boolean;
  /** Detected speakers (empty until speaker detection ran). */
  speakers: Speaker[];
  speakerTurns: SpeakerTurn[];
}

export interface Waveform {
  /** Normalized peak values 0..1, `peaksPerSecond` per second of audio. */
  peaks: number[];
  peaksPerSecond: number;
  durationSec: number;
}

export type TranscriptionStage =
  | "queued"
  | "decoding"
  | "loadingModel"
  | "transcribing"
  | "saving"
  | "done"
  | "error"
  | "cancelled";

/** Event `transcription://progress` */
export interface TranscriptionProgress {
  recordingId: string;
  stage: TranscriptionStage;
  /** 0..1 for the current stage */
  progress: number;
  message: string | null;
  /** Newly finalized segments since the last event (live preview). */
  newSegments: Segment[];
}

export type SpeakerStage =
  | "queued"
  | "decoding"
  | "loadingModel"
  | "embedding"
  | "clustering"
  | "done"
  | "error"
  | "cancelled";

/** Event `speakers://progress`: speaker detection of one recording. */
export interface SpeakerProgress {
  recordingId: string;
  stage: SpeakerStage;
  /** 0..1 for the current stage */
  progress: number;
  message: string | null;
}

/** Event `transcript://fix-progress` — one batch of an AI transcript fix finished. */
export interface FixProgress {
  recordingId: string;
  /** Batches finished (including failed ones) out of `total`. */
  done: number;
  total: number;
  /** Segments this batch changed, with `originalText` set. */
  changed: Segment[];
}

export interface FixSummary {
  /** Sentences whose text changed. */
  changed: number;
  batches: number;
  /** Batches that failed; their sentences were left as they were. */
  failed: number;
  /** The first failure, when some batches failed. */
  error: string | null;
}

export interface SearchHit {
  recordingId: string;
  recordingTitle: string;
  segmentId: number;
  start: number;
  end: number;
  text: string;
  /** Higher is better. Lexical hits are 0..1, semantic hits are cosine similarity. */
  score: number;
  kind: "lexical" | "semantic" | "tag" | "note";
  /** Set for kind "note". */
  noteId?: string | null;
  /** Ranges inside `text` to highlight, as [startCharIndex, endCharIndex) pairs (UTF-16 indices). */
  highlights: [number, number][];
}

export interface TagSummary {
  name: string;
  recordingCount: number;
  segmentCount: number;
}

export type AiLanguage = "auto" | "en" | "fa";
export type Theme = "system" | "light" | "dark";
export type WhisperQuant = "q8_0" | "f16";
/** Reasoning effort for the language model; "default" leaves it to the model. */
export type LlmEffort = "default" | "low" | "medium" | "high";

export interface Settings {
  openrouterApiKey: string;
  llmModel: string;
  llmEffort: LlmEffort;
  embeddingModel: string;
  aiLanguage: AiLanguage;
  /** Language the user transcribes in (ISO 639-1, or "auto"); filters and ranks models. */
  transcriptionLanguage: string;
  /** "" = the best installed model for `transcriptionLanguage`. */
  defaultModelId: string;
  useGpu: boolean;
  /** 0 = automatic */
  threads: number;
  copyIntoLibrary: boolean;
  theme: Theme;
  whisperQuant: WhisperQuant;
  /** Keep the original safetensors after converting Whisper models. */
  keepSourceWeights: boolean;
  /** Write spoken Persian numbers as digits. */
  persianDigits: boolean;
  /** Use Whisper DTW for precise word timings (slower). */
  preciseWordTimings: boolean;
  /** Automatically run AI analysis after a transcription finishes (needs API key). */
  autoAnalyze: boolean;
  /** Put the action items of each analysis on the task list without asking. */
  autoAddTasks: boolean;
  /** Detect speakers after each transcription (when a speaker model is installed). */
  detectSpeakers: boolean;
  speakerModelId: string;
  /** Anonymous usage statistics (PostHog): counts, models, formats, durations. Never content. */
  analyticsEnabled: boolean;
  /** Crash and error reports (Sentry). Turning it on takes effect after a restart. */
  crashReportsEnabled: boolean;
  /** Download and install updates in the background. */
  autoUpdate: boolean;
  /** "" follows the channel the installed build came from. */
  updateChannel: UpdateChannel | "";
  /** ffmpeg used to find slides in videos; "" = look for it automatically. */
  ffmpegPath: string;
  mcp: McpSettings;
  /** Where chat-model AI features run: OpenRouter, or a coding agent on this computer. */
  aiProvider: AiProvider;
  agent: AgentSettings;
}

export type AiProvider = "openrouter" | "agent";
export type AgentPreset = "" | "claude" | "codex" | "gemini" | "antigravity" | "custom";

/** The local coding agent used when `aiProvider` is "agent". */
export interface AgentSettings {
  preset: AgentPreset;
  /** Program to run (custom only). */
  command: string;
  /** Its arguments (custom only). */
  args: string[];
  /** Extra environment variables for the agent, any preset. */
  env: [string, string][];
  /** Run the preset's npm adapter with npx when it isn't installed. */
  allowNpx: boolean;
  /** "" = the agent's default model. */
  model: string;
}

/** One agent preset and what is installed of it (`detect_agents`). */
export interface PresetStatus {
  id: Exclude<AgentPreset, "" | "custom">;
  name: string;
  /** Where the program was found; null when not installed. */
  found: string | null;
  /** Not installed, but it can run with npx. */
  npxAvailable: boolean;
  installHint: string;
  loginHint: string;
}

export interface AgentModel {
  id: string;
  name: string;
}

export interface AgentAuthMethod {
  id: string;
  name: string;
  description: string | null;
  /** Signed in by running the agent in a terminal; otherwise `authenticateAgent` does it. */
  terminal: boolean;
}

/** What the agent said about itself. */
export interface AgentInfo {
  name: string;
  version: string;
  image: boolean;
  audio: boolean;
  systemPrompt: "none" | "append" | "override";
  /** Empty when the agent offers no model choice. */
  models: AgentModel[];
  currentModel: string | null;
  authMethods: AgentAuthMethod[];
  contextSize: number | null;
}

/** Result of testing an agent in Settings (`probe_agent`). */
export interface AgentProbe {
  ok: boolean;
  info: AgentInfo | null;
  errorKind: "missing" | "auth" | "crashed" | "timeout" | "other" | null;
  message: string | null;
  hint: string | null;
  replyMs: number | null;
}

/** The MCP server agents on this computer connect to. */
export interface McpSettings {
  /** Listen on 127.0.0.1 and let the stdio entry serve requests. */
  enabled: boolean;
  port: number;
  /** Bearer token for HTTP; "" until MCP is first enabled (the backend fills it). */
  token: string;
  /** Expose tools that change the library. */
  allowWrite: boolean;
  /** Expose tools that run the app's AI features. */
  allowAi: boolean;
}

export type McpState = "off" | "listening" | "portInUse" | "error";

/** Returned by `mcp_status` and sent on `mcp://status`. */
export interface McpStatus {
  state: McpState;
  message: string | null;
  /** "http://127.0.0.1:47821/mcp" while listening. */
  url: string | null;
  /** The executable stdio clients start (with `--mcp`). */
  exePath: string;
  /** Requests in the last 60 seconds. */
  recentRequests: number;
}

export type UpdateChannel = "stable" | "nightly";

export interface UpdateStatus {
  /** False for builds that don't update themselves (local and pull-request builds). */
  supported: boolean;
  channel: UpdateChannel | null;
  /** Newest build in use (the UI can be newer than the executable). */
  build: number | null;
  nativeBuild: number | null;
  state: "idle" | "checking" | "downloading" | "ready" | "upToDate" | "manual" | "offline" | "error";
  available: {
    build: number;
    version: string;
    notesUrl: string;
    downloadBytes: number;
    /** Applying restarts the app (new executable) instead of reloading the window. */
    restart: boolean;
  } | null;
  doneBytes: number;
  totalBytes: number;
  /** state "manual": where to download the installer. */
  manualUrl: string | null;
  error: string | null;
  /** Unix milliseconds */
  lastChecked: number | null;
  /** Builds that failed to start and were rolled back (never offered again). */
  rolledBack: number[];
}

export interface GpuDevice {
  name: string;
  description: string;
  memoryBytes: number | null;
}

export interface SystemInfo {
  os: string; // "windows" | "linux" | "macos"
  arch: string;
  appVersion: string;
  cpuCores: number;
  totalMemoryBytes: number;
  /** Compiled GPU backend for Whisper. */
  gpuBackend: "vulkan" | "metal" | "none";
  /** False when e.g. the Vulkan loader is missing on this machine. */
  gpuAvailable: boolean;
  gpuDevices: GpuDevice[];
  dataDir: string;
  engines: { whisper: boolean; onnx: boolean };
}

export interface LlmModelInfo {
  id: string;
  name: string;
  contextLength: number | null;
  /** USD per 1M tokens */
  promptPrice: number | null;
  completionPrice: number | null;
  /** "text", "image", "audio", "file"… */
  inputModalities: string[];
  /** Unix seconds when OpenRouter added the model. */
  created: number | null;
  /** Takes a reasoning effort. */
  reasoning?: boolean;
}

export type AnalysisPart = "summary" | "chapters" | "tags";

/** Event `llm://stream` — streamed tokens and agent progress for chat answers and docs. */
export interface LlmStreamEvent {
  requestId: string;
  delta: string | null;
  done: boolean;
  error: string | null;
  /** What the request is doing before the answer streams ("Transcribing the voice message…",
   *  "Reading the transcript…"). */
  status?: string | null;
  /** Discard the text streamed so far: it was the model's preface to tool calls. */
  reset?: boolean;
}


// ------------------------------------------------------------------ slides

/** Part of the video frame, as fractions of its width and height. */
export interface Crop {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** One time a slide was on screen (seconds). */
export interface SlideAppearance {
  start: number;
  end: number;
}

/** A distinct slide: one image, shown one or more times. */
export interface Slide {
  id: string;
  recordingId: string;
  /** Order of first appearance (0-based). */
  idx: number;
  imagePath: string;
  width: number;
  height: number;
  hash: string;
  /** "imported": came with the recording (BigBlueButton's own slide list). */
  origin: "detected" | "manual" | "imported";
  hidden: boolean;
  appearances: SlideAppearance[];
  createdAt: string;
}

export interface SlideScan {
  recordingId: string;
  crop: Crop | null;
  source: "video" | "connect-screenshare" | "bbb-deskshare";
  frames: number;
  createdAt: string;
}

export interface SlidesInfo {
  scan: SlideScan | null;
  slides: Slide[];
  running: boolean;
  /** The video file was moved or deleted. */
  sourceMissing: boolean;
}

export interface SlideProgress {
  recordingId: string;
  stage: "running" | "done" | "error" | "cancelled";
  fraction: number;
  message: string | null;
  slideCount: number | null;
}

export interface FfmpegInfo {
  path: string;
  version: string;
}

export interface SlideToolStatus {
  ffmpeg: FfmpegInfo | null;
  customPath: string;
}

export interface PreviewFrame {
  path: string;
  width: number;
  height: number;
  duration: number | null;
}

export type SlideExportFormat = "pdf" | "images" | "md";
export type SlideExportLayout = "unique" | "timeline";

export interface SlideExportOptions {
  format: SlideExportFormat;
  layout: SlideExportLayout;
  /** Markdown: what was said while each slide was up. */
  includeTranscript: boolean;
}
export type ExportFormat = "txt" | "md" | "docx" | "pdf" | "srt" | "vtt" | "csv" | "json";

/** What goes into an export. Formats ignore options that don't apply to them. */
export interface ExportOptions {
  timestamps: boolean;
  /** Speaker names, once speakers were detected. */
  speakers: boolean;
  /** AI summary, key points, action items and chapter headings. */
  analysis: boolean;
  notes: boolean;
  /** Slides found in the video, each before what was said while it was shown (Markdown, Word, PDF). */
  slides: boolean;
}

/** Word and PDF exports are built from this; the export dialog previews it. */
export interface ExportDoc {
  title: string;
  meta: string;
  /** Most of the transcript reads right to left. */
  rtl: boolean;
  blocks: ExportBlock[];
}

export interface ExportRun {
  text: string;
  style: "plain" | "muted" | "bold";
}

export type ExportBlock =
  | { kind: "heading"; level: number; text: string }
  | { kind: "speaker"; name: string }
  | { kind: "para"; runs: ExportRun[] }
  | { kind: "item"; runs: ExportRun[]; task: boolean }
  /** `image` is the JPEG on disk; `number` is 1-based. */
  | { kind: "slide"; number: number; image: string; width: number; height: number; caption: string };

/** The first `shown` of `total` segments of an export. */
export type ExportPreview = { shown: number; total: number } & (
  | { kind: "text"; text: string }
  | { kind: "document"; doc: ExportDoc }
);

// ---- Moodle connector (wwta-core/src/moodle.rs, src-tauri/src/moodle.rs)

/** How a Moodle site signs users in to apps (`typeoflogin`): in the app, or single sign-on
 *  in a browser. Only "app" is supported. */
export type MoodleLoginKind = "app" | "browser" | "embedded" | "unknown";

/** A site's public config, read before signing in. */
export interface MoodleSiteCheck {
  /** The site's root address, as the site reports it. */
  url: string;
  siteName: string;
  mobileService: boolean;
  login: MoodleLoginKind;
  maintenance: boolean;
  https: boolean;
  /** From a pasted course address (`/course/view.php?id=263`). */
  courseId: number | null;
  loginViaEmail: boolean;
  identityProviders: string[];
  /** Why the app can't sign in; null means go ahead. */
  problem: string | null;
  /** Worth knowing, doesn't stop sign-in (no https). */
  warning: string | null;
}

/** A connected site. Tokens stay in the backend. */
export interface MoodleSite {
  id: string;
  url: string;
  siteName: string;
  username: string;
  fullName: string;
  release: string;
  addedAt: string;
  /** The site stopped accepting the sign-in. */
  needsSignIn: boolean;
  /** The app can open the site's web pages (BigBlueButton and Adobe Connect need this). */
  webSessions: boolean;
}

export interface MoodleCourse {
  id: number;
  name: string;
  shortName: string;
  /** Unix seconds. */
  startDate: number | null;
  endDate: number | null;
  lastAccess: number | null;
  hidden: boolean;
}

export type MoodleItemKind = "file" | "mediaLink" | "youTube" | "aparat" | "bigBlueButton" | "adobeConnect";

/** One recording found in a course. */
export interface MoodleItem {
  /** Stable within the site; the library remembers it on the imported recording. */
  id: string;
  cmid: number;
  /** The activity's name. */
  activity: string;
  /** Title the recording gets in the library. */
  title: string;
  kind: MoodleItemKind;
  /** The activity's page on the site. */
  webUrl: string | null;
  mimeType: string | null;
  size: number | null;
  /** Unix seconds: when the file was added, or when the class was recorded. */
  date: number | null;
  durationSec: number | null;
  importable: boolean;
  /** Why it can't be imported, or something to know about it. */
  note: string | null;
  /** Already in the library as this recording. */
  recordingId: string | null;
}

export interface MoodleSection {
  id: number;
  number: number;
  name: string;
  items: MoodleItem[];
}

export interface MoodleCourseRecordings {
  courseId: number;
  sections: MoodleSection[];
  /** Problems that hid some recordings. */
  notices: string[];
}

export interface MoodleImportResult {
  itemId: string;
  recording: Recording | null;
  error: string | null;
}
