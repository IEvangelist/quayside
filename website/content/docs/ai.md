---
title: AI and agents
share: Ask Quayside why a container stopped, in plain words
card: ai-answer
description: Plain-words explanations of what went wrong, from a model you choose, and an MCP server that lets your own agent work with your containers.
---

The AI page brings two things together: explanations of what went wrong, written by a model you choose from facts Quayside already found, and the MCP server that lets agents like GitHub Copilot and Claude see and work with your containers. Open it from **AI** in the sidebar, press <kbd>Ctrl</kbd> <kbd>I</kbd>, or type "AI" in the command palette.

::shot ai | The AI page, ready with GitHub Copilot, listing what Quayside can explain right now

## Turn it on

AI is off until you choose a provider, and nothing is sent to any model before then. While it's off, the page says what AI would do here and how many things it could explain right now, and the **Provider** choice is how you turn it on.

| Provider | Where requests go |
|---|---|
| GitHub Copilot | GitHub Copilot, signed in through the Copilot CLI or GitHub CLI, or with a token you paste. Requests count toward your Copilot plan |
| OpenAI-Compatible | OpenAI, Azure OpenAI, Microsoft Foundry or any endpoint that speaks the OpenAI API, with your key |
| Local Model | A model server on this PC, such as Ollama or Foundry Local, so requests stay on your machine |

The first time you ask for an explanation, Quayside downloads the runtime it uses to reach every provider (about 120 MB from GitHub, checked against its published checksum). Keys stay in Windows Credential Manager, and nothing goes to GitHub unless you chose Copilot. Once everything works, the header says **Ready** with the provider and model, and the Provider section folds away until you need it.

## Ready to explain

This list is everything on the current engine that an assist can explain, worked out from what Quayside already keeps track of:

- Containers that exited with an error, ran out of memory, keep restarting or fail their health check
- Pulls, builds and app actions that failed, and builds from the last week that haven't succeeded since
- Apps that are unhealthy, only partly running or whose init step failed, and apps whose last check found problems
- The five most serious vulnerabilities in images you've scanned, critical before high and fixable ones first

Each row links to what it's about and has its own button, such as **Explain Why It Stopped** or **Suggest a Fix**, and the answer opens in a dialog. With **Preview requests before sending** on (the default), you first see exactly what Quayside will send, with secrets, keys and environment values already hidden, and nothing goes until you press **Send**.

::shot ai-preview | Before anything is sent: the facts for one vulnerability, with two values hidden

The answer streams into the same dialog. It leads with the cause, says how much it matters here, and ends with what to do, often a command or a compose change you can copy.

::shot ai-answer | The answer: what the vulnerability is, why this image carries it, and what to do

When nothing needs explaining, the page says so and lists what it watches for. The same Explain buttons also sit next to the facts they explain across Quayside, and the command palette offers the ones on screen.

> [!NOTE]
> A model writes each answer from Quayside's facts. Check it before acting on it.

## Recent explanations

Your last 20 answers stay on the page, newest first, so you can read one again, copy it or ask again. Quayside keeps the question, what it was about, the model and the answer, but never the facts it sent. **Clear** forgets them all.

## Agents and MCP

Quayside is also an MCP server ([MCP server](/docs/mcp-server) has the setup and every tool), so the agent you already use can list your containers, images and apps, read recent logs, run checks and read scan reports. Turn on **MCP server** in the Agents section, then add Quayside to your agent with the configuration for VS Code, the GitHub Copilot CLI or Claude Desktop. Each one has the real path to Quayside and a copy button.

::shot ai-agents | The Agents section: the MCP server on, an agent's recent calls and the configuration for VS Code

Agents can read without asking. Anything that changes something, like starting, stopping or restarting a container, pulling or scanning an image, or tracing a request, first asks you in a Quayside dialog that names the agent and what will happen, and removing anything asks every time. **Recent activity** shows what each agent asked for and how it ended (Answered, Allowed by you or Denied by you), and **Open Call Log** shows every call in Diagnostics. Nothing listens on the network: agents reach Quayside through a pipe only your Windows account can open.

> [!TIP]
> While AI or the MCP server is on, a small sparkle in the status bar shows where both stand and opens the AI page. Searching Settings for AI, Copilot, a model or MCP leads here too.
