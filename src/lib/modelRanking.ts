// Which speech models fit a language and this computer, best first.

import type { ModelEstimate, ModelInfo, ModelLanguage, Settings } from "./types";

export interface RankedModel {
  model: ModelInfo;
  /** Published accuracy for the language (null: supported, no comparable score). */
  score: ModelLanguage | null;
  estimate: ModelEstimate | null;
  /** Best choice for this language on this computer. */
  recommended: boolean;
  /** Can it transcribe at least as fast as real time here? (null: unknown yet) */
  realtime: boolean | null;
}

export function supports(model: ModelInfo, lang: string): boolean {
  return lang === "auto" || model.languages.some((l) => l.code === lang);
}

export function scoreFor(model: ModelInfo, lang: string): ModelLanguage | null {
  return model.languages.find((l) => l.code === lang && l.errorRate != null) ?? null;
}

const usable = (e: ModelEstimate | null) => !e || (e.fit !== "unavailable" && e.fit !== "tooBig");
const realtime = (e: ModelEstimate | null) => (e ? usable(e) && e.speed >= 1 : null);

/**
 * Models for `lang`, ranked: the recommended one first, then the rest by accuracy (models
 * without a comparable score after scored ones), and models that can't run here last.
 *
 * Recommended: the most accurate model that transcribes at least as fast as real time on this
 * computer; when none does, the fastest usable one.
 */
export function rankModels(models: readonly ModelInfo[], lang: string, estimates: readonly ModelEstimate[] | null): RankedModel[] {
  const est = new Map((estimates ?? []).map((e) => [e.modelId, e]));
  const rows = models
    .filter((m) => supports(m, lang))
    .map((model) => {
      const estimate = est.get(model.id) ?? null;
      return { model, score: scoreFor(model, lang), estimate, recommended: false, realtime: realtime(estimate) };
    });
  const err = (r: RankedModel) => r.score?.errorRate ?? Number.POSITIVE_INFINITY;
  rows.sort((a, b) => Number(!usable(a.estimate)) - Number(!usable(b.estimate)) || err(a) - err(b));
  if (estimates) {
    const pick =
      rows.find((r) => r.realtime && r.score) ??
      rows.find((r) => r.realtime) ??
      [...rows].filter((r) => usable(r.estimate)).sort((a, b) => (b.estimate?.speed ?? 0) - (a.estimate?.speed ?? 0))[0];
    if (pick) {
      pick.recommended = true;
      rows.splice(rows.indexOf(pick), 1);
      rows.unshift(pick);
    }
  }
  return rows;
}

/**
 * The model transcriptions use when none is picked (mirrors `models::resolve_default`): the
 * default model when installed, else the most accurate installed model for the language, else
 * any installed model.
 */
export function resolveDefaultModel(models: readonly ModelInfo[], settings: Pick<Settings, "defaultModelId" | "transcriptionLanguage"> | null): ModelInfo | null {
  const ready = models.filter((m) => m.status === "ready");
  if (!ready.length) return null;
  const preferred = ready.find((m) => m.id === settings?.defaultModelId);
  if (preferred) return preferred;
  const lang = settings?.transcriptionLanguage ?? "en";
  const ranked = rankModels(ready, lang, null);
  return ranked[0]?.model ?? ready[0];
}

/**
 * Default model to store after the language changes: keep the current one if it handles the new
 * language, else the most accurate installed model that does ("" when none is installed, so the
 * backend picks one once a model is installed).
 */
export function defaultForLanguage(models: readonly ModelInfo[], currentDefault: string, lang: string): string {
  const current = models.find((m) => m.id === currentDefault);
  if (current && supports(current, lang)) return currentDefault;
  const ready = models.filter((m) => m.status === "ready");
  return rankModels(ready, lang, null)[0]?.model.id ?? "";
}

/** "about 6 min per hour of audio" for a speed in multiples of real time. */
export function formatPerHour(speed: number): string {
  if (!(speed > 0)) return "";
  const minutes = 60 / speed;
  if (minutes < 1) return "under a minute per hour of audio";
  if (minutes < 90) return `about ${Math.round(minutes)} min per hour of audio`;
  const hours = minutes / 60;
  return `about ${hours < 10 ? hours.toFixed(1) : Math.round(hours)} h per hour of audio`;
}

/** "12× real time" / "0.4× real time". */
export function formatSpeed(speed: number): string {
  if (!(speed > 0)) return "";
  return `${speed >= 10 ? Math.round(speed) : speed.toFixed(1)}× real time`;
}
