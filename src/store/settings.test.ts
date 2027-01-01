import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Settings } from "../lib/types";

const saveSettings = vi.fn<(s: Settings) => Promise<Settings>>();
const getSettings = vi.fn<() => Promise<Settings>>();
vi.mock("../lib/api", () => ({ api: { saveSettings: (s: Settings) => saveSettings(s), getSettings: () => getSettings() } }));

const { useSettings, hasApiKey, aiReady, hasOpenRouterKey } = await import("./settings");
const { useToasts } = await import("./toasts");

const base: Settings = {
  openrouterApiKey: "",
  llmModel: "deepseek/deepseek-v4-flash",
  llmEffort: "default",
  embeddingModel: "baai/bge-m3",
  aiLanguage: "auto",
  transcriptionLanguage: "en",
  defaultModelId: "taraneh-wlarge",
  useGpu: true,
  threads: 0,
  copyIntoLibrary: true,
  theme: "system",
  whisperQuant: "q8_0",
  keepSourceWeights: false,
  persianDigits: true,
  preciseWordTimings: false,
  autoAnalyze: true,
  autoAddTasks: false,
  detectSpeakers: true,
  speakerModelId: "speakers-campplus-voxceleb",
  analyticsEnabled: true,
  crashReportsEnabled: true,
  autoUpdate: true,
  updateChannel: "",
  ffmpegPath: "",
  mcp: { enabled: false, port: 47821, token: "", allowWrite: true, allowAi: false },
  aiProvider: "openrouter",
  agent: { preset: "", command: "", args: [], env: [], allowNpx: false, model: "" },
};

describe("useSettings.patch", () => {
  beforeEach(() => {
    saveSettings.mockReset();
    useSettings.setState({ settings: { ...base } });
    useToasts.setState({ toasts: [] });
  });

  it("applies changes optimistically and keeps both of two quick edits", async () => {
    saveSettings.mockImplementation(async (s) => {
      await new Promise((r) => setTimeout(r, 5));
      return s;
    });
    const a = useSettings.getState().patch({ theme: "dark" });
    expect(useSettings.getState().settings?.theme).toBe("dark");
    const b = useSettings.getState().patch({ threads: 4 });
    await Promise.all([a, b]);
    // Saves are serialized and each sends the latest local state.
    expect(saveSettings).toHaveBeenCalledTimes(2);
    expect(saveSettings.mock.calls[1][0]).toMatchObject({ theme: "dark", threads: 4 });
    expect(useSettings.getState().settings).toMatchObject({ theme: "dark", threads: 4 });
  });

  it("reverts only the failed keys and shows a toast", async () => {
    saveSettings.mockRejectedValueOnce("disk is read-only");
    const ok = await useSettings.getState().patch({ autoAnalyze: false });
    expect(ok).toBe(false);
    expect(useSettings.getState().settings?.autoAnalyze).toBe(true);
    const toasts = useToasts.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0]).toMatchObject({ kind: "error", message: "disk is read-only" });
  });

  it("does nothing before settings are loaded", async () => {
    useSettings.setState({ settings: null });
    expect(await useSettings.getState().patch({ theme: "dark" })).toBe(false);
    expect(saveSettings).not.toHaveBeenCalled();
  });
});

describe("hasApiKey / aiReady", () => {
  const agent = (preset: Settings["agent"]["preset"]) => ({ ...base.agent, preset });

  it("needs a key with OpenRouter", () => {
    expect(hasApiKey(base)).toBe(false);
    expect(hasApiKey({ ...base, openrouterApiKey: "  " })).toBe(false);
    expect(hasApiKey({ ...base, openrouterApiKey: "sk-or-x" })).toBe(true);
    // a chosen agent doesn't count while OpenRouter is the provider
    expect(hasApiKey({ ...base, agent: agent("claude") })).toBe(false);
  });

  it("needs a chosen agent with a local agent, and no key", () => {
    expect(hasApiKey({ ...base, aiProvider: "agent" })).toBe(false);
    expect(hasApiKey({ ...base, aiProvider: "agent", agent: agent("codex") })).toBe(true);
    expect(hasApiKey({ ...base, aiProvider: "agent", agent: agent("custom") })).toBe(true);
    // a key alone doesn't make the agent provider ready
    expect(hasApiKey({ ...base, aiProvider: "agent", openrouterApiKey: "sk-or-x" })).toBe(false);
    expect(hasApiKey(null)).toBe(false);
    expect(aiReady).toBe(hasApiKey);
  });

  it("semantic search needs the OpenRouter key whatever the provider", () => {
    expect(hasOpenRouterKey({ ...base, aiProvider: "agent", agent: agent("claude") })).toBe(false);
    expect(hasOpenRouterKey({ ...base, aiProvider: "agent", agent: agent("claude"), openrouterApiKey: "sk-or-x" })).toBe(true);
    expect(hasOpenRouterKey(null)).toBe(false);
  });
});

describe("useSettings.syncDefaultModel", () => {
  beforeEach(() => {
    saveSettings.mockReset();
    saveSettings.mockImplementation(async (s) => s);
    getSettings.mockReset();
    getSettings.mockResolvedValue({ ...base, defaultModelId: "tinyasr-fa" });
    useSettings.setState({ settings: { ...base, defaultModelId: "shenava-koochik" } });
  });

  it("takes the new default and keeps an edit made meanwhile", async () => {
    const sync = useSettings.getState().syncDefaultModel();
    const edit = useSettings.getState().patch({ theme: "dark" });
    await Promise.all([sync, edit]);
    expect(saveSettings.mock.calls[0][0]).toMatchObject({ theme: "dark", defaultModelId: "tinyasr-fa" });
    expect(useSettings.getState().settings).toMatchObject({ theme: "dark", defaultModelId: "tinyasr-fa" });
  });

  it("keeps a model the user picks meanwhile", async () => {
    let answer!: (s: Settings) => void;
    getSettings.mockReturnValue(new Promise((r) => (answer = r)));
    const sync = useSettings.getState().syncDefaultModel();
    await vi.waitFor(() => expect(getSettings).toHaveBeenCalled());
    const pick = useSettings.getState().patch({ defaultModelId: "taraneh-wlarge" });
    answer({ ...base, defaultModelId: "tinyasr-fa" });
    await Promise.all([sync, pick]);
    expect(saveSettings.mock.calls[0][0].defaultModelId).toBe("taraneh-wlarge");
    expect(useSettings.getState().settings?.defaultModelId).toBe("taraneh-wlarge");
  });

  it("keeps a model picked while an earlier save holds the sync up", async () => {
    let saved!: () => void;
    saveSettings.mockImplementationOnce((s) => new Promise((r) => (saved = () => r(s))));
    const edit = useSettings.getState().patch({ theme: "dark" });
    const sync = useSettings.getState().syncDefaultModel();
    const pick = useSettings.getState().patch({ defaultModelId: "taraneh-wlarge" });
    await vi.waitFor(() => expect(saveSettings).toHaveBeenCalled());
    saved();
    await Promise.all([edit, sync, pick]);
    expect(saveSettings.mock.lastCall?.[0].defaultModelId).toBe("taraneh-wlarge");
    expect(useSettings.getState().settings?.defaultModelId).toBe("taraneh-wlarge");
  });
});
