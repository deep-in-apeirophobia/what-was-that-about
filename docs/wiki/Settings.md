# Settings

Changes save as you make them. The API key is the exception and saves when you press **Save**.

![The Settings page](images/settings.png)

## Transcription

| Setting | Default | What it does |
|---|---|---|
| Language | English | The language of your recordings. Speech models are ranked for it. |
| Default speech model | Automatic | Automatic uses the most accurate installed model that is faster than real time here. |
| Use GPU | On | Runs Whisper models on the graphics card. |
| Persian digits | On | Writes spoken numbers as digits in Persian transcripts. |
| Precise word timings | On | Better word highlighting with Whisper models. Turning it off makes them faster. |

## AI features

| Setting | Default | What it does |
|---|---|---|
| OpenRouter API key | None | Turns the AI features on. Stored on this computer only. |
| Language model | `deepseek/deepseek-v4-flash` | Used by every AI feature. The list shows only models that can use tools, which Ask and Docs need. |
| Reasoning effort | Default | How long reasoning models think. Higher is slower and costs more. |
| AI output language | Auto | Auto answers in the language of the recording. English and Persian can be forced. |
| Analyze automatically | Off | Analyzes every recording as soon as it's transcribed. |
| Add action items to Tasks | Off | Puts everything an analysis finds on your task list without asking. |

## Connect your agents (MCP)

Lets AI agents on this computer use your library. See [Connecting agents](Connecting-agents.md).

| Setting | Default | What it does |
|---|---|---|
| Let agents on this computer connect | Off | Starts the server on `127.0.0.1`. The line under it shows whether it is listening. |
| Agents may change things | On | Off leaves agents only reading. |
| Agents may use the AI features | Off | Lets agents run Analyze, Ask, Docs and transcript fixes with your OpenRouter key. Needs **Agents may change things**, since these save what they make. |
| Port | 47821 | Where agents connect. Change it only if another program uses it. |
| Access token | Made when you first turn it on | HTTP agents send it. Copy it, or regenerate it if someone else saw it. |
| Connect a client | | The setup for Claude Code, Claude Desktop, Codex, Cursor, VS Code, Gemini CLI, Antigravity, Zed and others, ready to copy. |

## Speakers

| Setting | Default | What it does |
|---|---|---|
| Detect speakers after transcribing | On | Needs the speaker model to be installed. |
| Saved voices | | The people you asked the app to remember. Rename or forget them here. |

## Library, privacy, updates and appearance

| Setting | Default | What it does |
|---|---|---|
| Copy imported files into the library | On | Keeps recordings playable if the original moves. |
| Share anonymous usage statistics | On | See [Privacy](Privacy.md). |
| Send crash reports | On | See [Privacy](Privacy.md). |
| Update automatically | On | Checks every few hours and downloads in the background. |
| Channel | The one you installed | Stable, or Nightly for the newest changes. |
| Theme | System | Light, dark or the same as your system. |

## Advanced

| Setting | Default | What it does |
|---|---|---|
| CPU threads | 0 | 0 is automatic: all but one, up to 16. |
| Whisper model format | `q8_0` | For converting Taraneh. `f16` is larger and only slightly more accurate. |
| Keep source weights | Off | Keeps Taraneh's original files after converting them. |
| Embedding model | `baai/bge-m3` | For semantic search. After changing it, enable semantic search again for each recording. |
