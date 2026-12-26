# AI in Quayside

A proposal for where AI belongs in Quayside and how it's built. Nothing here ships until the principles are agreed.

## Principles

- **Off until you turn it on.** No model is called, and nothing leaves the machine, until you choose a provider on the AI page.
- **You choose the provider.** GitHub Copilot, an OpenAI-compatible endpoint (Azure OpenAI, OpenAI, or anything that speaks the API), or a local model (Foundry Local, Ollama). Quayside doesn't ship or host a model.
- **You see what's sent.** Every conversation's first step, Started from what Quayside found, opens to the instructions, the facts, how many tool results followed and how many values were hidden. Showing each request before it goes is a setting.
- **Secrets stay out.** Environment values, registry credentials, tokens in URLs and anything that looks like a key are redacted before a request is built, using the same masking as the Diagnostics call log.
- **Facts first, AI second.** Quayside computes what it can (traces, preflight findings, scan results, the failing log entry) and AI explains or suggests from those facts. It never replaces a check Quayside can run itself.
- **Nothing happens without you.** The assistant can propose an action (restart a container, change a Compose file); it shows as an approval card with exactly what will happen, and runs only after you approve it, through the same code as the button or MCP tool.

## Two ways in

### 1. Quayside as an MCP server

Quayside exposes its view of your containers to any agent you already use (GitHub Copilot in VS Code or the CLI, Claude, and others) through the Model Context Protocol.

- **Resources (read):** engines, containers, images, volumes, networks, apps and their graph, recent logs for a container or app, network trace reports, preflight findings, scan reports.
- **Tools (act):** start, stop, restart, remove; pull; build; Compose up and down; run a network trace; run a scan. Destructive or state-changing tools ask for confirmation in Quayside itself, not just in the agent.
- **Transport:** a `quayside mcp` command speaks MCP over stdio and talks to the running app over a per-user named pipe (Windows) or a `0600` Unix socket, so agents configure it like any local MCP server. No TCP port is opened.
- **Implementation:** the official Rust SDK (`rmcp`), with tool handlers calling the same backend functions as the Tauri commands, so behavior and capability gating are identical.

### 2. Assists inside the app

Small, specific moments where the assistant saves real time: a button next to the facts it starts from, and one open conversation, Ask Quayside, for everything else.

| Where | Assist |
|---|---|
| A failed job (pull, build, Compose up) | **Diagnose:** the error, the last log lines and the command as the starting point; the assistant investigates and fixes |
| A container that stopped or is unhealthy, an app that isn't fully running | **Diagnose** (for a Kubernetes app, with its workloads, pods, Warning events and the troubled containers' last lines) |
| A network trace verdict | **Diagnose**, with the evidence the trace collected |
| Preflight findings on an app | **Fix with AI:** the assistant edits the compose file once you approve the diff, then runs the checks again |
| An error entry in logs, a vulnerability | **Explain:** what it means and what to do, looking further when that helps |
| A build's page, an image Quayside built | **Optimize Dockerfile:** a smaller, better-cached Dockerfile and `.dockerignore` as diffs, a rebuild, and the size before and after |
| An app's page | **Harden This App:** health checks, restart policies, limits, pinned images, `depends_on` conditions, secrets out of `environment` and read-only mounts, as diffs; then the checks again |
| Storage | **Free Up Space:** what's safe to delete, with evidence, each removal approved on its own |
| A running container's Stats tab | **Why Is It Slow?:** use against limits, logs and dependencies; the change, made or spelled out; measured again |
| Anywhere (title bar, Ctrl+J, AI page, command palette) | **Ask Quayside:** any question, with the page and object in view as context, in a dock that keeps the conversation |

## Settings

AI started as a Settings section and moved to a page of its own, **AI** (see The AI page below), so the setup sits next to what it's for:

- Provider: Off (default), GitHub Copilot, OpenAI-compatible endpoint, local model.
- Model, and endpoint and key for custom providers (key kept in the OS credential store).
- Show each request before sending (off by default since the assistant became agentic; a one-time migration turned off the old default in saved settings).
- Dictation: Auto (default), the system's speech recognizer, the on-device model, or Off; and the speech model's download (see Dictation below).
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
- **Assists are agentic sessions:** a system prompt per assist, the facts Quayside already computed as the opening context, and Quayside's own MCP tools registered in-process, so the assistant can investigate, propose and (once approved) act.
- **The MCP server** is the official Rust SDK (`rmcp`). `quayside mcp` speaks stdio and relays to the running app over a per-user named pipe, so agents configure it like any local MCP server and no network port opens.

### As built (assists and their setup)

