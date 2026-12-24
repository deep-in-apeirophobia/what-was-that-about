import { useEffect, useMemo, useRef, useState } from "react";
import clsx from "clsx";
import { ArrowRight, AudioLines, Bot, CheckCircle2, Cpu, Download, Gpu, KeyRound, RefreshCw, Sparkles } from "lucide-react";
import type { AgentSettings, PresetStatus, Settings } from "../lib/types";
import type { RankedModel } from "../lib/modelRanking";
import { rankModels, supports } from "../lib/modelRanking";
import { languageName } from "../lib/languages";
import { useHardware } from "../store/hardware";
import { LanguageSelect } from "./LanguageSelect";
import { EstimateLine } from "./ModelCard";
import { formatBytes } from "../lib/format";
import { api } from "../lib/api";
import { openExternal } from "../lib/platform";
import { useApp } from "../store/app";
import { hasReadyModel, useModels } from "../store/models";
import { useSettings } from "../store/settings";
import { toast } from "../store/toasts";
import { errorMessage } from "../lib/errors";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Badge, inputClass, Segmented, Spinner, Switch } from "./ui/misc";
import { DetectingAgents, ProbeResult, useAgentDetection, useAgentProbe } from "./settings/AgentSection";
import { ManualInstall, ModelProgressView } from "./ModelCard";
import { importViaDialog } from "./LibraryHeader";

type Step = "model" | "ai" | "done";

function ModelChoice({
  ranked,
  language,
  selected,
  onSelect,
}: {
  ranked: RankedModel;
  language: string;
  selected: boolean;
  onSelect: () => void;
}) {
  const model = ranked.model;
  const progress = useModels((s) => s.progress[model.id]);
  const installing = model.status === "downloading" || model.status === "converting" || !!progress;
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      title={ranked.score?.errorRate != null ? `${ranked.score.errorRate.toFixed(1)}% error rate in ${languageName(language)} (${ranked.score.benchmark})` : undefined}
      onClick={onSelect}
      className={clsx(
        "relative flex w-full flex-col rounded-xl border p-4 text-left transition-[border-color,box-shadow]",
        selected ? "border-accent ring-3 ring-accent/15" : "border-line hover:border-line-strong",
      )}
    >
      <div className="flex items-center gap-2.5">
        <div className={clsx("flex size-8 items-center justify-center rounded-lg", model.gpu ? "bg-accent-soft text-accent" : "bg-ok-soft text-ok")}>
          {model.gpu ? <Gpu className="size-4" /> : <Cpu className="size-4" />}
        </div>
        <div className="min-w-0 flex-1">
          <div className="text-[14px] font-semibold">{model.name}</div>
          <div className="text-[12px] text-muted">{model.recommendedFor}</div>
        </div>
      </div>
      {ranked.recommended && <Badge tone="accent" className="mt-2 self-start">Recommended for this computer</Badge>}
      {/* first run: how long it takes and how big it is; accuracy figures are on Speech models */}
      <div className="mt-2.5 space-y-1">
        <EstimateLine estimate={ranked.estimate} plain />
      </div>
      <div className="mt-3 flex items-center gap-3 text-[12px] text-faint">
        <span>{formatBytes(model.downloadBytes)} download</span>
        {model.status === "ready" && (
          <span className="flex items-center gap-1 font-medium text-ok">
            <CheckCircle2 className="size-3.5" /> Installed
          </span>
        )}
        {installing && <span className="font-medium text-accent">Installing…</span>}
      </div>
    </button>
  );
}

