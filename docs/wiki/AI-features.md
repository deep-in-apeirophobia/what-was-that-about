# AI features

These are optional. They run in one of two ways, chosen under **Settings → AI features → AI provider**:

- **OpenRouter.** You need an [OpenRouter](https://openrouter.ai/keys) account. OpenRouter passes your request to the AI model you choose and charges you per use. The app adds nothing to the price.
- **Local agent.** A coding agent you already have on this computer and are signed in to, such as Claude Code, Codex, Gemini CLI or Antigravity, does the work under your account with its provider. No OpenRouter key is needed. [Using a local agent](Using-a-local-agent.md) explains how to set one up.

Everything on this page works with either, except [semantic search](Search-and-topics.md#search-by-meaning), which always needs an OpenRouter key.

## Set it up with OpenRouter

1. Create a key at [openrouter.ai/keys](https://openrouter.ai/keys).
2. Paste it in **Settings → AI features** and press **Save**. **Test** checks that it works.
3. Pick a language model, or keep the default.

A one-hour recording is roughly 40,000 tokens. With the cheap models the app suggests, reading it costs a fraction of a cent. You can change the model and its reasoning effort in Settings or from the arrow next to the Analyze button. The choice applies to every AI feature.

With a local agent, cost depends on the agent's own plan, and the model list comes from the agent. Agents start more slowly and answer more slowly than OpenRouter, most of all for **Fix transcript**, which sends the transcript in many small parts.

## Analyze

Gives a recording a title, a summary, key points, chapters, topics, action items and a few questions you might ask. If speakers are detected and unnamed, it also suggests names.

![The Summary tab, with a summary and action items that can be added to Tasks](images/summary.png)

The first time, the button reads **Fix transcript & analyze**, because it corrects the transcript before reading it. To do only one of the two, use the arrow next to the button. **Settings → Analyze automatically** runs the analysis after every transcription.

## Fix the transcript

The model corrects misheard words, spelling and punctuation, and keeps the way people spoke. Corrected words are highlighted. Hover one to see what the speech model wrote. You can undo a single sentence from its menu or restore the whole transcript from the recording's **…** menu.

## Ask

Ask a question about one recording in its **Ask AI** tab, or about all of them on the **Ask** page.

![The Ask page, answering a question about the whole library with links to the moments](images/ask-library.png)

Answers link to the sentences they come from. Click a time to hear it. That's the quickest way to check an answer, and worth doing for anything that matters, because AI models make mistakes.

- Keep as many conversations as you like and switch between them above the chat.
- Attach images, or record a voice message with the microphone button. If the model accepts audio, a voice message of up to five minutes is sent to it as sound. Otherwise the app transcribes it on your computer and sends the text. If the model can't take images, a small OpenAI model on OpenRouter describes them. A local agent that can't take images gets a line saying an image was attached instead, or the description if the image already has one from before you switched; nothing goes to OpenRouter.
- Choose **All speakers** below the conversation to limit the question to what certain people said.

## Docs

Docs are small interactive pages made from a recording. Choose mind map, timeline, flashcards, quiz, meeting minutes or glossary, or describe what you want.

![The Docs tab with the available formats](images/docs.png)

Items in a doc can jump to the moment they come from, and some follow along while the recording plays. To change a doc, type what you want in **Ask for a change…** at the top.

![An interactive timeline, highlighting the chapter that is playing](images/doc-open.png)

## What gets sent

Transcript text, your notes and chat, and the images or voice messages you attach, to OpenRouter or, with a local agent, through the agent to its provider. The app sends them when you use one of these features, and after each transcription if you turned on **Analyze automatically**. The app never sends the audio of your recordings on its own. An audio file you attach to a question is treated like a voice message. [Privacy](Privacy.md) has the full list, and [How the AI features work](How-the-AI-features-work.md) explains how the app decides what to send.
