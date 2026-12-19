// What Settings → Connect your agents shows for each MCP client: the command to run or the
// config to paste. Pure functions, so the UI, its tests and the wiki can't drift apart.

export type McpClient = "claudeCode" | "claudeDesktop" | "codex" | "cursor" | "vscode" | "gemini" | "antigravity" | "zed" | "other";

/** stdio: the client starts `<exe> --mcp`. http: the client connects to the running app. */
export type McpTransport = "stdio" | "http";

export type SnippetOs = "windows" | "macos" | "linux";

export interface SnippetInput {
  /** `McpStatus.exePath` */
  exe: string;
  /** `http://127.0.0.1:<port>/mcp` */
  url: string;
  token: string;
  /** `SystemInfo.os`; anything that isn't "windows" or "macos" is treated as Linux. */
  os: string;
}

export interface Snippet {
  /** How to read `text`: a command to run, or the content of a config file. */
  language: "shell" | "json" | "toml" | "text";
  text: string;
  /** The config file it goes in, written the way the user's system names it. */
  file?: string;
}

export interface McpClientInfo {
  id: McpClient;
  label: string;
  transports: McpTransport[];
  defaultTransport: McpTransport;
}

export const MCP_CLIENTS: McpClientInfo[] = [
  { id: "claudeCode", label: "Claude Code", transports: ["http", "stdio"], defaultTransport: "http" },
  // Its remote connectors connect from Anthropic's servers, which can't reach 127.0.0.1.
  { id: "claudeDesktop", label: "Claude Desktop", transports: ["stdio"], defaultTransport: "stdio" },
  { id: "codex", label: "Codex", transports: ["http", "stdio"], defaultTransport: "http" },
  { id: "cursor", label: "Cursor", transports: ["http", "stdio"], defaultTransport: "http" },
  { id: "vscode", label: "VS Code", transports: ["http", "stdio"], defaultTransport: "http" },
  { id: "gemini", label: "Gemini CLI", transports: ["http", "stdio"], defaultTransport: "http" },
  { id: "antigravity", label: "Antigravity", transports: ["http", "stdio"], defaultTransport: "http" },
  { id: "zed", label: "Zed", transports: ["http", "stdio"], defaultTransport: "http" },
  { id: "other", label: "Other", transports: ["http", "stdio"], defaultTransport: "http" },
];

/** The name clients list the server under. */
export const SERVER_NAME = "wwta";

export function clientInfo(id: McpClient): McpClientInfo {
  return MCP_CLIENTS.find((c) => c.id === id)!;
}

export function snippetOs(os: string): SnippetOs {
  return os === "windows" || os === "macos" ? os : "linux";
}

/** The endpoint for a port; the snippets use it even while the server is off. */
export function mcpUrl(port: number): string {
  return `http://127.0.0.1:${port}/mcp`;
}

/**
 * One argument for the user's shell. Windows (cmd and PowerShell) takes double quotes, and
 * Windows paths can't contain `"`. POSIX shells get single quotes when anything in the path
 * would be read by the shell (spaces, `$`, quotes…), with `'` written as `'\''`.
 */
export function shellQuote(arg: string, os: SnippetOs): string {
  if (os === "windows") return `"${arg}"`;
  if (/^[A-Za-z0-9_@%+=:,./-]+$/.test(arg)) return arg;
  return `'${arg.replace(/'/g, `'\\''`)}'`;
}

/** A path in the user's home folder, as their system writes it. */
function home(os: SnippetOs, ...parts: string[]): string {
  return os === "windows" ? `%USERPROFILE%\\${parts.join("\\")}` : `~/${parts.join("/")}`;
}

/** Pretty JSON, with a one-string array (`"args": ["--mcp"]`) kept on one line. */
function json(value: unknown): string {
  return JSON.stringify(value, null, 2).replace(/\[\n\s+("(?:[^"\\]|\\.)*")\n\s+\]/g, "[$1]");
}

/** A TOML basic string. JSON's string escapes (`\\`, `\"`, `\n`, `\uXXXX`) are valid TOML. */
function tomlString(s: string): string {
  return JSON.stringify(s);
}

const stdioEntry = (exe: string) => ({ command: exe, args: ["--mcp"] });
const authHeaders = (token: string) => ({ Authorization: `Bearer ${token}` });

export function snippet(client: McpClient, transport: McpTransport, input: SnippetInput): Snippet {
  const os = snippetOs(input.os);
  const { exe, url, token } = input;
  const stdio = transport === "stdio";

  switch (client) {
    case "claudeCode":
      return {
        language: "shell",
        text: stdio
          ? `claude mcp add --scope user ${SERVER_NAME} -- ${shellQuote(exe, os)} --mcp`
          : `claude mcp add --scope user --transport http ${SERVER_NAME} ${url} --header ${shellQuote(`Authorization: Bearer ${token}`, os)}`,
      };

    case "claudeDesktop":
      return {
        language: "json",
        file:
          os === "windows"
            ? "%APPDATA%\\Claude\\claude_desktop_config.json"
            : os === "macos"
              ? "~/Library/Application Support/Claude/claude_desktop_config.json"
              : "~/.config/Claude/claude_desktop_config.json",
        // stdio only: see MCP_CLIENTS
        text: json({ mcpServers: { [SERVER_NAME]: stdioEntry(exe) } }),
      };

    case "codex":
      return {
        language: "toml",
        file: home(os, ".codex", "config.toml"),
        text: stdio
          ? `[mcp_servers.${SERVER_NAME}]\ncommand = ${tomlString(exe)}\nargs = ["--mcp"]`
          : `[mcp_servers.${SERVER_NAME}]\nurl = ${tomlString(url)}\nhttp_headers = { Authorization = ${tomlString(`Bearer ${token}`)} }`,
      };

    case "cursor":
      return {
        language: "json",
        file: home(os, ".cursor", "mcp.json"),
        text: json({ mcpServers: { [SERVER_NAME]: stdio ? stdioEntry(exe) : { url, headers: authHeaders(token) } } }),
      };

    case "vscode":
      return {
        language: "json",
        file: os === "windows" ? ".vscode\\mcp.json" : ".vscode/mcp.json",
        text: json({
          servers: {
            [SERVER_NAME]: stdio ? { type: "stdio", ...stdioEntry(exe) } : { type: "http", url, headers: authHeaders(token) },
          },
        }),
      };

    case "gemini":
      return {
        language: "json",
        file: home(os, ".gemini", "settings.json"),
        text: json({ mcpServers: { [SERVER_NAME]: stdio ? stdioEntry(exe) : { httpUrl: url, headers: authHeaders(token) } } }),
      };

    case "antigravity":
      return {
        language: "json",
        file: home(os, ".gemini", "config", "mcp_config.json"),
        text: json({ mcpServers: { [SERVER_NAME]: stdio ? stdioEntry(exe) : { serverUrl: url, headers: authHeaders(token) } } }),
      };

    case "zed":
      return {
        language: "json",
        file: os === "windows" ? "%APPDATA%\\Zed\\settings.json" : "~/.config/zed/settings.json",
        text: json({ context_servers: { [SERVER_NAME]: stdio ? stdioEntry(exe) : { url, headers: authHeaders(token) } } }),
      };

    case "other":
      return {
        language: "text",
        text: stdio
          ? `Command:   ${exe}\nArguments: --mcp`
          : `URL:    ${url}\nHeader: Authorization: Bearer ${token}`,
      };
  }
}
