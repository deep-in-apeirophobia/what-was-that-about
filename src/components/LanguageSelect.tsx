import { useMemo } from "react";
import clsx from "clsx";
import { ChevronDown, Languages } from "lucide-react";
import { availableLanguages, languageLabel } from "../lib/languages";
import { useModels } from "../store/models";
import { useSettings } from "../store/settings";
import { Menu, type MenuEntry, type MenuItem } from "./ui/Menu";
import { inputClass } from "./ui/misc";

/**
 * Change the transcription language. The default model is kept: it applies again whenever the
 * language is one it handles, and the best installed model for the language is used otherwise.
 */
export function useSetLanguage(): (lang: string) => Promise<boolean> {
  const patch = useSettings((s) => s.patch);
  return async (lang) => {
    const { settings } = useSettings.getState();
    if (!settings || settings.transcriptionLanguage === lang) return true;
    return patch({ transcriptionLanguage: lang });
  };
}

/** Picker for the language the user transcribes in; main languages first. Built on the app's
 *  menu so it looks and themes like every other dropdown. */
export function LanguageSelect({ id, className }: { id?: string; className?: string }) {
  const models = useModels((s) => s.models);
  const language = useSettings((s) => s.settings?.transcriptionLanguage ?? "en");
  const setLanguage = useSetLanguage();
  const { main, other } = useMemo(() => availableLanguages(models), [models]);
  const known = main.includes(language) || other.includes(language);
  const item = (c: string): MenuItem => ({ key: c, label: languageLabel(c), checked: c === language, onSelect: () => void setLanguage(c) });
  const items: MenuEntry[] = [
    ...(known ? [] : [item(language), "separator" as const]),
    { heading: "Main languages" },
    ...main.map(item),
    ...(other.length ? [{ heading: "More languages (multilingual models)" }, ...other.map(item)] : []),
  ];
  return (
    <Menu
      className={className}
      // long list; short enough to stay inside the onboarding dialog
      maxHeightClass="max-h-[min(60vh,300px)]"
      items={items}
      trigger={(p) => (
        <button
          {...p}
          id={id}
          type="button"
          aria-label={`Transcription language: ${languageLabel(language)}`}
          className={clsx(inputClass, "flex w-60 items-center gap-2 text-left")}
        >
          <Languages className="size-3.5 shrink-0 text-faint" aria-hidden />
          <span className="min-w-0 flex-1 truncate">{languageLabel(language)}</span>
          <ChevronDown className="size-3.5 shrink-0 text-faint" aria-hidden />
        </button>
      )}
    />
  );
}
