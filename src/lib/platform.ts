// Thin wrappers over Tauri plugins with browser fallbacks for the mock mode.

import { convertFileSrc } from "@tauri-apps/api/core";
import { api, isTauri } from "./api";
import { IMAGE_EXTENSIONS, VOICE_EXTENSIONS } from "./attachments";
import type { ExportFormat, SlideExportFormat } from "./types";

export const AUDIO_EXTENSIONS = [
  "mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "oga", "webm",
  "mp4", "mkv", "mov", "wma", "amr", "3gp",
  // Adobe Connect source archives and Flash streams
  "zip", "flv", "f4a",
];

export const isMac =
  typeof navigator !== "undefined" && /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent);

/** Label for the platform's primary modifier key. */
export const MOD = isMac ? "⌘" : "Ctrl";

/** URL the webview can load for a file on disk (or a mock blob/data URL). */
export function mediaUrl(path: string | null | undefined): string | null {
  if (!path) return null;
  if (/^(blob:|data:|https?:)/i.test(path)) return path;
  if (!isTauri()) return null;
  return convertFileSrc(path);
}

/** WebKitGTK (Linux) can't load <audio> or <img> from Tauri's asset:// scheme (fetch works):
 *  media streams from the app's loopback server there, images load into blob URLs. */
export const ASSET_NEEDS_BLOB =
  isTauri() && typeof navigator !== "undefined" && /Linux/i.test(navigator.userAgent) && !/Android/i.test(navigator.userAgent);

/** URL an <audio> or <video> element can play for a file on disk. Blob URLs it returns must be
 *  revoked. On Linux it streams from the app's loopback server: reading the file into a blob
 *  kept all of it (a whole video) in the webview's memory while it was open. */
export async function playableUrl(path: string): Promise<string> {
  const url = mediaUrl(path);
  if (!url) throw new Error("No playable file was produced.");
  if (!ASSET_NEEDS_BLOB || url.startsWith("blob:") || url.startsWith("data:")) return url;
  return api.mediaUrl(path);
}

