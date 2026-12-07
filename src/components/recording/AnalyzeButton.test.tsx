import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { LlmModelInfo, RecordingDetail, Settings } from "../../lib/types";

vi.mock("../../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/api")>()),
  api: {
    listLlmModels: vi.fn(),
    saveSettings: vi.fn(async (s: Settings) => s),
    fixTranscript: vi.fn(() => new Promise(() => {})),
    analyze: vi.fn(() => new Promise(() => {})),
    getRecording: vi.fn(() => new Promise(() => {})),
  },
}));

// jsdom doesn't lay out, so it has no scrollIntoView
Element.prototype.scrollIntoView = vi.fn();

const { api } = await import("../../lib/api");
const { AnalyzeButton } = await import("./AnalyzeButton");
const { useSettings } = await import("../../store/settings");
const { useLlmModels } = await import("../../store/llmModels");
const { useLibrary } = await import("../../store/library");

const mocked = api as unknown as Record<"listLlmModels" | "saveSettings" | "fixTranscript" | "analyze", ReturnType<typeof vi.fn>>;

const model = (id: string, name: string, reasoning: boolean): LlmModelInfo => ({
  id,
  name,
  contextLength: 128_000,
  promptPrice: 0.1,
  completionPrice: 0.3,
  inputModalities: ["text"],
  created: 0,
  reasoning,
});
const MODELS = [model("deepseek/deepseek-v4-flash", "DeepSeek V4 Flash", true), model("mistralai/mistral-small-4", "Mistral Small 4", false)];

const detail = {
  recording: { id: "r1", status: "ready" },
  segments: [{ id: 0, start: 0, end: 1, text: "hi", words: [] }],
  analysis: null,
} as unknown as RecordingDetail;

beforeEach(() => {
  vi.clearAllMocks();
  mocked.listLlmModels.mockResolvedValue(MODELS);
  useLlmModels.setState({ models: null, error: null });
  useLibrary.setState({ fixing: {}, analyzing: {} });
  useSettings.setState({
    settings: { openrouterApiKey: "sk-or-x", llmModel: "deepseek/deepseek-v4-flash", llmEffort: "default" } as Settings,
  });
});
afterEach(cleanup);

const openDropdown = () => fireEvent.click(screen.getByRole("button", { name: "Analysis options" }));

describe("AnalyzeButton", () => {
  it("fixes the transcript before analyzing on a plain click", async () => {
    render(<AnalyzeButton detail={detail} />);
    fireEvent.click(screen.getByRole("button", { name: /Fix transcript & analyze/ }));
    expect(mocked.fixTranscript).toHaveBeenCalledWith("r1");
    expect(mocked.analyze).not.toHaveBeenCalled();
  });

  it("shows the model on top, and searching picks another one", async () => {
    render(<AnalyzeButton detail={detail} />);
    openDropdown();
    const row = await screen.findByRole("menuitem", { name: /DeepSeek V4 Flash/ });
    expect(screen.getByRole("radiogroup", { name: "Reasoning effort" })).toBeTruthy();

    fireEvent.click(row);
    const search = screen.getByRole("combobox", { name: "Search language models" });
    fireEvent.change(search, { target: { value: "mistral" } });
    expect(screen.getAllByRole("option")).toHaveLength(1);
    fireEvent.keyDown(search, { key: "Enter" });

    await vi.waitFor(() => expect(mocked.saveSettings).toHaveBeenCalled());
    expect(useSettings.getState().settings!.llmModel).toBe("mistralai/mistral-small-4");
    // back on the main view, without an effort control for a model that doesn't reason
    expect(await screen.findByRole("menuitem", { name: /Mistral Small 4/ })).toBeTruthy();
    expect(screen.queryByRole("radiogroup", { name: "Reasoning effort" })).toBeNull();
  });

  it("uses a typed model id that isn't in the list", async () => {
    render(<AnalyzeButton detail={detail} />);
    openDropdown();
    fireEvent.click(await screen.findByRole("menuitem", { name: /DeepSeek/ }));
    const search = screen.getByRole("combobox", { name: "Search language models" });
    fireEvent.change(search, { target: { value: "vendor/new-model" } });
    fireEvent.click(screen.getByRole("option", { name: /Use vendor\/new-model/ }));
    expect(useSettings.getState().settings!.llmModel).toBe("vendor/new-model");
  });

  it("saves the reasoning effort", async () => {
    render(<AnalyzeButton detail={detail} />);
    openDropdown();
    fireEvent.click(await screen.findByRole("radio", { name: "High" }));
    expect(useSettings.getState().settings!.llmEffort).toBe("high");
  });

  it("Escape leaves the model search before it closes the dropdown", async () => {
    render(<AnalyzeButton detail={detail} />);
    openDropdown();
    fireEvent.click(await screen.findByRole("menuitem", { name: /DeepSeek/ }));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await screen.findByRole("menuitem", { name: /DeepSeek/ })).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("menuitem", { name: /DeepSeek/ })).toBeNull();
  });

  it("runs the fix alone from the dropdown", async () => {
    render(<AnalyzeButton detail={detail} />);
    openDropdown();
    fireEvent.click(await screen.findByRole("menuitem", { name: "Fix transcript only" }));
    expect(mocked.fixTranscript).toHaveBeenCalledWith("r1");
    expect(useLibrary.getState().analyzing).toEqual({});
  });
});
