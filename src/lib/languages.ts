// Transcription languages: names for the picker, and which languages the installed catalog covers.

import type { ModelInfo } from "./types";

/** Languages the app is built for, shown first in the picker. Keep in sync with `MAIN_LANGUAGES` in models.rs. */
export const MAIN_LANGUAGES = ["en", "zh", "ar", "de", "nl", "ja", "fa"] as const;

const FALLBACK_NAMES: Record<string, [english: string, native: string]> = {
  en: ["English", "English"],
  zh: ["Chinese", "中文"],
  yue: ["Cantonese", "粵語"],
  ar: ["Arabic", "العربية"],
  de: ["German", "Deutsch"],
  nl: ["Dutch", "Nederlands"],
  ja: ["Japanese", "日本語"],
  fa: ["Persian", "فارسی"],
};

function displayName(code: string, locale: string): string | null {
  try {
    const name = new Intl.DisplayNames([locale], { type: "language", fallback: "none" }).of(code);
    return name && name !== code ? name : null;
  } catch {
    return null;
  }
}

/** English name of a language ("German"). */
export function languageName(code: string): string {
  if (code === "auto") return "Detect automatically";
  return FALLBACK_NAMES[code]?.[0] ?? displayName(code, "en") ?? code;
}

/** The language's own name ("Deutsch"). */
export function nativeLanguageName(code: string): string {
  return FALLBACK_NAMES[code]?.[1] ?? displayName(code, code) ?? languageName(code);
}

/** "German · Deutsch", or just "English" when both names are the same. */
export function languageLabel(code: string): string {
  const en = languageName(code);
  const native = nativeLanguageName(code);
  return en === native ? en : `${en} · ${native}`;
}

/** Every language at least one model in the catalog transcribes: main languages first, then the rest by name. */
export function availableLanguages(models: readonly ModelInfo[]): { main: string[]; other: string[] } {
  const all = new Set(models.flatMap((m) => m.languages.map((l) => l.code)));
  const main = MAIN_LANGUAGES.filter((c) => all.has(c));
  const other = [...all]
    .filter((c) => !(MAIN_LANGUAGES as readonly string[]).includes(c))
    .sort((a, b) => languageName(a).localeCompare(languageName(b)));
  return { main, other };
}
