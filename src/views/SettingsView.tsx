import { useEffect, useMemo, useState, type ReactNode } from "react";
import clsx from "clsx";
import { AudioLines, Check, Eye, EyeOff, ImageIcon, Loader2, Pencil, RefreshCw, Search, Trash2 } from "lucide-react";
import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import { formatPrice } from "../lib/format";
import { openExternal } from "../lib/platform";
import type { AiLanguage, LlmEffort, LlmModelInfo, Settings, SpeakerProfile, Theme, UpdateChannel, UpdateStatus, WhisperQuant } from "../lib/types";
import { languageName } from "../lib/languages";
import { rankModels, resolveDefaultModel } from "../lib/modelRanking";
import { EFFORTS, filterLlmModels, useLlmModels } from "../store/llmModels";
import { useApp } from "../store/app";
import { useHardware } from "../store/hardware";
import { useModels } from "../store/models";
import { useSettings } from "../store/settings";
import { LanguageSelect } from "../components/LanguageSelect";
import { McpSection } from "../components/settings/McpSection";
import { attempt, toast } from "../store/toasts";
import { formatBytes, useUpdates } from "../store/updates";
import { Button, IconButton } from "../components/ui/Button";
import { ConfirmDialog } from "../components/ui/Dialog";
import { DisclosureChevron } from "../components/ui/Disclosure";
import { SelectMenu } from "../components/ui/SelectMenu";
import { Badge, Segmented, Spinner, Switch, inputClass } from "../components/ui/misc";
import { Row } from "../components/settings/Row";
import { AgentRows, AiProviderRow } from "../components/settings/AgentSection";

const QUICK_PICKS = ["deepseek/deepseek-v4-flash", "openai/gpt-6-luna", "anthropic/claude-haiku-5.5"];

function Section({
  title,
  description,
  children,
  collapsible,
  id,
}: {
  title: string;
  description?: string;
  children: ReactNode;
  /** Starts closed; the header toggles it. */
  collapsible?: boolean;
  /** Anchor for links into Settings (`goToSettings`). */
  id?: string;
}) {
  const [open, setOpen] = useState(!collapsible);
  const heading = (
    <>
      <h2 className="text-[14px] font-semibold">{title}</h2>
      {description && <p className="mt-0.5 text-[12.5px] text-muted">{description}</p>}
    </>
  );
  return (
    <section id={id} className="scroll-mt-4 rounded-xl border border-line bg-surface shadow-card">
      {collapsible ? (
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((o) => !o)}
          className={clsx("flex w-full items-center gap-3 px-5 py-3.5 text-left hover:bg-hover/50", open && "border-b border-line")}
        >
          <span className="min-w-0 flex-1">{heading}</span>
          <DisclosureChevron open={open} className="size-4 text-muted" />
        </button>
      ) : (
        <div className="border-b border-line px-5 py-3.5">{heading}</div>
      )}
      {open && <div className="divide-y divide-line">{children}</div>}
    </section>
  );
}

