import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { AgentInfo, AgentProbe, AgentSettings, PresetStatus, Settings } from "../../lib/types";

vi.mock("../../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/api")>()),
  api: {
    saveSettings: vi.fn(async (s: Settings) => s),
    detectAgents: vi.fn(),
    probeAgent: vi.fn(),
    authenticateAgent: vi.fn(),
  },
}));

const { api } = await import("../../lib/api");
const { AgentRows, AiProviderRow, joinArgs, parseEnv, readyLine, splitArgs } = await import("./AgentSection");
const { useSettings } = await import("../../store/settings");
const { useApp } = await import("../../store/app");
const { toast } = await import("../../store/toasts");

const mocked = api as unknown as Record<"saveSettings" | "detectAgents" | "probeAgent" | "authenticateAgent", ReturnType<typeof vi.fn>>;

// hints as crates/wwta-core/src/acp/presets.rs words them
const STATUSES: PresetStatus[] = [
  {
    id: "claude",
    name: "Claude Code",
    found: "/usr/local/bin/claude-agent-acp",
    npxAvailable: false,
    installHint: "Claude Code's ACP adapter isn't installed. Install it with `npm i -g @agentclientprotocol/claude-agent-acp`, or allow running it with npx.",
    loginHint: "Sign in to Claude Code first: run `claude` in a terminal and log in, then press Test again.",
  },
  {
    id: "codex",
    name: "Codex",
    found: null,
    npxAvailable: true,
    installHint: "Codex's ACP adapter isn't installed. Install it with `npm i -g @agentclientprotocol/codex-acp`, or allow running it with npx.",
    loginHint: "Sign in to Codex first: run `codex` in a terminal and log in, or press Sign in, then press Test again.",
  },
  {
    id: "gemini",
    name: "Gemini CLI",
    found: null,
    npxAvailable: false,
    installHint: "Gemini CLI isn't installed. Install it with `npm i -g @google/gemini-cli`.",
    loginHint: "Sign in to Gemini CLI first: run `gemini` in a terminal and log in, then press Test again.",
  },
];

const INFO: AgentInfo = {
  name: "Claude Code",
  version: "0.118.0",
  image: true,
  audio: false,
  systemPrompt: "append",
  models: [
    { id: "opus", name: "Opus" },
    { id: "sonnet", name: "Sonnet" },
  ],
  currentModel: "sonnet",
  authMethods: [],
  contextSize: 200_000,
};
const ok: AgentProbe = { ok: true, info: INFO, errorKind: null, message: null, hint: null, replyMs: 2400 };

const AGENT: AgentSettings = { preset: "", command: "", args: [], env: [], allowNpx: false, model: "" };
const base = { aiProvider: "openrouter", agent: AGENT, openrouterApiKey: "", llmEffort: "default" } as unknown as Settings;

function Harness() {
  const settings = useSettings((s) => s.settings)!;
  const patch = useSettings((s) => s.patch);
  return (
    <>
      <AiProviderRow settings={settings} update={patch} />
      {settings.aiProvider === "agent" && <AgentRows settings={settings} update={patch} />}
    </>
  );
}

const agentNow = () => useSettings.getState().settings!.agent;

beforeEach(() => {
  vi.clearAllMocks();
  mocked.detectAgents.mockResolvedValue(STATUSES);
  useSettings.setState({ settings: { ...base } });
});
afterEach(cleanup);

