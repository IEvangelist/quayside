---
title: AI and agents
share: Ask Quayside why a container stopped, and fix it with you
card: ai-answer
description: An assistant that finds out what's wrong, makes your images and apps better and answers any question with Quayside's own tools, changing things only once you approve, from a model you choose, and an MCP server that lets your own agent work with your containers.
---

The AI page brings two things together: an assistant that finds out what went wrong, makes things better and answers your questions, using a model you choose and Quayside's own tools, and the MCP server that lets agents like GitHub Copilot and Claude see and work with your containers. Open it from **AI** in the sidebar, press <kbd>Ctrl</kbd> <kbd>I</kbd>, or type "AI" in the command palette.

::shot ai | The AI page, ready with GitHub Copilot, listing what the assistant can look into right now

## Turn it on

AI is off until you choose a provider, and nothing is sent to any model before then. While it's off, the page says what AI would do here and how many things it could look into right now, and the **Provider** choice is how you turn it on.

| Provider | Where requests go |
|---|---|
| GitHub Copilot | GitHub Copilot, signed in through the Copilot CLI or GitHub CLI, or with a token you paste. Requests count toward your Copilot plan |
| OpenAI-Compatible | OpenAI, Azure OpenAI, Microsoft Foundry or any endpoint that speaks the OpenAI API, with your key |
| Local Model | A model server on this PC, such as Ollama or Foundry Local, so requests stay on your machine |

The first time you ask the assistant anything, Quayside downloads the runtime it uses to reach every provider (about 120 MB from GitHub, checked against its published checksum). When a Quayside update moves to a newer runtime, it downloads that one the next time you ask, and removes the old one once the new one is in place. Keys stay in Windows Credential Manager, and nothing goes to GitHub unless you chose Copilot. Once everything works, the header says **Ready** with the provider and model, and the Provider section folds away until you need it.

The assistant works by calling Quayside's tools, so a local model needs tool calling: with Ollama, pick a model tagged **tools**, ideally 7B or larger, since very small models call tools but choose them poorly. Foundry Local takes a downloaded model's id, such as `qwen2.5-0.5b-instruct-generic-cpu:4`, rather than its alias; `foundry cache ls` shows both. If the model can't call tools, isn't downloaded yet or the server isn't running, the panel says which and what to do, and **Test Connection** in the Provider section checks the server and lists its models without sending a prompt. For Azure OpenAI and Microsoft Foundry, the resource's address is enough; a deployment's full URL works too, and the deployment's name is the model.

With [Local models](/docs/local-models) on in Labs, **Found on this PC** lists the chat models the model servers on this computer keep, and choosing one fills in the server, address and model. The Models page's **Use for Quayside AI…** does the same from a model's row, after showing what changes.

## Ask Quayside

Once AI is on, ask anything, from anywhere: press <kbd>Ctrl</kbd> <kbd>J</kbd>, select the sparkle next to search in the title bar, use the field at the top of the AI page, or type a question in the command palette and choose **Ask Quayside: …**. A panel opens beside the page and keeps the conversation while you move around, so you can open a container, ask "Why is this slow?", go to Storage and follow up with "Free up 10 GB".

Each question goes with what's on screen: the page you're on and the container, app, image, volume, network or build you're looking at. The panel says what the next question is about ("Asking about Container api"), and before the first question it suggests a few for the page. **New Conversation** starts over, and <kbd>Esc</kbd> or <kbd>Ctrl</kbd> <kbd>J</kbd> closes the panel without losing anything.

The question field stays at the bottom of the panel while the conversation scrolls above it. <kbd>Enter</kbd> asks and <kbd>Shift</kbd> <kbd>Enter</kbd> starts a new line. The model name beside it switches models; with GitHub Copilot the next follow-up already uses the new one, and with other providers the next conversation does. While the panel is open, notifications appear to its left, so they never cover the question field.

To change how wide the panel is, drag its left edge, use the arrow keys with the edge focused, or choose **Dock width** in its header for **Wider**, **Narrower** and **Default Width**. Quayside keeps the width you pick. **Full Screen** fills the window with the conversation, and notifications then appear at the top, under the panel's header.

::shot ask-dock-width | Ask Quayside beside the Containers page, with its width menu open: Wider, Narrower and Default Width

### Dictation

Select the microphone in the question field to say your question instead of typing it. What you say appears in the field, and nothing is asked until you press **Send**, the arrow beside the microphone. While it listens, bars beside the microphone rise and fall with your voice. Select the microphone again to stop, or press <kbd>Esc</kbd> to throw away what it heard.

The **Dictation** section of the AI page picks how speech becomes text. **Auto** uses your system's speech recognition when it's ready and the on-device model otherwise:

