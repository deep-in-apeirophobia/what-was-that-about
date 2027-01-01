import { useEffect, useState } from "react";
import clsx from "clsx";
import { Check, Copy, Eye, EyeOff, RefreshCw } from "lucide-react";
import { api } from "../../lib/api";
import {
  MCP_CLIENTS,
  clientInfo,
  mcpUrl,
  snippet,
  type McpClient,
  type McpTransport,
} from "../../lib/mcpSnippets";
import type { McpSettings, McpStatus, Settings } from "../../lib/types";
import { useMcp } from "../../store/mcp";
import { useSettings } from "../../store/settings";
import { attempt, toast } from "../../store/toasts";
import { Button, IconButton } from "../ui/Button";
import { ConfirmDialog } from "../ui/Dialog";
import { Segmented, Switch, inputBaseClass } from "../ui/misc";
import {
  SettingsRow as Row,
  SettingsSection as Section,
} from "./SettingsLayout";

const MASK = "••••••••••••••••";

/** The status line under the main switch, and its tone. */
export function mcpStatusLine(
  status: McpStatus | null,
  mcp: McpSettings,
): { text: string; tone: "ok" | "warn" | "danger" | "off" } {
  if (!mcp.enabled) return { text: "Off. Nothing is listening.", tone: "off" };
  switch (status?.state) {
    case "listening": {
      const host = status.url
        ? status.url.replace(/^https?:\/\//, "").replace(/\/.*$/, "")
        : `127.0.0.1:${mcp.port}`;
      const n = status.recentRequests;
      const requests =
        n === 1
          ? "1 request in the last minute"
          : `${n} requests in the last minute`;
      return { text: `Listening on ${host} · ${requests}`, tone: "ok" };
    }
    case "portInUse":
      return {
        text:
          status.message ||
          `Port ${mcp.port} is used by another program. Pick another port.`,
        tone: "warn",
      };
    case "error":
      return {
        text: status.message || "The server couldn't start.",
        tone: "danger",
      };
    default:
      return { text: "Starting…", tone: "off" };
  }
}

async function copy(text: string, what: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    toast.success(`${what} copied`);
    return true;
  } catch (e) {
    toast.error("Couldn't copy", e);
    return false;
  }
}

function CopyButton({
  text,
  what,
  label = "Copy",
}: {
  text: string;
  what: string;
  label?: string;
}) {
  const [done, setDone] = useState(false);
  useEffect(() => {
    if (!done) return;
    const t = setTimeout(() => setDone(false), 1500);
    return () => clearTimeout(t);
  }, [done]);
  return (
    <Button
      size="sm"
      aria-label={`Copy ${what.toLowerCase()}`}
      icon={
        done ? (
          <Check className="size-3.5 text-ok" />
        ) : (
          <Copy className="size-3.5" />
        )
      }
      onClick={() => void copy(text, what).then(setDone)}
    >
      {label}
    </Button>
  );
}

function PortField({
  value,
  onSave,
}: {
  value: number;
  onSave: (port: number) => void;
}) {
  const [draft, setDraft] = useState(String(value));
  useEffect(() => setDraft(String(value)), [value]);
  const commit = () => {
    const n = Number(draft.trim());
    if (n === value) return;
    if (!Number.isInteger(n) || n < 1024 || n > 65535) {
      toast.error("The port must be a whole number from 1024 to 65535");
      setDraft(String(value));
      return;
    }
    onSave(n);
  };
  return (
    <input
      id="mcp-port"
      type="number"
      min={1024}
      max={65535}
      value={draft}
      spellCheck={false}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") commit();
      }}
      className={clsx(inputBaseClass, "w-24 text-right tabular-nums")}
    />
  );
}

