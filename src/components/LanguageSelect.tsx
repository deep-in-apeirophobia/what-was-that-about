import { useMemo } from "react";
import clsx from "clsx";
import { Languages } from "lucide-react";
import { availableLanguages, languageLabel } from "../lib/languages";
import { defaultForLanguage } from "../lib/modelRanking";
import { useModels } from "../store/models";
import { useSettings } from "../store/settings";
import { inputClass } from "./ui/misc";

/**
 * Change the transcription language. When the default model doesn't handle the new language,
 * the default becomes the best installed model that does (or "", resolved once one is installed).
 */
export function useSetLanguage(): (lang: string) => Promise<boolean> {
  const patch = useSettings((s) => s.patch);
  return async (lang) => {
    const { settings } = useSettings.getState();
    const models = useModels.getState().models;
    if (!settings || settings.transcriptionLanguage === lang) return true;
    return patch({
      transcriptionLanguage: lang,
      defaultModelId: defaultForLanguage(models, settings.defaultModelId, lang),
    });
  };
}

/** Picker for the language the user transcribes in; main languages first. */
export function LanguageSelect({ id, className }: { id?: string; className?: string }) {
  const models = useModels((s) => s.models);
  const language = useSettings((s) => s.settings?.transcriptionLanguage ?? "en");
  const setLanguage = useSetLanguage();
  const { main, other } = useMemo(() => availableLanguages(models), [models]);
  const known = main.includes(language) || other.includes(language);
  return (
    <div className={clsx("relative inline-flex items-center", className)}>
      <Languages className="pointer-events-none absolute left-2.5 size-3.5 text-faint" aria-hidden />
      <select
        id={id}
        aria-label="Transcription language"
        value={language}
        onChange={(e) => void setLanguage(e.target.value)}
        className={clsx(inputClass, "w-60 pl-8")}
      >
        {!known && <option value={language}>{languageLabel(language)}</option>}
        <optgroup label="Main languages">
          {main.map((c) => (
            <option key={c} value={c}>
              {languageLabel(c)}
            </option>
          ))}
        </optgroup>
        {other.length > 0 && (
          <optgroup label="More languages (multilingual models)">
            {other.map((c) => (
              <option key={c} value={c}>
                {languageLabel(c)}
              </option>
            ))}
          </optgroup>
        )}
      </select>
    </div>
  );
}
