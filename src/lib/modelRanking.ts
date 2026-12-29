// Which speech models fit a language and this computer, best first.

import type { ModelEstimate, ModelInfo, ModelLanguage, Settings } from "./types";

/** Models replaced by a better one (id -> name): listed only while installed. */
export const RETIRED_MODELS: Record<string, string> = { "shenava-koochik": "Shenava Koochik v1.0" };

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

/**
 * An estimated speed must reach this before the app counts on it keeping up with real time
 * (estimates can be off by a third); measured speeds count as they are. Keep in sync with
 * `hardware::ESTIMATE_MARGIN`.
 */
export const ESTIMATE_MARGIN = 1.3;

/**
 * Error rates this close (percentage points) count as equally accurate when recommending: the
 * faster model wins. Keep in sync with `models::ACCURACY_TIE`.
 */
export const ACCURACY_TIE = 0.5;

const usable = (e: ModelEstimate | null) => !e || (e.fit !== "unavailable" && e.fit !== "tooBig");
const realtime = (e: ModelEstimate | null) => (e ? usable(e) && e.speed >= (e.measured ? 1 : ESTIMATE_MARGIN) : null);

/**
 * Models for `lang`, ranked: the recommended one first, then the rest by accuracy (models
 * without a comparable score after scored ones), and models that can't run here last.
 *
 * Recommended: among scored models that keep up with real time on this computer (an estimate
 * needs `ESTIMATE_MARGIN`), the most accurate, or the fastest of those within `ACCURACY_TIE`
 * points of it; else the first that keeps up; when none does, the fastest usable one.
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
    // Among scored models that keep up, the most accurate; within ACCURACY_TIE points of it,
    // the fastest (a fraction of a point isn't worth a model twice as slow).
    const keepUp = rows.filter((r) => r.realtime && r.score);
    const best = Math.min(...keepUp.map(err));
    const nearBest = keepUp
      .filter((r) => err(r) <= best + ACCURACY_TIE)
      .reduce<RankedModel | undefined>((a, r) => (!a || (r.estimate?.speed ?? 0) > (a.estimate?.speed ?? 0) ? r : a), undefined);
    const pick =
      nearBest ??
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
 * The model transcriptions use when none is picked (mirrors `models::resolve_default`). Only
 * installed models that handle the language qualify: the chosen default when it is one of them,
 * else the recommended one for this computer (most accurate that keeps up with real time), else
 * the most accurate. Null when no installed model handles the language: a model for another
 * language would only produce gibberish.
 */
export function resolveDefaultModel(
  models: readonly ModelInfo[],
  settings: Pick<Settings, "defaultModelId" | "transcriptionLanguage"> | null,
  estimates: readonly ModelEstimate[] | null = null,
): ModelInfo | null {
  const lang = settings?.transcriptionLanguage ?? "en";
  const candidates = models.filter((m) => m.status === "ready" && supports(m, lang));
  const preferred = candidates.find((m) => m.id === settings?.defaultModelId);
  if (preferred) return preferred;
  return rankModels(candidates, lang, estimates)[0]?.model ?? null;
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
