import { describe, expect, it } from "vitest";
import { agentErrorKind, errorMessage, isAgentSetupError } from "./errors";

describe("errorMessage", () => {
  it("handles the shapes invoke can reject with", () => {
    expect(errorMessage("boom")).toBe("boom");
    expect(errorMessage(new Error("bad"))).toBe("bad");
    expect(errorMessage({ message: "from rust" })).toBe("from rust");
    expect(errorMessage({ kind: "Io", error: "disk full" })).toBe("disk full");
    expect(errorMessage({ code: 3 })).toBe('{"code":3}');
    expect(errorMessage(null)).toBe("Unknown error");
    expect(errorMessage("  ")).toBe("Unknown error");
  });
});

describe("agentErrorKind", () => {
  it("recognises AcpError's display text", () => {
    expect(agentErrorKind("agent not installed: npm i -g @agentclientprotocol/claude-agent-acp")).toBe("missing");
    expect(agentErrorKind("agent needs sign-in: run `claude` in a terminal and log in")).toBe("auth");
    expect(agentErrorKind("agent stopped unexpectedly")).toBe("crashed");
    expect(agentErrorKind("agent timed out: initialize")).toBe("timeout");
    expect(agentErrorKind(new Error("Agent needs sign-in: x"))).toBe("auth");
  });

  it("finds it after a context prefix", () => {
    expect(agentErrorKind("analysis failed: agent not installed: choose an agent in Settings")).toBe("missing");
    expect(agentErrorKind({ message: "ask: agent timed out: session/new" })).toBe("timeout");
  });

  it("ignores other errors, and the phrase in the middle of a sentence", () => {
    expect(agentErrorKind("No OpenRouter API key. Add one in Settings to use AI features.")).toBeNull();
    expect(agentErrorKind("the agent declined to answer")).toBeNull();
    expect(agentErrorKind("why is the agent not installed here")).toBeNull();
    expect(agentErrorKind(null)).toBeNull();
  });

  it("marks only the problems Settings can fix", () => {
    expect(isAgentSetupError("agent not installed: x")).toBe(true);
    expect(isAgentSetupError("agent needs sign-in: x")).toBe(true);
    expect(isAgentSetupError("agent stopped unexpectedly")).toBe(false);
    expect(isAgentSetupError("network error")).toBe(false);
  });
});
