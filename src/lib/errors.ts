/** Turn anything thrown by `invoke` (string, Error, `{ message }`, …) into readable text. */
export function errorMessage(e: unknown): string {
  if (e == null) return "Unknown error";
  if (typeof e === "string") return e.trim() || "Unknown error";
  if (e instanceof Error) return e.message || e.name;
  if (typeof e === "object") {
    const o = e as Record<string, unknown>;
    for (const key of ["message", "error", "reason", "details"]) {
      const v = o[key];
      if (typeof v === "string" && v.trim()) return v;
    }
    try {
      return JSON.stringify(e);
    } catch {
      return String(e);
    }
  }
  return String(e);
}

/** A local-agent problem the user fixes in Settings → AI features. */
export type AgentErrorKind = "missing" | "auth" | "crashed" | "timeout";

// The stable starts of `AcpError`'s display text (crates/wwta-core/src/acp/mod.rs). Commands
// may wrap them in context ("analysis failed: agent not installed: …"), so they can follow
// a colon as well as start the message.
const AGENT_ERRORS: [AgentErrorKind, string][] = [
  ["missing", "agent not installed"],
  ["auth", "agent needs sign-in"],
  ["crashed", "agent stopped unexpectedly"],
  ["timeout", "agent timed out"],
];

/** Which local-agent problem `e` is, if it is one. */
export function agentErrorKind(e: unknown): AgentErrorKind | null {
  const text = errorMessage(e).toLowerCase();
  for (const [kind, prefix] of AGENT_ERRORS) {
    const at = text.indexOf(prefix);
    if (at === 0 || (at > 0 && /:\s*$/.test(text.slice(0, at)))) return kind;
  }
  return null;
}

/** Errors that Settings can fix (install or sign in to the agent), so they get an "Open Settings" action. */
export const isAgentSetupError = (e: unknown): boolean => {
  const kind = agentErrorKind(e);
  return kind === "missing" || kind === "auth";
};
