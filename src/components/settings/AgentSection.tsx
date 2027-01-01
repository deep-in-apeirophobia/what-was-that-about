// Settings → AI features with "Local agent" chosen: which coding agent runs the AI features,
// how it starts, a test, and its models. Onboarding reuses the detection, test and result parts.

import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import clsx from "clsx";
import { Check, Copy, LogIn, RefreshCw } from "lucide-react";
import { api } from "../../lib/api";
import { errorMessage } from "../../lib/errors";
import type { AgentPreset, AgentProbe, AgentSettings, AiProvider, PresetStatus, Settings } from "../../lib/types";
import { useApp } from "../../store/app";
import { toast } from "../../store/toasts";
import { Button, IconButton } from "../ui/Button";
import { SelectMenu } from "../ui/SelectMenu";
import { Badge, Segmented, Spinner, Switch, inputClass, textareaClass } from "../ui/misc";
import { Row } from "./Row";

type Update = (partial: Partial<Settings>) => Promise<boolean>;
type PresetId = PresetStatus["id"];

/** The presets in the order they are shown, with names to use before detection answers. */
export const PRESETS: { id: PresetId; name: string; experimental?: boolean }[] = [
  { id: "claude", name: "Claude Code" },
  { id: "codex", name: "Codex" },
  { id: "gemini", name: "Gemini CLI" },
  { id: "antigravity", name: "Antigravity", experimental: true },
];

export const presetName = (id: AgentPreset, statuses?: PresetStatus[] | null): string =>
  id === "custom" ? "Custom agent" : (statuses?.find((s) => s.id === id)?.name ?? PRESETS.find((p) => p.id === id)?.name ?? "the agent");

// ---- arguments and environment as text --------------------------------------------------

/** Split a command line into arguments: spaces separate, double or single quotes group. */
export function splitArgs(text: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: string | null = null;
  let has = false;
  for (const ch of text) {
    if (quote) {
      if (ch === quote) quote = null;
      else cur += ch;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
      has = true;
    } else if (/\s/.test(ch)) {
      if (has || cur) out.push(cur);
      cur = "";
      has = false;
    } else {
      cur += ch;
    }
  }
  if (has || cur) out.push(cur);
  return out;
}

