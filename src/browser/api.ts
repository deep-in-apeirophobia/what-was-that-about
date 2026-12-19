// Commands and state of the sign-in window's toolbar (browser.html). The commands are in
// src-tauri/src/browser.rs and answer only this page. This page only runs inside Tauri.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Recording, Settings } from "../lib/types";

export type FoundKind = "media" | "bbb" | "connect" | "stream" | "player";

export type ImportState =
  | { state: "starting" }
  | { state: "started"; recordingId: string }
  | { state: "failed"; message: string };

export interface FoundItem {
  key: string;
  url: string;
  kind: FoundKind;
  name: string;
  host: string;
  ext: string | null;
  importable: boolean;
  import: ImportState | null;
}

export interface BrowserState {
  /** The page's address; empty on the start page. */
  url: string;
  title: string;
  loading: boolean;
  items: FoundItem[];
}

export const browserApi = {
  state: () => invoke<BrowserState>("browser_state"),
  navigate: (address: string) => invoke<void>("browser_navigate", { address }),
  go: (action: "back" | "forward" | "reload") => invoke<void>("browser_go", { action }),
  setBar: (height: number) => invoke<void>("browser_set_bar", { height }),
  clear: () => invoke<void>("browser_clear"),
  importItem: (key: string) => invoke<Recording>("browser_import", { key }),
  settings: () => invoke<Settings>("get_settings"),
};

export const onBrowserState = (cb: (s: BrowserState) => void): Promise<UnlistenFn> =>
  listen<BrowserState>("browser://state", (e) => cb(e.payload));

const AUDIO_EXTS = new Set(["mp3", "m4a", "aac", "wav", "flac", "ogg", "oga", "opus", "f4a", "wma"]);

/** What the list calls an item. */
export function kindLabel(item: Pick<FoundItem, "kind" | "ext" | "importable">): string {
  switch (item.kind) {
    case "media":
      if (!item.ext) return "Media file";
      return `${AUDIO_EXTS.has(item.ext) ? "Audio" : "Video"} file (${item.ext.toUpperCase()})`;
    case "bbb":
      return item.importable ? "BigBlueButton recording" : "BigBlueButton: not supported in this version";
    case "connect":
      return "Adobe Connect recording";
    case "stream":
      return "Stream: not supported yet";
    case "player":
      return "Player: can't be downloaded";
  }
}
