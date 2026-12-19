/** What kind of recording a pasted link points at, guessed from the address alone, so the
 *  import dialog can say what it will do. The engine decides for real (`remote::classify`). */
export type LinkKind = "media" | "bbb" | "moodle-bbb" | "connect";

/** File types the app reads from a direct link (`wwta_core::remote::MEDIA_EXTS`). */
const MEDIA_EXTS = new Set([
  "mp3", "m4a", "aac", "wav", "flac", "ogg", "oga", "opus", "webm", "mp4", "m4v", "mkv", "mov",
  "flv", "f4a", "wma", "wmv", "avi", "3gp",
]);

/** A BigBlueButton record id: `<40 hex>-<13 digit ms timestamp>`. */
const RECORD_ID = /(?:^|[^0-9a-z])[0-9a-f]{40}-\d{13}(?!\d)/i;

export function linkKind(input: string): LinkKind | null {
  let u: URL;
  try {
    u = new URL(input.trim());
  } catch {
    return null;
  }
  if (u.protocol !== "http:" && u.protocol !== "https:") return null;
  if (u.pathname.endsWith("/mod/bigbluebuttonbn/bbb_view.php")) return "moodle-bbb";
  if (RECORD_ID.test(u.pathname) || (u.pathname.includes("playback") && RECORD_ID.test(u.search))) return "bbb";
  const last = u.pathname.split("/").filter(Boolean).pop() ?? "";
  const ext = last.includes(".") ? last.split(".").pop()!.toLowerCase() : "";
  if (MEDIA_EXTS.has(ext)) return "media";
  return "connect";
}
