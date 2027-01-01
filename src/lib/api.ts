// Typed wrappers around the Tauri commands exposed by src-tauri/src/commands.rs.
// When the UI runs outside Tauri (plain `pnpm dev` in a browser), calls are
// routed to an in-memory mock so the interface can be developed without the backend.

import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AgentProbe,
  AgentSettings,
  PresetStatus,
  AnalysisPart,
  AskResult,
  AttachmentUpload,
  ChatAttachment,
  ChatMessage,
  ChatThread,
  Doc,
  ExportFormat,
  ExportOptions,
  ExportPreview,
  FixProgress,
  FixSummary,
  HardwareReport,
  LlmModelInfo,
  LlmStreamEvent,
  McpStatus,
  ModelInfo,
  MoodleCourse,
  MoodleCourseRecordings,
  MoodleImportResult,
  MoodleSite,
  MoodleSiteCheck,
  ModelProgress,
  ModelReplaced,
  Recording,
  RecordingDetail,
  SearchHit,
  Segment,
  Settings,
  SpeakerProfile,
  SpeakerProgress,
  SpeakerScope,
  SpeakerUpdate,
  SystemInfo,
  TagSummary,
  TranscriptionProgress,
  UpdateStatus,
  Waveform,
  Analysis,
  Note,
  NoteColor,
  NoteWithRecording,
  Crop,
  PreviewFrame,
  Slide,
  SlideExportOptions,
  SlideProgress,
  SlideToolStatus,
  SlidesInfo,
  Task,
  TaskFields,
} from "./types";

export const isTauri = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

type Handler = (args: Record<string, unknown>) => unknown | Promise<unknown>;
let mockHandlers: Record<string, Handler> | null = null;
let mockEmitter: ((event: string, cb: (payload: unknown) => void) => () => void) | null = null;

async function loadMock() {
  if (!mockHandlers) {
    const m = await import("./mock");
    mockHandlers = m.handlers;
    mockEmitter = m.subscribe;
  }
}

async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  if (isTauri()) return tauriInvoke<T>(cmd, args);
  await loadMock();
  const h = mockHandlers![cmd];
  if (!h) throw new Error(`mock: no handler for ${cmd}`);
  return (await h(args)) as T;
}

export async function listen<T>(event: string, cb: (payload: T) => void): Promise<UnlistenFn> {
  if (isTauri()) return tauriListen<T>(event, (e) => cb(e.payload));
  await loadMock();
  return mockEmitter!(event, cb as (p: unknown) => void);
}

export const EVENTS = {
  modelProgress: "model://progress",
  /** Payload: ModelReplaced */
  modelReplaced: "model://replaced",
  transcriptionProgress: "transcription://progress",
  llmStream: "llm://stream",
  transcriptFix: "transcript://fix-progress",
  speakerProgress: "speakers://progress",
  /** Payload: Recording — emitted whenever a recording row changes. */
  recordingUpdated: "library://recording-updated",
  /** Payload: string (recording id) */
  recordingDeleted: "library://recording-deleted",
  /** Payload: UpdateStatus */
  updateStatus: "update://status",
  /** Payload: SlideProgress */
  slidesProgress: "slides://progress",
  /** No payload: tasks were added outside a task call (after an automatic analysis). */
  tasksChanged: "tasks://changed",
  /** Payload: McpStatus */
  mcpStatus: "mcp://status",
  /** Payload: string (recording id) — a connected agent changed its notes, transcript,
   *  speakers or docs. */
  recordingChanged: "library://recording-changed",
} as const;

export const onModelProgress = (cb: (p: ModelProgress) => void) => listen(EVENTS.modelProgress, cb);
export const onModelReplaced = (cb: (r: ModelReplaced) => void) => listen(EVENTS.modelReplaced, cb);
export const onTranscriptionProgress = (cb: (p: TranscriptionProgress) => void) =>
  listen(EVENTS.transcriptionProgress, cb);
export const onLlmStream = (cb: (p: LlmStreamEvent) => void) => listen(EVENTS.llmStream, cb);
export const onFixProgress = (cb: (p: FixProgress) => void) => listen(EVENTS.transcriptFix, cb);
export const onSpeakerProgress = (cb: (p: SpeakerProgress) => void) => listen(EVENTS.speakerProgress, cb);
export const onRecordingUpdated = (cb: (r: Recording) => void) => listen(EVENTS.recordingUpdated, cb);
export const onRecordingDeleted = (cb: (id: string) => void) => listen(EVENTS.recordingDeleted, cb);
export const onSlidesProgress = (cb: (p: SlideProgress) => void) => listen(EVENTS.slidesProgress, cb);
export const onUpdateStatus = (cb: (s: UpdateStatus) => void) => listen(EVENTS.updateStatus, cb);
export const onTasksChanged = (cb: () => void) => listen(EVENTS.tasksChanged, cb);
export const onMcpStatus = (cb: (s: McpStatus) => void) => listen(EVENTS.mcpStatus, cb);
export const onRecordingChanged = (cb: (id: string) => void) => listen(EVENTS.recordingChanged, cb);

