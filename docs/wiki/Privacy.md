# Privacy

Your recordings stay on your computer. This page lists everything the app does send, and when.

```mermaid
flowchart LR
    subgraph pc["On your computer"]
        audio["Recordings"] -->|"speech model, offline"| text["Transcripts, notes, chats"]
    end
    text -->|"only when you use<br/>an AI feature"| or["OpenRouter"]
    app["The app itself"] -->|"asks for speech models"| hf["Hugging Face"]
    app -->|"asks for updates"| gh["GitHub"]
    app -->|"anonymous counts"| ph["PostHog"]
    app -->|"crash reports"| se["Sentry"]
    text -->|"only if you connect one,<br/>when it asks"| ag["Your AI agent"]
```

| Service | When | What it gets | Turn it off |
|---|---|---|---|
| Hugging Face | You install a speech model, or the app starts and an installed model [has been replaced](Speech-models.md#shenava-was-replaced-by-tinyasr) by a better one | A normal download request | Install the files [by hand](Speech-models.md#installing-without-internet), including a replacement's |
| OpenRouter | You use an AI feature | See below | Don't add a key |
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

## Agents you connect

With **Settings → Connect your agents (MCP)** turned on, AI agents on this computer, such as Claude Code or Codex, can read your library through the app. The app's server only accepts connections from this computer and asks HTTP clients for an access token. It sends nothing anywhere itself.

What an agent reads is then sent by the agent to the company that runs its AI model, under that company's terms. That can include whole transcripts. The app doesn't control this, so connect only agents you trust with your recordings. **Agents may change things** and **Agents may use the AI features** limit what they can do. If you allow the AI features, an agent's requests use your OpenRouter key and send transcript text to OpenRouter as described above. While the app is open, any connected agent can have it list the courses and recordings of a Moodle site you connected, which contacts that site with your sign-in, as the **Moodle course…** dialog does. With **Agents may change things** on, an agent can also have the app import a recording from a link or from a Moodle site you connected, and the app then contacts that server as it does when you import yourself. An agent can't connect a new Moodle site or use the sign-in window. [Connecting agents](Connecting-agents.md) has the details.

## What the statistics contain

Included: a random install id, the app version, your operating system, CPU, memory and graphics card, which models and languages you use, file formats, recording lengths in seconds, speeds, AI response times and costs, and counts of things like searches, notes and exports.

Never included: audio, transcripts, notes, tasks, chats, attachments, generated docs, titles, file names, search text or API keys. When agents use the app, the statistics count which tools they call and which agent it was, never what they asked or got back.

Events wait in a file while you are offline. Turning statistics off deletes that file. The [telemetry reference](Telemetry-reference.md) lists every event.

## Where your data is

Everything is in one folder:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\com.whatwasthatabout.desktop` |
| Linux | `~/.local/share/com.whatwasthatabout.desktop` |
| macOS | `~/Library/Application Support/com.whatwasthatabout.desktop` |

The sign-in window keeps its cookies apart, in `browser-profile` (on Windows in `%LOCALAPPDATA%\com.whatwasthatabout.desktop`). **Clear sign-ins** deletes them.

It isn't encrypted. The OpenRouter key and the agents' access token are in `settings.json` and Moodle sign-in tokens are in `moodle-sites.json`, all as plain text. On Linux and macOS only your user account can read those files. Your Moodle password is not stored. To back up your library, close the app and copy the folder. [How storage works](How-storage-works.md) describes what's inside.
