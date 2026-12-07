import { useMemo } from "react";
import { Languages } from "lucide-react";
import { availableLanguages, languageLabel } from "../lib/languages";
import { useModels } from "../store/models";
import { useSettings } from "../store/settings";
import { SelectMenu, type SelectOption } from "./ui/SelectMenu";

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

/** Picker for the language the user transcribes in; main languages first. */
export function LanguageSelect({
  id,
  align,
  inDialog,
}: {
  id?: string;
  align?: "start" | "end";
  inDialog?: boolean;
}) {
  const models = useModels((s) => s.models);
  const language = useSettings((s) => s.settings?.transcriptionLanguage ?? "en");
  const setLanguage = useSetLanguage();
  // each group in alphabetical order, so a name is where you expect it
  const { main, other } = useMemo(() => {
    const byName = (a: string, b: string) => languageLabel(a).localeCompare(languageLabel(b));
    const { main, other } = availableLanguages(models);
    return { main: [...main].sort(byName), other: [...other].sort(byName) };
  }, [models]);
  const known = main.includes(language) || other.includes(language);
  const options: SelectOption<string>[] = [
    ...(known ? [] : [{ value: language, label: languageLabel(language) }]),
    ...main.map((c) => ({ value: c, label: languageLabel(c), group: "Main languages" })),
    // multilingual models handle these
    ...other.map((c) => ({ value: c, label: languageLabel(c), group: "More languages" })),
  ];
  return (
    <SelectMenu
      id={id}
      value={language}
      options={options}
      onChange={(c) => void setLanguage(c)}
      ariaLabel="Transcription language"
      icon={<Languages />}
      align={align}
      inDialog={inDialog}
    />
  );
}