/** Options for `api.importUrl`. */
export interface ImportUrlOptions {
  title?: string;
  cookie?: string;
  mediaExt?: string;
}

export const api = {
  // ---- system & settings
  getSystemInfo: () => invoke<SystemInfo>("get_system_info"),
  getSettings: () => invoke<Settings>("get_settings"),
  /** Record an allow-listed UI event for anonymous usage statistics (no-op when disabled). */
  trackUi: (event: "onboarding completed" | "onboarding skipped" | "doc template used" | "search opened", props?: Record<string, string | number | boolean>) =>
    invoke<void>("track_ui", { event, props: props ?? null }).catch(() => undefined),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),

  // ---- local agents (AI provider "agent")
  /** The agent presets and what is installed of each. */
  detectAgents: () => invoke<PresetStatus[]>("detect_agents"),
  /** Start `agent`, handshake and send one tiny prompt (Settings → Test). */
  probeAgent: (agent: AgentSettings) => invoke<AgentProbe>("probe_agent", { agent }),
  /** Sign in to the configured agent with one of its own methods. */
  authenticateAgent: (methodId: string) => invoke<void>("authenticate_agent", { methodId }),

  // ---- updates
  getUpdateStatus: () => invoke<UpdateStatus>("get_update_status"),
  /** Check the channel and download whatever the newest build needs. */
  checkForUpdates: () => invoke<UpdateStatus>("check_for_updates"),
  /** Install the downloaded update: restarts the app, or resolves true when the window
   *  should reload (UI-only update). */
  applyUpdate: () => invoke<boolean>("apply_update"),
  /** The UI rendered, so a freshly installed update works (otherwise it is rolled back). */
  markUpdateHealthy: () => invoke<void>("mark_update_healthy").catch(() => undefined),

  // ---- speech models
  listModels: () => invoke<ModelInfo[]>("list_models"),
  /** Hardware summary and per-model speed estimates (runs a short CPU benchmark once). */
  getHardwareReport: () => invoke<HardwareReport>("get_hardware_report"),
  /** Share the hardware profile with usage statistics (no-op when they're off; once per version). */
  sendHardwareProfile: () => invoke<void>("send_hardware_profile"),
  /** Starts a background install (download + conversion). Progress via `model://progress`. */
  installModel: (modelId: string) => invoke<void>("install_model", { modelId }),
  cancelModelInstall: (modelId: string) => invoke<void>("cancel_model_install", { modelId }),
  /** Install from files the user downloaded by hand. `paths` are absolute file paths.
   *  Runs conversion when needed; progress via `model://progress`. */
  importModelFiles: (modelId: string, paths: string[]) =>
    invoke<void>("import_model_files", { modelId, paths }),
  deleteModel: (modelId: string) => invoke<void>("delete_model", { modelId }),

  // ---- library
  listRecordings: () => invoke<Recording[]>("list_recordings"),
  getRecording: (id: string) => invoke<RecordingDetail>("get_recording", { id }),
  /** Import audio/video files. Returns the new recordings. */
  importFiles: (paths: string[]) => invoke<Recording[]>("import_files", { paths }),
  /** Import a recording from a link (a media file or an Adobe Connect recording). It downloads
   *  in the background (progress via `transcription://progress`, stage "decoding"). `cookie` is
   *  a Cookie header for sites the user signed in to; `mediaExt` forces a direct media download
   *  for links that hide the file type. */
  importUrl: (url: string, options?: ImportUrlOptions) =>
    invoke<Recording>("import_url", { url, options: options ?? null }),
  /** Open the sign-in window (or bring it to the front): a browser for sites that need a
   *  login, which lists the recordings on a page and imports them with its cookies. */
  openBrowser: () => invoke<void>("browser_open"),

  // ---- Moodle
  /** Read a Moodle site's public config (no sign-in): is the app service on, how it signs in. */
  moodleCheckSite: (address: string) => invoke<MoodleSiteCheck>("moodle_check_site", { address }),
  /** Sign in and remember the site (the token, never the password). Signing in again to the
   *  same site and user replaces its token. */
  moodleAddSite: (address: string, username: string, password: string) =>
    invoke<MoodleSite>("moodle_add_site", { address, username, password }),
  moodleListSites: () => invoke<MoodleSite[]>("moodle_list_sites"),
  /** Forget a site and its token; recordings imported from it stay. */
  moodleRemoveSite: (siteId: string) => invoke<void>("moodle_remove_site", { siteId }),
  /** Enrolled courses, most recently opened first. */
  moodleListCourses: (siteId: string) => invoke<MoodleCourse[]>("moodle_list_courses", { siteId }),
  /** A course's recordings by section, with what's already in the library marked. */
  moodleListRecordings: (siteId: string, courseId: number) =>
    invoke<MoodleCourseRecordings>("moodle_list_recordings", { siteId, courseId }),
  /** Import items of the course last listed. Each downloads in the background like a link
   *  import; results come back per item, in order. */
  moodleImport: (siteId: string, courseId: number, itemIds: string[]) =>
    invoke<MoodleImportResult[]>("moodle_import", { siteId, courseId, itemIds }),

  /** For recordings in status "needsDecode": the UI decoded the file with Web Audio
   *  and sends mono float32 PCM. Body is sent as raw bytes for speed. */
  submitDecodedAudio: (id: string, samples: Float32Array, sampleRate: number) =>
    isTauri()
      ? tauriInvoke<Recording>("submit_decoded_audio", new Uint8Array(samples.buffer), {
          headers: { "x-recording-id": id, "x-sample-rate": String(sampleRate) },
        })
      : invoke<Recording>("submit_decoded_audio", { id, sampleRate, length: samples.length }),
  renameRecording: (id: string, title: string) => invoke<Recording>("rename_recording", { id, title }),
  deleteRecording: (id: string) => invoke<void>("delete_recording", { id }),
  /** Queue a transcription. `modelId` null = settings.defaultModelId. */
  transcribe: (id: string, modelId: string | null) => invoke<void>("transcribe", { id, modelId }),
  cancelTranscription: (id: string) => invoke<void>("cancel_transcription", { id }),
  updateSegmentText: (id: string, segmentId: number, text: string) =>
    invoke<Segment>("update_segment_text", { id, segmentId, text }),
  getWaveform: (id: string) => invoke<Waveform>("get_waveform", { id }),
  /** Linux: a loopback URL the player streams a file from (WebKitGTK can't play asset:// URLs). */
  mediaUrl: (path: string) => invoke<string>("media_url", { path }),
  /** Writes a 16-bit WAV copy for webviews that cannot play the original format. */
  preparePlaybackWav: (id: string) => invoke<string>("prepare_playback_wav", { id }),
  exportTranscript: (id: string, format: ExportFormat, path: string, options: ExportOptions) =>
    invoke<void>("export_transcript", { id, format, path, options }),
  /** What an export would contain, cut to its first `limit` segments. */
  /** A character the PDF font can't show, when a PDF with these options would be mostly
   *  unreadable (the PDF export refuses then); null when PDF works. */
  pdfUnsupported: (id: string, options: ExportOptions) => invoke<string | null>("pdf_unsupported", { id, options }),
  previewExport: (id: string, format: ExportFormat, options: ExportOptions, limit: number) =>
    invoke<ExportPreview>("preview_export", { id, format, options, limit }),

  // ---- speakers
  /** Queue speaker detection of a transcribed recording (no re-transcription). Progress on
   *  `speakers://progress`; the transcript reloads when it's done. */
  detectSpeakers: (id: string) => invoke<void>("detect_speakers", { id }),
  cancelSpeakers: (id: string) => invoke<void>("cancel_speakers", { id }),
  /** Re-cluster the stored voice embeddings (instant). `count` null = automatic. */
  setSpeakerCount: (id: string, count: number | null) => invoke<SpeakerUpdate>("set_speaker_count", { id, count }),
  mergeSpeakers: (id: string, from: number, into: number) => invoke<SpeakerUpdate>("merge_speakers", { id, from, into }),
  splitSpeaker: (id: string, speaker: number) => invoke<SpeakerUpdate>("split_speaker", { id, speaker }),
  /** Give a sentence to another speaker by hand (`speaker` null = a new speaker). */
  setSegmentSpeaker: (id: string, segmentId: number, speaker: number | null) =>
    invoke<SpeakerUpdate>("set_segment_speaker", { id, segmentId, speaker }),
  /** Name a speaker ("" = unnamed). With `remember`, the voice is saved under the name and
   *  speakers with that voice in other recordings get named too. */
  renameSpeaker: (id: string, speaker: number, name: string, remember: boolean) =>
    invoke<SpeakerUpdate>("rename_speaker", { id, speaker, name, remember }),
  /** Name the unnamed speakers from what is said in the recording (AI). */
  nameSpeakers: (id: string) => invoke<SpeakerUpdate>("name_speakers", { id }),
  clearSpeakers: (id: string) => invoke<SpeakerUpdate>("clear_speakers", { id }),
  listSpeakerProfiles: () => invoke<SpeakerProfile[]>("list_speaker_profiles"),
  renameSpeakerProfile: (profileId: string, name: string) => invoke<void>("rename_speaker_profile", { profileId, name }),
  deleteSpeakerProfile: (profileId: string) => invoke<void>("delete_speaker_profile", { profileId }),

  // ---- notes
  addNote: (recordingId: string, start: number, end: number, body: string, color: NoteColor | null) =>
    invoke<Note>("add_note", { recordingId, start, end, body, color }),
  /** Saves all editable fields of the note. */
  updateNote: (note: Pick<Note, "id" | "start" | "end" | "body" | "color">) =>
    invoke<Note>("update_note", { id: note.id, start: note.start, end: note.end, body: note.body, color: note.color }),
  deleteNote: (id: string) => invoke<void>("delete_note", { id }),
  /** Every note in the library, newest recording first, then by time. */
  listAllNotes: () => invoke<NoteWithRecording[]>("list_all_notes"),

  // ---- tasks
  /** Every task: open ones first, then by deadline, priority and age. */
  listTasks: () => invoke<Task[]>("list_tasks"),
  /** Put a recording's action items on the task list (`texts` null = all of them). Items
   *  already there are skipped; resolves with the tasks added. */
  addActionItems: (recordingId: string, texts: string[] | null) =>
    invoke<Task[]>("add_action_items", { recordingId, texts }),
  createTask: (fields: TaskFields, recordingId: string | null = null, start: number | null = null) =>
    invoke<Task>("create_task", { fields, recordingId, start }),
  updateTask: (id: string, fields: TaskFields) => invoke<Task>("update_task", { id, fields }),
  setTaskDone: (id: string, done: boolean) => invoke<Task>("set_task_done", { id, done }),
  deleteTask: (id: string) => invoke<void>("delete_task", { id }),
  /** Undo a delete: the same task back, with its id, spoken deadline and source. */
  restoreTask: (task: Task) => invoke<Task>("restore_task", { task }),

  // ---- search
  /** Lexical search (always available) merged with semantic search when embeddings exist.
   *  `recordingId` null = whole library. */
  search: (query: string, recordingId: string | null, limit = 50) =>
    invoke<SearchHit[]>("search", { query, recordingId, limit }),
  /** Segments similar to the given one, across the library (needs embeddings; falls back to lexical similarity). */
  relatedSegments: (id: string, segmentId: number, limit = 10) =>
    invoke<SearchHit[]>("related_segments", { id, segmentId, limit }),
  listTags: () => invoke<TagSummary[]>("list_tags"),
  segmentsForTag: (tag: string) => invoke<SearchHit[]>("segments_for_tag", { tag }),

  // ---- AI (OpenRouter)
  listLlmModels: () => invoke<LlmModelInfo[]>("list_llm_models"),
  /** Validates the key by calling OpenRouter. Returns credit info text. */
  testApiKey: (apiKey: string) => invoke<string>("test_api_key", { apiKey }),
  analyze: (id: string, parts: AnalysisPart[] = ["summary", "chapters", "tags"]) =>
    invoke<Analysis>("analyze", { id, parts }),
  /** Correct recognition errors with the AI model, keeping the recognized text in
   *  `originalText`. Each finished batch arrives on `transcript://fix-progress`. */
  fixTranscript: (id: string) => invoke<FixSummary>("fix_transcript", { id }),
  /** Stop a running fix; corrections already saved are kept. */
  cancelFixTranscript: (id: string) => invoke<void>("cancel_llm", { requestId: `fix:${id}` }),
  /** Put back the recognized text of AI-fixed sentences (`segmentIds` null = all).
   *  Returns the sentences that changed. */
  revertTranscriptFixes: (id: string, segmentIds: number[] | null) =>
    invoke<Segment[]>("revert_transcript_fixes", { id, segmentIds }),
  /** Build the embedding index for semantic search. */
  indexEmbeddings: (id: string) => invoke<void>("index_embeddings", { id }),
  /** Ask a question in a thread (`threadId` null starts a new one). Streams tokens and status
   *  on `llm://stream` with the given requestId; resolves with the thread and both stored
   *  messages. `recordingId` null = ask the whole library. `speakerScope` limits what the
   *  model can read to some speakers (enforced by its tools). */
  ask: (
    recordingId: string | null,
    threadId: string | null,
    question: string,
    attachmentIds: string[],
    requestId: string,
    speakerScope: SpeakerScope | null = null,
  ) => invoke<AskResult>("ask", { recordingId, threadId, question, attachmentIds, requestId, speakerScope }),
  /** Conversations of a recording (or the library when null), most recent first. */
  listChatThreads: (recordingId: string | null) => invoke<ChatThread[]>("list_chat_threads", { recordingId }),
  listChatMessages: (threadId: string) => invoke<ChatMessage[]>("list_chat_messages", { threadId }),
  renameChatThread: (threadId: string, title: string) => invoke<ChatThread>("rename_chat_thread", { threadId, title }),
  deleteChatThread: (threadId: string) => invoke<void>("delete_chat_thread", { threadId }),
  /** Attach an image or audio file from disk to the message being written. */
  addChatAttachmentFile: (path: string) => invoke<AttachmentUpload>("add_chat_attachment_file", { path }),
  /** Attach image bytes (PNG, JPEG, WebP or GIF). */
  addChatImage: (bytes: Uint8Array, name: string) =>
    isTauri()
      ? tauriInvoke<ChatAttachment>("add_chat_attachment", bytes, {
          headers: { "x-kind": "image", "x-name": encodeURIComponent(name) },
        })
      : invoke<ChatAttachment>("add_chat_attachment", { kind: "image", name, bytes }),
  /** Attach a voice clip as mono float32 samples. */
  addChatAudio: (samples: Float32Array, sampleRate: number, name: string) =>
    isTauri()
      ? tauriInvoke<ChatAttachment>("add_chat_attachment", new Uint8Array(samples.buffer, samples.byteOffset, samples.byteLength), {
          headers: { "x-kind": "audio", "x-name": encodeURIComponent(name), "x-sample-rate": String(sampleRate) },
        })
      : invoke<ChatAttachment>("add_chat_attachment", { kind: "audio", name, samples, sampleRate }),
  /** Drop an attachment that wasn't sent. */
  discardChatAttachment: (id: string) => invoke<void>("discard_chat_attachment", { id }),
  /** Generate an interactive HTML doc. Streams on `llm://stream`. `skill` names the design
   *  guide of a template (e.g. "quiz") so the model gets it up front. `speakers` limits it to
   *  what those speakers said (empty = everyone). */
  generateDoc: (id: string, prompt: string, skill: string | null, requestId: string, speakers: number[] = []) =>
    invoke<Doc>("generate_doc", { id, prompt, skill, requestId, speakers }),
  /** Revise an existing doc with an instruction. */
  reviseDoc: (docId: string, instruction: string, requestId: string) =>
    invoke<Doc>("revise_doc", { docId, instruction, requestId }),
  deleteDoc: (docId: string) => invoke<void>("delete_doc", { docId }),
  cancelLlm: (requestId: string) => invoke<void>("cancel_llm", { requestId }),

  // slides
  slidesToolStatus: () => invoke<SlideToolStatus>("slides_tool_status"),
  setFfmpegPath: (path: string | null) => invoke<SlideToolStatus>("set_ffmpeg_path", { path }),
  getSlides: (id: string) => invoke<SlidesInfo>("get_slides", { id }),
  slidePreviewFrame: (id: string, time: number) => invoke<PreviewFrame>("slide_preview_frame", { id, time }),
  scanSlides: (id: string, crop: Crop | null) => invoke<void>("scan_slides", { id, crop }),
  cancelSlideScan: (id: string) => invoke<void>("cancel_slide_scan", { id }),
  addSlideAt: (id: string, time: number) => invoke<Slide>("add_slide_at", { id, time }),
  setSlideHidden: (slideId: string, hidden: boolean) => invoke<Slide>("set_slide_hidden", { slideId, hidden }),
  deleteSlide: (slideId: string) => invoke<void>("delete_slide", { slideId }),
  exportSlides: (id: string, slideIds: string[], options: SlideExportOptions, path: string) =>
    invoke<void>("export_slides", { id, slideIds, options, path }),
  relinkSource: (id: string, path: string) => invoke<Recording>("relink_source", { id, path }),

  // MCP server (enabling is a save_settings with mcp.enabled)
  mcpStatus: () => invoke<McpStatus>("mcp_status"),
  /** New access token; clients configured with the old one stop connecting. */
  mcpRegenerateToken: () => invoke<Settings>("mcp_regenerate_token"),
};

export type Api = typeof api;
