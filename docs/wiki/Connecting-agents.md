# Connecting your agents

AI agents on your computer, such as Claude Code, Codex, Cursor, Claude Desktop, Gemini CLI, Antigravity, VS Code or Zed, can use What Was That About as a tool. Ask one "summarise yesterday's lecture" or "transcribe this file and list the action items", and it reads your library, starts the transcription and waits for it.

This works through MCP (the Model Context Protocol), a standard way for agents to talk to other programs. It is off until you turn it on.

![Settings → Connect your agents (MCP), with the server listening and the Claude Code setup shown](images/mcp.png)

## Turn it on

1. Open **Settings → Connect your agents (MCP)** and turn on **Let agents on this computer connect**. The status line under it should read "Listening on 127.0.0.1:47821".
2. Under **Connect a client**, pick your agent.
3. Copy what it shows. For Claude Code that is a command to run in a terminal. For the others it is a few lines to add to a config file, merged with what the file already has.
4. Restart the agent, or reload its MCP servers. It lists the server as `wwta`.

Copy the setup from the app rather than from this page: it has your access token and the exact path of the app on your computer.

## Two ways to connect

| | HTTP | Command |
|---|---|---|
| How | The agent connects to the app on `127.0.0.1` | The agent starts the app's program in the background (`what-was-that-about --mcp`) and talks to it |
| Needs the app open | Yes | No. With the app closed, agents can read the library but can't change it or start jobs. They can still export a transcript to a file on your computer, replacing one if they ask to, unless **Agents may change things** is off |
| Uses the access token | Yes | No. The program reads it from the app's settings itself |

The picker uses HTTP for most agents. Claude Desktop only supports the command: its remote connectors run on Anthropic's servers and can't reach your computer. Both ways are off while **Let agents on this computer connect** is off. A command-based agent then gets the answer "MCP access is turned off in What Was That About → Settings."

## What agents can do

| Always (reading) | With **Agents may change things** (on by default) | With **Agents may use the AI features** too (off by default) |
|---|---|---|
| List and search recordings, read transcripts, summaries, chapters, topics, notes, tasks, docs, chats, speakers and slides; check on running jobs; export a transcript as text; with the app open, list the courses and recordings of Moodle sites you connected | Import files, links (a media file, BigBlueButton or Adobe Connect) or recordings from a connected Moodle course, transcribe, detect speakers, find slides, install a speech model, rename recordings and speakers, correct sentences, add and edit notes and tasks, export to a file | Analyze, fix the transcript, Ask, make and change Docs, name speakers, turn on semantic search |

Agents can't delete recordings, change your settings, or read your OpenRouter key, your local agent's settings, the access token or your Moodle sign-in. They also can't connect a Moodle site or use the sign-in window, because both need you to sign in yourself: connect the site in the app first (**Moodle course…**), and agents can then use it.

The AI switch runs the app's own AI features with the AI provider in **Settings**, so those calls may cost money and send transcript text to OpenRouter or through your [local agent](Using-a-local-agent.md), as when you use them yourself. It needs **Agents may change things** too, because these features save what they make. Most agents don't need it: they can read the transcript and do the work themselves. Without it, an agent's searches stay on your computer (no meaning-based matches).

Recordings an agent imports or transcribes follow your settings, like your own imports: if **Analyze automatically** is on, they are analyzed with your AI provider too.

Long jobs, such as transcribing an hour of audio, run in the app as usual. The agent starts the job and then checks on it until it's done. You can watch it in the app too.

## Example setups

These are what the picker shows on macOS for an app in `/Applications`. Windows paths look like `C:\Users\you\AppData\Local\What Was That About\what-was-that-about.exe`; in JSON and TOML each `\` is written twice. `<TOKEN>` is your access token.

Claude Code, HTTP:

```sh
claude mcp add --scope user --transport http wwta http://127.0.0.1:47821/mcp --header 'Authorization: Bearer <TOKEN>'
```

Claude Code, command:

```sh
claude mcp add --scope user wwta -- '/Applications/What Was That About.app/Contents/MacOS/what-was-that-about' --mcp
```

Claude Desktop, in `claude_desktop_config.json` (`%APPDATA%\Claude\` on Windows, `~/Library/Application Support/Claude/` on macOS, `~/.config/Claude/` on Linux):

```json
{
  "mcpServers": {
    "wwta": {
      "command": "/Applications/What Was That About.app/Contents/MacOS/what-was-that-about",
      "args": ["--mcp"]
    }
  }
}
```

Codex, in `~/.codex/config.toml`:

```toml
[mcp_servers.wwta]
url = "http://127.0.0.1:47821/mcp"
http_headers = { Authorization = "Bearer <TOKEN>" }
```

Cursor (`~/.cursor/mcp.json`), Gemini CLI (`~/.gemini/settings.json`), Antigravity (`~/.gemini/config/mcp_config.json`), VS Code (`.vscode/mcp.json`) and Zed (its `settings.json`) take the same information in JSON. The field names differ a little between them, which the picker takes care of:

| Agent | Top-level key | URL field |
|---|---|---|
| Cursor | `mcpServers` | `url` |
| Gemini CLI | `mcpServers` | `httpUrl` |
| Antigravity | `mcpServers` | `serverUrl` |
| VS Code | `servers` (with `"type": "http"` or `"stdio"`) | `url` |
| Zed | `context_servers` | `url` |

For any other agent, choose **Other**: it shows the URL and header, or the command and its argument.

Antigravity's file location and field names come from its documentation at the time of writing and may change between versions.

## The settings

| Setting | Default | What it does |
|---|---|---|
| Let agents on this computer connect | Off | Starts or stops the server. Off also stops the command-based connection. |
| Agents may change things | On | Off leaves agents only the reading tools. |
| Agents may use the AI features | Off | Lets agents run the app's AI features with your key. Needs **Agents may change things**. |
| Port | 47821 | Where the server listens. Change it only if another program uses it, then set up your agents again. |
| Access token | Made when you first turn it on | HTTP agents send it with every request. **Regenerate** makes a new one; agents with the old one stop connecting until you paste the new one. |

## Privacy

The server only accepts connections from this computer (`127.0.0.1`), and HTTP requests need the access token. It contacts other services only when an agent uses a tool that needs them: listing a Moodle course contacts that site, importing a link or a Moodle recording contacts its server, installing a speech model downloads it, and the AI features send text to your AI provider.

An agent you connect is another matter. What it reads from your library, transcripts included, goes to the company that runs the agent's AI model, under their terms. Connect only agents you trust with your recordings, and turn off **Agents may change things** if you only want them to read. [Privacy](Privacy.md) has the full list.

The access token is stored in `settings.json` as plain text, like the OpenRouter key.

## When it doesn't work

| What you see | What to do |
|---|---|
| "Port 47821 is used by another program" | Another program has that port. Pick another port, such as 47822, then copy the setup again for each agent. Until the server listens, the picker shows no HTTP setup, so your token isn't sent to that program. |
| The agent says it can't connect, or gets "401" | Check that the app is open and the status line says "Listening". If you regenerated the token or changed the port, copy the setup again. |
| "What Was That About isn't running. Open it to …" | The agent uses the command and the app is closed. Reading works; open the app to change things. |
| "MCP access is turned off" | Turn on **Let agents on this computer connect**. |
| The agent can't start the command after you moved the app or the AppImage | The setup contains the app's path. Copy it again from Settings. |
| A long transcription times out in the agent | The job keeps running in the app. Ask the agent to check again, or raise its tool timeout. |

Developers: [MCP reference](MCP-reference.md) lists every tool and how the server is built.
