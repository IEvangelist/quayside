# AI in Quayside

A proposal for where AI belongs in Quayside and how it's built. Nothing here ships until the principles are agreed.

## Principles

- **Off until you turn it on.** No model is called, and nothing leaves the machine, until you choose a provider on the AI page.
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

AI started as a Settings section and moved to a page of its own, **AI** (see The AI page below), so the setup sits next to what it's for:

- Provider: Off (default), GitHub Copilot, OpenAI-compatible endpoint, local model.
- Model, and endpoint and key for custom providers (key kept in the OS credential store).
- Preview requests before sending (on by default).
- MCP server: off by default; when on, shows the command to add Quayside to an agent, and which tools need confirmation (see The MCP server below).

Settings keeps one row, AI and agents, with the current state and Open AI; searching Settings for AI, Copilot, OpenAI, Ollama, model, key, MCP or agent finds it. The old links (`/settings?section=ai` and `section=mcp`) open the AI page.
## Decisions

Agreed on 2026-12-18.

- **Principles:** as above.
- **GitHub Copilot** is both an MCP client of Quayside and a provider inside the app, signed in with GitHub.
- **The MCP server** offers read resources and actions; every action that changes something is confirmed in Quayside itself.
- **Assists:** all four (Explain This Failure, Explain on error log entries, Why? on traces, Suggest a Fix on preflight findings).
- **Providers:** GitHub Copilot, any OpenAI-compatible endpoint (including Azure OpenAI and Microsoft Foundry), and local models (Foundry Local, Ollama).

## How it's built

- **One client for every provider:** the Copilot SDK's Rust crate (`copilot-sdk`) talks to the Copilot runtime. GitHub Copilot uses the user's GitHub sign-in; every other provider is the SDK's bring-your-own-key mode with `github.capi.enabled: false`, so nothing goes to GitHub when you pick another provider.
- **Assists are narrow sessions:** a system prompt per assist, the facts Quayside already computed as context, and no tools that change anything.
- **The MCP server** is the official Rust SDK (`rmcp`). `quayside mcp` speaks stdio and relays to the running app over a per-user named pipe, so agents configure it like any local MCP server and no network port opens.

### As built (assists and their setup)

