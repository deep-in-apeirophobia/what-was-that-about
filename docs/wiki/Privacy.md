# Privacy

Your recordings stay on your computer. This page lists everything the app does send, and when.

```mermaid
flowchart LR
    subgraph pc["On your computer"]
        audio["Recordings"] -->|"speech model, offline"| text["Transcripts, notes, chats"]
    end
    text -->|"only when you use<br/>an AI feature"| or["OpenRouter"]
    text -->|"or, with Local agent,<br/>through your agent"| ag["Your local agent<br/>(Claude Code, Codex, …)"]
    ag -->|"your account"| vendor["The agent's provider<br/>(Anthropic, OpenAI, Google, …)"]
    app["The app itself"] -->|"asks for speech models"| hf["Hugging Face"]
    app -->|"asks for updates"| gh["GitHub"]
    app -->|"anonymous counts"| ph["PostHog"]
    app -->|"crash reports"| se["Sentry"]
    text -->|"only if you connect one,<br/>when it asks"| ag["Your AI agent"]
```

| Service | When | What it gets | Turn it off |
|---|---|---|---|
| Hugging Face | You install a speech model, or the app starts and an installed model [has been replaced](Speech-models.md#shenava-was-replaced-by-tinyasr) by a better one | A normal download request | Install the files [by hand](Speech-models.md#installing-without-internet), including a replacement's |
| OpenRouter | You use an AI feature with **OpenRouter** as the provider, or semantic search with either provider | See below | Don't add a key |
| Your local agent (Claude Code, Codex, …) | You use an AI feature with **Local agent** selected | The same text OpenRouter would get, sent by the agent to its own provider under your account | Switch the provider back to OpenRouter, or don't pick an agent |
| npm | You turn on **Run with npx** for an agent that isn't installed, and it starts | A normal download of the agent's adapter, made by `npx` | Leave **Run with npx** off and install the adapter yourself |
| GitHub | 20 seconds after launch, then every 6 hours | A normal download request, nothing about you or your library | **Settings → Update automatically** |
| PostHog | During use | Anonymous usage counts | **Settings → Share anonymous usage statistics** |
| Sentry | After a crash or an unexpected error | The error, with file paths and tokens removed. A report of the app crashing outright also has a memory snapshot, which can contain paths, and in rare cases part of an unusual file name can remain ([details](Telemetry-reference.md#scrubbing-keeping-private-data-out)) | **Settings → Send crash reports** |
| The server in a link you import (Adobe Connect, BigBlueButton or any other) | You import a recording by link | Requests for the recording's files, with the session in the link (Connect's `?session=`) or the cookies of a sign-in, if any | Download the recording yourself and import the file |
| Sites you open in the sign-in window | You browse there, or import a recording found there | What any browser sends. For an import, the download request carries that site's cookies from the sign-in window | Don't use the sign-in window |
| Your Moodle site | You connect it, open a course or import from it | Your username and password once, then the sign-in token Moodle gave the app | Remove the site in **Moodle course…** |
| An agent you connect | It calls one of the app's tools | Whatever the tool returns: transcripts, summaries, notes, tasks, chats, docs | **Settings → Let agents on this computer connect** (off by default) |

Builds you compile yourself send nothing to PostHog or Sentry unless you add keys at build time. They don't update themselves either.

## What OpenRouter gets

The transcript text a feature needs, your notes and chat, and any images you attach to a question. If you enabled [semantic search](Search-and-topics.md#search-by-meaning), the words you search for are sent too.

The app never sends the audio of your recordings on its own. Sound you add to a question yourself, as a voice message or an attached audio file, is sent if the model you chose accepts audio. Otherwise the app transcribes it on your computer and sends the text. Clips over five minutes are also transcribed here, as long as a speech model is installed.

OpenRouter passes the request to the company that runs the model. Their privacy terms apply to it.

## What a local agent gets

With **Settings → AI features → AI provider → Local agent**, the app starts the coding agent you picked (Claude Code, Codex, Gemini CLI, Antigravity or your own) on this computer and gives it what OpenRouter would otherwise get:

- the transcript text a feature needs, your notes, and your chat with its earlier messages
- images you attach to a question
- audio you attach, only if the agent says it accepts audio. Otherwise the app transcribes it here and sends the text, as it does for OpenRouter

The agent then sends this to its own provider (Anthropic for Claude Code, OpenAI for Codex, Google for Gemini CLI and Antigravity, or whoever runs a custom agent) under the account you signed in to the agent with. That provider's terms and data settings for your account apply, not OpenRouter's.

Other things to know:

- The agent may keep its own history of these sessions on this computer, as it does for your coding sessions. Claude Code, for example, writes them under `~/.claude/projects/`. The app starts the agent in an empty folder, `agent-workdir` inside the app's data folder, so its project files land there.
- The agent loads its own configuration: your global instructions (such as `CLAUDE.md`), its settings and any MCP servers you set up for it. They can change its answers.
- The app answers every permission request the agent makes itself, and grants only its own tools: searching and reading the recording or library the request is about, and for Docs writing the draft. Requests to run commands, change files or browse are refused. The app can only refuse what the agent asks about, though: what an agent does without asking depends on its own settings. Codex, which the app asks to start in its read-only mode (a managed Codex installation whose policy doesn't allow that mode uses another one), may read files on this computer without asking; Claude Code is started with its built-in tools turned off. An agent you have set up to skip permission prompts entirely would not ask at all; the app never selects such a mode. The agent's working folder is empty, but it is not a sandbox.
- **Run with npx** lets `npx` download the agent's adapter from npm the first time it starts. Nothing is downloaded while it is off.
- OpenRouter gets nothing in this mode, except your search words and transcript text for [semantic search](Search-and-topics.md#search-by-meaning) if you turned that on, since local agents can't make embeddings.
- The app shows no prompt before it first sends something to the agent. Choosing **Local agent** and an agent is the consent, as adding an OpenRouter key is.

## Agents you connect

With **Settings → Connect your agents (MCP)** turned on, AI agents on this computer, such as Claude Code or Codex, can read your library through the app. The app's server only accepts connections from this computer and asks HTTP clients for an access token. It contacts other services only when an agent uses a tool that needs them, described below.

What an agent reads is then sent by the agent to the company that runs its AI model, under that company's terms. That can include whole transcripts. The app doesn't control this, so connect only agents you trust with your recordings. **Agents may change things** and **Agents may use the AI features** limit what they can do. If you allow the AI features, an agent's requests use your AI provider and send transcript text to OpenRouter or your local agent as described above. While the app is open, any connected agent can have it list the courses and recordings of a Moodle site you connected, which contacts that site with your sign-in, as the **Moodle course…** dialog does. With **Agents may change things** on, an agent can also have the app import a recording from a link or from a Moodle site you connected, and the app then contacts that server as it does when you import yourself. An agent can't connect a new Moodle site or use the sign-in window. [Connecting agents](Connecting-agents.md) has the details.

## What the statistics contain

Included: a random install id, the app version, your operating system, CPU, memory and graphics card, which models and languages you use, file formats, recording lengths in seconds, speeds, AI response times and costs, and counts of things like searches, notes and exports.

Never included: audio, transcripts, notes, tasks, chats, attachments, generated docs, titles, file names, search text or API keys. When agents use the app, the statistics count which tools they call and which agent it was, never what they asked or got back. With a local agent, the statistics name the agent preset (such as `claude`) and the model id you chose, never the agent's output, its error log or the path it was found at.

Events wait in a file while you are offline. Turning statistics off deletes that file. The [telemetry reference](Telemetry-reference.md) lists every event.

## Where your data is

Everything is in one folder:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\com.whatwasthatabout.desktop` |
| Linux | `~/.local/share/com.whatwasthatabout.desktop` |
| macOS | `~/Library/Application Support/com.whatwasthatabout.desktop` |

The sign-in window keeps its cookies apart, in `browser-profile` (on Windows in `%LOCALAPPDATA%\com.whatwasthatabout.desktop`). **Clear sign-ins** deletes them.

It isn't encrypted. The OpenRouter key, the agents' access token and any environment variables you give a local agent (which may include its API keys) are in `settings.json`, and Moodle sign-in tokens are in `moodle-sites.json`, all as plain text. On Linux and macOS only your user account can read those files. Your Moodle password is not stored. To back up your library, close the app and copy the folder. [How storage works](How-storage-works.md) describes what's inside.