function quoteArg(a: string): string {
  if (a !== "" && !/[\s"']/.test(a)) return a;
  if (!a.includes('"')) return `"${a}"`;
  if (!a.includes("'")) return `'${a}'`;
  // both kinds: each double quote in single quotes, the rest in double quotes
  return a
    .split(/("+)/)
    .filter(Boolean)
    .map((part) => (part.startsWith('"') ? `'${part}'` : `"${part}"`))
    .join("");
}

/** The reverse of `splitArgs`, quoting arguments that need it. */
export const joinArgs = (args: string[]): string => args.map(quoteArg).join(" ");

/** `NAME=value` lines → pairs; `bad` lists the lines that aren't in that form. */
export function parseEnv(text: string): { env: [string, string][]; bad: string[] } {
  const env: [string, string][] = [];
  const bad: string[] = [];
  for (const raw of text.split("\n")) {
    const line = raw.trim();
    if (!line || line.startsWith("#")) continue;
    const eq = line.indexOf("=");
    const name = eq > 0 ? line.slice(0, eq).trim() : "";
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) bad.push(line);
    else env.push([name, line.slice(eq + 1)]);
  }
  return { env, bad };
}

export const formatEnv = (env: [string, string][]): string => env.map(([k, v]) => `${k}=${v}`).join("\n");

// ---- detection and testing ---------------------------------------------------------------

/** `detect_agents`, run on mount and again with `refresh`. */
export function useAgentDetection() {
  const [statuses, setStatuses] = useState<PresetStatus[] | null>(null);
  const [checking, setChecking] = useState(false);
  const refresh = useCallback(async () => {
    setChecking(true);
    try {
      setStatuses(await api.detectAgents());
    } catch (e) {
      console.error("detect_agents", e);
      setStatuses((s) => s ?? []);
    } finally {
      setChecking(false);
    }
  }, []);
  useEffect(() => void refresh(), [refresh]);
  return { statuses, checking, refresh };
}

/** What makes two agent settings start the same process (the model is set per session). */
const launchKey = (a: AgentSettings) => JSON.stringify([a.preset, a.command, a.args, a.env, a.allowNpx]);

/**
 * Test an agent and sign in to it. A result is kept only while the settings it was made with
 * stay the same. `ensureSaved` runs before signing in, which acts on the saved agent.
 */
export function useAgentProbe(agent: AgentSettings, ensureSaved?: () => Promise<boolean>) {
  const [result, setResult] = useState<{ key: string; probe: AgentProbe } | null>(null);
  const [testing, setTesting] = useState(false);
  const [signingIn, setSigningIn] = useState<string | null>(null);
  const key = launchKey(agent);
  // the settings on screen now; null once the section is gone (another page or provider)
  const current = useRef<string | null>(key);
  useEffect(() => {
    current.current = key;
    return () => {
      current.current = null;
    };
  }, [key]);
  /** Whether `agent` as it was when this render's `test` started is still what is set. */
  const isCurrent = () => current.current === key;

  // numbers each test; only the latest one shows its result (a manual test can still be
  // running when signing in starts another)
  const lastTest = useRef(0);

  const test = async (): Promise<AgentProbe> => {
    const run = ++lastTest.current;
    setTesting(true);
    let probe: AgentProbe;
    try {
      probe = await api.probeAgent(agent);
    } catch (e) {
      probe = { ok: false, info: null, errorKind: "other", message: errorMessage(e), hint: null, replyMs: null };
    }
    if (run === lastTest.current) {
      setResult({ key, probe });
      setTesting(false);
    }
    return probe;
  };

  const signIn = async (methodId: string) => {
    setSigningIn(methodId);
    try {
      if (ensureSaved && !(await ensureSaved())) return;
      await api.authenticateAgent(methodId);
      // the agent was replaced while signing in: its test would push out the new one's
      if (!isCurrent()) return;
      await test();
    } catch (e) {
      toast.error("Couldn't sign in", e);
    } finally {
      setSigningIn(null);
    }
  };

  const probe = result?.key === key ? result.probe : null;
  return { probe, testing, signingIn, test, signIn, isCurrent };
}

// ---- small pieces ------------------------------------------------------------------------

function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <IconButton
      label={copied ? "Copied" : "Copy"}
      size="xs"
      onClick={() =>
        navigator.clipboard
          .writeText(text)
          .then(() => {
            setCopied(true);
            setTimeout(() => setCopied(false), 1500);
          })
          .catch((e) => toast.error("Couldn't copy", e))
      }
    >
      {copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
    </IconButton>
  );
}

const looksLikeCommand = (s: string) => /^(npm|npx|pnpm|bun|brew|winget|scoop|curl|pip|uv|claude|codex|gemini|antigravity)\s/.test(s.trim());

/** Hint text from the agent side: `backticked` parts become code with a Copy button; a bare command does too. */
export function HintText({ text }: { text: string }) {
  if (!text.includes("`") && looksLikeCommand(text)) {
    return (
      <span className="inline-flex max-w-full items-center gap-1 align-middle">
        <code className="min-w-0 truncate rounded bg-sunken px-1.5 py-0.5 font-mono text-[12px] text-fg">{text.trim()}</code>
        <CopyButton text={text.trim()} />
      </span>
    );
  }
  const parts = text.split("`");
  return (
    <>
      {parts.map((p, i) =>
        i % 2 === 1 ? (
          <span key={i} className="inline-flex max-w-full items-center gap-0.5 align-middle">
            <code className="min-w-0 truncate rounded bg-sunken px-1.5 py-0.5 font-mono text-[12px] text-fg">{p}</code>
            <CopyButton text={p} />
          </span>
        ) : (
          <span key={i}>{p}</span>
        ),
      )}
    </>
  );
}

function Notice({ tone, children }: { tone: "ok" | "warn" | "danger" | "info"; children: ReactNode }) {
  return (
    <div
      role="status"
      className={clsx(
        "space-y-1.5 rounded-lg px-3 py-2 text-[12.5px] leading-relaxed",
        tone === "ok" && "bg-ok-soft text-ok",
        tone === "warn" && "bg-warn-soft text-warn",
        tone === "danger" && "bg-danger-soft text-danger",
        tone === "info" && "bg-sunken/70 text-muted",
      )}
    >
      {children}
    </div>
  );
}

const FALLBACK_MESSAGES: Record<NonNullable<AgentProbe["errorKind"]>, string> = {
  missing: "The agent isn't installed.",
  auth: "Sign in to the agent first, then press Test again.",
  crashed: "The agent stopped unexpectedly.",
  timeout: "The agent didn't respond. Details are in the log.",
  other: "The agent couldn't be started.",
};

/**
 * What a failed test says. `message` is the backend's error text ("agent not installed: <hint>",
 * "agent timed out: initialize"), which is made for logs and toasts: show the hint on its own for
 * a missing agent or a needed sign-in, and plain words for a crash or a timeout.
 */
export function probeMessage(p: AgentProbe): string {
  const kind = p.errorKind ?? "other";
  if ((kind === "missing" || kind === "auth") && p.hint) return p.hint;
  if (kind === "crashed" || kind === "timeout") return FALLBACK_MESSAGES[kind];
  return p.message || FALLBACK_MESSAGES[kind];
}

/** One line about a working agent: "Claude Code 0.118 · ready · images: yes". */
export function readyLine(p: AgentProbe): string {
  const info = p.info;
  const parts = [info ? `${info.name}${info.version ? ` ${info.version}` : ""}` : "Agent", "ready", `images: ${info?.image ? "yes" : "no"}`];
  if (p.replyMs != null) parts.push(`answered in ${(p.replyMs / 1000).toFixed(1)} s`);
  return parts.join(" · ");
}

/** The outcome of Test: ready, or what is wrong and what to do about it. */
export function ProbeResult({
  probe,
  signingIn,
  onSignIn,
}: {
  probe: AgentProbe;
  signingIn: string | null;
  onSignIn: (methodId: string) => void;
}) {
  if (probe.ok) return <Notice tone="ok">{readyLine(probe)}</Notice>;
  const kind = probe.errorKind ?? "other";
  const message = probeMessage(probe);
  // methods the app can run itself; the others mean "log in from a terminal", which the hint says
  // An API-key method needs the key passed along, which the app doesn't do (keys go under
  // Environment variables), so it gets no button either.
  const methods =
    kind === "auth" ? (probe.info?.authMethods ?? []).filter((m) => !m.terminal && !/api[-_ ]?key/i.test(`${m.id} ${m.name}`)) : [];
  return (
    <Notice tone={kind === "auth" ? "warn" : "danger"}>
      <div>
        <HintText text={message} />
      </div>
      {probe.hint && probe.hint !== message && (
        <div className="text-muted">
          <HintText text={probe.hint} />
        </div>
      )}
      {methods.length > 0 && (
        <div className="flex flex-wrap gap-2 pt-0.5">
          {methods.map((m) => (
            <Button
              key={m.id}
              size="sm"
              icon={<LogIn className="size-3.5" />}
              loading={signingIn === m.id}
              disabled={!!signingIn && signingIn !== m.id}
              title={m.description ?? undefined}
              onClick={() => onSignIn(m.id)}
            >
              {/^sign in|^log in/i.test(m.name) ? m.name : `Sign in: ${m.name}`}
            </Button>
          ))}
        </div>
      )}
    </Notice>
  );
}

function statusLine(id: AgentPreset, status: PresetStatus | undefined, statuses: PresetStatus[] | null): ReactNode {
  if (id === "custom") return "Any other ACP agent";
  if (!statuses) return "Checking…";
  if (status?.found) return <span title={status.found}>Found at {status.found}</span>;
  if (status?.npxAvailable) return "Not installed · can run with npx";
  return "Not installed";
}

function AgentCard({
  name,
  selected,
  onSelect,
  status,
  tone,
  experimental,
}: {
  name: string;
  selected: boolean;
  onSelect: () => void;
  status: ReactNode;
  tone: "ok" | "warn" | "muted";
  experimental?: boolean;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      onClick={onSelect}
      className={clsx(
        "flex min-w-0 flex-col gap-1 rounded-lg border px-3 py-2.5 text-left transition-[border-color,box-shadow]",
        selected ? "border-accent ring-3 ring-accent/15" : "border-line hover:border-line-strong",
      )}
    >
      <span className="flex items-center gap-1.5 text-[13px] font-medium">
        <span
          aria-hidden
          className={clsx("size-1.5 shrink-0 rounded-full", tone === "ok" ? "bg-ok" : tone === "warn" ? "bg-warn" : "bg-line-strong")}
        />
        {name}
        {experimental && <Badge className="ms-auto">Experimental</Badge>}
      </span>
      <span className="truncate text-[12px] text-muted">{status}</span>
    </button>
  );
}

/** Text field that saves on Enter or when it loses focus. */
function CommitInput({
  id,
  value,
  onCommit,
  placeholder,
  mono,
}: {
  id: string;
  value: string;
  onCommit: (v: string) => void;
  placeholder?: string;
  mono?: boolean;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const commit = () => {
    if (draft !== value) onCommit(draft);
  };
  return (
    <input
      id={id}
      value={draft}
      placeholder={placeholder}
      spellCheck={false}
      autoComplete="off"
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") commit();
      }}
      className={clsx(inputClass, mono && "font-mono")}
    />
  );
}

function EnvField({ value, onCommit }: { value: [string, string][]; onCommit: (env: [string, string][]) => void }) {
  const formatted = formatEnv(value);
  const [draft, setDraft] = useState(formatted);
  const [bad, setBad] = useState<string[]>([]);
  // by contents: a save hands back an equal but new array, which mustn't wipe an edit
  useEffect(() => setDraft(formatted), [formatted]);
  return (
    <div className="space-y-1.5">
      <textarea
        id="agent-env"
        rows={2}
        value={draft}
        spellCheck={false}
        autoComplete="off"
        placeholder="NAME=value, one per line"
        onChange={(e) => {
          setDraft(e.target.value);
          setBad([]);
        }}
        onBlur={() => {
          const parsed = parseEnv(draft);
          setBad(parsed.bad);
          if (!parsed.bad.length && formatEnv(parsed.env) !== formatEnv(value)) onCommit(parsed.env);
        }}
        className={clsx(textareaClass, "font-mono")}
      />
      {bad.length > 0 && <p className="text-[12px] text-warn">Not saved: each line needs the form NAME=value ({bad[0]}).</p>}
    </div>
  );
}

// ---- the rows ------------------------------------------------------------------------------

/** The provider switch at the top of AI features. */
export function AiProviderRow({ settings, update }: { settings: Settings; update: Update }) {
  return (
    <Row
      id="ai-provider"
      label="AI provider"
      description="OpenRouter runs the AI features with your key. A local agent uses a coding agent you have installed and signed in to."
    >
      <Segmented<AiProvider>
        label="AI provider"
        value={settings.aiProvider}
        onChange={(aiProvider) => void update({ aiProvider })}
        options={[
          { value: "openrouter", label: "OpenRouter" },
          { value: "agent", label: "Local agent" },
        ]}
      />
    </Row>
  );
}

/** The rows shown in place of the OpenRouter key and model picker when the provider is a local agent. */
export function AgentRows({ settings, update }: { settings: Settings; update: Update }) {
  const agent = settings.agent;
  const { statuses, checking, refresh } = useAgentDetection();
  const { probe, testing, signingIn, test, signIn, isCurrent } = useAgentProbe(agent);
  const setAgent = (partial: Partial<AgentSettings>) => update({ agent: { ...agent, ...partial } });

  const status = statuses?.find((s) => s.id === agent.preset);
  const name = presetName(agent.preset, statuses);
  const isPreset = agent.preset !== "" && agent.preset !== "custom";
  const missing = isPreset && !!statuses && !status?.found && !(agent.allowNpx && status?.npxAvailable);
  const showNpx = isPreset && !!status && !status.found && status.npxAvailable;
  const canTest = agent.preset === "custom" ? !!agent.command.trim() : isPreset;

  const models = probe?.ok ? (probe.info?.models ?? []) : [];
  const modelOptions = [
    { value: "", label: "Agent default" },
    ...models.map((m) => ({ value: m.id, label: m.name || m.id })),
    // keep a saved choice visible before the agent has been tested again
    ...(agent.model && !models.some((m) => m.id === agent.model) ? [{ value: agent.model, label: agent.model }] : []),
  ];

  const runTest = async () => {
    const p = await test();
    const back = useApp.getState().returnFromSettings;
    // came here from a "Set up AI" prompt: offer the way back once the agent works (not for
    // one that was replaced while its test ran)
    if (p.ok && back && isCurrent()) toast.success(`${p.info?.name ?? name} is ready`, undefined, { label: "Go back", onClick: () => useApp.getState().navigate(back) });
  };

  return (
    <>
      <Row
        id="agent-preset"
        label="Agent"
        stacked
        description={
          <span className="flex items-center gap-1.5">
            Coding agents that speak the Agent Client Protocol (ACP). Use one you are already signed in to.
            <button
              type="button"
              onClick={() => void refresh()}
              disabled={checking}
              className="inline-flex items-center gap-1 text-accent hover:underline disabled:opacity-50"
            >
              <RefreshCw className={clsx("size-3", checking && "animate-spin")} /> Check again
            </button>
          </span>
        }
      >
        <div role="radiogroup" aria-label="Agent" className="grid grid-cols-2 gap-2 sm:grid-cols-3">
          {[...PRESETS.map((p) => ({ ...p, name: presetName(p.id, statuses) })), { id: "custom" as const, name: "Custom", experimental: false }].map((p) => {
            const st = statuses?.find((s) => s.id === p.id);
            return (
              <AgentCard
                key={p.id}
                name={p.name}
                experimental={p.experimental}
                selected={agent.preset === p.id}
                status={statusLine(p.id, st, statuses)}
                tone={p.id === "custom" ? "muted" : st?.found ? "ok" : st?.npxAvailable ? "warn" : "muted"}
                onSelect={() => {
                  if (agent.preset !== p.id) void setAgent({ preset: p.id, model: "", allowNpx: false });
                }}
              />
            );
          })}
        </div>
        {missing && status && (
          <Notice tone="info">
            {/* the hint names the agent and says how to install it (and about npx where it applies) */}
            <HintText text={status.installHint} />
          </Notice>
        )}
        {agent.preset === "" && <p className="text-[12.5px] text-warn">Pick an agent to use the AI features.</p>}
      </Row>

      {showNpx && (
        <Row label="Run with npx" description="Downloads the adapter from npm the first time. Needs Node.js 22 or newer.">
          <Switch label="Run with npx" checked={agent.allowNpx} onChange={(allowNpx) => void setAgent({ allowNpx })} />
        </Row>
      )}

      {agent.preset === "custom" && (
        <>
          <Row label="Program" htmlFor="agent-command" stacked description="The agent's program: a name on PATH or a full path.">
            <CommitInput id="agent-command" value={agent.command} placeholder="opencode" mono onCommit={(command) => void setAgent({ command: command.trim() })} />
          </Row>
          <Row label="Arguments" htmlFor="agent-args" stacked description="What starts it in ACP mode, for example “acp” for OpenCode (opencode acp) and Goose (goose acp).">
            <CommitInput id="agent-args" value={joinArgs(agent.args)} placeholder="acp" mono onCommit={(v) => void setAgent({ args: splitArgs(v) })} />
          </Row>
        </>
      )}

      {agent.preset !== "" && (
        <Row
          label="Check the agent"
          stacked
          description="Starts the agent and sends it one short prompt. The first start can take a while."
        >
          <div className="space-y-2">
            <Button onClick={() => void runTest()} loading={testing} disabled={!canTest}>
              {testing ? "Testing…" : "Test"}
            </Button>
            {probe && !testing && <ProbeResult probe={probe} signingIn={signingIn} onSignIn={(id) => void signIn(id)} />}
          </div>
        </Row>
      )}

      {agent.preset !== "" && (
        <Row
          label="Model"
          htmlFor="agent-model"
          description={
            probe?.ok
              ? models.length
                ? `The models ${probe.info?.name ?? name} offers.`
                : "This agent doesn't offer a choice of model."
              : "Press Test to list the agent's models."
          }
        >
          <SelectMenu id="agent-model" align="end" ariaLabel="Agent model" value={agent.model} onChange={(model) => void setAgent({ model })} options={modelOptions} />
        </Row>
      )}

      {agent.preset !== "" && (
        <Row
          label="Environment variables"
          htmlFor="agent-env"
          stacked
          description="Added to the agent's environment, one NAME=value per line. Stored in this app's settings file on this computer."
        >
          <EnvField value={agent.env} onCommit={(env) => void setAgent({ env })} />
        </Row>
      )}

      <Row label="What this means" stacked>
        <p className="text-[12.5px] leading-relaxed text-muted">
          The agent sends transcript text, notes, your questions and any images or voice messages you attach to its own provider (Anthropic, OpenAI,
          Google…) under your account, and may keep its own history files on this computer. The app turns down every request it makes
          to run a command, change a file or browse; what an agent does without asking (Codex reads files in its read-only mode) is up
          to its own settings. Agents are slower than OpenRouter, most of all for Fix transcript. Semantic search still needs an
          OpenRouter key.
        </p>
      </Row>
    </>
  );
}

/** Shown while detection runs, for callers that wait on it. */
export const DetectingAgents = () => (
  <div className="flex items-center gap-2 py-3 text-[12.5px] text-muted">
    <Spinner /> Looking for agents on this computer…
  </div>
);