function ClientPicker({
  mcp,
  exe,
  os,
  showToken,
  listening,
}: {
  mcp: McpSettings;
  exe: string;
  os: string;
  showToken: boolean;
  listening: boolean;
}) {
  const [client, setClient] = useState<McpClient>("claudeCode");
  const [chosen, setChosen] = useState<
    Partial<Record<McpClient, McpTransport>>
  >({});
  const info = clientInfo(client);
  const transport = chosen[client] ?? info.defaultTransport;
  const input = { exe, url: mcpUrl(mcp.port), token: mcp.token, os };
  const real = snippet(client, transport, input);
  const shown = showToken
    ? real
    : snippet(client, transport, { ...input, token: MASK });

  return (
    <div className="space-y-2.5">
      <div className="flex flex-wrap gap-1.5" role="group" aria-label="Client">
        {MCP_CLIENTS.map((c) => (
          <button
            key={c.id}
            type="button"
            aria-pressed={client === c.id}
            onClick={() => setClient(c.id)}
            className={clsx(
              "flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[12.5px] font-medium transition-colors",
              client === c.id
                ? "border-accent bg-accent-soft text-accent"
                : "border-line hover:border-line-strong",
            )}
          >
            {client === c.id && <Check className="size-3.5" />}
            {c.label}
          </button>
        ))}
      </div>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
        {info.transports.length > 1 ? (
          <Segmented<McpTransport>
            label="How the client connects"
            size="sm"
            value={transport}
            onChange={(t) => setChosen((c) => ({ ...c, [client]: t }))}
            options={[
              { value: "http", label: "HTTP" },
              { value: "stdio", label: "Command" },
            ]}
          />
        ) : null}
        <p className="min-w-0 flex-1 text-[12px] text-faint">
          {client === "claudeDesktop"
            ? "Claude Desktop starts the app's command itself. Its remote connectors run on Anthropic's servers and can't reach this computer."
            : transport === "http"
              ? "Connects to the app while it's open."
              : "The client starts the app's command in the background. With the app closed, agents can still read the library."}
        </p>
      </div>

      {transport === "http" && !listening ? (
        // another program may hold the port: don't hand out a setup that sends it the token
        <p className="text-[12px] text-muted">
          The HTTP setup appears once the server is listening. If the port is
          used by another program, pick another one first.
        </p>
      ) : (
        <div className="space-y-1.5">
          <div className="flex items-center gap-2">
            <p className="min-w-0 flex-1 text-[12px] text-muted">
              {real.language === "shell" ? (
                "Run this in a terminal:"
              ) : real.file ? (
                <>
                  Add this to{" "}
                  <span className="font-mono break-all text-fg">
                    {real.file}
                  </span>
                  {real.language === "json"
                    ? ", merged with what's already there:"
                    : ":"}
                </>
              ) : (
                "Enter these in the client's MCP settings:"
              )}
            </p>
            <CopyButton
              text={real.text}
              what={real.language === "shell" ? "Command" : "Config"}
            />
          </div>
          <pre
            aria-label={`${info.label} configuration`}
            className="max-h-72 overflow-auto rounded-lg border border-line bg-sunken px-3 py-2.5 font-mono text-[12px] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]"
          >
            {shown.text}
          </pre>
          {client === "antigravity" && (
            <p className="text-[12px] text-faint">
              The file's place and field names may differ between Antigravity
              versions.
            </p>
          )}
          {client === "vscode" && (
            <p className="text-[12px] text-faint">
              In a project folder, or in your user configuration (MCP: Open User
              Configuration).
            </p>
          )}
        </div>
      )}
    </div>
  );
}