- **Runtime, downloaded on first use.** The SDK's default build bundles its runtime into the app: about 170 MB more in the executable (a minimal program grew to 173 MB). Quayside instead depends on `copilot-sdk` 2.0.15 with only its `runtime` feature (its client adds about 5 MB to the release binary, 15.6 to 20.5 MB, and under a minute to a clean release build) and downloads the runtime that SDK version pins, `github-copilot-1.0.128-<platform>.tgz` from the `github/copilot-cli` release (112 MB on Windows x64, about 218 MB unpacked), verifies it against the SHA-256 the SDK pins, and unpacks it into Quayside's data folder (`ai/runtime/<version>`) the way the SDK's build script does. The AI page offers it as Download Runtime, an Activity job. A development build also finds the copy the SDK's build script cached. `ai::runtime` holds the pins; a test fails when Cargo.lock's `copilot-sdk` moves without them.
- **A child process, not in-process.** The runtime runs as `copilot-runtime` beside Quayside rather than as the 178 MB in-process library: a crash can't take the window down, and it's stopped after five idle minutes so AI costs nothing while unused. It starts in about 0.3 s, with its own state folder (`ai/home`), client telemetry off, and `ClientMode::Empty`.
- **Sign-in for Copilot.** Automatic by default: the runtime uses the Copilot CLI's sign-in, then GitHub CLI's (`gh auth token`). A pasted token is the fallback, kept in Windows Credential Manager. The AI page shows who is signed in and how ("Signed in as … through GitHub CLI"). Other providers get no GitHub identity at all.
- **Providers.** OpenAI-compatible endpoints are `type: openai` connections; an address with no path gets `/v1` (or `/openai/v1` on Azure OpenAI and Foundry hosts), Chat Completions or Responses is a choice, and a key is never sent over plain http to anything but this PC. Local presets: Ollama at `localhost:11434/v1`, Foundry Local at the port its CLI reports (`foundry service status`), or any address. Test Connection lists the endpoint's models without sending a prompt. Settings live in `ai.json`; keys only ever in the credential store.
- **Sessions.** Each assist is a new session with the system message replaced, no tools, the built-in GitHub MCP server, skills and custom instructions off, and every permission request denied. Answers stream into the panel and can be stopped; each request is listed in Diagnostics (provider, model, characters sent, values redacted; never the text).
- **What each assist sends.** Always the engine name. Explain This Failure: the job, error and detail, the failing engine command from the call log, the failed build step and its output, and the last 40 output lines. Explain: the entry's message, raw line, fields and stack trace, and up to 15 lines before and 5 after from the same container. Why?: every trace step with its summary, explanation, commands and output, and the verdict. Suggest a Fix: the finding and the compose file (only the services involved when it's over 16 KB). Prompts are capped at 24 KB, oldest output first.
- **More facts, gathered by Quayside itself.** Explain Why It Stopped / Why It's Unhealthy (a container that exited non-zero, was OOM-killed, is restarting or dead, or fails its health check; on its page and in its row's menu): the container's state from `inspect` (exit code, OOM flag, error, restart count and policy, memory limit, times), the health check and its last five results, the command and image, and the last 40 log lines. Environment, labels and mounts are left out. Explain on an app (Unhealthy, Init failed or partly running; next to its status): each container's role, state, exit code and health, the start order, the last 20 lines of up to three failing containers, and its preflight problems and warnings. Explain on a vulnerability (each row of an image's Security tab): the advisory, package, installed and fixed versions and severity, the scanner, the image's platform and base image label, and which containers use it, running or stopped. Explain on logs now covers warning entries as well as errors.
- **Finding them.** The AI page says when the provider is ready ("Ready · GitHub Copilot · Auto"), lists everything that can be explained right now, and lists where each assist appears; turning AI on the first time shows one toast pointing to Ready to explain. While AI is on, the command palette has an Explain section: every assist on screen (each registers while it's shown) plus the three latest failed jobs. Assists from a row's menu or the palette open in a dialog.
- **Redaction** (`ai::redact`) runs on every piece before the prompt exists: private keys, `Authorization` and cookie headers, credentials and secret-looking parameters in URLs, GitHub, GitLab, AWS, OpenAI, Slack, Google, Stripe, npm and Hugging Face token shapes, JWTs, Azure connection-string keys, `--password`-style flags, every `-e NAME=value` and compose `environment:` value, and any `key=value` or `key: value` whose key names a secret. The home folder becomes `~`. The preview shows the count.
- **Suggest a Fix** asks for FIND/REPLACE blocks, applies them as text like Add Watch Rules (each FIND must match exactly once; a `[redacted]` in it matches the hidden value, which is put back), parses the result again, runs preflight on it to say whether the finding goes away, and shows a diff. Apply asks first and writes only if the file hasn't changed since.

### The AI page

A sidebar item (sparkles, under Deploy, before Diagnostics), `#/ai`, Ctrl+I and Go to AI in the command palette. It sits with the tools in the sidebar's lower group: like Diagnostics, it's about understanding what Quayside's other pages show, not a kind of object on the engine. It's Operate mode: state first, then what you can do about it.

- **Header:** a lamp and word (Off, Almost ready, Ready), the provider and model when ready, and the MCP server's state ("MCP server on, 1 agent connected").
- **Off:** what AI does here in one paragraph, how many things it could explain right now ("2 containers in trouble and 1 failed job or build"), and the Provider choice, which is the way to turn it on. Nothing else nags about it.
- **Provider:** the setup rows (provider, runtime, sign-in, model, endpoint, key, API, server presets, Test Connection, preview). Open while setting up; folded once ready, since the header already says which provider and model.
- **Ready to explain:** everything on the active engine an assist can explain, computed from what Quayside already keeps: containers that exited non-zero, are restarting or dead, or fail their health check; failed jobs in Activity this session; apps that are Unhealthy, Init failed or partly running; apps whose last preflight (from Start or the Checks tab, never run just for this page) found problems; failed builds from the last week whose image hasn't built since; and the five most severe findings in saved scan reports (critical before high, then ones with a fix, then images a container uses). Each row has the object's link, its lamp or severity, one line of fact and its assist button, which opens the same panel in a dialog, as the palette does. Empty: "Nothing needs explaining right now" and what Quayside watches for.
- **Recent explanations:** the last 20 answers, newest first, one per question and subject. Each opens to read again, with Copy, Ask Again, Go to the subject and Forget; Clear forgets them all. Kept in local storage across restarts: the question, subject, provider, model, time and answer (cut at 16,000 characters), never the facts that were sent. After a restart, Ask Again is offered only for assists whose facts Quayside gathers itself by name (a container, an app).
- **Agents:** the MCP server switch and status, recent agent activity from the call log (agent, tool, how many times in a row, and the outcome: Answered, Allowed by you, Allowed for this session, Denied by you, Not answered, Failed), the configuration snippets for VS Code, the Copilot CLI and Claude Desktop, and which tools answer and which ask. Open Call Log opens Diagnostics filtered to Agents.
- **Cost:** it reads the same queries the Containers, Apps, Builds and Security pages use, so engine events keep them fresh and it adds no engine commands. Only the riskiest four images' saved reports are read in full (files, not engine calls). Agent activity reads the call log from where it last stopped: on arrival, when an agent connects, leaves or starts an action, and every 5 seconds only while an agent is connected and the window is showing, an in-app call that never reaches the engine.
- **Status bar:** while AI or the MCP server is on, a sparkle among the quiet tools opens the AI page; its tooltip and name say where both stand. It's absent while both are off, so it never advertises.

## The MCP server

Built as agreed: `src-tauri/src/mcp/`, on the official Rust SDK (`rmcp` 3.16).

### How it runs

- **`quayside mcp`** is the command an agent runs. `main.rs` checks for it before Tauri starts, so there's no window, WebView, tray or single-instance hand-off. The executable stays a GUI-subsystem program (no console window flashes); a GUI-subsystem process still inherits the stdin and stdout pipes its parent hands it, which is all an MCP client provides. Verified with the built executable.
- **The relay:** `quayside mcp` copies bytes between its stdio and a per-user named pipe, `\\.\pipe\quayside-mcp-<user SID>` (`quayside-mcp-debug-<SID>` for debug builds, which keep their own data too). The MCP server itself runs inside the app, with the same backend functions as the Tauri commands.
- **Not listening:** if Quayside isn't running or its server is off, `quayside mcp` answers every request with an error that says to open Quayside and turn the server on on the AI page. It never launches the app on its own.
- **macOS and Linux (later):** the same code serves a Unix socket in a `0700` folder in the user's runtime directory, with the socket itself `0600`.

### Security

- **Off by default.** The pipe exists only while the switch on the AI page is on. Turning it off closes it and disconnects every agent.
- **Only you:** the pipe's DACL grants the current user and nobody else (`D:P(A;;GA;;;<SID>)`), remote clients are rejected, and the first instance is created exclusively so another program can't take the name first. `quayside mcp` also checks that the pipe's server runs as you, so another account can't stand in for Quayside while it's closed.
- **Inputs:** each tool's arguments are parsed strictly (unknown fields are refused) and every name, ID and image reference goes through the same operand check as the app's own commands, so nothing can become a flag. Containers and apps are looked up on the engine before anything runs, and the prompt names what was found.
- **Outputs:** lists stop at 500 items, logs at 1,000 lines of 2,000 characters, and any result at 256 KB. Secrets are masked with the Diagnostics call log's rules (secret-looking keys and flags, tokens, URL passwords, `Authorization` headers), and inspect output masks every environment value, keeping the names.
- **Audit:** every call is recorded in the Diagnostics call log (kind Agents, operation `MCP · <tool>`) with the agent's name, the masked arguments, how long it took, and the answer you gave.
- **Engine scoping:** tools always use the engine that's active in Quayside. An action allowed after you switched engines fails rather than run on the other one.




| Tool | What it does | Asks |
|---|---|---|
| `get_engines` | Engines found, whether each is ready, capabilities, which is active | No |
| `list_containers` | Containers, optionally one app's or only running ones | No |
| `list_images`, `list_volumes`, `list_networks` | What's on the active engine | No |
| `inspect` | One container, image, volume or network, secrets masked | No |
| `get_logs` | Recent lines from a container or every container in an app | No |
| `list_apps`, `get_app` | Apps, and one app's model and graph | No |
| `get_preflight` | An app's preflight findings | No |
| `get_network_findings` | Network findings for a container, an app or everything | No |
| `list_scan_reports`, `get_scan_report` | Saved scan summaries, and one report's most severe findings | No |
| `start_container`, `stop_container`, `restart_container` | As the buttons do | Yes |
| `pull_image` | Pulls an image, with layer progress in Activity | Yes |
| `start_app`, `apply_app_changes`, `stop_app`, `restart_app` | App lifecycle; start and apply run preflight first and list any problems in the prompt | Yes |
| `run_network_trace` | Traces a request from one container to another target | Yes |
| `scan_image` | Scans an image with Trivy or Grype and saves the report | Yes |
| `remove_container`, `remove_app` | Deletes a container, or an app's containers and networks (and volumes when asked) | Always |

Resources mirror the read tools: `quayside://engines`, `…/containers`, `…/images`, `…/volumes`, `…/networks`, `…/apps`, `…/network/findings`, `…/security/reports`, and the templates `quayside://containers/{container}`, `…/containers/{container}/logs`, `…/apps/{app}`, `…/apps/{app}/logs`, `…/apps/{app}/preflight` and `…/images/{image}/scan`.

### Confirmation

- An action opens a dialog in Quayside (the window shows if it was hidden or minimized, and flashes in the taskbar): the agent's name from its MCP handshake, the question, exactly what will happen, and the engine.
- **Deny** has focus, and Escape denies. **Allow** and **Allow for This Session** stay disabled for a moment after the dialog appears, so a key press meant for something else can't answer it.
- **Allow for This Session** covers that tool until the agent disconnects. It isn't offered for destructive actions (`remove_container`, `remove_app`), which ask every time.
- Unanswered requests are denied after 2 minutes, and the agent is told to ask you rather than retry. Agents that asked for progress hear that the call is waiting for you.
- Allowed actions run as jobs in the Activity panel ("· asked by" the agent), can be cancelled there, and end with the usual notification.

### Adding Quayside to an agent

The AI page's Agents section shows these with the real path to `quayside.exe` and copy buttons.

VS Code (`.vscode/mcp.json`, or MCP: Open User Configuration):

```json
{ "servers": { "quayside": { "type": "stdio", "command": "C:\\Users\\you\\AppData\\Local\\Quayside\\quayside.exe", "args": ["mcp"] } } }
```

GitHub Copilot CLI (`~/.copilot/mcp-config.json`):

```json
{ "mcpServers": { "quayside": { "type": "local", "command": "C:\\Users\\you\\AppData\\Local\\Quayside\\quayside.exe", "args": ["mcp"], "tools": ["*"] } } }
```

Claude Desktop (`claude_desktop_config.json`):

```json
{ "mcpServers": { "quayside": { "command": "C:\\Users\\you\\AppData\\Local\\Quayside\\quayside.exe", "args": ["mcp"] } } }
```
## Order of work

1. Settings › AI with Off as the default, the provider picker, request preview and redaction (shared with the Diagnostics call log masking).
2. Explain This Failure on failed jobs, then Explain on error log entries.
3. The MCP server: resources first, then actions with in-app confirmation.
4. Why? on traces and Suggest a Fix on preflight findings.