export function newRequestId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") return crypto.randomUUID();
  return `req-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
}

export function fileName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

/** Browser-only file picker for the mock. Must be called synchronously from a click. */
function browserPickFiles(accept: string, multiple: boolean): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = multiple;
    if (accept) input.accept = accept;
    input.style.display = "none";
    const done = (files: File[]) => {
      input.remove();
      resolve(files);
    };
    input.addEventListener("change", () => done(Array.from(input.files ?? [])));
    input.addEventListener("cancel", () => done([]));
    document.body.appendChild(input);
    input.click();
  });
}

function browserPick(accept: string, multiple: boolean, dir: string): Promise<string[]> {
  return browserPickFiles(accept, multiple).then((files) => files.map((f) => `${dir}/${f.name}`));
}

/** Files picked for an Ask message: paths in the app, File objects in the browser mock. */
export interface PickedFiles {
  paths: string[];
  files: File[];
}

/** Open the system picker for images and audio to attach to a question. */
export async function pickChatFiles(): Promise<PickedFiles> {
  if (!isTauri()) {
    const files = await browserPickFiles("image/*,audio/*", true);
    return { paths: [], files };
  }
  const { open } = await import("@tauri-apps/plugin-dialog");
  const res = await open({
    multiple: true,
    title: "Attach images or audio",
    filters: [
      { name: "Images and audio", extensions: [...IMAGE_EXTENSIONS, ...VOICE_EXTENSIONS] },
      { name: "Images", extensions: IMAGE_EXTENSIONS },
      { name: "Audio", extensions: VOICE_EXTENSIONS },
    ],
  });
  return { paths: res ?? [], files: [] };
}

/** Open the system picker for audio/video files. Returns absolute paths ([] on cancel). */
export async function pickAudioFiles(): Promise<string[]> {
  if (!isTauri()) {
    return browserPick(AUDIO_EXTENSIONS.map((e) => `.${e}`).join(","), true, "/home/you/Recordings");
  }
  const { open } = await import("@tauri-apps/plugin-dialog");
  const res = await open({
    multiple: true,
    title: "Import audio or video",
    filters: [{ name: "Audio & video", extensions: AUDIO_EXTENSIONS }],
  });
  return res ?? [];
}

/** Pick model files downloaded by hand. */
export async function pickModelFiles(): Promise<string[]> {
  if (!isTauri()) return browserPick("", true, "/home/you/Downloads");
  const { open } = await import("@tauri-apps/plugin-dialog");
  const res = await open({ multiple: true, title: "Select the downloaded model files" });
  return res ?? [];
}

const FORMAT_NAMES: Record<ExportFormat, string> = {
  txt: "Plain text",
  md: "Markdown",
  docx: "Word document",
  pdf: "PDF",
  srt: "SubRip subtitles",
  vtt: "WebVTT subtitles",
  csv: "CSV spreadsheet",
  json: "JSON",
};

/** Ask where to save an export. Returns null when cancelled. */
export async function pickSavePath(baseName: string, format: ExportFormat): Promise<string | null> {
  const safe = baseName.replace(/[\\/:*?"<>|]+/g, " ").trim() || "transcript";
  const defaultPath = `${safe}.${format}`;
  if (!isTauri()) return `/home/you/Downloads/${defaultPath}`;
  const { save } = await import("@tauri-apps/plugin-dialog");
  return save({
    title: "Export transcript",
    defaultPath,
    filters: [{ name: FORMAT_NAMES[format], extensions: [format] }],
  });
}

const VIDEO_EXTENSIONS = ["mp4", "m4v", "mkv", "mov", "webm", "avi", "wmv", "flv", "f4v", "ts", "mts", "m2ts", "3gp", "zip"];

/** Is this a video file the player can show (not an Adobe Connect archive, whose screen shares
 *  are separate streams)? */
export function isVideoFile(path: string | null | undefined): boolean {
  const ext = path && /\.([a-z0-9]+)$/i.exec(fileName(path))?.[1]?.toLowerCase();
  return !!ext && ext !== "zip" && VIDEO_EXTENSIONS.includes(ext);
}

/** Formats that only ever hold sound. */
const SOUND_ONLY_EXTENSIONS = ["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "oga", "wma", "amr", "f4a", "aif", "aiff", "caf", "mka"];

/** Could this recording have video (and so slides)? Anything but a sound-only file: video
 *  files, and Adobe Connect archives (a ZIP, or an extracted folder, whose name may well have
 *  a dot in it, "Lecture 2026.12.07"), whose screen shares are video. A file that turns out to
 *  have no picture gets a clear message when slides are looked for. */
export function mayHaveVideo(sourcePath: string | null | undefined): boolean {
  if (!sourcePath) return false;
  const name = fileName(sourcePath);
  const dot = name.lastIndexOf(".");
  return dot < 0 || !SOUND_ONLY_EXTENSIONS.includes(name.slice(dot + 1).toLowerCase());
}

const SLIDE_FORMATS: Record<SlideExportFormat, { ext: string; name: string }> = {
  pdf: { ext: "pdf", name: "PDF" },
  images: { ext: "zip", name: "ZIP archive" },
  md: { ext: "zip", name: "ZIP archive" },
};

/** Ask where to save a slide export. Returns null when cancelled. */
export async function pickSlideExportPath(baseName: string, format: SlideExportFormat): Promise<string | null> {
  const safe = baseName.replace(/[\\/:*?"<>|]+/g, " ").trim() || "slides";
  const { ext, name } = SLIDE_FORMATS[format];
  const defaultPath = `${safe} - slides.${ext}`;
  if (!isTauri()) return `/home/you/Downloads/${defaultPath}`;
  const { save } = await import("@tauri-apps/plugin-dialog");
  return save({ title: "Export slides", defaultPath, filters: [{ name, extensions: [ext] }] });
}

/** Pick the ffmpeg program. */
export async function pickFfmpeg(): Promise<string | null> {
  if (!isTauri()) return "/usr/bin/ffmpeg";
  const { open } = await import("@tauri-apps/plugin-dialog");
  const res = await open({ multiple: false, title: "Choose the ffmpeg program" });
  return typeof res === "string" ? res : null;
}

/** Pick the moved original of a recording. */
export async function pickMovedFile(title: string): Promise<string | null> {
  if (!isTauri()) return "/home/you/Videos/moved.mp4";
  const { open } = await import("@tauri-apps/plugin-dialog");
  const res = await open({ multiple: false, title: `Where is “${title}” now?` });
  return typeof res === "string" ? res : null;
}

/** Open a URL in the system browser. */
export async function openExternal(url: string): Promise<void> {
  if (!/^https?:\/\//i.test(url)) throw new Error(`Refusing to open non-web URL: ${url}`);
  if (!isTauri()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}

/** Positions are CSS pixels in the window. `files` is only set in the browser mock. */
export type DropEvent =
  | { type: "enter" | "leave" }
  | { type: "over"; x: number; y: number }
  | { type: "drop"; paths: string[]; files: File[]; x: number; y: number };

/**
 * Listen for files dragged onto the window. In Tauri this uses the webview's native
 * drag & drop (real absolute paths); in the browser mock, HTML5 events with fake paths.
 */
export async function listenFileDrop(cb: (e: DropEvent) => void): Promise<() => void> {
  if (isTauri()) {
    const { getCurrentWebview } = await import("@tauri-apps/api/webview");
    const css = (v: number) => v / (window.devicePixelRatio || 1);
    return getCurrentWebview().onDragDropEvent((event) => {
      const p = event.payload;
      if (p.type === "enter") cb({ type: "enter" });
      else if (p.type === "leave") cb({ type: "leave" });
      else if (p.type === "over") cb({ type: "over", x: css(p.position.x), y: css(p.position.y) });
      else if (p.type === "drop")
        cb({ type: "drop", paths: p.paths, files: [], x: css(p.position.x), y: css(p.position.y) });
    });
  }
  let depth = 0;
  const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes("Files");
  const onEnter = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    if (depth++ === 0) cb({ type: "enter" });
  };
  const onOver = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    cb({ type: "over", x: e.clientX, y: e.clientY });
  };
  const onLeave = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    if (--depth <= 0) {
      depth = 0;
      cb({ type: "leave" });
    }
  };
  const onDrop = (e: DragEvent) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth = 0;
    const files = Array.from(e.dataTransfer?.files ?? []);
    const paths = files.map((f) => `/home/you/Recordings/${f.name}`);
    cb({ type: "drop", paths, files, x: e.clientX, y: e.clientY });
  };
  window.addEventListener("dragenter", onEnter);
  window.addEventListener("dragover", onOver);
  window.addEventListener("dragleave", onLeave);
  window.addEventListener("drop", onDrop);
  return () => {
    window.removeEventListener("dragenter", onEnter);
    window.removeEventListener("dragover", onOver);
    window.removeEventListener("dragleave", onLeave);
    window.removeEventListener("drop", onDrop);
  };
}

/** True when keyboard focus is in a text field (shortcuts like Space must not fire). */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName;
  if (tag === "TEXTAREA" || tag === "SELECT") return true;
  if (tag === "INPUT") {
    const type = (target as HTMLInputElement).type;
    return !["button", "checkbox", "radio", "range", "submit", "reset", "color", "file"].includes(type);
  }
  return false;
}

/** A shortcut as the platform writes it: "⌘K" on macOS, "Ctrl+K" elsewhere. */
export function shortcut(key: string): string {
  return isMac ? `${MOD}${key}` : `${MOD}+${key}`;
}