function ApiKeyField({ value, onSave }: { value: string; onSave: (v: string) => Promise<boolean> }) {
  const [draft, setDraft] = useState(value);
  const [show, setShow] = useState(false);
  const [testing, setTesting] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  useEffect(() => setDraft(value), [value]);
  const dirty = draft.trim() !== value;

  const test = async () => {
    setTesting(true);
    setResult(null);
    try {
      setResult({ ok: true, text: await api.testApiKey(draft.trim()) });
    } catch (e) {
      setResult({ ok: false, text: errorMessage(e) });
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="space-y-2">
      <div className="flex gap-2">
        <div className="relative flex-1">
          <input
            id="api-key"
            type={show ? "text" : "password"}
            value={draft}
            autoComplete="off"
            spellCheck={false}
            placeholder="sk-or-v1-…"
            onChange={(e) => {
              setDraft(e.target.value);
              setResult(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && dirty) void onSave(draft.trim());
            }}
            className={clsx(inputClass, "pr-9 font-mono")}
          />
          <button
            type="button"
            onClick={() => setShow((s) => !s)}
            aria-label={show ? "Hide key" : "Show key"}
            className="absolute top-1/2 right-1.5 -translate-y-1/2 rounded p-1 text-faint hover:text-fg"
          >
            {show ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
          </button>
        </div>
        <Button onClick={() => void test()} loading={testing} disabled={!draft.trim()}>
          Test
        </Button>
        <Button variant="primary" disabled={!dirty} onClick={() => void onSave(draft.trim())}>
          Save
        </Button>
      </div>
      {result && (
        <div className={clsx("rounded-lg px-3 py-2 text-[12.5px]", result.ok ? "bg-ok-soft text-ok" : "bg-danger-soft text-danger")}>
          {result.text}
        </div>
      )}
      {dirty && <p className="text-[12px] text-warn">Not saved yet. Press Save or Enter to keep this key.</p>}
    </div>
  );
}

/** How Ask treats images and voice messages with this model, in one plain sentence. */
function attachmentHint(m: LlmModelInfo): string {
  const image = m.inputModalities?.includes("image");
  const audio = m.inputModalities?.includes("audio");
  if (image && audio) return "It can look at images and listen to voice messages you attach in Ask.";
  const parts = [
    image ? "It looks at images you attach in Ask" : "Images you attach in Ask are described to it by another model",
    audio ? "and listens to voice messages." : "and voice messages are transcribed on this computer first.",
  ];
  return parts.join(" ");
}

function LlmPicker({ value, onChange }: { value: string; onChange: (id: string) => void }) {
  const models = useLlmModels((s) => s.models);
  const error = useLlmModels((s) => s.error);
  const load = useLlmModels((s) => s.load);
  const [filter, setFilter] = useState("");
  const [custom, setCustom] = useState("");
  // The full catalogue is for people who want something other than the quick picks.
  const [browsing, setBrowsing] = useState(() => !QUICK_PICKS.includes(value));
  useEffect(() => load(), [load]);

  const visible = useMemo(() => filterLlmModels(models ?? [], filter), [models, filter]);

  const byId = (id: string) => models?.find((m) => m.id === id);

  return (
    <div className="space-y-2.5">
      <div className="flex flex-wrap gap-1.5">
        {QUICK_PICKS.map((id) => {
          const m = byId(id);
          return (
            <button
              key={id}
              type="button"
              aria-pressed={value === id}
              onClick={() => onChange(id)}
              className={clsx(
                "flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12.5px] transition-colors",
                value === id ? "border-accent bg-accent-soft text-accent" : "border-line hover:border-line-strong",
              )}
            >
              {value === id && <Check className="size-3.5" />}
              <span className="font-medium">{m?.name ?? id}</span>
            </button>
          );
        })}
      </div>

      {byId(value) && <p className="text-[11.5px] text-faint">{attachmentHint(byId(value)!)}</p>}

      {!browsing ? (
        <button type="button" className="text-[12.5px] font-medium text-accent hover:underline" onClick={() => setBrowsing(true)}>
          Choose another model…
        </button>
      ) : (
        <>
          <div className="overflow-hidden rounded-lg border border-line">
            <div className="relative border-b border-line">
              <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-faint" />
              <input
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
                placeholder="Search OpenRouter models…"
                aria-label="Search language models"
                className="h-8 w-full bg-transparent pr-2.5 pl-8 text-[13px] outline-none placeholder:text-faint"
              />
            </div>
            <div className="max-h-56 overflow-y-auto" role="listbox" aria-label="Language models">
              {models == null ? (
                <div className="flex justify-center py-5">
                  <Spinner />
                </div>
              ) : error ? (
                <div className="flex items-center justify-between gap-3 px-3 py-3 text-[12.5px] text-danger">
                  <span>Couldn't load the model list: {error}</span>
                  <Button size="sm" icon={<RefreshCw className="size-3" />} onClick={() => load(true)}>
                    Retry
                  </Button>
                </div>
              ) : visible.length === 0 ? (
                <div className="px-3 py-4 text-center text-[12.5px] text-muted">No models match.</div>
              ) : (
                visible.map((m) => (
                  <button
                    key={m.id}
                    type="button"
                    role="option"
                    aria-selected={m.id === value}
                    onClick={() => onChange(m.id)}
                    className={clsx(
                      "flex w-full items-center gap-3 px-3 py-1.5 text-left text-[12.5px]",
                      m.id === value ? "bg-accent-soft" : "hover:bg-hover",
                    )}
                  >
                    <Check className={clsx("size-3.5 shrink-0 text-accent", m.id !== value && "invisible")} />
                    <span className="min-w-0 flex-1">
                      <span className="flex items-center gap-1.5">
                        <span className="truncate font-medium">{m.name}</span>
                        {m.inputModalities?.includes("image") && (
                          <ImageIcon className="size-3 shrink-0 text-faint" aria-label="Accepts images" />
                        )}
                        {m.inputModalities?.includes("audio") && (
                          <AudioLines className="size-3 shrink-0 text-faint" aria-label="Accepts audio" />
                        )}
                      </span>
                      <span className="block truncate font-mono text-[11px] text-faint">{m.id}</span>
                    </span>
                    <span className="shrink-0 text-right text-[11.5px] text-muted tabular-nums">
                      {formatPrice(m.promptPrice)} / {formatPrice(m.completionPrice)}
                      <span className="block text-[10.5px] text-faint">in / out per 1M</span>
                    </span>
                  </button>
                ))
              )}
            </div>
          </div>
          <div className="flex items-center gap-2">
            <input
              value={custom}
              onChange={(e) => setCustom(e.target.value)}
              placeholder="…or type any model id, e.g. vendor/model-name"
              aria-label="Custom model id"
              spellCheck={false}
              onKeyDown={(e) => {
                if (e.key === "Enter" && custom.trim()) {
                  onChange(custom.trim());
                  setCustom("");
                }
              }}
              className={clsx(inputClass, "font-mono")}
            />
            <Button
              disabled={!custom.trim()}
              onClick={() => {
                onChange(custom.trim());
                setCustom("");
              }}
            >
              Use
            </Button>
          </div>
          <div className="text-[12px] text-muted">
            Current: <span className="font-mono">{value}</span>
          </div>
        </>
      )}
    </div>
  );
}

function TextSetting({
  id,
  value,
  onSave,
  placeholder,
  type = "text",
  min,
  max,
  className,
}: {
  id: string;
  value: string;
  onSave: (v: string) => void;
  placeholder?: string;
  type?: "text" | "number";
  min?: number;
  max?: number;
  className?: string;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const commit = () => {
    if (draft.trim() !== value) onSave(draft.trim());
  };
  return (
    <input
      id={id}
      type={type}
      min={min}
      max={max}
      value={draft}
      placeholder={placeholder}
      spellCheck={false}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") commit();
      }}
      className={clsx(inputClass, className)}
    />
  );
}

/** Voices the user named and asked to remember, with rename and forget. */
function SavedVoices() {
  const [profiles, setProfiles] = useState<SpeakerProfile[] | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [forget, setForget] = useState<SpeakerProfile | null>(null);
  const load = () => void api.listSpeakerProfiles().then(setProfiles, () => setProfiles([]));
  useEffect(load, []);
  if (!profiles) return <Spinner className="size-4" />;
  if (!profiles.length)
    return <p className="text-[12.5px] text-faint">None yet. Name a speaker in a transcript and keep “Remember this voice” on.</p>;
  return (
    <ul className="w-full divide-y divide-line rounded-lg border border-line">
      {profiles.map((p) => (
        <li key={p.id} className="flex items-center gap-2 px-3 py-1.5 text-[13px]">
          {editing === p.id ? (
            <TextSetting
              id={`voice-${p.id}`}
              value={p.name}
              onSave={(name) => {
                setEditing(null);
                if (name) void attempt("Couldn't rename the voice", () => api.renameSpeakerProfile(p.id, name)).then(load);
              }}
              className="h-7 flex-1 font-fa"
            />
          ) : (
            <span dir="auto" className="min-w-0 flex-1 truncate font-fa">
              {p.name}
            </span>
          )}
          <span className="shrink-0 text-[12px] text-faint">{p.recordingCount === 1 ? "1 recording" : `${p.recordingCount} recordings`}</span>
          <IconButton label={`Rename ${p.name}`} size="xs" onClick={() => setEditing(editing === p.id ? null : p.id)}>
            <Pencil className="size-3.5" />
          </IconButton>
          <IconButton label={`Forget ${p.name}`} size="xs" variant="danger-ghost" onClick={() => setForget(p)}>
            <Trash2 className="size-3.5" />
          </IconButton>
        </li>
      ))}
      <ConfirmDialog
        open={!!forget}
        title={`Forget ${forget?.name ?? ""}?`}
        message="Speakers named automatically from this voice become unnamed again. Names you typed yourself stay."
        confirmLabel="Forget voice"
        danger
        onConfirm={() => {
          const p = forget;
          setForget(null);
          if (p) void attempt("Couldn't forget the voice", () => api.deleteSpeakerProfile(p.id)).then(load);
        }}
        onCancel={() => setForget(null)}
      />
    </ul>
  );
}

function updateLine(s: UpdateStatus): string {
  const a = s.available;
  switch (s.state) {
    case "checking":
      return "Checking for updates…";
    case "downloading":
      return `Downloading build ${a?.build ?? ""}: ${formatBytes(s.doneBytes)} of ${formatBytes(s.totalBytes)}`;
    case "ready": {
      if (!a) return "An update is ready.";
      const ready = a.downloadBytes > 0 ? `Build ${a.build} is ready (${formatBytes(a.downloadBytes)} downloaded).` : `Build ${a.build} is ready.`;
      return s.error ? `${ready} The last check failed: ${s.error}` : ready;
    }
    case "offline":
      return "Offline.";
    case "manual":
      return `Build ${a?.build ?? ""} is available, but this installation can't update itself. Download the installer to update.`;
    case "upToDate":
      return "You're up to date.";
    case "error":
      return `Couldn't check for updates: ${s.error ?? "unknown error"}`;
    default:
      return s.lastChecked ? "" : "Not checked yet.";
  }
}

function UpdatesSection({ settings, update }: { settings: Settings; update: (p: Partial<Settings>) => Promise<boolean> }) {
  const status = useUpdates((s) => s.status);
  const check = useUpdates((s) => s.check);
  const install = useUpdates((s) => s.install);
  const system = useSettings((s) => s.system);
  if (!status) return null;
  const version = system?.appVersion ?? "";
  if (!status.supported) {
    return (
      <Section title="Updates">
        <Row label={`Version ${version}`} description="This is a development build. It doesn't update itself." >
          <span />
        </Row>
      </Section>
    );
  }
  const busy = status.state === "checking" || status.state === "downloading";
  // Only while it matters: a newer build in use means the rollback is history.
  const rolledBack = status.rolledBack.filter((b) => b > (status.build ?? 0)).at(-1);
  const channel = (settings.updateChannel || status.channel || "stable") as UpdateChannel;
  const native = status.nativeBuild != null && status.nativeBuild !== status.build ? ` (app core ${status.nativeBuild})` : "";
  return (
    <Section title="Updates" description="Updates download in the background. Most only replace the interface, a few hundred KB.">
      <Row
        label={`Version ${version} · build ${status.build ?? "?"}${native}`}
        description={
          <span aria-live="polite">
            {rolledBack != null && (
              <span className="block text-warn">
                Build {rolledBack} didn't start and was rolled back. It won't be offered again; a later build will be.
              </span>
            )}
            {updateLine(status)}
            {status.available && status.state !== "downloading" && (
              <>
                {" "}
                <button type="button" className="text-accent hover:underline" onClick={() => void openExternal(status.available!.notesUrl)}>
                  What's new
                </button>
              </>
            )}
          </span>
        }
      >
        <div className="flex gap-2">
          {status.state === "ready" && (
            <Button variant="primary" onClick={() => void install()}>
              {status.available?.restart ? "Restart to update" : "Reload to update"}
            </Button>
          )}
          {status.state === "manual" && status.manualUrl && (
            <Button variant="primary" onClick={() => void openExternal(status.manualUrl!)}>
              Download
            </Button>
          )}
          <Button icon={<RefreshCw className="size-3.5" />} loading={busy} disabled={busy} onClick={() => void check()}>
            Check now
          </Button>
        </div>
      </Row>
      <Row label="Update automatically" description="Check every few hours and download updates. They install when you restart or reload.">
        <Switch label="Update automatically" checked={settings.autoUpdate} onChange={(autoUpdate) => void update({ autoUpdate })} />
      </Row>
      <Row label="Channel" description="Nightly builds have the newest changes and may be less stable.">
        <Segmented<UpdateChannel>
          label="Update channel"
          value={channel}
          onChange={(updateChannel) => void update({ updateChannel })}
          options={[
            { value: "stable", label: "Stable" },
            { value: "nightly", label: "Nightly" },
          ]}
        />
      </Row>
    </Section>
  );
}

function speechModelsSummary(models: { name: string; status: string }[]): string {
  const ready = models.filter((m) => m.status === "ready").map((m) => m.name);
  return ready.length ? `Installed: ${ready.join(", ")}.` : "None installed yet. Install one to transcribe recordings.";
}

export function SettingsView() {
  const settings = useSettings((s) => s.settings);
  const system = useSettings((s) => s.system);
  const patch = useSettings((s) => s.patch);
  const models = useModels((s) => s.models);
  const navigate = useApp((s) => s.navigate);
  const estimates = useHardware((s) => s.report?.estimates ?? null);
  const speakerModels = useModels((s) => s.speakerModels);
  const [saving, setSaving] = useState(false);
  const [savedAt, setSavedAt] = useState<number | null>(null);

  if (!settings) {
    return (
      <div className="flex h-full items-center justify-center">
        <Spinner />
      </div>
    );
  }

  const update = async (partial: Partial<Settings>) => {
    setSaving(true);
    const ok = await patch(partial);
    setSaving(false);
    if (ok) setSavedAt(Date.now());
    return ok;
  };

  const gpuUsable = !system || (system.gpuBackend !== "none" && system.gpuAvailable);
  const installedForLanguage = rankModels(
    models.filter((m) => m.status === "ready"),
    settings.transcriptionLanguage,
    null,
  ).map((r) => r.model);
  const autoModel = resolveDefaultModel(models, { ...settings, defaultModelId: "" }, estimates);
  // shown for both providers: semantic search needs the key even with a local agent
  const apiKeyRow = (
    <Row
      label="OpenRouter API key"
      htmlFor="api-key"
      stacked
      description={
        <>
          {settings.aiProvider === "agent" && "Optional: only semantic search uses it, because agents can't do that. "}
          Stored on this computer only.{" "}
          <button
            type="button"
            className="text-accent hover:underline"
            onClick={() => openExternal("https://openrouter.ai/keys").catch((e) => toast.error("Couldn't open the link", e))}
          >
            Get a key
          </button>
        </>
      }
    >
      <ApiKeyField
        value={settings.openrouterApiKey}
        onSave={async (v) => {
          const ok = await update({ openrouterApiKey: v });
          if (!ok) return ok;
          toast.success(v ? "API key saved" : "API key removed");
          // came here from an "Add API key" prompt: go back to what they were doing
          const back = useApp.getState().returnFromSettings;
          if (v && back) useApp.getState().navigate(back);
          return ok;
        }}
      />
    </Row>
  );

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center border-b border-line px-6 py-3.5">
        <div className="mr-auto">
          <h1 className="text-[17px] font-semibold">Settings</h1>
          <p className="text-[12.5px] text-muted">Changes save as you make them. The API key saves when you press Save.</p>
        </div>
        <span className="flex items-center gap-1.5 text-[12px] text-faint" aria-live="polite">
          {saving ? (
            <>
              <Loader2 className="size-3.5 animate-spin" /> Saving…
            </>
          ) : savedAt ? (
            <>
              <Check className="size-3.5 text-ok" /> Saved
            </>
          ) : null}
        </span>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-3xl space-y-5 p-6">
          <Section id="transcription" title="Transcription" description="Speech models run on this computer, so recordings never leave it to be transcribed.">
            <Row label="Language" htmlFor="settings-language" description="The language your recordings are in. Models are ranked for it.">
              <LanguageSelect id="settings-language" align="end" />
            </Row>
            <Row label="Speech models" description={speechModelsSummary(models)}>
              <Button onClick={() => navigate({ name: "models" })}>Open speech models</Button>
            </Row>
            <Row
              label="Default speech model"
              htmlFor="default-model"
              description="Used for new transcriptions and voice messages in this language. “Automatic” picks the most accurate installed model that runs faster than real time here."
            >
              <SelectMenu
                id="default-model"
                align="end"
                ariaLabel="Default speech model"
                value={installedForLanguage.some((m) => m.id === settings.defaultModelId) ? settings.defaultModelId : ""}
                onChange={(defaultModelId) => void update({ defaultModelId })}
                options={[
                  {
                    value: "",
                    label: `Automatic${autoModel ? ` (${autoModel.name})` : ` (no ${languageName(settings.transcriptionLanguage)} model installed)`}`,
                  },
                  ...installedForLanguage.map((m) => ({
                    value: m.id,
                    label: m.name,
                    group: `Installed · ${languageName(settings.transcriptionLanguage)}`,
                  })),
                ]}
              />
            </Row>
            <Row
              label="Use GPU"
              description={
                gpuUsable ? (
                  "Much faster for Whisper models (Taraneh, large-v3, turbo, kotoba)."
                ) : (
                  <span className="flex items-center gap-1.5">
                    <Badge tone="warn">No usable GPU</Badge> Transcription runs on the CPU.
                  </span>
                )
              }
            >
              <Switch label="Use GPU" checked={settings.useGpu && gpuUsable} disabled={!gpuUsable} onChange={(useGpu) => void update({ useGpu })} />
            </Row>
            <Row label="Persian digits" description="Write spoken numbers as digits in Persian transcripts.">
              <Switch label="Persian digits" checked={settings.persianDigits} onChange={(persianDigits) => void update({ persianDigits })} />
            </Row>
            <Row label="Precise word timings" description="More accurate karaoke highlighting with Whisper; transcription is slower.">
              <Switch
                label="Precise word timings"
                checked={settings.preciseWordTimings}
                onChange={(preciseWordTimings) => void update({ preciseWordTimings })}
              />
            </Row>
          </Section>

          <Section
            title="AI features"
            description={
              settings.aiProvider === "agent"
                ? "Summaries, chapters, topics, Ask and Docs run through a coding agent on this computer. It sends transcript text, plus any images or voice messages you attach in Ask (as sound only to agents that take audio), to its own provider."
                : "Summaries, chapters, topics, Ask and Docs use OpenRouter. It receives transcript text, plus any images or voice messages you attach in Ask."
            }
          >
            <AiProviderRow settings={settings} update={update} />
            {settings.aiProvider === "agent" ? (
              <>
                <AgentRows settings={settings} update={update} />
                {apiKeyRow}
              </>
            ) : (
              <>
                {apiKeyRow}
                <Row label="Language model" stacked description="The recommended models are cheap and work well for summaries and questions.">
                  <LlmPicker value={settings.llmModel} onChange={(llmModel) => void update({ llmModel })} />
                </Row>
              </>
            )}
            <Row
              label="Reasoning effort"
              description={
                settings.aiProvider === "agent"
                  ? "How long the agent thinks before answering, for agents that offer the choice. Default leaves it to the agent."
                  : "How long reasoning models think before answering. Higher is slower and costs more; Default leaves it to the model."
              }
            >
              <Segmented<LlmEffort>
                label="Reasoning effort"
                value={settings.llmEffort}
                onChange={(llmEffort) => void update({ llmEffort })}
                options={EFFORTS}
              />
            </Row>
            <Row label="AI output language" description="“Auto” answers in the language of the recording.">
              <Segmented<AiLanguage>
                label="AI output language"
                value={settings.aiLanguage}
                onChange={(aiLanguage) => void update({ aiLanguage })}
                options={[
                  { value: "auto", label: "Auto" },
                  { value: "en", label: "English" },
                  { value: "fa", label: "فارسی" },
                ]}
              />
            </Row>
            <Row label="Analyze automatically" description="Run AI analysis as soon as a transcription finishes.">
              <Switch
                label="Analyze automatically"
                checked={settings.autoAnalyze}
                onChange={(autoAnalyze) => void update({ autoAnalyze })}
              />
            </Row>
            <Row
              id="auto-add-tasks"
              label="Add action items to Tasks"
              description="Put the assignments, readings and other to-dos an analysis finds straight on your task list. Otherwise you pick them from a recording's Summary."
            >
              <Switch
                label="Add action items to Tasks"
                checked={settings.autoAddTasks}
                onChange={(autoAddTasks) => void update({ autoAddTasks })}
              />
            </Row>
          </Section>

          <McpSection settings={settings} update={update} />

          <Section
            title="Speakers"
            description="Who speaks when, found on this computer from the voices in a recording. Needs a speaker model (Settings → Speech models)."
          >
            <Row label="Detect speakers after transcribing" description="Adds a few seconds per hour of audio. You can also detect them later from the transcript.">
              <Switch
                label="Detect speakers after transcribing"
                checked={settings.detectSpeakers}
                onChange={(detectSpeakers) => void update({ detectSpeakers })}
              />
            </Row>
            {speakerModels.length > 1 && (
              <Row label="Speaker model" htmlFor="speaker-model">
                <SelectMenu
                  id="speaker-model"
                  align="end"
                  ariaLabel="Speaker model"
                  value={settings.speakerModelId}
                  onChange={(speakerModelId) => void update({ speakerModelId })}
                  options={speakerModels.map((m) => ({ value: m.id, label: `${m.name}${m.status === "ready" ? "" : " (not installed)"}` }))}
                />
              </Row>
            )}
            <Row label="Saved voices" description="People you named. They are recognized in other recordings and can be asked about in Ask your library.">
              <SavedVoices />
            </Row>
          </Section>

          <Section title="Library">
            <Row label="Copy imported files into the library" description="Keeps recordings playable even if you move or delete the originals.">
              <Switch
                label="Copy imported files into the library"
                checked={settings.copyIntoLibrary}
                onChange={(copyIntoLibrary) => void update({ copyIntoLibrary })}
              />
            </Row>
          </Section>

          <Section
            id="privacy"
            title="Privacy"
            description="Anonymous and on by default. Never includes recordings, transcripts, notes, titles, file names, search text or keys."
          >
            <Row
              label="Share anonymous usage statistics"
              description="Counts of app opens, which models, languages and file formats are used, recording lengths and speeds, and this computer's CPU, memory and GPU (so we know which models people can run). Helps decide what to improve."
            >
              <Switch
                label="Share anonymous usage statistics"
                checked={settings.analyticsEnabled}
                onChange={(analyticsEnabled) => {
                  // an explicit choice here counts as consent for the hardware profile
                  useApp.getState().markStatsChoice();
                  void update({ analyticsEnabled });
                }}
              />
            </Row>
            <Row
              label="Send crash reports"
              description="Error details and crash dumps with personal paths removed. Turning it back on takes effect after a restart."
            >
              <Switch
                label="Send crash reports"
                checked={settings.crashReportsEnabled}
                onChange={(crashReportsEnabled) => void update({ crashReportsEnabled })}
              />
            </Row>
          </Section>

          <UpdatesSection settings={settings} update={update} />

          <Section title="Appearance">
            <Row label="Theme">
              <Segmented<Theme>
                label="Theme"
                value={settings.theme}
                onChange={(theme) => void update({ theme })}
                options={[
                  { value: "system", label: "System" },
                  { value: "light", label: "Light" },
                  { value: "dark", label: "Dark" },
                ]}
              />
            </Row>
          </Section>

          <Section title="Advanced" description="Rarely needed. The defaults work for most people." collapsible>
            <Row label="CPU threads" htmlFor="threads" description={`0 = automatic${system ? ` (this computer has ${system.cpuCores} cores)` : ""}.`}>
              <TextSetting
                id="threads"
                type="number"
                min={0}
                max={256}
                value={String(settings.threads)}
                onSave={(v) => {
                  const n = Math.round(Number(v));
                  if (!Number.isFinite(n) || n < 0) {
                    toast.error("Threads must be 0 or a positive number");
                    return;
                  }
                  void update({ threads: n });
                }}
                className="w-24 text-right tabular-nums"
              />
            </Row>
            <Row label="Whisper model format" description="Applies when converting Taraneh-WLarge. q8_0 is smaller and faster; f16 is marginally more accurate.">
              <Segmented<WhisperQuant>
                label="Whisper model format"
                value={settings.whisperQuant}
                onChange={(whisperQuant) => void update({ whisperQuant })}
                options={[
                  { value: "q8_0", label: "q8_0 · smaller" },
                  { value: "f16", label: "f16" },
                ]}
              />
            </Row>
            <Row label="Keep source weights" description="Keep the original safetensors after conversion (uses ~3 GB more disk).">
              <Switch
                label="Keep source weights"
                checked={settings.keepSourceWeights}
                onChange={(keepSourceWeights) => void update({ keepSourceWeights })}
              />
            </Row>
            <Row label="Embedding model" htmlFor="embedding-model" description="Used for semantic search. Needs an OpenRouter key. Changing it requires re-indexing.">
              <TextSetting
                id="embedding-model"
                value={settings.embeddingModel}
                placeholder="baai/bge-m3"
                onSave={(v) => void update({ embeddingModel: v || "baai/bge-m3" })}
                className="w-64 font-mono"
              />
            </Row>
          </Section>
        </div>
      </div>
    </div>
  );
}
