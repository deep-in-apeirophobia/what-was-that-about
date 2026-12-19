import { describe, expect, it } from "vitest";
import { MCP_CLIENTS, mcpUrl, shellQuote, snippet, type SnippetInput } from "./mcpSnippets";

const URL = "http://127.0.0.1:47821/mcp";
const TOKEN = "Zm9vYmFy-_tok";
const WIN: SnippetInput = {
  exe: "C:\\Users\\Sara Ahmadi\\AppData\\Local\\What Was That About\\what-was-that-about.exe",
  url: URL,
  token: TOKEN,
  os: "windows",
};
const LINUX: SnippetInput = { exe: "/home/sara/Apps/What Was That About.AppImage", url: URL, token: TOKEN, os: "linux" };
const MAC: SnippetInput = {
  exe: "/Applications/What Was That About.app/Contents/MacOS/what-was-that-about",
  url: URL,
  token: TOKEN,
  os: "macos",
};

/** The `command` a JSON snippet starts, whatever the client's layout. */
function jsonCommand(text: string): { command: string; args: string[] } {
  const root = JSON.parse(text) as Record<string, Record<string, { command: string; args: string[] }>>;
  return Object.values(root)[0].wwta;
}

describe("shellQuote", () => {
  it("double-quotes on Windows", () => {
    expect(shellQuote(WIN.exe, "windows")).toBe(`"${WIN.exe}"`);
  });
  it("leaves plain POSIX paths alone", () => {
    expect(shellQuote("/usr/bin/what-was-that-about", "linux")).toBe("/usr/bin/what-was-that-about");
  });
  it("single-quotes POSIX paths with spaces and shell characters", () => {
    expect(shellQuote(LINUX.exe, "linux")).toBe("'/home/sara/Apps/What Was That About.AppImage'");
    expect(shellQuote("/opt/$HOME/a`b", "macos")).toBe("'/opt/$HOME/a`b'");
    expect(shellQuote("/opt/it's", "linux")).toBe(`'/opt/it'\\''s'`);
  });
});

