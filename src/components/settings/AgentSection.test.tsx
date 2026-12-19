import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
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

const mocked = api as unknown as Record<"saveSettings" | "detectAgents" | "probeAgent" | "authenticateAgent", ReturnType<typeof vi.fn>>;

const STATUSES: PresetStatus[] = [
  { id: "claude", name: "Claude Code", found: "/usr/local/bin/claude-agent-acp", npxAvailable: false, installHint: "npm i -g @agentclientprotocol/claude-agent-acp", loginHint: "run `claude`" },
  { id: "codex", name: "Codex", found: null, npxAvailable: true, installHint: "npm i -g @agentclientprotocol/codex-acp", loginHint: "run `codex login`" },
  { id: "gemini", name: "Gemini CLI", found: null, npxAvailable: false, installHint: "npm i -g @google/gemini-cli", loginHint: "run `gemini`" },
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
    expect(await screen.findByText("Gemini CLI isn't installed.")).toBeTruthy();
    expect(screen.getByText("npm i -g @google/gemini-cli")).toBeTruthy();
    expect(screen.queryByRole("switch", { name: "Run with npx" })).toBeNull();

    fireEvent.click(screen.getByRole("radio", { name: /Codex/ }));
    expect(await screen.findByText("Or turn on Run with npx below.")).toBeTruthy();
    fireEvent.click(screen.getByRole("switch", { name: "Run with npx" }));
    expect(agentNow()).toMatchObject({ preset: "codex", allowNpx: true });
    await waitFor(() => expect(screen.queryByText("Codex isn't installed.")).toBeNull());

    // npx is per agent: another preset starts without it
    fireEvent.click(screen.getByRole("radio", { name: /Gemini CLI/ }));
    expect(agentNow()).toMatchObject({ preset: "gemini", allowNpx: false });
    expect(await screen.findByText("Gemini CLI isn't installed.")).toBeTruthy();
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
        ],
      },
      errorKind: "auth",
      message: "Sign in to Codex first: run `codex login` in a terminal, then press Test again.",
      hint: null,
      replyMs: null,
    });
    mocked.probeAgent.mockResolvedValueOnce({ ...ok, info: { ...INFO, name: "Codex", version: "0.9" } });
    mocked.authenticateAgent.mockResolvedValue(undefined);
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: "Test" }));
    expect(await screen.findByText("codex login")).toBeTruthy();
    // the terminal method has no button
    expect(screen.queryByRole("button", { name: /API key/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sign in with ChatGPT" }));
    expect(await screen.findByText(/Codex 0\.9 · ready/)).toBeTruthy();
    expect(mocked.authenticateAgent).toHaveBeenCalledWith("chatgpt");
    expect(mocked.probeAgent).toHaveBeenCalledTimes(2);
  });

  it("shows why a test failed and drops the result when the agent changes", async () => {
    useSettings.setState({ settings: { ...base, aiProvider: "agent", agent: { ...AGENT, preset: "claude" } } });
    mocked.probeAgent.mockResolvedValue({ ok: false, info: null, errorKind: "timeout", message: null, hint: null, replyMs: null });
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

describe("text helpers", () => {
  it("splits and joins arguments", () => {
    expect(splitArgs(`acp  --x "a b" 'c"d' ""`)).toEqual(["acp", "--x", "a b", 'c"d', ""]);
    expect(splitArgs("   ")).toEqual([]);
    expect(joinArgs(["acp", "a b", 'c"d', ""])).toBe(`acp "a b" 'c"d' ""`);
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
