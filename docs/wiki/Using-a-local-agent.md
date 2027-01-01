# Using a local agent

If you already use a coding agent such as Claude Code or Codex, the app can run its AI features through it instead of OpenRouter. You don't need an OpenRouter key, and the work counts against the plan or account you already signed in to the agent with.

![Settings → AI features with Local agent selected: agent cards, a successful test and the model choice](images/local-agent.png)

## What works

Everything in [AI features](AI-features.md): Analyze, Fix transcript, speaker naming, Ask about a recording or the whole library, and Docs.

Two differences:

- **Semantic search** still needs an OpenRouter key, because it uses embeddings, which agents don't provide. Without a key it stays off and search matches words, as it does today.
- **Speed.** An agent starts a session with its own large built-in prompt for every request, so answers take longer than with OpenRouter. Analyze and Ask are fine. **Fix transcript** is the slowest, because it sends the transcript in many small parts.

## Supported agents

The app talks to agents with the [Agent Client Protocol](https://agentclientprotocol.com) (ACP), the protocol editors such as Zed use to drive coding agents.

| Agent | What the app runs | Install | Sign in |
|---|---|---|---|
| Claude Code | `claude-agent-acp`, the ACP adapter for Claude Code | `npm i -g @agentclientprotocol/claude-agent-acp` (needs Node.js 22 or newer) | Run `claude` in a terminal and log in. The adapter uses the same login. |
| Codex | `codex-acp`, the ACP adapter for Codex | `npm i -g @agentclientprotocol/codex-acp` (needs Node.js 22 or newer) | Run `codex` in a terminal and log in, or press **Sign in** when a test asks for it |
| Gemini CLI | `gemini --acp` | [Gemini CLI](https://github.com/google-gemini/gemini-cli): `npm i -g @google/gemini-cli` | Run `gemini` in a terminal and sign in |
| Antigravity (experimental) | `antigravity acp --process-per-session` | Install Antigravity and make sure `antigravity` is on your `PATH` | Open Antigravity and sign in |
| Custom | The program and arguments you enter | Any agent with an ACP mode, for example OpenCode (`opencode` with `acp`), Goose (`goose` with `acp`) or GitHub Copilot CLI (`npx` with `@github/copilot --acp`) | As that agent requires |

The app looks for these programs on your `PATH` and in the usual install folders (npm's global folder, `~/.local/bin`, Volta, Homebrew and so on). If yours is somewhere else, add that folder to your `PATH`, or choose **Custom** and enter its full path. A Custom agent doesn't get the extra settings the app gives a known one: for Codex, add `INITIAL_AGENT_MODE=read-only` under **Environment variables**. The app still refuses the agent's requests to run commands or change files.

### Run with npx

For Claude Code and Codex, if the adapter isn't installed but `npx` (part of Node.js) is, the card says **Not installed · can run with npx** and Settings shows a **Run with npx** switch. With it on, `npx` downloads the adapter from npm the first time the agent starts, and the first test can take a minute or two. It is off by default; nothing is downloaded until you turn it on. In the first-run setup the same choice is a card that says "Runs with npx"; the app never picks it for you, and choosing it and pressing **Test** or **Use** turns the switch on.

## Set it up

1. Install the agent and sign in to it, as in the table above. Check that it works in a terminal.
2. In **Settings → AI features**, set **AI provider** to **Local agent**. You can also choose **Use an agent installed on this computer** in the first-run setup.
3. Pick the agent. Each card says where it was found, or that it isn't installed. After installing one, press **Check again**.
4. Press **Test**. The app starts the agent and sends it one short prompt. A working agent shows a line such as "Claude Code 0.118.0 · ready · images: yes · answered in 2.4 s". If the agent offers its own way to sign in, such as Codex's ChatGPT login, a failed test shows a **Sign in** button.
5. Choose a **Model** if you want one other than the agent's default. The list is filled in after a successful test.

**Reasoning effort**, **AI output language**, **Analyze automatically** and **Add action items to Tasks** work as with OpenRouter. Reasoning effort applies only to agents that offer the choice.

**Environment variables** adds `NAME=value` lines to the agent's environment, for example an API key the agent reads instead of a login. They are stored as plain text in the app's `settings.json`.

## What the agent receives

The same as OpenRouter would: the transcript text a feature needs, your notes and chat, and images you attach (audio only if the agent accepts it). The agent sends it to its own provider, such as Anthropic, OpenAI or Google, under your account, and may keep its own history of these sessions on this computer. It also loads its own configuration, such as your `CLAUDE.md` and its MCP servers, which can change its answers.

The app refuses the agent's requests to run commands, change files or browse, and gives it only its own search and read tools for the recording or library you asked about. It can't stop what an agent does without asking: Codex, for example, may read files in its read-only mode. [Privacy](Privacy.md#what-a-local-agent-gets) has the full list.

## When something goes wrong

**Test** says what is wrong. An AI action that fails says it in its error message, in a shorter form; when the agent is missing or needs a sign-in, that message has an **Open Settings** button.

| Test says | An AI action says | What to do |
|---|---|---|
| "… isn't installed. Install it with …" | "agent not installed: …" | Install it with the command shown (it has a copy button) and press **Check again**, or turn on **Run with npx** |
| "This agent needs Node.js 22 or newer." | "agent not installed: This agent needs Node.js 22 or newer." | Install a current Node.js from [nodejs.org](https://nodejs.org) |
| "Sign in to … first: …" | "agent needs sign-in: …" | Log in to the agent in a terminal as the message says, or press **Sign in** if it shows one, then **Test** again |
| "The agent didn't respond. Details are in the log." | "agent timed out: …" | It started but didn't answer in time: 30 seconds to start (2 minutes through npx), 3 minutes without any sign of progress during an answer. Press **Test** again. The log file has details ([Troubleshooting](Troubleshooting.md#log-files)) |
| "The agent stopped unexpectedly." | "agent stopped unexpectedly" | The agent's process ended mid-request. The next request starts it again. Changing the agent settings while it works also ends the request this way. If it keeps happening, check that the agent works on its own |
| | "the agent declined to answer" | Its provider refused the request. Rephrase or try again |

More in [Troubleshooting](Troubleshooting.md#local-agents).

## See also

- [AI features](AI-features.md)
- [Privacy](Privacy.md)
- [Local agents reference](Local-agents-reference.md), for developers