function ModelStep({ onNext }: { onNext: () => void }) {
  const models = useModels((s) => s.models);
  const progress = useModels((s) => s.progress);
  const install = useModels((s) => s.install);
  const cancel = useModels((s) => s.cancel);
  const settings = useSettings((s) => s.settings);
  const patch = useSettings((s) => s.patch);
  const report = useHardware((s) => s.report);
  const hardwareFailed = useHardware((s) => s.failed);
  const language = settings?.transcriptionLanguage ?? "en";
  const [showAll, setShowAll] = useState(false);
  const ranked = useMemo(() => rankModels(models, language, report?.estimates ?? null), [models, language, report]);
  const recommendedId = ranked[0]?.model.id;
  const [selectedId, setSelectedId] = useState<string | undefined>(undefined);
  const [manual, setManual] = useState(false);
  const selected = ranked.find((r) => r.model.id === selectedId)?.model ?? models.find((m) => m.id === recommendedId);
  const visible = showAll ? ranked : ranked.slice(0, 2);
  const selProgress = selected ? progress[selected.id] : undefined;
  const installing = !!selected && (selected.status === "downloading" || selected.status === "converting" || !!selProgress);
  // ready for the chosen language (a model for another language doesn't help here)
  const anyReady = models.some((m) => m.status === "ready" && supports(m, language));
  // wait for the hardware check before offering a download, so the recommendation counts
  const hardwarePending = !report && !hardwareFailed;

  const startInstall = async () => {
    if (!selected) return;
    // Picking the recommendation leaves "Automatic" on, so a better model installed later is used;
    // another pick becomes the default.
    const defaultModelId = selected.id === recommendedId ? "" : selected.id;
    if (settings && settings.defaultModelId !== defaultModelId) void patch({ defaultModelId });
    await install(selected.id);
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <label htmlFor="onboarding-language" className="text-[13px] font-medium">
          Which language are your recordings in?
        </label>
        <LanguageSelect id="onboarding-language" inDialog />
      </div>
      <p className="text-[13px] leading-relaxed text-muted">
        Transcription runs entirely on this computer. These models handle {languageName(language)}, ranked by accuracy and by what
        runs well here. You can add others later from{" "}
        <b className="font-medium text-fg">Settings → Speech models</b>.
      </p>
      {!models.length || (!report && !hardwareFailed) ? (
        <div className="flex items-center justify-center gap-2 py-6 text-[12.5px] text-muted">
          <Spinner /> {models.length ? "Checking what this computer can run…" : null}
        </div>
      ) : (
        <>
          <div role="radiogroup" aria-label="Speech model" className="grid gap-3 sm:grid-cols-2">
            {visible.map((r) => (
              <ModelChoice key={r.model.id} ranked={r} language={language} selected={r.model.id === selected?.id} onSelect={() => setSelectedId(r.model.id)} />
            ))}
          </div>
          {ranked.length > visible.length && (
            <button type="button" onClick={() => setShowAll(true)} className="text-[12.5px] font-medium text-accent hover:underline">
              Show all {ranked.length} models for {languageName(language)}…
            </button>
          )}
        </>
      )}

      {selected && installing && <ModelProgressView progress={selProgress} />}

      {selected && manual && !installing && selected.status !== "ready" && <ManualInstall model={selected} />}

      {/* Pinned to the dialog's bottom edge: the model list can be taller than the window. */}
      <div className="sticky -bottom-6 z-[1] -mx-6 -mb-6 flex items-center justify-between gap-3 border-t border-line bg-surface px-6 py-3">
        {selected && selected.status !== "ready" && !installing ? (
          <button type="button" onClick={() => setManual((m) => !m)} className="text-[12.5px] font-medium text-accent hover:underline">
            {manual ? "Hide manual install" : "I already downloaded the files…"}
          </button>
        ) : (
          <span className="text-[12px] text-faint">{installing ? "You can continue while it downloads." : ""}</span>
        )}
        <div className="flex gap-2">
          {installing && (
            <Button onClick={() => selected && void cancel(selected.id)} size="md">
              Cancel
            </Button>
          )}
          {selected && selected.status !== "ready" && !installing && !hardwarePending && (
            <Button variant="primary" icon={<Download className="size-3.5" />} onClick={() => void startInstall()}>
              Install {selected.name}
            </Button>
          )}
          {(installing || anyReady || selected?.status === "ready") && (
            <Button variant={anyReady ? "primary" : "secondary"} onClick={onNext}>
              Continue <ArrowRight className="size-3.5" />
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

type AiChoice = "openrouter" | "agent";

function AiStep({ onNext }: { onNext: () => void }) {
  const settings = useSettings((s) => s.settings);
  const [choice, setChoice] = useState<AiChoice>(settings?.aiProvider === "agent" ? "agent" : "openrouter");

  return (
    <div className="space-y-4">
      <div className="flex gap-3 rounded-xl bg-sunken/70 p-4">
        <Sparkles className="mt-0.5 size-4 shrink-0 text-accent" />
        <div className="text-[13px] leading-relaxed text-muted">
          A language model can summarize recordings, split them into chapters, answer questions with citations and build interactive
          study docs. Use an <b className="font-medium text-fg">OpenRouter</b> key, or a coding agent you already have on this computer
          (Claude Code, Codex, Gemini CLI). Recordings are always transcribed on this computer; the AI provider receives transcript
          text, plus any images or voice messages you attach to a question. This is optional.
        </div>
      </div>
      <Segmented<AiChoice>
        label="How to run the AI features"
        fill
        value={choice}
        onChange={setChoice}
        options={[
          { value: "openrouter", label: "Paste an OpenRouter key" },
          { value: "agent", label: "Use an agent installed on this computer" },
        ]}
      />
      {choice === "openrouter" ? <OpenRouterChoice onNext={onNext} /> : <AgentChoice onNext={onNext} />}
    </div>
  );
}

function OpenRouterChoice({ onNext }: { onNext: () => void }) {
  const settings = useSettings((s) => s.settings);
  const patch = useSettings((s) => s.patch);
  const [key, setKey] = useState(settings?.openrouterApiKey ?? "");
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);

  const test = async () => {
    setTesting(true);
    setResult(null);
    try {
      const text = await api.testApiKey(key.trim());
      setResult({ ok: true, text });
    } catch (e) {
      setResult({ ok: false, text: errorMessage(e) });
    } finally {
      setTesting(false);
    }
  };

  const [saving, setSaving] = useState(false);
  // Only move on once the key is really saved; on failure stay here with the key still typed in.
  const save = async () => {
    if (!key.trim()) return;
    setSaving(true);
    const ok = await patch({ openrouterApiKey: key.trim(), aiProvider: "openrouter" });
    setSaving(false);
    if (ok) {
      toast.success("API key saved");
      onNext();
    } else {
      setResult({ ok: false, text: "Couldn't save the key. Try again, or skip for now and add it later in Settings." });
    }
  };

  return (
    <>
      <label className="block">
        <span className="mb-1.5 flex items-center justify-between text-[12.5px] font-medium">
          OpenRouter API key
          <button
            type="button"
            onClick={() => openExternal("https://openrouter.ai/keys").catch((e) => toast.error("Couldn't open the link", e))}
            className="font-normal text-accent hover:underline"
          >
            Get a key
          </button>
        </span>
        <div className="flex gap-2">
          <input
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={key}
            onChange={(e) => {
              setKey(e.target.value);
              setResult(null);
            }}
            placeholder="sk-or-…"
            className={inputClass}
          />
          <Button onClick={() => void test()} loading={testing} disabled={!key.trim()}>
            Test
          </Button>
        </div>
      </label>
      {result && (
        <div className={clsx("rounded-lg px-3 py-2 text-[12.5px]", result.ok ? "bg-ok-soft text-ok" : "bg-danger-soft text-danger")}>
          {result.text}
        </div>
      )}
      <div className="flex justify-between pt-1">
        <Button variant="ghost" onClick={onNext}>
          Skip for now
        </Button>
        <Button variant="primary" icon={<KeyRound className="size-3.5" />} onClick={() => void save()} loading={saving} disabled={!key.trim()}>
          Save key
        </Button>
      </div>
    </>
  );
}

function AgentChoice({ onNext }: { onNext: () => void }) {
  const settings = useSettings((s) => s.settings);
  const patch = useSettings((s) => s.patch);
  const { statuses, checking, refresh } = useAgentDetection();
  // installed agents first; ones that can run with npx after them
  const usable = (statuses ?? []).filter((s) => s.found || s.npxAvailable).sort((a, b) => Number(!!b.found) - Number(!!a.found));
  const [picked, setPicked] = useState<PresetStatus["id"] | null>(null);
  // An agent that runs with npx is downloaded from npm when it starts, so it is used only once
  // the user picks its card (which says so); the default is an installed one.
  const saved = usable.find((s) => s.id === settings?.agent.preset && (s.found || settings?.agent.allowNpx));
  const current = picked ?? saved?.id ?? usable.find((s) => s.found)?.id ?? null;
  const status = usable.find((s) => s.id === current);
  const agent: AgentSettings = {
    ...(settings?.agent ?? { preset: "", command: "", args: [], env: [], allowNpx: false, model: "" }),
    preset: current ?? "",
    allowNpx: !!status && !status.found,
    model: current === settings?.agent.preset ? (settings?.agent.model ?? "") : "",
  };
  const saveAgent = () => patch({ aiProvider: "agent", agent });
  // Signing in acts on the saved agent, so it saves the choice first. Until Use is pressed
  // that is only for the sign-in: leaving this step any other way puts the earlier provider
  // and agent back.
  const before = useRef<{ aiProvider: Settings["aiProvider"]; agent: AgentSettings } | null>(null);
  const saveForSignIn = () => {
    const s = useSettings.getState().settings;
    if (!before.current && s) before.current = { aiProvider: s.aiProvider, agent: s.agent };
    return saveAgent();
  };
  useEffect(
    () => () => {
      if (before.current) void useSettings.getState().patch(before.current);
    },
    [],
  );
  const { probe, testing, signingIn, test, signIn } = useAgentProbe(agent, saveForSignIn);
  const [saving, setSaving] = useState(false);

  const use = async () => {
    setSaving(true);
    const ok = await saveAgent();
    setSaving(false);
    if (ok) {
      before.current = null;
      toast.success(`AI features will use ${status?.name ?? "the agent"}`);
      onNext();
    }
  };

  return (
    <>
      {!statuses ? (
        <DetectingAgents />
      ) : usable.length ? (
        <div role="radiogroup" aria-label="Agent" className="grid gap-2 sm:grid-cols-2">
          {usable.map((s) => (
            <button
              key={s.id}
              type="button"
              role="radio"
              aria-checked={s.id === current}
              onClick={() => setPicked(s.id)}
              className={clsx(
                "flex min-w-0 flex-col gap-0.5 rounded-xl border px-4 py-3 text-left transition-[border-color,box-shadow]",
                s.id === current ? "border-accent ring-3 ring-accent/15" : "border-line hover:border-line-strong",
              )}
            >
              <span className="flex items-center gap-2 text-[13.5px] font-semibold">
                <Bot className="size-4 text-accent" /> {s.name}
              </span>
              <span className="truncate text-[12px] text-muted" title={s.found ?? undefined}>
                {s.found ? `Found at ${s.found}` : "Runs with npx: downloads the adapter from npm the first time"}
              </span>
            </button>
          ))}
        </div>
      ) : (
        <div className="rounded-lg bg-sunken/70 px-3 py-2.5 text-[12.5px] leading-relaxed text-muted">
          No coding agent found on this computer. Claude Code, Codex, Gemini CLI and Antigravity work once installed and signed in; you
          can also set one up later in <b className="font-medium text-fg">Settings → AI features</b>.
        </div>
      )}
      {probe && !testing && <ProbeResult probe={probe} signingIn={signingIn} onSignIn={(id) => void signIn(id)} />}
      <div className="flex justify-between gap-2 pt-1">
        <Button variant="ghost" onClick={onNext}>
          Skip for now
        </Button>
        <div className="flex gap-2">
          {statuses && !usable.length ? (
            <Button icon={<RefreshCw className="size-3.5" />} loading={checking} onClick={() => void refresh()}>
              Check again
            </Button>
          ) : (
            <Button onClick={() => void test()} loading={testing} disabled={!current}>
              Test
            </Button>
          )}
          <Button variant="primary" icon={<Bot className="size-3.5" />} onClick={() => void use()} loading={saving} disabled={!current}>
            {status ? `Use ${status.name}` : "Use this agent"}
          </Button>
        </div>
      </div>
    </>
  );
}

function TelemetryNotice() {
  const settings = useSettings((s) => s.settings);
  const patch = useSettings((s) => s.patch);
  const markSeen = useApp((s) => s.markStatsNoticeSeen);
  const shown = !!settings;
  useEffect(() => {
    if (shown) markSeen();
  }, [shown, markSeen]);
  if (!settings) return null;
  const on = settings.analyticsEnabled && settings.crashReportsEnabled;
  return (
    <div className="flex items-start gap-3 rounded-lg border border-line bg-sunken/50 p-3 text-left">
      <p className="flex-1 text-[12px] leading-relaxed text-muted">
        The app sends anonymous usage statistics and crash reports to help improve it, including this computer's CPU,
        memory and GPU and how fast each speech model runs on it — never recordings, transcripts, notes, names or keys.
        You can change this anytime in Settings → Privacy.
      </p>
      <Switch
        label="Share anonymous usage statistics and crash reports"
        checked={on}
        onChange={(v) => void patch({ analyticsEnabled: v, crashReportsEnabled: v })}
      />
    </div>
  );
}

function DoneStep({ onClose }: { onClose: () => void }) {
  const models = useModels((s) => s.models);
  const language = useSettings((s) => s.settings?.transcriptionLanguage ?? "en");
  const ready = models.some((m) => m.status === "ready" && supports(m, language));
  return (
    <div className="space-y-4 text-center">
      <div className="mx-auto flex size-12 items-center justify-center rounded-2xl bg-ok-soft text-ok">
        <CheckCircle2 className="size-6" />
      </div>
      <div>
        <div className="text-[15px] font-semibold">{ready ? "You're all set" : "Almost there"}</div>
        <p className="mx-auto mt-1 max-w-sm text-[13px] text-muted">
          {ready
            ? "Import a recording — or drag files anywhere into the window — and transcribe it."
            : "The model keeps installing in the background. Meanwhile you can import recordings; transcribe them once it's ready."}
        </p>
      </div>
      <TelemetryNotice />
      <div className="flex justify-center gap-2">
        <Button onClick={onClose}>Close</Button>
        <Button
          variant="primary"
          onClick={() => {
            onClose();
            void importViaDialog();
          }}
        >
          Import audio
        </Button>
      </div>
    </div>
  );
}

const STEPS: { id: Step; label: string }[] = [
  { id: "model", label: "Speech model" },
  { id: "ai", label: "AI features" },
  { id: "done", label: "Done" },
];

/** First-run setup, shown while no speech model is ready (until dismissed). */
export function Onboarding() {
  const modelsLoaded = useModels((s) => s.loaded);
  const models = useModels((s) => s.models);
  const dismissed = useApp((s) => s.onboardingDismissed);
  const dismiss = useApp((s) => s.dismissOnboarding);
  const [open, setOpen] = useState(false);
  const [step, setStep] = useState<Step>("model");
  const needed = modelsLoaded && models.length > 0 && !hasReadyModel(models) && !dismissed;

  // Latch open: once shown, stay until the user closes it (even after a model becomes ready).
  useEffect(() => {
    if (needed) setOpen(true);
  }, [needed]);

  const close = () => {
    void api.trackUi(step === "done" ? "onboarding completed" : "onboarding skipped", {
      step,
      model_ready: hasReadyModel(models),
    });
    setOpen(false);
    dismiss();
  };

  return (
    <Dialog open={open} onClose={close} size="lg" bare labelledBy="onboarding-title">
      <div className="flex flex-col">
        <div className="flex items-center gap-3 border-b border-line px-6 py-4">
          <div className="flex size-9 items-center justify-center rounded-xl bg-accent-solid text-accent-fg">
            <AudioLines className="size-5" />
          </div>
          <div className="min-w-0 flex-1">
            <h2 id="onboarding-title" className="text-[15px] font-semibold">
              Welcome to What Was That About
            </h2>
            <p className="text-[12.5px] text-muted">Transcribe recordings on this computer, then search them, skim them and ask them questions.</p>
          </div>
          <Button variant="ghost" size="sm" onClick={close}>
            Skip setup
          </Button>
        </div>
        <ol className="flex gap-1 px-6 pt-4" aria-label="Setup steps">
          {STEPS.map((s, i) => {
            const idx = STEPS.findIndex((x) => x.id === step);
            return (
              <li key={s.id} className="flex flex-1 flex-col gap-1.5" aria-current={s.id === step ? "step" : undefined}>
                <div className={clsx("h-1 rounded-full", i <= idx ? "bg-accent" : "bg-sunken")} />
                <span className={clsx("text-[11.5px] font-medium", i <= idx ? "text-fg" : "text-faint")}>{s.label}</span>
              </li>
            );
          })}
        </ol>
        <div className="max-h-[70vh] overflow-y-auto px-6 pt-4 pb-6">
          {step === "model" && <ModelStep onNext={() => setStep("ai")} />}
          {step === "ai" && <AiStep onNext={() => setStep("done")} />}
          {step === "done" && <DoneStep onClose={close} />}
        </div>
      </div>
    </Dialog>
  );
}
