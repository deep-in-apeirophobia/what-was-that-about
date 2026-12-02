import { describe, expect, it } from "vitest";
import type { ModelEstimate, ModelInfo } from "./types";
import { formatPerHour, formatSpeed, rankModels, resolveDefaultModel } from "./modelRanking";
import { availableLanguages, languageLabel } from "./languages";

function model(id: string, langs: [string, number | null][], status: ModelInfo["status"] = "notInstalled"): ModelInfo {
  return {
    id,
    name: id,
    engine: "onnx",
    description: "",
    license: "MIT",
    licenseNote: null,
    recommendedFor: "",
    params: "",
    languages: langs.map(([code, errorRate]) => ({ code, errorRate, benchmark: errorRate == null ? null : "bench" })),
    gpu: false,
    downloadBytes: 0,
    diskBytes: 0,
    homepage: "",
    status,
    error: null,
    installDir: "",
    manualFiles: [],
    manualInstructions: "",
  };
}

const est = (modelId: string, speed: number, fit: ModelEstimate["fit"] = speed >= 3 ? "fast" : speed >= 1 ? "good" : "slow"): ModelEstimate => ({
  modelId,
  speed,
  device: "cpu",
  measured: false,
  fit,
  note: null,
});

const MODELS = [
  model("accurate-slow", [["en", 5], ["de", 3]]),
  model("good-fast", [["en", 7]]),
  model("unscored", [["en", null]]),
  model("german-only", [["de", 4]]),
  model("huge", [["en", 4]]),
];

describe("rankModels", () => {
  it("lists only models for the language, recommended first, then by accuracy", () => {
    const estimates = [est("accurate-slow", 0.5), est("good-fast", 20), est("unscored", 50), est("huge", 1, "tooBig")];
    const ranked = rankModels(MODELS, "en", estimates);
    expect(ranked.map((r) => r.model.id)).toEqual(["good-fast", "accurate-slow", "unscored", "huge"]);
    expect(ranked[0].recommended).toBe(true);
    expect(ranked.filter((r) => r.recommended)).toHaveLength(1);
    expect(ranked[1].realtime).toBe(false);
    expect(ranked[3].realtime).toBe(false);
  });

  it("treats near-equal accuracy as a tie and recommends the faster model", () => {
    const models = [model("big", [["en", 6.7]]), model("small", [["en", 6.9]]), model("worse", [["en", 8]])];
    const ranked = rankModels(models, "en", [est("big", 4), est("small", 10), est("worse", 30)]);
    expect(ranked[0].model.id).toBe("small");
    // a real accuracy gap still wins
    const gap = rankModels(models, "en", [est("big", 4), est("worse", 30), est("small", 0.5)]);
    expect(gap[0].model.id).toBe("big");
  });

  it("recommends the most accurate model that keeps up with real time", () => {
    const ranked = rankModels(MODELS, "en", [est("accurate-slow", 2), est("good-fast", 20), est("unscored", 50), est("huge", 1.5)]);
    expect(ranked[0].model.id).toBe("huge");
  });

  it("falls back to the fastest usable model when nothing is real time", () => {
    const ranked = rankModels(MODELS, "en", [est("accurate-slow", 0.2), est("good-fast", 0.6), est("unscored", 0.3), est("huge", 0, "unavailable")]);
    expect(ranked[0].model.id).toBe("good-fast");
    expect(ranked[ranked.length - 1].model.id).toBe("huge");
  });

  it("ranks by accuracy without estimates and recommends nothing", () => {
    const ranked = rankModels(MODELS, "de", null);
    expect(ranked.map((r) => r.model.id)).toEqual(["accurate-slow", "german-only"]);
    expect(ranked.some((r) => r.recommended)).toBe(false);
  });
});