- **Runtime, downloaded on first use.** The SDK's default build bundles its runtime into the app: about 170 MB more in the executable (a minimal program grew to 173 MB). Quayside instead depends on `copilot-sdk` 2.0.15 with only its `runtime` feature (its client adds about 5 MB to the release binary, 15.6 to 20.5 MB, and under a minute to a clean release build) and downloads the runtime that SDK version pins, `github-copilot-1.0.128-<platform>.tgz` from the `github/copilot-cli` release (112 MB on Windows x64, about 218 MB unpacked), verifies it against the SHA-256 the SDK pins, and unpacks it into Quayside's data folder (`ai/runtime/<version>`) the way the SDK's build script does. The AI page offers it as Download Runtime, an Activity job. A development build also finds the copy the SDK's build script cached. `ai::runtime` holds the pins; tests fail when Cargo.lock's `copilot-sdk` moves without them, or when they differ from the SDK's own snapshot (see Updating the Copilot runtime below). Once the runtime an update pins is installed and verified, the folders earlier versions downloaded are removed (see the same section).
- **A child process, not in-process.** The runtime runs as `copilot-runtime` beside Quayside rather than as the 178 MB in-process library: a crash can't take the window down, and it's stopped after five idle minutes so AI costs nothing while unused. It starts in about 0.3 s, with its own state folder (`ai/home`), client telemetry off, and `ClientMode::Empty`.
- **Sign-in for Copilot.** Automatic by default: the runtime uses the Copilot CLI's sign-in, then GitHub CLI's (`gh auth token`). A pasted token is the fallback, kept in Windows Credential Manager. The AI page shows who is signed in and how ("Signed in as … through GitHub CLI"). Other providers get no GitHub identity at all.
- **Providers.** OpenAI-compatible endpoints are `type: openai` connections; an address with no path gets `/v1` (or `/openai/v1` on Azure OpenAI and Foundry hosts), Chat Completions or Responses is a choice, and a key is never sent over plain http to anything but this PC. Local presets: Ollama at `localhost:11434/v1`, Foundry Local at the port its CLI reports (`foundry server status`, or `foundry service status` before 0.14), or any address. Test Connection lists the endpoint's models without sending a prompt. Settings live in `ai.json`; keys only ever in the credential store. Details and what's been checked against real servers are under Providers in practice below.
- **Sessions.** Each assist is a new session with the system message replaced, Quayside's tools as the only tools (no built-in tools, tool search off), the built-in GitHub MCP server, skills and custom instructions off, and every runtime permission request denied. Answers stream into the panel and can be stopped; each turn is listed in Diagnostics (provider, model, characters sent, values redacted, tool calls, and tokens when the provider reported them; never the text), and each tool call as `AI · <tool>`.
- **What each assist sends.** Always the engine name. Explain This Failure: the job, error and detail, the failing engine command from the call log, the failed build step and its output, and the last 40 output lines. Explain: the entry's message, raw line, fields and stack trace, and up to 15 lines before and 5 after from the same container. Why?: every trace step with its summary, explanation, commands and output, and the verdict. Suggest a Fix: the finding and the compose file (only the services involved when it's over 16 KB). Prompts are capped at 24 KB, oldest output first.
- **More facts, gathered by Quayside itself.** Explain Why It Stopped / Why It's Unhealthy (a container that exited non-zero, was OOM-killed, is restarting or dead, or fails its health check; on its page and in its row's menu): the container's state from `inspect` (exit code, OOM flag, error, restart count and policy, memory limit, times), the health check and its last five results, the command and image, and the last 40 log lines. Environment, labels and mounts are left out. Explain on an app (Unhealthy, Init failed or partly running; next to its status): each container's role, state, exit code and health, the start order, the last 20 lines of up to three failing containers, and its preflight problems and warnings. Explain on a vulnerability (each row of an image's Security tab): the advisory, package, installed and fixed versions and severity, the scanner, the image's platform and base image label, and which containers use it, running or stopped. Explain on logs now covers warning entries as well as errors.
- **Finding them.** The AI page says when the provider is ready ("Ready · GitHub Copilot · Auto"), lists everything that can be explained right now, and lists where each assist appears; turning AI on the first time shows one toast pointing to Ask Quayside and Insights (Ready to diagnose has since merged into Insights). While AI is on, the command palette has an Explain section: every assist on screen (each registers while it's shown) plus the three latest failed jobs. Assists from a row's menu or the palette open in a dialog.
- **Redaction** (`ai::redact`) runs on every piece before the prompt exists, and again on every tool result before the model reads it: private keys, `Authorization` and cookie headers, credentials and secret-looking parameters in URLs, GitHub, GitLab, AWS, OpenAI, Slack, Google, Stripe, npm and Hugging Face token shapes, JWTs, Azure connection-string keys, `--password`-style flags (any flag naming a pass, auth, secret, token or key, plus `redis-cli -a` and MySQL's `-p<password>`), every `-e NAME=value` and compose `environment:` value, `ENV NAME value` for a secret-looking name, and any `key=value` or `key: value` whose key names a secret or ends in `pass`, `pwd`, `secret`, `token` or `key`. The home folder becomes `~`. The preview shows the count.
- **Fix with AI** (was Suggest a Fix) edits through `edit_app_file` (below). If a model writes FIND/REPLACE blocks instead, the panel still applies them as text like Add Watch Rules (each FIND must match exactly once; a `[redacted]` in it matches the hidden value, which is put back), parses the result again, runs preflight on it to say whether the finding goes away, and shows a diff. Apply asks first and writes only if the file hasn't changed since.

### The assistant (agentic assists)

The user asked for AI that solves problems, not just explains them, and for one click instead of a preview gate. As built:

- **One click.** `preview` defaults to off. `ai.json` gained a `version`; a file without one (version 0) is migrated once on load: preview off, version 1, saved. The AI page keeps the choice as "Show each request before sending". After each answer a folded **What was sent** shows the instructions, the facts, how many tool results followed and the values hidden.
- **Tools in-process.** `ai::agent::Runner` registers every `mcp::tools` spec as a Copilot SDK tool (`Tool::with_handler`, `skip_permission`, `defer: Never`, tool search off, `available_tools` = exactly these names). Calls run through `mcp::tools::call` with an in-app `Host` (`AgentHost`) that delegates to the app's MCP host for engines, jobs and app actions, but routes confirmations to the panel: `ask` opens a prompt in the conversation's own `confirm::Book` and emits an `approval` event; the panel answers with `ai_agent_decide(jobId, promptId, approve)`. Stopping or ending a turn withdraws every open card, which the waiting call reads as denied. Policies are the MCP ones: reads run at once, changes and deletions ask, and the panel never offers "for this session".
- **Budget and clocks.** 24 tool calls per question; past that the tool answers "answer now" without running, and the panel shows the limit once. The 240-second answer limit and 120-second quiet limit count only model time: they pause while a tool runs or waits for the user (the 2-minute approval timeout and each tool's own limits apply there).
- **Redaction of results.** Tool results already carry the MCP masking; `agent::for_model` runs `ai::redact` over them as well, counts what it hid, and caps each result at 32 KB (file contents keep their paths unshortened so an edit copied from them matches).
- **Instructions.** Investigate with tools before concluding, find the root cause, propose a concrete fix, change things only through tools (each asks the user), one change at a time, and after a change run the check that showed the problem again and say whether it's fixed.
- **Conversations.** A turn that finished or was stopped keeps its session for follow-ups (`ai_assist_follow_up`), up to four at a time, ended when the panel closes (`ai_assist_end`), when settings change, or when the runtime stops after five idle minutes.
- **Events** (`AssistEvent`, camelCase, tagged by `kind`): `status`, `delta`, `note` (what the model said before calling tools; the panel moves it into the timeline), `step` (`{ id, tool, title, status: running|done|failed|denied|unanswered, effect: read|change|destroy, evidence }`), `approval` (`{ step, prompt }`, the MCP prompt shape plus `diff` for file edits), `approvalClosed` (`{ promptId }`) and `limit`. The answer adds `conversation`, `steps`, `hidden` and `usage` (below).
- **Usage per answer.** The runtime emits `assistant.usage` once per model call; `ai::usage::Tally` adds up a turn's `inputTokens` and `outputTokens` (Copilot's, or what an OpenAI-compatible server put in `usage`, which the runtime passes on) and returns `usage: { inputTokens, outputTokens, credits }`, or `null` when no call reported tokens. `credits` is Copilot's charge (`copilotUsage.totalNanoAiu` ÷ 10⁹ AI credits), only when every call in the turn reported one and none said `aiCreditsStatus: "unavailable"`, since a missing charge isn't a zero charge; other providers never report a cost, so it stays `null`. The panel (and so the Ask dock) shows a quiet line under a finished answer, "1.2k tokens in, 340 out", with "· 0.03 AI credits" when Copilot charged, and nothing when usage is unknown. It lives in the lazily loaded panel (`usageLine` in `lib/assistSession.ts`), not the startup bundle.
- **Labels.** Diagnose for failures, containers, apps and traces; Explain for a log entry and a vulnerability; Fix with AI for checks (and insights). Recent sessions became Recent sessions and keep follow-ups.

### Ask Quayside and improvement goals

The user asked for AI that does more than explain: once a provider is set up, one click should just work, and the assistant should diagnose, notice patterns, recommend and improve. As built:

- **Ask Quayside** is one open conversation in a dock beside the page (`components/ai/AskDock.tsx`, loaded the first time it opens), not a modal: the sparkle beside search in the title bar, **Ctrl+J** (open or close; Ctrl+J in a text field too), the Ask Quayside entry at the top of the AI page, Ask Quayside… in the command palette, and, once you type anything there, **Ask Quayside: ‹what you typed›** after the matches (only while AI is on; it's never filtered out). While AI is off, the title bar button and Ctrl+J open the AI page instead.
- **Context.** Each question goes as the `ask` assist with the page it was asked on (`lib/askContext.ts`: the page in words, the route, and the object in view from the route: container, app, image, volume, network or build, with the container's or build's name when Quayside has it). Quayside adds what it already knows (`ai_assist_prepare`): running and stopped containers, which are restarting, dead or unhealthy, the apps, and for the object in view its state and limits (container), its containers (app), its size (image) or its status and error (build). A follow-up asked from another page says where it was asked ("(Asked from the Storage page, /storage.)"); the dock says what the next question is about ("Asking about Container api").
- **The dock** stays mounted once opened, so its conversation survives closing it and moving between pages; New Conversation starts over. Before the first question it shows starter questions for the page (`starterQuestions`). Questions from elsewhere continue the conversation when it's idle, or start a new one. If the runtime stopped after its idle minutes and the conversation ended, the next question starts a new one by itself. Focus moves into the dock when it opens and back when it closes; Esc closes it. Wide windows give it a third column (26rem); under 860px it lays over the page. Drag its left edge to resize it, or focus the edge and use the arrow keys (Shift for bigger steps, Home and End for the narrowest and widest); double-click the edge to go back to 26rem. It stays at least 20rem wide and leaves the page at least 30rem. **Full screen** in its header covers the sidebar and the page, which leave the tab order until you exit full screen or close the dock. The width and full screen are remembered (`quayside.askDock.v1`, `lib/askDock.ts`), with the width in rem so it follows the text size.
- **The composer** (`components/ai/Composer.tsx`) is pinned to the bottom of the dock while the conversation scrolls above it: the "Asking about" line, a multi-line field (Enter asks, Shift+Enter adds a line), the model picker, the mic and Ask. The panel renders its follow-up field there through a portal, so it stays in one place for the first question and every follow-up; while an answer runs you can type, and Ask waits. The model picker writes the same setting as the AI page's Model row and lists the provider's models (`ai_models`) only once it's opened. A Copilot conversation switches to a newly picked model from its next question (`Session::set_model`); other providers keep the model the conversation started with, since it's part of their endpoint.
- **Dictation.** The mic turns speech into text in the field and never sends the question; Esc while listening throws the dictation away. Auto uses the system's recognizer where this computer has one ready, and otherwise the on-device model. Windows speech recognition (WinRT dictation, `ai/voice/winspeech.rs`) captures the microphone itself and streams partial and final text; it uses Microsoft's online speech service, so it's offered only when Online speech recognition is on in Windows Settings, and the AI page says audio leaves the PC. On macOS the web view's `SpeechRecognition` is used (`Info.plist` carries the microphone and speech usage strings). The on-device model is NVIDIA's Nemotron 3.5 ASR (multilingual, int8, the model VS Code's dictation uses), run by sherpa-onnx; both download on first use from sherpa-onnx's GitHub releases (about 500 MB, pinned SHA-256s, `ai/voice/model.rs`) into `ai/voice`. Dictating loads sherpa-onnx's C API library from that folder into Quayside (`ai/voice/stream.rs`) and keeps the model loaded for ten minutes after the last dictation, so only the first one waits for it (a few seconds; what's said meanwhile is kept). `ai_voice_stream` runs one dictation as a job, and the web view sends 16 kHz mono PCM about four times a second as the raw body of `ai_voice_feed` (the job id, then the samples). Words show in the field while they're said, and each phrase is final at a pause or when the mic stops. Audio never leaves the computer. The AI page's Dictation section (`components/ai/DictationSettings.tsx`) holds the choice and the model: its size on disk (`diskBytes`) or download size, and its folder. **Download** runs as an Activity job titled "Download the speech model", and the section and the mic both find that job (`useVoiceModel` in `lib/dictation.ts`). The section's bar reads the job's "Downloaded 120 of 485 MB" lines, which count both archives toward one total in decimal MB, every 2%. **Remove** deletes `ai/voice`. The Copilot CLI's own voice helper isn't reused: it speaks a private protocol and needs Foundry Local's runtime.
- **Improvement goals**, each its own assist and instructions (`ai/context.rs`): **Optimize Dockerfile** (`dockerfile`, a build id: the Dockerfile and `.dockerignore`, the image's size, platform, user and largest layers; it reads where the waste is with `image_efficiency`; propose two to four changes, edit them, `rebuild_image`, report size before and after), **Harden This App** (`harden`: the app, its compose file and checks; health checks, restart policies, `depends_on` conditions, limits, pinned images, secrets, read-only mounts and loopback ports; then `get_preflight` and an offer to apply), **Free Up Space** (`space`: `Backend::disk_overview`, sizes by kind, the largest images with their containers, stopped containers and volumes with what mounts them; a table of what's safe, then one approved removal at a time and a new measurement) and **Why Is It Slow?** (`performance`: limits, a stats sample, recent logs; the cause with numbers, the change with values, a new measurement). Recent sessions can ask these again after a restart, since Quayside gathers their facts by name.
- **New tools** for them, classified like the rest: `get_disk_usage`, `get_image_history` and `image_efficiency` read; `remove_image`, `remove_volume` (each refused while a container uses it) and `prune_build_cache` (Docker Engine) always ask; `rebuild_image` asks first and runs a recorded build again with the same settings as a new build in the history (its id is the job's, so the Builds page shows it running). The file tools take `build` (a build id) as well as `app`: a build reaches its folder's top-level app files and the Dockerfile it named, resolved after symlinks like an app's. `edit_app_file` can create a `.dockerignore` (or `.containerignore`) at the top of an app or build folder that has none, from one edit with an empty find, and only if nothing appeared there meanwhile; nothing else is ever created.

### Providers in practice

Checked in December 2026 (issue #18). Every provider goes through the same runtime, so the end-to-end tests in `ai/tests.rs` run the real runtime against a small OpenAI-compatible server on loopback; the live checks below used the real servers.

- **Ollama, live.** `ollama/ollama` in a throwaway container on WSL Containers, published on `127.0.0.1:11434` like a real install, with the Ollama preset's default `http://localhost:11434/v1`. Test Connection and the model list read `/v1/models`. A Diagnose round trip with qwen2.5:0.5b streamed an answer and reported its tokens (about 4–6k in, 40–60 out over two calls). Small models do call tools, but poorly: qwen2.5:0.5b reached for `restart_app`, `stop_container` and `pull_image` (with an invented image) where a read would do. Every change still asks first, so nothing ran without approval; for real use pick a model of 7B or more with tool support. To repeat it, run `cargo test local_model_live -- --ignored --nocapture` (`QUAYSIDE_LOCAL_MODEL`, `QUAYSIDE_LOCAL_ENDPOINT` and `QUAYSIDE_LOCAL_PRESET=foundry` change the target); it uses a temporary data folder, never your settings.
- **Models without tools.** Assists need tool calling. Ollama refuses a request with tools for such a model (gemma3:270m: "does not support tools", HTTP 400), and the panel says "gemma3:270m can't call tools, and assists investigate with Quayside's tools. Choose a model that supports tool calling on the AI page." (`is_tools_refusal` also knows vLLM's and other servers' wording.) A model that isn't pulled reads "llama3.2 isn't available from Ollama on this PC. Get it with `ollama pull llama3.2`, or choose another model on the AI page.", and Test Connection reports a problem when the chosen model isn't in the list (except on Azure, whose list holds models rather than the deployment names requests use).
- **Not running.** Test Connection reads "Nothing answered at http://localhost:11434/v1. Check the address, and that the server is running." The runtime retries an unreachable provider for about 40 seconds, so before a first turn on a local model Quayside checks that something accepts connections (3-second limit) and otherwise says at once "Quayside couldn't reach Ollama on this PC. Check that it's running and the address on the AI page." A server under Other goes by its address in these messages ("couldn't reach gpu-box.lan:8000").
- **Foundry Local, live** (0.14.0, model cache on D:). `foundry server status` gives the port. `/v1/models` lists the whole catalog (124 ids), so Test Connection lists the models `foundry cache ls -o json` says are downloaded. Chat requests take a variant id such as `qwen2.5-0.5b-instruct-generic-cpu:4` and answer 404 for the alias `qwen2.5-0.5b`, so Test Connection names the id when the chosen model is a downloaded alias. A Diagnose round trip on that CPU build answered in about 15 seconds and reported its tokens (about 6k in, 20 out). Its default pick for the alias was a TensorRT-RTX build that failed to load on the test PC (error 126), so download a `generic-cpu` id where there's no supported GPU.
- **Azure OpenAI and Microsoft Foundry.** No real deployment was available, so these are covered with mock servers only. A host under `.openai.azure.com`, `.services.ai.azure.com` or `.cognitiveservices.azure.com` with no path gets `/openai/v1`; a classic deployment URL (`/openai/deployments/<name>/chat/completions?api-version=…`) or a bare `/openai` becomes `/openai/v1` too, since the v1 API serves the same deployments by name as the model and needs no `api-version`; Foundry's `/models` inference address becomes `/openai/v1` as well. The query is always dropped. Model listing sends the key as `api-key` to Azure hosts and as a bearer token elsewhere; requests through the runtime send `Authorization: Bearer <key>` to `<base>/chat/completions` (or `/responses`), which the v1 API accepts. Unverified against a real resource: that bearer key, the Responses API on Foundry models, and `api-version=preview` features (Quayside never sends one).
- **Copilot's charge, live.** A Diagnose answer on Auto (`cargo test copilot_live -- --ignored --nocapture`, which prints the usage) reported 19,679 tokens in, 436 out and 3.107 AI credits, so the panel reads "19.7k tokens in, 436 out · 3.11 AI credits". At $0.01 a credit that's about 3 cents, in line with GPT-5-class token prices.

### Updating the Copilot runtime

The runtime is pinned twice: the `copilot-sdk` crate version, and the runtime package that crate was built against. Bump them together:

1. `src-tauri/Cargo.toml`: `copilot-sdk = { version = "=<new>", … }`, then `cargo update -p copilot-sdk` so `Cargo.lock` follows.
2. `src-tauri/src/ai/runtime.rs`: `SDK_VERSION` to the crate version; `RUNTIME_VERSION` to the `version=` line of the crate's `cli-version-in-process.txt` (in Cargo's registry, `~/.cargo/registry/src/*/copilot-sdk-<new>/`); and each `PACKAGES` row's SHA-256 from that file's `copilot-<platform>=` lines. Update each row's size (the `content-length` of `https://github.com/github/copilot-cli/releases/download/v<runtime>/github-copilot-<runtime>-<platform>.tgz`); it's only shown on the AI page.
3. Read the crate's `build_support/in_process.rs` for changes to `hostless_runtime_path`, and mirror them in `runtime_path`.
4. Run `cargo test ai::` and `cargo test runtime_download -- --ignored --nocapture` (downloads, verifies, unpacks and starts the new runtime in a temporary folder).

`pins_follow_the_sdk_crate_in_cargo_lock` fails when `Cargo.lock` or `Cargo.toml` moves without `SDK_VERSION`; `pins_match_the_runtime_the_sdk_was_built_against` fails when `RUNTIME_VERSION` or any hash differs from the crate's `cli-version-in-process.txt` (it skips, saying so, when the crate's source isn't in the local Cargo registry).

**On users' machines** the new version downloads into `ai/runtime/<new>` the first time an assist needs it (Download Runtime on the AI page), beside the old one. Only once that folder is complete, checksum-verified and marked installed does Quayside remove what earlier versions left in `ai/runtime` (`runtime::prune_old`): their folders, interrupted installs (`<version>.partial`) and downloads (`github-copilot-<version>-<platform>.tgz.download`), and nothing else. It runs at startup (on a background thread), after Download Runtime finishes, and when the runtime stops after its idle minutes, and never while a turn runs or the runtime is up. Each old folder is renamed (`<version>.removing`) before it's deleted, so one Windows still holds open is left whole and tried again next time. The SDK's own build cache on a development machine is never touched.
### The AI page

A sidebar item (sparkles, under Extensions, before Diagnostics), `#/ai`, Ctrl+I and Go to AI in the command palette. It sits with the app utilities pinned to the bottom of the sidebar: like Diagnostics, it's about understanding what Quayside's other pages show, not a kind of object on the engine or a workflow. It's Operate mode: state first, then what you can do about it.

- **Header:** a lamp and word (Off, Almost ready, Ready), the provider and model when ready, and the MCP server's state ("MCP server on, 1 agent connected").
- **Order:** the header, then Ask Quayside (a field, starter questions, and where else the assistant appears), Insights, Recent sessions, Provider and Agents. While AI is off, the Off text and Provider choice take Ask Quayside's place.
- **Off:** what AI does here in one paragraph, how many things it could look into right now ("2 containers in trouble and 1 failed job or build"), and the Provider choice, which is the way to turn it on. Nothing else nags about it.
- **Provider:** the setup rows (provider, runtime, sign-in, model, endpoint, key, API, server presets, Test Connection, preview, dictation and the speech model). Open while setting up; folded once ready, since the header already says which provider and model.
- **Insights, merged with what's ready to diagnose:** one list of what needs attention. Insights come with what the assistant can diagnose from what Quayside already keeps (containers that exited non-zero, are restarting or dead, or fail their health check; failed jobs this session; apps that are Unhealthy, Init failed or partly running; apps whose last preflight found problems; failed builds from the last week; the most severe findings in saved scan reports), minus anything an insight already covers, dismissed insights included (`attentionList` in `lib/aiPage.ts`: a container by ID, an app by name or by an insight on one of its containers, an app's checks, an image's fixable findings). Problems first, then warnings, then info; insights before the rest at the same severity. A diagnose row has its lamp or severity, the object as a link, its kind, one line of fact, Read Answer when there's an earlier one, and its assist button.
- **Recent sessions:** the last 20 answers, newest first, one per question and subject. Each opens to read again, with Copy, Ask Again, Go to the subject and Forget; Clear forgets them all. Kept in local storage across restarts: the question, subject, provider, model, time and answer (cut at 16,000 characters), never the facts that were sent. After a restart, Ask Again is offered only for assists whose facts Quayside gathers itself by name (a container, an app).
- **Agents:** the MCP server switch and status, recent agent activity from the call log (agent, tool, how many times in a row, and the outcome: Answered, Allowed by you, Allowed for this session, Denied by you, Not answered, Failed), the configuration snippets for VS Code, the Copilot CLI and Claude Desktop, and which tools answer and which ask. Open Call Log opens Diagnostics filtered to Agents.
- **Cost:** it reads the same queries the Containers, Apps, Builds and Security pages use, so engine events keep them fresh and it adds no engine commands. Only the riskiest four images' saved reports are read in full (files, not engine calls). Agent activity reads the call log from where it last stopped: on arrival, when an agent connects, leaves or starts an action, and every 5 seconds only while an agent is connected and the window is showing, an in-app call that never reaches the engine.
- **Status bar:** while AI or the MCP server is on, a sparkle among the quiet tools opens the AI page; its tooltip and name say where both stand. It's absent while both are off, so it never advertises.

### Insights

Explanations answer a question someone asked; insights are Quayside noticing patterns on its own and saying what to do. Detection is deterministic and local (`src-tauri/src/insights`): no model is involved, nothing leaves the PC, and it works with AI off. With AI on, each insight also offers **Fix with AI**, the `insight` assist, which hands the insight to the assistant to confirm, find the cause and fix.

- **Where:** an Insights section at the top of the AI page (also while AI is off), most serious first: a lamp and word (Problem, Warning, Info), the title, what it's about (linked), what Quayside saw with the numbers, **Recommended:**, the evidence under "What Quayside saw", the app's own step when there is one (Remove Images, Clear Cache, Remove Stopped behind the usual confirmations; Restart; View Logs, Open Stats, Open Checks, Review Findings and the like as links), Fix with AI, Snooze for a Day and Dismiss. Empty is "Everything looks healthy" and what Quayside looks for. Problems and warnings (never info) also show as a count on AI in the sidebar (a dot in the rail) and as a small mark on the container's row on Containers and the app's row on Apps, which opens the insight (`#/ai?insight=<id>`).
- **Dismiss and snooze:** per insight, by its stable ID (kind and subject), in local storage (`quayside.insights.dismissed.v1`, at most 200). Snooze hides it for a day. Either way it comes back if its severity gets worse. Dismissed and snoozed insights are listed under the section with Show Again.
- **Detectors** (each speaks only when its data supports it; a list Quayside hasn't read is unknown, not empty):

| Insight | Fires when | Data |
|---|---|---|
| Restart loop (problem) | 3 exits nobody asked for in 10 minutes, or 3+ restarts with a start in the last 10 minutes or the container restarting now; restarting with no restart count (WSL Containers) | Exits recorded from the event stream (a stop, kill or restart within 15 s means it was asked for); `inspect` restart count, policy and exit code |
| Crashed (problem, info after a day) | Exited with a code other than 0, 130 or 143, or dead; an unknown code isn't claimed | List status, `inspect` exit code, finish time and engine error |
| Out of memory (problem) | `inspect` says OOM-killed, or the event stream reported `oom` in the last hour | `inspect` memory limit; whether a limit is set changes the advice |
| Unhealthy (problem) | Health is unhealthy | `inspect` failing streak, last check output and check command |
| Memory near limit (warning, problem from 97%) | Every sample in the last minute, at least 3 over 20 s, at 90% or more of the memory it can use | Stats sampled while the window shows |
| Memory growing (warning, problem when the limit is under 30 minutes away) | Up to an hour of 30-second samples covering 10+ minutes: grew 25% and 64 MB, rose in 80% of intervals, still at its peak | The same samples, kept sparse |
| CPU maxed out (warning) | 90 s+ of samples averaging 90% of capacity, none under 70% | Capacity from the container's CPU limit (`inspect`) or the engine's CPUs from the Resources page; neither known, nothing said |
| Unnamed images (info, warning from 5 GB) | Untagged images no container uses, 100 MB or more | Image list; offers Remove Images |
| Build cache (info, warning from 10 GB) | 1 GB or more reclaimable | Disk use; Clear Cache on Docker Engine and WSL Containers, the engines with BuildKit |
| Stopped containers (info) | 10 or more, or 1 GB of writable layers | Container list and disk use; offers Remove Stopped |
| Unused volumes (info) | 500 MB or more reclaimable | Disk use; WSL Containers reports neither size nor use, so never there. Links to Volumes rather than pruning data |
| Unused images (info) | 5 GB or more reclaimable | Disk use; links to Storage |
| Fixable vulnerabilities (problem with a fixable critical in a running image; warning; info) | The last scan found fixable critical or high findings, and the scanned image is still the one with that tag | Saved scan reports (read from disk, cached by file time) and the image list |
| Checks failing (problem; warning for network problems alone) | The app's last preflight or network check found problems; never run just for this | Cached preflight and network findings |
| Unpinned image (info) | Running containers use a `latest` or untagged image, not a digest, a `localhost/` image or one Compose built | Container list |
| Port conflict (warning; info for a stopped container) | An app that isn't up publishes a host port a running container outside it holds, on an overlapping address; or a stopped container's published port is held (Podman lists those; Docker Engine doesn't, so never there) | App endpoints from the compose file and the container list |

- **Cost (docs/performance.md):** detection adds no polling and no engine command of its own beyond `inspect` for containers already in trouble or running hot (at most 8 per pass, cached until the container's state, health or exit count changes). The UI sends what it already has (containers, images, cached disk use, apps, preflight and network findings, and stats sampled while a page polls them) to `insights_detect` when any of it changes, only while the window shows; stats count once per 30-second trend sample. Exits come from the event stream Quayside already follows. Opening the AI page reads disk use once (stale after two minutes, never on focus). The runner loads after startup.
- **Fix with AI** sends `{ assist: "insight", engine, insight }` where `insight` is `InsightFacts`: `id`, `kind`, `severity`, `subject` (`kind`, `id`, `name`), `title`, `detail`, `recommendation` and `evidence`. For a container, Quayside adds its `inspect` state and last 30 log lines, as for Diagnose. The instructions say the facts came from Quayside's own checks, to confirm the insight still holds before acting, to treat the recommendation as a starting point and to say so when the insight no longer holds. Redaction applies to every fact, evidence included.

## The MCP server

Built as agreed: `src-tauri/src/mcp/`, on the official Rust SDK (`rmcp` 3.16).

### How it runs

- **`quayside mcp`** is the command an agent runs. `main.rs` checks for it before Tauri starts, so there's no window, WebView, tray or single-instance hand-off. The executable stays a GUI-subsystem program (no console window flashes); a GUI-subsystem process still inherits the stdin and stdout pipes its parent hands it, which is all an MCP client provides. Verified with the built executable.
- **The relay:** `quayside mcp` copies bytes between its stdio and a per-user named pipe, `\\.\pipe\quayside-mcp-<user SID>` (`quayside-mcp-debug-<SID>` for debug builds, which keep their own data too). The MCP server itself runs inside the app, with the same backend functions as the Tauri commands.
- **Not listening:** if Quayside isn't running or its server is off, `quayside mcp` answers every request with an error that says to open Quayside and turn the server on on the AI page. It never launches the app on its own.
- **macOS and Linux:** the same code serves a Unix socket in a `0700` folder in the user's runtime directory, with the socket itself `0600`, and both ends check the peer's uid.

### Security

- **Off by default.** The pipe exists only while the switch on the AI page is on. Turning it off closes it and disconnects every agent.
- **Only you:** the pipe's DACL grants the current user and nobody else (`D:P(A;;GA;;;<SID>)`), remote clients are rejected, and the first instance is created exclusively so another program can't take the name first. `quayside mcp` also checks that the pipe's server runs as you, so another account can't stand in for Quayside while it's closed.
- **Inputs:** each tool's arguments are parsed strictly (unknown fields are refused) and every name, ID and image reference goes through the same operand check as the app's own commands, so nothing can become a flag. Containers and apps are looked up on the engine before anything runs, and the prompt names what was found.
- **Outputs:** lists stop at 500 items, logs at 1,000 lines of 2,000 characters, and any result at 256 KB. Secrets are masked with the Diagnostics call log's rules (secret-looking keys and flags, tokens, URL passwords, `Authorization` headers), and inspect output masks every environment value, keeping the names.
- **Audit:** every call is recorded in the Diagnostics call log (kind Agents, operation `MCP · <tool>`) with the agent's name, the masked arguments, how long it took, and the answer you gave.
- **Engine scoping:** tools always use the engine that's active in Quayside. An action allowed after you switched engines fails rather than run on the other one.

### Checking the pipe with a second account

The other-user checks need a second Windows account, so no automated test covers them. Run this before a release that changes `src-tauri/src/mcp/pipe.rs`. Account A runs Quayside; account B is any other local user. Find A's SID with `whoami /user`.

1. **B can't connect.** In A's Quayside, turn the MCP server on. As B (`runas /user:B powershell`), run `$p = [IO.Pipes.NamedPipeClientStream]::new('.', 'quayside-mcp-<A's SID>', 'InOut'); $p.Connect(2000)`. It must fail with access denied, and nothing new appears in A's Diagnostics call log. If B is an administrator who gets through the ACL, Diagnostics shows `MCP · connect` with "Turned away a client running as a different user." and the connection closes.
2. **B can't stand in for Quayside.** Quit A's Quayside. As B, run `$s = [IO.Pipes.NamedPipeServerStream]::new('quayside-mcp-<A's SID>', 'InOut', 1); $s.WaitForConnection()`. As A, run `quayside mcp` and send `{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}`. The reply must be an error that starts "Quayside's MCP pipe isn't safe to use", not a connection to B's pipe.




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
| `get_container_stats` | CPU, memory, network and disk for one container, an app, or everything running | No |
| `list_builds`, `get_build` | Recent builds, and one build's steps, error and log tail (build argument values left out) | No |
| `list_app_files`, `read_app_file` | An app's compose files, Dockerfiles, `.dockerignore` and `.env` files, only in its folder and build contexts (resolved after symlinks), or a recorded build's folder and Dockerfile (`build`). A build folder that's a drive root or the home folder (or above it) opens nothing up; a named Dockerfile outside those folders isn't offered (a build's may be, only when it's named like a Dockerfile), and one named like `.env` stays masked and read-only. `.env` values and compose environment values are always hidden | No |
| `get_disk_usage` | Disk use by kind with what's reclaimable, the largest images and the containers made from each, stopped containers, volumes with what mounts them, and the BuildKit builders on Docker Engine and WSL Containers | No |
| `get_image_history` | An image's size, platform, base image, user and layers with the instruction and size of each | No |
| `image_efficiency` | How efficiently an image is built, from Quayside's layer index (`layers/efficiency.rs`, reading the layers through `save` the first time): Dive's score and wasted bytes with the files behind them and their layers, files in deleted folders (which Dive doesn't count), the largest files, folders and layers, and suggestions (package caches, build tools in the final image, build-context files for `.dockerignore`), each naming its files and the layer and step that added them | No |
| `check_dockerfile` | Quayside's Dockerfile checks (`craft/rules.rs`) on an app's or a build's Dockerfile, resolved like `read_app_file`: each finding's lines, severity, rule, why and fix, with its snippet; the output goes through the AI redaction | No |
| `get_image_readiness` | Publish readiness for an image (`craft/readiness.rs`, reading its layers through `save` the first time): runtime, secrets, contents, supply chain and platform checks with their evidence and fixes, never secret values | No |
| `get_registry_manifest` | An image read straight from its registry without pulling it: the digest per platform, one platform's layers, sizes and config, and its signatures, SBOMs and attestations, every document checked against its digest. A registry that isn't Docker Hub, `mcr.microsoft.com`, `ghcr.io`, `quay.io` or one the active engine's images come from asks first (an agent could send data out in a registry or repository name); "Allow for this session" covers that one registry | Unfamiliar registries |
| `get_image_packages` | An image's OS release, package counts by type, and its packages (name, version, type, licenses, file and layer), filtered by type or name, from the list Syft made on its Packages tab; it never runs Syft | No |
| `compare_images` | Two local images (`image`, `other`) compared on the layer index (`layers/compare.rs`, reading layers through `save` the first time): base OS, platform, sizes, the run settings that differ, environment variable names added, removed or changed (values hidden), labels, ports and volumes; packages from both images' saved Syft lists (`sbom::report`), paired by type and name, or a note naming the image whose packages aren't listed (the tool never runs Syft); shared, changed, added and removed layers with their steps and sizes; file totals, the 40 largest differing files and the 20 busiest folders | No |
| `start_container`, `stop_container`, `restart_container` | As the buttons do | Yes |
| `pull_image` | Pulls an image, with layer progress in Activity | Yes |
| `start_app`, `apply_app_changes`, `stop_app`, `restart_app` | App lifecycle; start and apply run preflight first and list any problems in the prompt | Yes |
| `run_network_trace` | Traces a request from one container to another target | Yes |
| `scan_image` | Scans an image with Trivy or Grype and saves the report | Yes |
| `restart_service`, `rebuild_service` | One service: restart its containers, or build (or pull) its image again and recreate it | Yes |
| `rebuild_image` | Runs a recorded build again with the same settings, as a new build in the history, and reports the image's size before and after | Yes |
| `edit_app_file` | Find-and-replace edits to an app's or build's compose file, Dockerfile or `.dockerignore` (never `.env`), or a new `.dockerignore` where there's none; the prompt's diff is the edits applied to the masked file, so every value the model wrote shows literally and only values carried over through `[redacted]` stay hidden (an edit that can't be shown that way is refused), a compose file must still parse, and it's written only if unchanged since | Always |
| `remove_container`, `remove_app` | Deletes a container, or an app's containers and networks (and volumes when asked) | Always |
| `remove_image`, `remove_volume`, `prune_build_cache` | Deletes an image or a volume nothing uses, or clears the build cache (Docker Engine and WSL Containers) | Always |

Resources mirror the read tools: `quayside://engines`, `…/containers`, `…/images`, `…/volumes`, `…/networks`, `…/apps`, `…/network/findings`, `…/security/reports`, and the templates `quayside://containers/{container}`, `…/containers/{container}/logs`, `…/apps/{app}`, `…/apps/{app}/logs`, `…/apps/{app}/preflight` and `…/images/{image}/scan`.

### Confirmation

- An action opens a dialog in Quayside (the window shows if it was hidden or minimized, and flashes in the taskbar): the agent's name from its MCP handshake, the question, exactly what will happen, and the engine.
- **Deny** has focus, and Escape denies. **Allow** and **Allow for This Session** stay disabled for a moment after the dialog appears, so a key press meant for something else can't answer it.
- **Allow for This Session** covers that tool until the agent disconnects. It isn't offered for destructive actions (`remove_container`, `remove_app`, `edit_app_file`), which ask every time.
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

### Adding a tool

Everything lives in `src-tauri/src/mcp/tools.rs`:

1. Add a `Spec` to `SPECS`: `reader(...)` for reads, `changer(...)` for changes, or a `Spec` with `Effect::Destroy` for deletes. The effect sets the MCP hints and whether Quayside asks first.
2. Give it an input schema in `schema()`, built with `object(...)` so it rejects unknown arguments. `every_tool_has_a_strict_schema_and_honest_hints` fails for a tool without one.
3. Handle it in `dispatch()`. Call the same backend function the Tauri command uses, so engine scoping and capability checks match the UI. A change calls `ask()` before it acts; a long one reports through `JobEvent` so it shows in Activity. Box a large future (`Box::pin`); debug builds overflow a runtime thread's stack otherwise.
4. Return bounded output: `capped()` for lists, `render()` for values, with secrets masked.
5. Give it step wording in `ai/agent.rs` (`describe`) for the assistant's timeline.
6. Add a row to the tool tables in `website/content/docs/mcp-server.md`.

`the_catalog_stays_within_its_budget` (`mcp/tests.rs`) fails when `tools/list` and `prompts/list` together pass 37,000 bytes (about 8,900 tokens; 35.7 KB in December 2026, raised from 32,000 when seven tools arrived together), since every agent and Quayside's own assistant pay for them on each turn. Trim descriptions before raising it.

### Prompts, insights and completions

- **Prompts** (`mcp/prompts.rs`) are the assists for outside agents: `triage`, `diagnose_container`, `diagnose_app`, `fix_insight`, `harden_app`, `free_space`, `why_slow` and `optimize_dockerfile`. Each gathers the same facts through the helpers in `ai/mod.rs` (`container_built`, `app_built` and the rest, which `ai_assist_prepare` uses too) and sends one user message: `context::agent_instructions` (the assist's own instructions after `AGENT_COMMON`, worded for a chat outside Quayside) and the redacted facts. A prompt call is logged as `MCP · prompt <name>`.
- **`get_insights`** runs the detectors in the backend (`insights::current`): containers, images and disk use are read from the engine at the call, and stats, CPUs and apps with their cached checks come from the UI's last `insights_detect`, so it answers with the window closed. Dismissals live in the window's local storage, so agents see dismissed insights too. `quayside://insights` reads it as a resource.
- **Completions** answer `completion/complete` for the prompts' arguments and the resource templates' placeholders (`container`, `app`, `image`, `build`, `insight`) from the engine, prefix matches first, at most 100.
- **Adding to an agent** (`mcp/agents.rs`): VS Code through its `vscode:mcp/install` link; the Copilot CLI's `mcp-config.json` and Claude Desktop's `claude_desktop_config.json` by changing only the `quayside` entry, atomically, with a one-time `.quayside.bak`, and never a file that isn't valid JSON.

### Events, running things, policies and undo

- **Events** (`mcp/events.rs`): `streams::watch_events` hands every engine event to `events::publish`, which keeps the last hour (at most 500, the action without what follows a colon, since `exec_start: <command>` can hold secrets) and broadcasts it. `get_events` and `quayside://events` read the history. `resources/subscribe` (the legacy method current clients use; the 2026-07-28 `subscriptions/listen` isn't implemented) starts one task per agent that gathers the active engine's events for 500 ms and sends `notifications/resources/updated` for each subscribed URI `events::affects` says the batch touched, everything when it lagged. At most 100 URIs per agent.
- **`exec_in_container`** is `Effect::Destroy`, so it always asks and never offers the session. The command is an argument list (no shell on this PC), its first argument can't start with `-`, and hidden or control characters other than newline and tab are refused. The prompt shows it shell-quoted (`shell_word`). It runs `exec [-w] [-u] <id> ...` through `cli::capture_with_code` within its time limit, and returns the exit code and the last 32 KB of each stream with every line masked. A time limit only stops the local CLI; the engines don't end the process inside the container, so the prompt and the timeout result say it may still be running.
- **`run_container`** builds a `RunSpec` from a narrow schema: ports publish on 127.0.0.1, the network can't be `host` or another namespace (anything with a colon), volumes must be names (letters, digits, `_`, `.` and `-`, starting with a letter or digit, so never a path), environment names are checked and the prompt lists them without values. **`open_app`** loads the compose file the way Open does and remembers it after asking. **`show_in_quayside`** emits `mcp://show` with a route `tools::route` built from a fixed page list and percent-encoded ids; `lib/tray.ts` navigates only when `isShowRoute` matches. The window is shown if hidden, never focused.
- **Policies** (`mcp/policy.rs`, `mcp-policies.json` in the config folder): per engine and Kubernetes context, Ask First, Allow Changes or Read Only. `ask_with` consults them for MCP sessions only; `Effect::Destroy` always asks, Read Only refuses before any grant is read, and an unknown registry asks regardless: `get_registry_manifest`, and `pull_image` or `run_container` when it would pull (`pull_scope` asks under the registry's scope, which no policy maps to, after checking the engine isn't Read Only).
- **Undo** (`mcp/undo.rs`, `<data>/mcp/undo/`): `edit_app_file` keeps the previous text (or that there was none) with the sha256 of what it wrote, refusing the edit if the copy can't be saved; the newest 50 are kept. Undo writes back atomically, or deletes a created `.dockerignore`, only while the file's hash still matches.

### Evals

`ai/evals.rs` runs a real model through scripted scenarios (an out-of-memory restart loop, a health check whose tool isn't in the image, a taken port, a name that doesn't resolve, an image for another architecture). `Runner::scripted` answers tool calls from the scenario instead of an engine and declines every change, so nothing runs. Each answer must name the cause (any word from each of the scenario's groups), stay within its call budget, never try a deletion and never retry a declined change. Run `cargo test --lib evals -- --ignored --nocapture --test-threads=1` (Copilot; `QUAYSIDE_EVAL_PROVIDER=local` with `QUAYSIDE_LOCAL_MODEL` for Ollama; `QUAYSIDE_EVAL=<name>` for one). In December 2026 all five passed on Copilot's Auto model in 23 seconds.

### Views, background diagnosis, notes, the skill and hand-off

- **MCP Apps** (`mcp/apps.rs`, `mcp/apps/*.html`, spec 2026-01-26): when a client's capabilities carry `extensions["io.modelcontextprotocol/ui"].mimeTypes` with `text/html;profile=mcp-app`, `list_tools` adds `_meta.ui.resourceUri` to `get_container_stats`, `get_insights`, `get_app`, `edit_app_file` and `undo_app_file_edit`, and `list_resources` lists `ui://quayside/{stats,insights,app,file-change}`; `read_resource` serves them to any client. `catalog()` and Quayside's own assistant are unchanged, so the budget test measures the plain catalog (the links add 278 bytes for such hosts). Each view is `head.html` (theme and host messaging) plus its own file, one offline document with empty CSP domain lists. Data goes on the page only as text, and a view's only call is its own read tool again, to refresh.
- **Background diagnosis** (`lib/backgroundDiagnosis.ts`, `Runner::read_only`): `backgroundDiagnosis` in `ai.json`, off by default. Mounted beside the insights runner, it reacts to new insights of severity Problem (not dismissed or snoozed, seen after the setting went on), at most one running, 5 an hour and once per insight id in 24 hours, with seen and run times in local storage. `ai_assist_run` with `background: true` refuses unless the setting is on, runs the `insight` assist with a read-only runner (any tool that isn't a read, and `show_in_quayside`, is refused at once; a read that would ask is denied without a card), notes that in the prompt, ignores Show each request before sending, and keeps no conversation. Diagnostics marks the turn "(in the background)".
- **Notes** (`notes.rs`, `app-notes.json`): keyed `engine/app` for Compose and by `k8s/...` id; plain text up to 500 characters, at most 50 per app (the 51st is refused), redacted on save and refused when mostly secret. The shared helpers load them and the builders take up to 10, newest first, about 2 KB, labelled as saved by the user or an agent and possibly out of date. `get_app_notes` reads; `add_app_note` is a change that shows the exact note. There's no remove tool, to stay inside the catalog budget; the app page deletes.
- **The skill** (`skills/quayside/SKILL.md`, `mcp/skill.rs`): **Add Skill** writes `~/.copilot/skills/quayside/SKILL.md` (or under `COPILOT_HOME`), read by VS Code and the Copilot CLI, through a temp folder renamed into place. `agent-skills.json` keeps the hash of what Quayside wrote: a copy still matching it updates without asking, an edited one only on **Update Skill**, which keeps it as `SKILL.md.quayside.bak`.
- **Hand off** (`lib/handoff.ts`): `vscode://GitHub.Copilot-Chat/chat?agent=agent%26prompt=…` (VS Code decodes the query twice, so the prompt is encoded twice), capped at 2,000 characters with the whole prompt on the clipboard when cut; `copilot -i '…'` quoted for PowerShell on Windows and POSIX shells elsewhere.
- **MCP Registry**: `server.json` (`io.github.IEvangelist/quayside`, no packages, pointing at the MCP server docs, as the registry allows for a server inside a desktop app). `scripts/version.mjs` keeps its version with the app's; publishing (`mcp-publisher`) is in `docs/releasing.md` and hasn't been done.

## Order of work

1. Settings › AI with Off as the default, the provider picker, request preview and redaction (shared with the Diagnostics call log masking).
2. Explain This Failure on failed jobs, then Explain on error log entries.
3. The MCP server: resources first, then actions with in-app confirmation.
4. Why? on traces and Suggest a Fix on preflight findings.