/** Settings → Connect your agents (MCP). */
export function McpSection({
  settings,
  update,
}: {
  settings: Settings;
  update: (p: Partial<Settings>) => Promise<boolean>;
}) {
  const status = useMcp((s) => s.status);
  const load = useMcp((s) => s.load);
  const os = useSettings((s) => s.system?.os ?? "");
  const [showToken, setShowToken] = useState(false);
  const [confirmRegen, setConfirmRegen] = useState(false);
  const [regenerating, setRegenerating] = useState(false);
  useEffect(() => void load(), [load]);

  const mcp = settings.mcp;
  const set = (p: Partial<McpSettings>) => update({ mcp: { ...mcp, ...p } });
  const line = mcpStatusLine(status, mcp);

  const regenerate = async () => {
    setRegenerating(true);
    const saved = await attempt("Couldn't create a new token", () =>
      api.mcpRegenerateToken(),
    );
    setRegenerating(false);
    setConfirmRegen(false);
    if (saved) {
      // only the token: other changes may still be waiting to be saved
      useSettings.setState(({ settings: now }) => ({
        settings: now ? { ...now, mcp: { ...now.mcp, token: saved.mcp.token } } : saved,
      }));
      toast.success(
        "New token created",
        "Update the clients that connect over HTTP.",
      );
    }
  };

  return (
    <Section
      id="mcp"
      title="Connect your agents (MCP)"
      description="Lets AI agents on this computer, such as Claude Code, Codex or Cursor, read your library and start transcriptions. What an agent reads goes to the company that runs it."
    >
      <Row
        id="mcp-enabled"
        label="Let agents on this computer connect"
        description={
          <span aria-live="polite" className="flex items-center gap-1.5">
            <span
              aria-hidden
              className={clsx(
                "inline-block size-1.5 shrink-0 rounded-full",
                {
                  ok: "bg-ok",
                  warn: "bg-warn",
                  danger: "bg-danger",
                  off: "bg-line-strong",
                }[line.tone],
              )}
            />
            <span
              className={clsx(
                line.tone === "warn" && "text-warn",
                line.tone === "danger" && "text-danger",
              )}
            >
              {line.text}
            </span>
          </span>
        }
      >
        <Switch
          label="Let agents on this computer connect"
          checked={mcp.enabled}
          onChange={(enabled) => void set({ enabled })}
        />
      </Row>
      <Row
        label="Agents may change things"
        description="Import and transcribe recordings, edit transcripts, speakers, notes and tasks, and export to files. Off: agents can only read."
      >
        <Switch
          label="Agents may change things"
          checked={mcp.allowWrite}
          onChange={(allowWrite) => void set({ allowWrite })}
        />
      </Row>
      <Row
        label="Agents may use the AI features"
        description={
          mcp.allowWrite
            ? "Analyze, fix transcripts, Ask and Docs, run with the AI provider you set up above. They may cost money. Most agents don't need this: they read the transcript and work it out themselves."
            : "Needs “Agents may change things”, because these features save what they make."
        }
      >
        <Switch
          label="Agents may use the AI features"
          checked={mcp.allowAi && mcp.allowWrite}
          disabled={!mcp.allowWrite}
          onChange={(allowAi) => void set({ allowAi })}
        />
      </Row>
      <Row
        label="Port"
        htmlFor="mcp-port"
        description="Agents connect to 127.0.0.1 on this port. After changing it, set up your clients again."
      >
        <PortField value={mcp.port} onSave={(port) => void set({ port })} />
      </Row>
      {mcp.enabled && mcp.token && (
        <Row
          label="Access token"
          description="Clients that connect over HTTP send it. Make a new one if someone else saw it."
        >
          <div className="flex items-center gap-1.5">
            <code
              aria-label="Access token"
              className="max-w-56 truncate rounded-md bg-sunken px-2 py-1 font-mono text-[12px]"
            >
              {showToken ? mcp.token : MASK}
            </code>
            <IconButton
              label={showToken ? "Hide token" : "Show token"}
              size="sm"
              onClick={() => setShowToken((s) => !s)}
            >
              {showToken ? (
                <EyeOff className="size-3.5" />
              ) : (
                <Eye className="size-3.5" />
              )}
            </IconButton>
            <CopyButton text={mcp.token} what="Token" />
            <Button
              size="sm"
              icon={<RefreshCw className="size-3.5" />}
              onClick={() => setConfirmRegen(true)}
            >
              Regenerate
            </Button>
          </div>
        </Row>
      )}
      {mcp.enabled && mcp.token && (
        <Row
          label="Connect a client"
          stacked
          description="Pick your agent and copy its setup. The name it lists the server under is “wwta”."
        >
          <ClientPicker
            mcp={mcp}
            exe={status?.exePath ?? ""}
            os={os}
            showToken={showToken}
            // right after a port change the status is still the old listener's
            listening={status?.state === "listening" && status.url === mcpUrl(mcp.port)}
          />
        </Row>
      )}
      <ConfirmDialog
        open={confirmRegen}
        title="Make a new access token?"
        message="Clients that connect over HTTP with the current token stop connecting until you paste the new one. Clients that start the app's command are not affected."
        confirmLabel="Make new token"
        busy={regenerating}
        onConfirm={() => void regenerate()}
        onCancel={() => setConfirmRegen(false)}
      />
    </Section>
  );
}
