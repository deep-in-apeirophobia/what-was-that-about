import { useState } from "react";
import { AudioLines, ChevronDown, RefreshCw } from "lucide-react";
import type { ModelInfo, Recording } from "../../lib/types";
import { useApp } from "../../store/app";
import { resolveDefaultModel, supports } from "../../lib/modelRanking";
import { languageName } from "../../lib/languages";
import { useHardware } from "../../store/hardware";
import { useModels } from "../../store/models";
import { useSettings } from "../../store/settings";
import { Button } from "../ui/Button";
import { Menu, type MenuItem } from "../ui/Menu";
import { startTranscription } from "./actions";

export function readyModels(models: ModelInfo[]): ModelInfo[] {
  return models.filter((m) => m.status === "ready");
}

/**
 * Model id to use by default (the same rule as the backend, see `resolveDefaultModel`); null
 * when no installed model handles the transcription language.
 */
export function useDefaultModelId(): string | null {
  const models = useModels((s) => s.models);
  const settings = useSettings((s) => s.settings);
  const estimates = useHardware((s) => s.report?.estimates ?? null);
  return resolveDefaultModel(models, settings, estimates)?.id ?? null;
}

/** "Transcribe" button with an attached model picker (only ready models). */
export function TranscribeButton({
  recording,
  size = "md",
  variant,
}: {
  recording: Recording;
  size?: "sm" | "md" | "lg";
  variant?: "primary" | "secondary";
}) {
  const models = useModels((s) => s.models);
  const navigate = useApp((s) => s.navigate);
  const defaultId = useDefaultModelId();
  const language = useSettings((s) => s.settings?.transcriptionLanguage ?? "en");
  // A pick from the menu applies until the default model changes; then the new default wins.
  const [choice, setChoice] = useState<{ id: string; whenDefault: string | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const ready = readyModels(models);
  const chosen = choice && choice.whenDefault === defaultId ? choice.id : null;
  const modelId = chosen && ready.some((m) => m.id === chosen) ? chosen : defaultId;
  const model = ready.find((m) => m.id === modelId);
  const again = recording.status === "ready" || recording.status === "error";
  const v = variant ?? (again ? "secondary" : "primary");

  if (!ready.length) {
    return (
      <Button size={size} variant={v} icon={<AudioLines className="size-3.5" />} onClick={() => navigate({ name: "models" })}>
        Install a speech model
      </Button>
    );
  }

  const run = async () => {
    setBusy(true);
    // null = the default model when the job starts, so changing the default applies to queued jobs
    await startTranscription(recording.id, chosen && modelId !== defaultId ? modelId : null);
    setBusy(false);
  };

  // Installed models, but none for the language: point to the Models page; a model for another
  // language can still be picked from the menu on purpose.
  const needsModel = !model;

  const items: MenuItem[] = ready.map((m) => ({
    key: m.id,
    label: m.name,
    hint: supports(m, language) ? m.recommendedFor : `doesn't do ${languageName(language)}`,
    checked: m.id === modelId,
    onSelect: () => setChoice({ id: m.id, whenDefault: defaultId }),
  }));

  return (
    <div className="inline-flex">
      <Button
        size={size}
        variant={v}
        loading={busy}
        icon={again && !needsModel ? <RefreshCw className="size-3.5" /> : <AudioLines className="size-3.5" />}
        onClick={() => (needsModel ? navigate({ name: "models" }) : void run())}
        className="rounded-r-none"
        title={model ? `Transcribe with ${model.name}` : `None of the installed models handles ${languageName(language)}`}
      >
        {needsModel ? (
          `Install a model for ${languageName(language)}`
        ) : (
          <>
            {again ? "Re-transcribe" : "Transcribe"}
            {ready.length > 1 && model && <span className="font-normal opacity-75">· {model.name}</span>}
          </>
        )}
      </Button>
      <Menu
        align="end"
        items={[{ heading: "Speech model" }, ...items]}
        trigger={(p) => (
          <Button
            {...p}
            size={size}
            variant={v}
            aria-label="Choose speech model"
            className="rounded-l-none border-l border-l-black/10 px-1.5 dark:border-l-white/10"
          >
            <ChevronDown className="size-3.5" />
          </Button>
        )}
      />
    </div>
  );
}