describe("AI provider and agent rows", () => {
  it("switches to a local agent and shows what detection found", async () => {
    render(<Harness />);
    expect(screen.queryByRole("radiogroup", { name: "Agent" })).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: "Local agent" }));
    expect(useSettings.getState().settings?.aiProvider).toBe("agent");
    expect(await screen.findByText("Found at /usr/local/bin/claude-agent-acp")).toBeTruthy();
    expect(screen.getByText("Not installed · can run with npx")).toBeTruthy();
    expect(screen.getAllByText("Not installed").length).toBeGreaterThan(0);
    expect(screen.getByText("Pick an agent to use the AI features.")).toBeTruthy();
    expect(mocked.saveSettings).toHaveBeenCalledWith(expect.objectContaining({ aiProvider: "agent" }));
  });

  it("explains a missing agent and offers npx where it can run that way", async () => {
    useSettings.setState({ settings: { ...base, aiProvider: "agent" } });
    render(<Harness />);
    fireEvent.click(await screen.findByRole("radio", { name: /Gemini CLI/ }));
    expect(agentNow().preset).toBe("gemini");
    expect(await screen.findByText(/^Gemini CLI isn't installed\. Install it with/)).toBeTruthy();
    expect(screen.getByText("npm i -g @google/gemini-cli")).toBeTruthy();
    expect(screen.queryByRole("switch", { name: "Run with npx" })).toBeNull();

    fireEvent.click(screen.getByRole("radio", { name: /Codex/ }));
    expect(await screen.findByText(/, or allow running it with npx\./)).toBeTruthy();
    fireEvent.click(screen.getByRole("switch", { name: "Run with npx" }));
    expect(agentNow()).toMatchObject({ preset: "codex", allowNpx: true });
    await waitFor(() => expect(screen.queryByText(/Codex's ACP adapter isn't installed/)).toBeNull());

    // npx is per agent: another preset starts without it
    fireEvent.click(screen.getByRole("radio", { name: /Gemini CLI/ }));
    expect(agentNow()).toMatchObject({ preset: "gemini", allowNpx: false });
    expect(await screen.findByText(/^Gemini CLI isn't installed\./)).toBeTruthy();
    expect(screen.queryByRole("switch", { name: "Run with npx" })).toBeNull();
  });

  it("tests the agent and then lists its models", async () => {
    useSettings.setState({ settings: { ...base, aiProvider: "agent", agent: { ...AGENT, preset: "claude" } } });
    mocked.probeAgent.mockResolvedValue(ok);
    render(<Harness />);
    expect(screen.getByText("Press Test to list the agent's models.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Test" }));
    expect(await screen.findByText("Claude Code 0.118.0 · ready · images: yes · answered in 2.4 s")).toBeTruthy();
    expect(mocked.probeAgent).toHaveBeenCalledWith(expect.objectContaining({ preset: "claude" }));
    expect(screen.getByText("The models Claude Code offers.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Agent model/ }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: "Opus" }));
    expect(agentNow().model).toBe("opus");
  });

  it("shows a sign-in button for agents that sign in themselves, then tests again", async () => {
    useSettings.setState({ settings: { ...base, aiProvider: "agent", agent: { ...AGENT, preset: "codex", allowNpx: true } } });
    mocked.probeAgent.mockResolvedValueOnce({
      ok: false,
      info: {
        ...INFO,
        name: "Codex",
        authMethods: [
          { id: "chatgpt", name: "Sign in with ChatGPT", description: null, terminal: false },
          { id: "key", name: "API key", description: null, terminal: true },
          // Codex also offers this one, which needs the key passed along: no button
          { id: "openai-api-key", name: "API Key", description: null, terminal: false },
        ],
      },
      errorKind: "auth",
      // as the backend sends it: the error text, and the hint on its own
      message: "agent needs sign-in: Sign in to Codex first: run `codex login` in a terminal, then press Test again.",
      hint: "Sign in to Codex first: run `codex login` in a terminal, then press Test again.",
      replyMs: null,
    });
    mocked.probeAgent.mockResolvedValueOnce({ ...ok, info: { ...INFO, name: "Codex", version: "0.9" } });
    mocked.authenticateAgent.mockResolvedValue(undefined);
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: "Test" }));
    expect(await screen.findByText("codex login")).toBeTruthy();
    // the hint once, without the error prefix
    expect(screen.getAllByText("codex login")).toHaveLength(1);
    expect(screen.queryByText(/agent needs sign-in/)).toBeNull();
    // the terminal method has no button
    expect(screen.queryByRole("button", { name: /API key/i })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sign in with ChatGPT" }));
    expect(await screen.findByText(/Codex 0\.9 · ready/)).toBeTruthy();
    expect(mocked.authenticateAgent).toHaveBeenCalledWith("chatgpt");
    expect(mocked.probeAgent).toHaveBeenCalledTimes(2);
  });

  it("shows why a test failed and drops the result when the agent changes", async () => {
    useSettings.setState({ settings: { ...base, aiProvider: "agent", agent: { ...AGENT, preset: "claude" } } });
    mocked.probeAgent.mockResolvedValue({ ok: false, info: null, errorKind: "timeout", message: "agent timed out: initialize", hint: null, replyMs: null });
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: "Test" }));
    expect(await screen.findByText("The agent didn't respond. Details are in the log.")).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: /Custom/ }));
    expect(screen.queryByText("The agent didn't respond. Details are in the log.")).toBeNull();
    // custom: nothing to test until there is a program
    expect((screen.getByRole("button", { name: "Test" }) as HTMLButtonElement).disabled).toBe(true);
    const program = screen.getByLabelText("Program");
    fireEvent.change(program, { target: { value: "opencode" } });
    fireEvent.blur(program);
    const args = screen.getByLabelText("Arguments");
    fireEvent.change(args, { target: { value: 'acp --name "my agent"' } });
    fireEvent.blur(args);
    expect(agentNow()).toMatchObject({ preset: "custom", command: "opencode", args: ["acp", "--name", "my agent"] });
    expect((screen.getByRole("button", { name: "Test" }) as HTMLButtonElement).disabled).toBe(false);
  });
});

