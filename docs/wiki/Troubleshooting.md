# Troubleshooting

## Transcription

**It says no installed model handles my language.** Install one from **Settings → Speech models**, or pick the right language at the top of that page. The app doesn't fall back to a model for another language, because the result would be nonsense.

**It's slow.** Look at the speed on the model's card. Whisper models need a graphics card. Without one, choose a CPU model such as Parakeet or TinyASR. If you do have a graphics card, check that **Use GPU** is on.

**The first Whisper run seems stuck.** On NVIDIA cards the driver compiles shaders once, which can take a couple of minutes. Later runs start quickly.

**Whisper uses the wrong graphics card.** On computers with two, the app picks the separate card with the most memory. The recording's progress message shows which device it uses.

**Whisper runs on the CPU although I have a graphics card.** The card has too little memory for that model. It needs about 1.5 times the size of the model file, plus some headroom for the desktop. Whisper large-v3 turbo is smaller than large-v3.

**Whisper models don't work on Windows.** They need a graphics driver with Vulkan, which current NVIDIA, AMD and Intel drivers include. Update your driver, or use a CPU model.

**The text is in the wrong language or makes no sense.** Set the right language under **Settings → Transcription → Language**, install a model for it, and transcribe the recording again.

**A model won't download.** Try the install again, since it continues where it stopped. If your network blocks it, [install the files by hand](Speech-models.md#installing-without-internet).

**"No speech was detected".** The file is silent or very quiet. Play it in the app to check.

## Importing

**The app can't read a file.** Convert it to MP3, M4A or WAV and import that.

**A BigBlueButton link says the server protects its recordings.** The server only lets signed-in people download them, and a pasted link doesn't carry your sign-in. Ask the person who runs the course or the server for a copy of the recording.

**A BigBlueButton link says no audio was found.** The recording isn't in BigBlueButton's "presentation" format, or it isn't published yet.

**An Adobe Connect link doesn't import.** The recording probably needs a login. Open it in your browser, sign in and copy the address from there, with its `?session=…` part. Or [download the ZIP](Importing-recordings.md#adobe-connect-meetings) yourself.

## Playback

**A file doesn't play on Linux.** Install `gst-plugins-good` and `gst-libav`, or use the AppImage, which includes them.

**A recording stopped playing after I moved the file.** It wasn't copied into the library. Put the file back, or import it again with **Copy imported files into the library** turned on. The Slides tab can be pointed to a moved video.

## AI features

**"No OpenRouter API key".** Add one in Settings. Use **Test** to check it. Or switch **AI provider** to **Local agent** and use a coding agent you have installed.

## Local agents

Press **Test** under **Settings → AI features** after each fix. [Using a local agent](Using-a-local-agent.md) has the details for each agent.

**"agent not installed" or "isn't installed".** The app couldn't find the agent's program. Install it with the command the message shows (it has a copy button), then press **Check again**. For Claude Code and Codex you can instead turn on **Run with npx** if Node.js is installed. If you installed the agent but the app still can't find it, it may be in a folder the app doesn't search; pick **Custom** and enter its full path.

**"This agent needs Node.js 22 or newer".** The Claude Code and Codex adapters are Node.js programs. Install Node.js 22 or newer from [nodejs.org](https://nodejs.org).

**"agent needs sign-in" or "Sign in to … first".** The agent isn't logged in. Run the command the message shows in a terminal and log in, then press **Test** again. Some agents, such as Codex, show a **Sign in** button that does it from the app.

**"The agent didn't respond" or "agent timed out".** It started but didn't answer in time: it has 30 seconds to start (2 minutes through npx) and 3 minutes without any sign of progress while answering. The first start through npx can take a minute or two while it downloads. Press **Test** again; if it keeps failing, the log file has the details.

**"agent stopped unexpectedly".** The agent's process ended in the middle of a request. The next request starts it again. Changing the agent, its model or the AI provider while a request runs also ends it this way. If it keeps happening, check that the agent works on its own in a terminal.

**"the agent declined to answer".** The agent's provider refused the request. Try again, or rephrase the question.

**Answers are slow.** Agents start a session with a large built-in prompt for every request, so they are slower than OpenRouter. Fix transcript is the slowest, since it sends many small parts.

**Semantic search is off with a local agent.** It needs embeddings, which only OpenRouter provides here. Add an **OpenRouter API key** in **Settings → AI features** as well (the field is below the agent's settings); the other AI features keep using the agent.

**An answer is wrong.** Click its citations and listen. If the transcript itself is wrong there, fix the sentence and ask again. A model with more reasoning effort can also help.

**A doc comes out empty or broken.** Try again, or choose a stronger model. Very small models have trouble with long tasks.

## Agents (MCP)

**"Port 47821 is used by another program".** Pick another port in **Settings → Connect your agents (MCP)**, then copy the setup again for each agent.

**An agent can't connect.** Check that the status line under **Let agents on this computer connect** says "Listening". If you changed the port or regenerated the token, copy the setup again. Agents that connect over HTTP need the app open.

**"What Was That About isn't running".** The agent starts the app's command and the app is closed. Reading still works. Open the app to transcribe or change things.

More in [Connecting agents](Connecting-agents.md#when-it-doesnt-work).

## Updates and installing

**Windows warns about the installer.** The installers aren't code-signed yet. Choose **More info → Run anyway**.

**macOS says the app is damaged or can't be opened.** Right-click it and choose **Open**, or run the `xattr` command in [Getting started](Getting-started.md#1-install-the-app).

**The app offers a download instead of updating itself.** That's normal for `.msi` installs on Windows and for larger updates on macOS. Download the new installer and run it.

**The app doesn't start after an update.** Start it a few more times. After three failed starts it goes back to the version that worked. If nothing happens at all, reinstall it. Your library isn't touched.

## Log files

| System | Folder |
|---|---|
| Windows | `%LOCALAPPDATA%\com.whatwasthatabout.desktop\logs` |
| Linux | `~/.local/share/com.whatwasthatabout.desktop/logs` |
| macOS | `~/Library/Logs/com.whatwasthatabout.desktop` |

Found a bug? [Open an issue](https://github.com/deep-in-apeirophobia/what-was-that-about/issues) with what you did, what happened, and the end of the log file. Read the log before you post it, since it can contain file paths.
