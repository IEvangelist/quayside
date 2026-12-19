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

## Decisions

Agreed on 2026-12-18.

- **Principles:** as above.
- **GitHub Copilot** is both an MCP client of Quayside and a provider inside the app, signed in with GitHub.
- **The MCP server** offers read resources and actions; every action that changes something is confirmed in Quayside itself.
- **Assists:** all four (Explain This Failure, Explain on error log entries, Why? on traces, Suggest a Fix on preflight findings).
- **Providers:** GitHub Copilot, any OpenAI-compatible endpoint (including Azure OpenAI and Microsoft Foundry), and local models (Foundry Local, Ollama).

## How it's built

- **One client for every provider:** the Copilot SDK's Rust crate (`copilot-sdk`) runs the agent runtime inside Quayside. GitHub Copilot uses the user's GitHub sign-in; every other provider is the SDK's bring-your-own-key mode with `github.capi.enabled: false`, so nothing goes to GitHub when you pick another provider.
- **Assists are narrow sessions:** a system prompt per assist, the facts Quayside already computed as context, and no tools that change anything.
- **The MCP server** is the official Rust SDK (`rmcp`). `quayside mcp` speaks stdio and relays to the running app over a per-user named pipe, so agents configure it like any local MCP server and no network port opens.

## Order of work

1. Settings › AI with Off as the default, the provider picker, request preview and redaction (shared with the Diagnostics call log masking).
2. Explain This Failure on failed jobs, then Explain on error log entries.
3. The MCP server: resources first, then actions with in-app confirmation.
4. Why? on traces and Suggest a Fix on preflight findings.
