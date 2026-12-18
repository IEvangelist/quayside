# AI in Quayside

A proposal for where AI belongs in Quayside and how it's built. Nothing here ships until the principles are agreed.

## Principles

- **Off until you turn it on.** No model is called, and nothing leaves the machine, until you choose a provider in Settings.
- **You choose the provider.** GitHub Copilot, an OpenAI-compatible endpoint (Azure OpenAI, OpenAI, or anything that speaks the API), or a local model (Foundry Local, Ollama). Quayside doesn't ship or host a model.
- **You see what's sent.** Every request can be previewed: the prompt, the logs or findings attached, and the provider it goes to.
- **Secrets stay out.** Environment values, registry credentials, tokens in URLs and anything that looks like a key are redacted before a request is built, using the same masking as the Diagnostics call log.
- **Facts first, AI second.** Quayside computes what it can (traces, preflight findings, scan results, the failing log entry) and AI explains or suggests from those facts. It never replaces a check Quayside can run itself.
- **Nothing happens without you.** AI can propose an action (restart a container, change a Compose file); you confirm it, and it runs through the same code path as the button would.

## Two ways in

### 1. Quayside as an MCP server

Quayside exposes its view of your containers to any agent you already use (GitHub Copilot in VS Code or the CLI, Claude, and others) through the Model Context Protocol.

- **Resources (read):** engines, containers, images, volumes, networks, apps and their graph, recent logs for a container or app, network trace reports, preflight findings, scan reports.
- **Tools (act):** start, stop, restart, remove; pull; build; Compose up and down; run a network trace; run a scan. Destructive or state-changing tools ask for confirmation in Quayside itself, not just in the agent.
- **Transport:** a `quayside mcp` command speaks MCP over stdio and talks to the running app over a per-user named pipe (Windows) or a `0600` Unix socket, so agents configure it like any local MCP server. No TCP port is opened.
- **Implementation:** the official Rust SDK (`rmcp`), with tool handlers calling the same backend functions as the Tauri commands, so behavior and capability gating are identical.

### 2. Assists inside the app

Small, specific moments where an explanation saves real time. Each is a button next to the facts it explains, never a chat box looking for a problem.

| Where | Assist |
|---|---|
| A failed job (pull, build, Compose up) | **Explain This Failure:** the error, the last log lines and the command, explained in plain words with a likely fix |
| An error entry in logs | **Explain:** the entry, its stack trace and the lines around it |
| A network trace verdict | **Why?** in more depth, with the evidence the trace collected |
| Preflight findings on an app | **Suggest a Fix:** a proposed Compose change shown as a diff you can apply |
| Image efficiency findings | **Suggest Dockerfile Changes:** a proposed diff grounded in the files and layers found |

## Settings

A new Settings section, **AI**:

- Provider: Off (default), GitHub Copilot, OpenAI-compatible endpoint, local model.
- Model, and endpoint and key for custom providers (key kept in the OS credential store).
- Preview requests before sending (on by default).
- MCP server: off by default; when on, shows the command to add Quayside to an agent, and which tools need confirmation.

## Open questions

1. GitHub Copilot as a provider: through the Copilot SDK with the user's GitHub sign-in, or only through MCP (where Copilot is the client)?
2. Should MCP tools that change state be allowed at all, or should the first version be read-only?
3. Which assist first: Explain This Failure is the most broadly useful.