describe("default model", () => {
  const installed = [model("en-a", [["en", 8]], "ready"), model("en-b", [["en", 6]], "ready"), model("de-a", [["de", 4]], "ready"), model("de-b", [["de", 3]])];

  it("uses the chosen default when it handles the language", () => {
    expect(resolveDefaultModel(installed, { defaultModelId: "en-a", transcriptionLanguage: "en" })?.id).toBe("en-a");
    // the default is kept for when the language matches again; another language uses its own model
    expect(resolveDefaultModel(installed, { defaultModelId: "en-a", transcriptionLanguage: "de" })?.id).toBe("de-a");
  });

  it("otherwise picks the best installed model for the language, never one for another language", () => {
    expect(resolveDefaultModel(installed, { defaultModelId: "", transcriptionLanguage: "en" })?.id).toBe("en-b");
    expect(resolveDefaultModel(installed, { defaultModelId: "de-b", transcriptionLanguage: "de" })?.id).toBe("de-a");
    expect(resolveDefaultModel(installed, { defaultModelId: "", transcriptionLanguage: "ja" })).toBeNull();
    expect(resolveDefaultModel([], { defaultModelId: "", transcriptionLanguage: "en" })).toBeNull();
  });

  it("needs a margin before an estimate counts as real time", () => {
    // en-b is more accurate but only estimated at 1.1×: too close to call
    expect(resolveDefaultModel(installed, { defaultModelId: "", transcriptionLanguage: "en" }, [est("en-a", 20), est("en-b", 1.1)])?.id).toBe("en-a");
    // measured at 1.1×, it does keep up
    const measured = { ...est("en-b", 1.1), measured: true };
    expect(resolveDefaultModel(installed, { defaultModelId: "", transcriptionLanguage: "en" }, [est("en-a", 20), measured])?.id).toBe("en-b");
  });

  it("compares exact speeds with the thresholds", () => {
    const s = { defaultModelId: "", transcriptionLanguage: "en" };
    // measured 0.96× doesn't keep up; the fast model wins
    expect(resolveDefaultModel(installed, s, [est("en-a", 20), { ...est("en-b", 0.96), measured: true }])?.id).toBe("en-a");
    // an estimated 1.26× is under the 1.3× margin
    expect(resolveDefaultModel(installed, s, [est("en-a", 20), est("en-b", 1.26)])?.id).toBe("en-a");
  });

  it("breaks ties like the backend: fastest by raw speed, ties to the more accurate", () => {
    const s = { defaultModelId: "", transcriptionLanguage: "en" };
    expect(resolveDefaultModel(installed, s, [est("en-a", 0.5), est("en-b", 0.5)])?.id).toBe("en-b");
    // nothing keeps up: the faster raw speed wins, measured or not
    expect(resolveDefaultModel(installed, s, [{ ...est("en-b", 0.8), measured: true }, est("en-a", 0.9)])?.id).toBe("en-a");
  });

  it("prefers a model that keeps up with real time on this computer", () => {
    const estimates = [est("en-a", 20), est("en-b", 0.4)];
    expect(resolveDefaultModel(installed, { defaultModelId: "", transcriptionLanguage: "en" }, estimates)?.id).toBe("en-a");
  });
});

describe("formatting", () => {
  it("describes speeds", () => {
    expect(formatSpeed(32)).toBe("32× real time");
    expect(formatSpeed(0.45)).toBe("0.5× real time");
    expect(formatPerHour(12)).toBe("about 5 min per hour of audio");
    expect(formatPerHour(0.5)).toBe("about 2.0 h per hour of audio");
    expect(formatPerHour(100)).toBe("under a minute per hour of audio");
    expect(formatPerHour(0)).toBe("");
  });

  it("lists main languages first", () => {
    const langs = availableLanguages([model("a", [["fr", null], ["en", 5], ["zh", 3], ["af", null]])]);
    expect(langs.main).toEqual(["en", "zh"]);
    expect(langs.other).toEqual(["af", "fr"]);
    expect(languageLabel("de")).toBe("German · Deutsch");
    expect(languageLabel("en")).toBe("English");
  });
});