describe("snippet", () => {
  it("Claude Code stdio quotes the exe for each shell", () => {
    expect(snippet("claudeCode", "stdio", WIN).text).toBe(`claude mcp add --scope user wwta -- "${WIN.exe}" --mcp`);
    expect(snippet("claudeCode", "stdio", LINUX).text).toBe(`claude mcp add --scope user wwta -- '${LINUX.exe}' --mcp`);
    expect(snippet("claudeCode", "stdio", { ...LINUX, exe: "/usr/bin/wwta-app" }).text).toBe(
      "claude mcp add --scope user wwta -- /usr/bin/wwta-app --mcp",
    );
  });

  it("Claude Code HTTP passes the token in a header", () => {
    expect(snippet("claudeCode", "http", WIN).text).toBe(
      `claude mcp add --scope user --transport http wwta ${URL} --header "Authorization: Bearer ${TOKEN}"`,
    );
    expect(snippet("claudeCode", "http", MAC).text).toBe(
      `claude mcp add --scope user --transport http wwta ${URL} --header 'Authorization: Bearer ${TOKEN}'`,
    );
  });

  it("JSON snippets escape Windows backslashes and keep spaces", () => {
    for (const c of ["claudeDesktop", "cursor", "vscode", "gemini", "antigravity", "zed"] as const) {
      const s = snippet(c, "stdio", WIN);
      expect(s.language).toBe("json");
      expect(s.text).toContain("C:\\\\Users\\\\Sara Ahmadi\\\\AppData");
      expect(jsonCommand(s.text)).toMatchObject({ command: WIN.exe, args: ["--mcp"] });
    }
  });

  it("JSON snippets carry POSIX paths unchanged", () => {
    for (const c of ["claudeDesktop", "cursor", "vscode", "gemini", "antigravity", "zed"] as const) {
      expect(jsonCommand(snippet(c, "stdio", MAC).text).command).toBe(MAC.exe);
    }
  });

  it("matches each client's HTTP layout", () => {
    const parse = (c: Parameters<typeof snippet>[0]) => JSON.parse(snippet(c, "http", LINUX).text);
    const headers = { Authorization: `Bearer ${TOKEN}` };
    expect(parse("cursor")).toEqual({ mcpServers: { wwta: { url: URL, headers } } });
    expect(parse("vscode")).toEqual({ servers: { wwta: { type: "http", url: URL, headers } } });
    expect(parse("gemini")).toEqual({ mcpServers: { wwta: { httpUrl: URL, headers } } });
    expect(parse("antigravity")).toEqual({ mcpServers: { wwta: { serverUrl: URL, headers } } });
    expect(parse("zed")).toEqual({ context_servers: { wwta: { url: URL, headers } } });
    expect(JSON.parse(snippet("vscode", "stdio", LINUX).text).servers.wwta.type).toBe("stdio");
  });

  it("Claude Desktop is stdio even when asked for HTTP", () => {
    expect(snippet("claudeDesktop", "http", MAC).text).toBe(snippet("claudeDesktop", "stdio", MAC).text);
    expect(MCP_CLIENTS.find((c) => c.id === "claudeDesktop")!.transports).toEqual(["stdio"]);
  });

  it("Codex TOML escapes backslashes like a basic string", () => {
    expect(snippet("codex", "stdio", WIN).text).toBe(
      '[mcp_servers.wwta]\ncommand = "C:\\\\Users\\\\Sara Ahmadi\\\\AppData\\\\Local\\\\What Was That About\\\\what-was-that-about.exe"\nargs = ["--mcp"]',
    );
    expect(snippet("codex", "stdio", LINUX).text).toBe(`[mcp_servers.wwta]\ncommand = "${LINUX.exe}"\nargs = ["--mcp"]`);
    expect(snippet("codex", "http", LINUX).text).toBe(
      `[mcp_servers.wwta]\nurl = "${URL}"\nhttp_headers = { Authorization = "Bearer ${TOKEN}" }`,
    );
  });

  it("names config files the way each system does", () => {
    expect(snippet("claudeDesktop", "stdio", WIN).file).toBe("%APPDATA%\\Claude\\claude_desktop_config.json");
    expect(snippet("claudeDesktop", "stdio", MAC).file).toBe("~/Library/Application Support/Claude/claude_desktop_config.json");
    expect(snippet("claudeDesktop", "stdio", LINUX).file).toBe("~/.config/Claude/claude_desktop_config.json");
    expect(snippet("codex", "http", WIN).file).toBe("%USERPROFILE%\\.codex\\config.toml");
    expect(snippet("codex", "http", LINUX).file).toBe("~/.codex/config.toml");
    expect(snippet("antigravity", "http", LINUX).file).toBe("~/.gemini/config/mcp_config.json");
    expect(snippet("zed", "http", WIN).file).toBe("%APPDATA%\\Zed\\settings.json");
    expect(snippet("claudeCode", "http", WIN).file).toBeUndefined();
  });

  it("stdio snippets never contain the token", () => {
    for (const c of MCP_CLIENTS) {
      expect(snippet(c.id, "stdio", WIN).text).not.toContain(TOKEN);
    }
  });

  it("Other lists the command or the URL and header", () => {
    expect(snippet("other", "stdio", WIN).text).toBe(`Command:   ${WIN.exe}\nArguments: --mcp`);
    expect(snippet("other", "http", WIN).text).toBe(`URL:    ${URL}\nHeader: Authorization: Bearer ${TOKEN}`);
  });

  it("builds the URL from the port", () => {
    expect(mcpUrl(48000)).toBe("http://127.0.0.1:48000/mcp");
  });
});

describe("json layout", () => {
  it("keeps args on one line", () => {
    expect(snippet("cursor", "stdio", WIN).text).toBe(
      `{\n  "mcpServers": {\n    "wwta": {\n      "command": "C:\\\\Users\\\\Sara Ahmadi\\\\AppData\\\\Local\\\\What Was That About\\\\what-was-that-about.exe",\n      "args": ["--mcp"]\n    }\n  }\n}`,
    );
  });
});
