import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { McpSettings, McpStatus, Settings, SystemInfo } from "../../lib/types";

vi.mock("../../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/api")>()),
  api: {
    mcpStatus: vi.fn(),
    mcpRegenerateToken: vi.fn(),
    saveSettings: vi.fn(async (s: Settings) => s),
  },
}));

const { api } = await import("../../lib/api");
const { McpSection, mcpStatusLine } = await import("./McpSection");
const { useSettings } = await import("../../store/settings");
const { useMcp } = await import("../../store/mcp");

const mocked = api as unknown as Record<"mcpStatus" | "mcpRegenerateToken" | "saveSettings", ReturnType<typeof vi.fn>>;

const TOKEN = "tok_ABCDEFGHIJKLMNOPQRSTUVWXYZ012345";
const MCP_OFF: McpSettings = { enabled: false, port: 47821, token: "", allowWrite: true, allowAi: false };
const MCP_ON: McpSettings = { ...MCP_OFF, enabled: true, token: TOKEN };
const status = (s: Partial<McpStatus>): McpStatus => ({
  state: "off",
  message: null,
  url: null,
  exePath: "C:\\Program Files\\What Was That About\\what-was-that-about.exe",
  recentRequests: 0,
  ...s,
});
const LISTENING = status({ state: "listening", url: "http://127.0.0.1:47821/mcp", recentRequests: 2 });

const writeText = vi.fn(async (_: string) => {});
Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

function Harness() {
  const settings = useSettings((s) => s.settings)!;
  return <McpSection settings={settings} update={(p) => useSettings.getState().patch(p)} />;
}

function setup(mcp: McpSettings, st: McpStatus) {
  mocked.mcpStatus.mockResolvedValue(st);
  useMcp.setState({ status: st });
  useSettings.setState({ settings: { mcp } as Settings, system: { os: "windows" } as SystemInfo });
  return render(<Harness />);
}

beforeEach(() => {
  vi.clearAllMocks();
});
afterEach(cleanup);

describe("mcpStatusLine", () => {
  it("describes each state", () => {
    expect(mcpStatusLine(LISTENING, MCP_ON).text).toBe("Listening on 127.0.0.1:47821 · 2 requests in the last minute");
    expect(mcpStatusLine(status({ state: "listening", url: "http://127.0.0.1:48000/mcp", recentRequests: 1 }), MCP_ON).text).toBe(
      "Listening on 127.0.0.1:48000 · 1 request in the last minute",
    );
    expect(mcpStatusLine(status({ state: "portInUse" }), MCP_ON)).toEqual({
      text: "Port 47821 is used by another program. Pick another port.",
      tone: "warn",
    });
    expect(mcpStatusLine(status({ state: "error", message: "boom" }), MCP_ON)).toEqual({ text: "boom", tone: "danger" });
    expect(mcpStatusLine(LISTENING, MCP_OFF).text).toBe("Off. Nothing is listening.");
  });
});