| Choice | How it works |
|---|---|
| Windows Speech | Windows speech recognition, which sends the audio to Microsoft's online speech service. Turn on **Online speech recognition** in Windows Settings, under Privacy & security > Speech, to use it |
| macOS Speech | macOS speech recognition, which may send the audio to Apple |
| On-Device Model | NVIDIA's Nemotron 3.5 ASR, the model VS Code dictates with, running on your computer so the audio never leaves it. It understands English and many other languages. The first time you use it, Quayside asks before downloading it (about 500 MB from GitHub, checked against its published checksum) |

Below the choice, the model has its own row. It says whether the model is installed and how much space it takes, or how big the download is. **Download** fetches it, with a progress bar and **Cancel** while it runs. Once it's installed, **Show in Folder** opens where it's kept and **Remove** deletes it. With AI off, an installed model still shows there so you can remove it.

While AI is off, the sparkle and <kbd>Ctrl</kbd> <kbd>J</kbd> open the AI page so you can set it up.

## Make things better

Beyond finding out what went wrong, a few buttons ask the assistant to improve things, and it does the work with you:

| Button | Where | What it does |
|---|---|---|
| **Optimize Dockerfile** | A build's page, and an image Quayside built | Finds where the image's size and build time go, using the image's [efficiency findings](/docs/image-details#efficiency), proposes a smaller, better-cached Dockerfile and `.dockerignore` (multi-stage builds, slimmer pinned base images, dependency layers that survive code changes, caches cleaned in the same step), builds again and reports the size before and after |
| **Harden This App** | An app's page | Adds health checks, restart policies, memory and CPU limits, pinned image tags, `depends_on` conditions, secrets out of plain environment values and read-only mounts to the compose file, then checks the app again |
| **Free Up Space** | Storage | Lists what's safe to delete with the evidence for each (unnamed images, the build cache, long-stopped containers, unused images and volumes) and removes them one at a time as you approve |
| **Why Is It Slow?** | A running container's Stats tab | Compares CPU and memory with the container's limits, reads its logs and its dependencies, and recommends or makes the change, then measures again |
| **Refine with AI** | [Containerize a Folder](/docs/containerize#refine-with-ai) | Reads what Quayside found in the project and the files it drafted, and changes the drafts where the project needs more: a start command, a health endpoint it serves, system packages, files to leave out. Quayside checks the changed Dockerfile before you use the changes, and nothing is written until **Write Files** |

Every change is a card you approve first, and a file change shows its diff.
## Insights

Insights come right after Ask Quayside on the AI page. They're patterns Quayside notices on its own, from what it already reads, each with what it saw, the numbers behind it and what it recommends. Finding them involves no AI and sends nothing anywhere, so they show whether AI is on or off:

- A container stuck in a restart loop, crashing with an error, killed for running out of memory or failing its health check
- Memory close to its limit or growing steadily, or CPU maxed out, from the usage Quayside samples while you have it open
- An engine that keeps a CPU busy with no container running, on Windows and macOS, while [energy estimates](/docs/container-details#on-battery) are on in Labs
- Space you can get back: unnamed images, the build cache, stopped containers, unused volumes and images no container uses
- A drive holding the engine's data or Quayside's with under 5 GB free (or under 5% of a big drive). An engine whose disk can't grow turns its file system read-only, and the errors from inside its VM don't say why
- Images whose last scan found serious vulnerabilities that have fixes
- Apps whose checks or network checks found problems
- Containers running an image pulled by `latest`, which the next pull can change without warning
- Images with an update published, as one note after a check, and a warning for each update that fixes critical vulnerabilities or isn't signed when the current image is (see [Check for updates](/docs/images#check-for-updates))
- An app that can't publish a port because another container already holds it
- On Windows, a Docker pipe another account or a sandboxed program holds, which Docker tools would reach instead of Quayside ([Docker API and CLI](/docs/docker-api#a-pipe-someone-else-holds))
- A container on a Kubernetes cluster that keeps crashing, runs out of memory, can't pull its image or can't be scheduled, with the cluster's Warning events as evidence

Where Quayside already has the step, it's right there: **Remove Images**, **Clear Cache**, **Restart**, **View Logs**, **View Events**, **Open Checks**, **Open Storage** or **Review Findings**. With AI on, **Fix with AI** hands the insight and its evidence to the assistant, which checks it still holds, finds the cause and fixes it, asking you before it changes anything.

Not relevant right now? **Snooze** hides an insight for a day and **Dismiss** hides it for good; either way it comes back if it gets worse, and the hidden ones are listed below the section to show again. Problems and warnings also show as a count on **AI** in the sidebar and as a small mark on the container or app they're about, which opens the insight.

Quayside only says what its data supports: an engine that doesn't report something, like volume sizes on WSL Containers, simply gets no insight about it. Finding insights adds no polling of its own.

### Everything that needs attention, in one list

The Insights list also holds what the assistant can look into that no insight already covers, so nothing appears twice:

- Pulls, builds and app actions that failed, and builds from the last week that haven't succeeded since
- Containers that exited with an error, ran out of memory, keep restarting or fail their health check
- Apps that are unhealthy, only partly running or whose init step failed, and apps whose last check found problems
- The most serious vulnerabilities in images you've scanned, critical before high and fixable ones first

Problems come first, then warnings. Each of these rows links to what it's about and has its own button: **Diagnose** for something that went wrong, **Fix with AI** for an app's check, **Explain** for a vulnerability. One click starts it; there's no extra step.
## Inside the assistant

The assistant starts from the facts Quayside already found, then looks further with Quayside's own tools: it reads logs, inspects containers, checks memory and CPU, reads the app's compose file and Dockerfiles, runs the app's checks and reads build history and scan reports. Each thing it does shows as a step in plain words, such as "Read the last 100 lines of logs from api", and you can open a step to see exactly what it read.

When it knows the cause, it proposes the fix. Anything that changes something, like restarting a container, rebuilding a service, applying an app's changes or editing its compose file, shows as a card right in the panel with exactly what will happen (a file edit shows the diff), and nothing happens until you press **Approve**. **Deny** tells it no, and a card left for 2 minutes counts as no. With 20 seconds left, the card says so and offers **More Time**, which adds 2 minutes, up to 10 times, while the step waits. After a change, it checks again (the app's checks, a trace, the logs) and says whether it worked. When an answer proposes changes the assistant hasn't made yet, the panel asks **Want Quayside to do this?** under it: **Do It** has the assistant make them, each on its own card, and **No Thanks** leaves things as they are.

::diagram assistant-loop | Nothing changes until you press Approve

The answer streams in below the steps. Ask a follow-up in the field at the bottom of the panel, beside the model picker, and it carries on with everything it already knows. **Stop** ends it at any point, and each question gets at most 24 steps. When the provider reports it, a quiet line under each answer says how many tokens it took, such as "1.2k tokens in, 340 out", and with GitHub Copilot, what it charged in AI credits. **Copy** sits beside it.

::shot ai-answer | The answer: what the vulnerability is, why this image carries it, and what to do

The first step, **Started from what Quayside found**, opens to the facts and instructions exactly as they went, how many tool results followed, and how many values were hidden. Secrets, keys, tokens and every environment value are hidden before anything leaves this PC, in the facts and in everything the tools read. To see each request before it goes, turn on **Show each request before sending** in the Provider section; the panel then waits for **Send**.

::shot ai-preview | With Show each request before sending on: the facts for one vulnerability, with two values hidden

When nothing needs a look, the Insights list says so and lists what it watches for. The same buttons also sit next to the facts they start from across Quayside, and the command palette offers the ones on screen.

## Diagnose in the background

Turn on **Diagnose new problems in the background** in the Provider section and the assistant looks into each new problem Insights finds without being asked. It uses read-only tools: it never changes anything, never opens an approval card, and ends with the fix as steps for you to take. It runs one at a time, at most 5 an hour and once a day per problem, and only for problems that appear after you turn it on. The answer goes to Recent sessions with what it cost, the insight gets **Read Answer**, and a notification tells you it's ready. It's off by default, since every run uses your provider (Copilot AI credits with GitHub Copilot).

Under a finished answer, **Hand Off** passes the conversation to your own agent: **Continue in VS Code** opens Copilot chat with it filled in, and **Copy Copilot CLI Command** copies a command to paste in a terminal.

> [!NOTE]
> A model writes each answer from Quayside's facts and tools. Check it before acting on it.

## Recent sessions

Your last 20 conversations stay on the page, newest first, follow-ups included, so you can read one again, copy it or ask again. Quayside keeps the question, what it was about, the model and the answers, but never the facts or tool results it sent. **Clear** forgets them all. A question keeps the language it was asked in, and after you change the language, **Read Answer** still finds the answers given before.

## Agents and MCP

Quayside is also an MCP server ([MCP server](/docs/mcp-server) has the setup and every tool), so the agent you already use can list your containers, images and apps, read recent logs, run checks and read scan reports. Turn on **MCP server** in the Agents section, then add Quayside to your agent with the configuration for VS Code, the GitHub Copilot CLI or Claude Desktop. Each one has the real path to Quayside and a copy button, under **Copy the configuration yourself**.

::shot ai-agents | The Agents section: the MCP server on, an agent's recent calls and the configuration for VS Code

Agents can read without asking. Anything that changes something, like starting, stopping or restarting a container, pulling or scanning an image, or tracing a request, first asks you in a Quayside dialog that names the agent and what will happen, and removing anything asks every time. **Recent activity** shows what each agent asked for and how it ended (Answered, Allowed by you or Denied by you), and **Open Call Log** shows every call in Diagnostics. Nothing listens on the network: agents reach Quayside through a pipe only your Windows account can open.

> [!TIP]
> While AI or the MCP server is on, a small sparkle in the status bar shows where both stand and opens the AI page. Searching Settings for AI, Copilot, a model or MCP leads here too.
