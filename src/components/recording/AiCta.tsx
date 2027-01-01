import type { ReactNode } from "react";
import { KeyRound, Sparkles } from "lucide-react";
import { goToSettings } from "../../store/app";
import { useSettings } from "../../store/settings";
import { Button } from "../ui/Button";

/** Open Settings at the AI setup (the API key field, or the agent choice); saving a key comes back here. */
export const goToApiKey = (): void =>
  useSettings.getState().settings?.aiProvider === "agent" ? goToSettings("agent-preset", false, true) : goToSettings("api-key", true, true);

/** Friendly placeholder shown in AI features while no AI provider is set up. */
export function NoKeyCta({ what, compact }: { what: string; compact?: boolean }) {
  if (compact) {
    return (
      <div className="flex items-center gap-3 rounded-lg bg-sunken/70 px-3 py-2.5 text-[12.5px]">
        <KeyRound className="size-4 shrink-0 text-accent" />
        <span className="min-w-0 flex-1 text-muted">Add an OpenRouter key or pick a local agent to {what}.</span>
        <Button size="sm" onClick={goToApiKey}>
          Set up AI
        </Button>
      </div>
    );
  }
  return (
    <div className="mx-4 my-6 rounded-xl border border-dashed border-line-strong p-5 text-center">
      <div className="mx-auto flex size-10 items-center justify-center rounded-xl bg-accent-soft text-accent">
        <Sparkles className="size-5" />
      </div>
      <div className="mt-3 text-[13.5px] font-semibold">AI features need setting up</div>
      <p className="mx-auto mt-1 max-w-xs text-[12.5px] text-muted">
        Paste an OpenRouter key in Settings, or use a coding agent installed on this computer, to {what}. With OpenRouter a cheap
        model costs about a cent per recording. Recordings are transcribed on this computer; the AI provider receives transcript
        text, and any images or voice clips you attach in Ask.
      </p>
      <Button className="mt-4" variant="primary" icon={<KeyRound className="size-3.5" />} onClick={goToApiKey}>
        Set up AI
      </Button>
    </div>
  );
}

export function PanelSection({ title, children, action }: { title: string; children: ReactNode; action?: ReactNode }) {
  return (
    <section className="border-b border-line px-4 py-4 last:border-b-0">
      <div className="mb-2 flex items-center justify-between gap-2">
        <h3 className="eyebrow">{title}</h3>
        {action}
      </div>
      {children}
    </section>
  );
}