describe("the way back after a test", () => {
  const start = () => {
    useSettings.setState({ settings: { ...base, aiProvider: "agent", agent: { ...AGENT, preset: "claude" } } });
    useApp.setState({ returnFromSettings: { name: "library" } });
    let finish!: (p: AgentProbe) => void;
    mocked.probeAgent.mockReturnValue(new Promise<AgentProbe>((r) => (finish = r)));
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: "Test" }));
    return () => act(async () => finish(ok));
  };

  it("is offered when the tested agent is still the chosen one", async () => {
    const success = vi.spyOn(toast, "success").mockImplementation(() => undefined as never);
    await start()();
    expect(success).toHaveBeenCalledWith("Claude Code is ready", undefined, expect.objectContaining({ label: "Go back" }));
    success.mockRestore();
  });

  it("is not offered for an agent or provider that was replaced meanwhile", async () => {
    const success = vi.spyOn(toast, "success").mockImplementation(() => undefined as never);
    const finish = start();
    fireEvent.click(screen.getByRole("radio", { name: /Gemini CLI/ }));
    await finish();
    cleanup();
    const finish2 = start();
    fireEvent.click(screen.getByRole("radio", { name: "OpenRouter" }));
    await finish2();
    expect(success).not.toHaveBeenCalled();
    success.mockRestore();
  });
});

describe("a missing agent", () => {
  const hint = STATUSES[2].installHint;

  it("says once how to install it, in the card notice and in the test result", async () => {
    useSettings.setState({ settings: { ...base, aiProvider: "agent", agent: { ...AGENT, preset: "gemini" } } });
    mocked.probeAgent.mockResolvedValue({ ok: false, info: null, errorKind: "missing", message: `agent not installed: ${hint}`, hint, replyMs: null });
    render(<Harness />);
    expect(await screen.findByText("npm i -g @google/gemini-cli")).toBeTruthy();
    expect(screen.queryByText(/isn't installed\..*isn't installed/)).toBeNull();
    expect(screen.getAllByText(/^Gemini CLI isn't installed\./)).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Test" }));
    await waitFor(() => expect(screen.getAllByText("npm i -g @google/gemini-cli")).toHaveLength(2));
    expect(screen.queryByText(/agent not installed/)).toBeNull();
  });
});

describe("text helpers", () => {
  it("splits and joins arguments", () => {
    expect(splitArgs(`acp  --x "a b" 'c"d' ""`)).toEqual(["acp", "--x", "a b", 'c"d', ""]);
    expect(splitArgs("   ")).toEqual([]);
    expect(joinArgs(["acp", "a b", 'c"d', ""])).toBe(`acp "a b" 'c"d' ""`);
    for (const both of [`a'b"c`, `"it's"`, `'""'`, `say "don't stop"`]) {
      expect(splitArgs(`${joinArgs([both, "--extra"])} -v`)).toEqual([both, "--extra", "-v"]);
    }
    const args = ["--flag", "two words", ""];
    expect(splitArgs(joinArgs(args))).toEqual(args);
  });

  it("parses environment lines", () => {
    expect(parseEnv("A=1\n\n# note\nB_2 = x=y\n")).toEqual({ env: [["A", "1"], ["B_2", " x=y"]], bad: [] });
    expect(parseEnv("nope\n=1\n9X=2").bad).toEqual(["nope", "=1", "9X=2"]);
  });

  it("describes a ready agent in one line", () => {
    expect(readyLine({ ...ok, replyMs: null, info: { ...INFO, image: false } })).toBe("Claude Code 0.118.0 · ready · images: no");
  });
});