describe("McpSection", () => {
  it("turning it on saves mcp.enabled and keeps the other fields", async () => {
    setup(MCP_OFF, status({}));
    expect(screen.queryByText("Access token")).toBeNull();
    fireEvent.click(screen.getByRole("switch", { name: "Let agents on this computer connect" }));
    await waitFor(() => expect(mocked.saveSettings).toHaveBeenCalled());
    expect(mocked.saveSettings.mock.calls[0][0].mcp).toEqual({ ...MCP_OFF, enabled: true });
  });

  it("shows the status line", () => {
    setup(MCP_ON, LISTENING);
    expect(screen.getByText("Listening on 127.0.0.1:47821 · 2 requests in the last minute")).toBeTruthy();
    cleanup();
    setup({ ...MCP_ON, port: 8080 }, status({ state: "portInUse", message: "Port 8080 is used by another program. Pick another port." }));
    expect(screen.getByText("Port 8080 is used by another program. Pick another port.")).toBeTruthy();
  });

  it("hides the token on screen but copies the real one", async () => {
    setup(MCP_ON, LISTENING);
    expect(screen.queryByText(TOKEN)).toBeNull();
    const pre = screen.getByLabelText("Claude Code configuration");
    expect(pre.textContent).not.toContain(TOKEN);
    expect(pre.textContent).toContain("claude mcp add --scope user --transport http wwta http://127.0.0.1:47821/mcp");

    fireEvent.click(screen.getByRole("button", { name: "Copy command" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
    expect(writeText.mock.calls[0][0]).toContain(`"Authorization: Bearer ${TOKEN}"`);

    fireEvent.click(screen.getByRole("button", { name: "Copy token" }));
    await waitFor(() => expect(writeText).toHaveBeenLastCalledWith(TOKEN));

    fireEvent.click(screen.getByRole("button", { name: "Show token" }));
    expect(screen.getByLabelText("Access token").textContent).toBe(TOKEN);
  });

  it("switches client and transport, with Windows paths escaped", async () => {
    setup(MCP_ON, LISTENING);
    fireEvent.click(screen.getByRole("button", { name: "Codex" }));
    fireEvent.click(screen.getByRole("radio", { name: "Command" }));
    const pre = screen.getByLabelText("Codex configuration");
    expect(pre.textContent).toBe(
      '[mcp_servers.wwta]\ncommand = "C:\\\\Program Files\\\\What Was That About\\\\what-was-that-about.exe"\nargs = ["--mcp"]',
    );
    expect(screen.getByText("%USERPROFILE%\\.codex\\config.toml")).toBeTruthy();

    // Claude Desktop has only the command
    fireEvent.click(screen.getByRole("button", { name: "Claude Desktop" }));
    expect(screen.queryByRole("radio", { name: "HTTP" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Copy config" }));
    await waitFor(() => expect(writeText).toHaveBeenCalled());
    expect(JSON.parse(writeText.mock.calls[0][0])).toEqual({
      mcpServers: { wwta: { command: "C:\\Program Files\\What Was That About\\what-was-that-about.exe", args: ["--mcp"] } },
    });
  });

  it("regenerates the token after confirming", async () => {
    setup(MCP_ON, LISTENING);
    mocked.mcpRegenerateToken.mockResolvedValue({ mcp: { ...MCP_ON, token: "new-token" } } as Settings);
    fireEvent.click(screen.getByRole("button", { name: "Regenerate" }));
    expect(mocked.mcpRegenerateToken).not.toHaveBeenCalled();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Make new token" })));
    expect(mocked.mcpRegenerateToken).toHaveBeenCalledTimes(1);
    expect(useSettings.getState().settings!.mcp.token).toBe("new-token");
  });

  it("keeps a permission change made while the token was being regenerated", async () => {
    setup(MCP_ON, LISTENING);
    let finish!: (s: Settings) => void;
    mocked.mcpRegenerateToken.mockReturnValue(new Promise<Settings>((r) => (finish = r)));
    fireEvent.click(screen.getByRole("button", { name: "Regenerate" }));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Make new token" })));
    await act(async () => void useSettings.getState().patch({ mcp: { ...MCP_ON, allowWrite: false } }));
    await act(async () => finish({ mcp: { ...MCP_ON, token: "new-token" } } as Settings));
    expect(useSettings.getState().settings!.mcp).toMatchObject({ token: "new-token", allowWrite: false });
  });

  it("rejects a port outside 1024–65535", () => {
    setup(MCP_ON, LISTENING);
    const input = screen.getByLabelText("Port") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "80" } });
    fireEvent.blur(input);
    expect(mocked.saveSettings).not.toHaveBeenCalled();
    expect(input.value).toBe("47821");
    fireEvent.change(input, { target: { value: "48000" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(useSettings.getState().settings!.mcp.port).toBe(48000);
  });

  it("shows no HTTP setup while the port is taken", () => {
    setup(MCP_ON, status({ state: "portInUse", message: "Port 47821 is used by another program." }));
    expect(screen.queryByRole("button", { name: "Copy command" })).toBeNull();
    expect(screen.getByText(/The HTTP setup appears once the server is listening/)).toBeTruthy();
    // the command-based setup needs no token, so it stays
    fireEvent.click(screen.getByRole("radio", { name: "Command" }));
    expect(screen.getByRole("button", { name: "Copy command" })).toBeTruthy();
  });

  it("shows no HTTP setup for a new port until the server listens there", () => {
    setup({ ...MCP_ON, port: 48000 }, LISTENING);
    expect(screen.queryByRole("button", { name: "Copy command" })).toBeNull();
    act(() => useMcp.setState({ status: { ...LISTENING, url: "http://127.0.0.1:48000/mcp" } }));
    expect(screen.getByRole("button", { name: "Copy command" })).toBeTruthy();
  });

  it("turns the AI switch off while changes are off", () => {
    setup({ ...MCP_ON, allowWrite: false, allowAi: true }, LISTENING);
    const ai = screen.getByRole("switch", { name: "Agents may use the AI features" });
    expect(ai.getAttribute("aria-checked")).toBe("false");
    expect((ai as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/Needs “Agents may change things”/)).toBeTruthy();
  });
});
