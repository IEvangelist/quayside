// Every diagram on the site, by id. Docs place one with `::diagram <id> | caption`; the landing page
// imports them directly. Coordinates are in SVG units; diagram.mjs explains the spec.
import { diagramFigure, diagramMermaid, diagramSvg } from "./diagram.mjs";

export const diagrams = {
  architecture: {
    title: "How Quayside connects your tools to your engine",
    alt: "You use the Quayside window, Docker clients such as the docker CLI, Compose and Testcontainers use Quayside's Docker API endpoint, and AI agents use its MCP server. All three go through Quayside's core, which logs every call, masks secrets and runs the call on the engine in use: WSL Containers, Docker Engine, Podman or Apple containers. The core can also send traces, logs and metrics to an Aspire dashboard or your own collector.",
    width: 820,
    height: 448,
    groups: [
      { x: 16, y: 32, w: 188, h: 300, label: "Your tools" },
      { x: 228, y: 32, w: 388, h: 300, label: "Quayside", kind: "accent" },
      { x: 640, y: 32, w: 164, h: 300, label: "One engine at a time" },
    ],
    nodes: [
      { id: "you", x: 32, y: 56, w: 156, h: 64, title: "You", sub: ["keyboard, mouse,", "screen reader"] },
      { id: "clients", x: 32, y: 152, w: 156, h: 64, title: "Docker clients", sub: ["docker, Compose,", "Testcontainers"] },
      { id: "agents", x: 32, y: 248, w: 156, h: 64, title: "AI agents", sub: ["Copilot, Claude,", "any MCP client"] },
      { id: "window", x: 244, y: 56, w: 156, h: 64, title: "Window", sub: ["React in Tauri"] },
      { id: "dockerapi", x: 244, y: 152, w: 156, h: 64, title: "Docker API", sub: ["named pipe", "or Unix socket"] },
      { id: "mcp", x: 244, y: 248, w: 156, h: 64, title: "MCP server", sub: ["quayside mcp,", "private pipe"] },
      { id: "core", x: 440, y: 56, w: 160, h: 256, title: "Core", sub: ["every call logged,", "secrets masked"], kind: "accent" },
      { id: "wslc", x: 652, y: 52, w: 140, h: 52, title: "WSL Containers", sub: "wslc" },
      { id: "docker", x: 652, y: 124, w: 140, h: 52, title: "Docker Engine", sub: "docker" },
      { id: "podman", x: 652, y: 196, w: 140, h: 52, title: "Podman", sub: "podman" },
      { id: "apple", x: 652, y: 268, w: 140, h: 52, title: "Apple containers", sub: "container" },
      { id: "otel", x: 440, y: 376, w: 160, h: 56, title: "Aspire dashboard", sub: "or your collector", kind: "ghost" },
    ],
    edges: [
      { from: "you.r", to: "window.l" },
      { from: "clients.r", to: "dockerapi.l" },
      { from: "agents.r", to: "mcp.l" },
      { from: "window.r", to: "core.l@0.125", kind: "accent" },
      { from: "dockerapi.r", to: "core.l@0.5", kind: "accent" },
      { from: "mcp.r", to: "core.l@0.875", kind: "accent" },
      { from: "core.r@0.0859375", to: "wslc.l" },
      { from: "core.r@0.3671875", to: "docker.l" },
      { from: "core.r@0.6484375", to: "podman.l" },
      { from: "core.r@0.9296875", to: "apple.l" },
      { from: "core.b", to: "otel.t", label: "OpenTelemetry", kind: "dashed" },
    ],
  },

  "docker-api": {
    title: "Where a Docker client's request goes",
    alt: "A Docker client, such as the docker CLI, Compose or Testcontainers, connects to Quayside's endpoint on a named pipe or Unix socket. Quayside sends the request to the engine in use. On WSL Containers it goes to dockerd inside the WSL Containers session, except creating and removing containers, networks and volumes, which go through wslc. On Docker Engine it goes through docker system dial-stdio, on Podman through the Podman machine's pipe, and on Apple containers each request becomes container commands.",
    width: 760,
    height: 356,
    groups: [{ x: 420, y: 16, w: 324, h: 324, label: "Engine in use" }],
    nodes: [
      { id: "client", x: 16, y: 144, w: 150, h: 64, title: "Docker client", sub: ["docker, Compose,", "Testcontainers"] },
      { id: "endpoint", x: 214, y: 136, w: 170, h: 80, title: "Quayside endpoint", sub: ["named pipe", "or Unix socket"], kind: "accent" },
      { id: "wslc", x: 436, y: 36, w: 292, h: 64, title: "WSL Containers", sub: ["dockerd in its session;", "creates and removes via wslc"] },
      { id: "docker", x: 436, y: 112, w: 292, h: 64, title: "Docker Engine", sub: ["docker system dial-stdio"] },
      { id: "podman", x: 436, y: 188, w: 292, h: 64, title: "Podman", sub: ["the Podman machine's pipe"] },
      { id: "apple", x: 436, y: 264, w: 292, h: 64, title: "Apple containers", sub: ["each request becomes", "container commands"] },
    ],
    edges: [
      { from: "client.r", to: "endpoint.l" },
      { from: "endpoint.r", to: "wslc.l", mid: 402, kind: "accent" },
      { from: "endpoint.r", to: "docker.l", mid: 402, kind: "accent" },
      { from: "endpoint.r", to: "podman.l", mid: 402, kind: "accent" },
      { from: "endpoint.r", to: "apple.l", mid: 402, kind: "accent" },
    ],
  },

  "engine-states": {
    title: "Engine states and the button that moves each one on",
    alt: "An engine that isn't installed gets a Get button. Podman without a machine, or Apple containers before Quayside has its docker CLI, then needs Set Up. A stopped engine gets Start, which makes it Ready. An engine that's older than Quayside needs gets Update, and one that was found but didn't answer gets Check Again. Ready engines offer Use, or show In use.",
    width: 792,
    height: 320,
    nodes: [
      { id: "missing", x: 20, y: 24, w: 140, h: 52, title: "Not installed", sub: "not found", lamp: "planned" },
      { id: "setup", x: 224, y: 24, w: 140, h: 52, title: "Setup needed", sub: "no machine yet", lamp: "unverified" },
      { id: "stopped", x: 428, y: 24, w: 140, h: 52, title: "Stopped", sub: "machine, distro, VM", lamp: "planned" },
      { id: "silent", x: 428, y: 132, w: 140, h: 52, title: "Not responding", sub: "found, no answer", lamp: "no" },
      { id: "old", x: 428, y: 236, w: 140, h: 52, title: "Update needed", sub: "older than needed", lamp: "unverified" },
      { id: "ready", x: 660, y: 128, w: 116, h: 60, title: "Ready", sub: "Use, or In use", lamp: "yes", kind: "ok" },
    ],
    edges: [
      { from: "missing.r", to: "setup.l", label: "Get" },
      { from: "setup.r", to: "stopped.l", label: "Set Up" },
      { from: "stopped.r", to: "ready.t", label: "Start" },
      { from: "silent.r", to: "ready.l", label: "Check Again" },
      { from: "old.r", to: "ready.b", label: "Update" },
    ],
    notes: [{ x: 20, y: 312, text: "Engines that need no setup skip Set Up, and WSL Containers starts on demand." }],
  },

  "engine-move": {
    title: "What a move copies from one engine to another",
    alt: "Moving to another engine copies images from the source engine's save into the target's load, copies volumes as a tar between two short-lived helpers, starts Compose apps on the target from their compose files, and recreates standalone containers from their settings. Nothing is deleted from the source; what moved is stopped there.",
    width: 760,
    height: 360,
    groups: [
      { x: 16, y: 24, w: 184, h: 300, label: "Move from" },
      { x: 560, y: 24, w: 184, h: 300, label: "Move to" },
    ],
    nodes: [
      { id: "img1", x: 32, y: 52, w: 152, h: 52, title: "Images", sub: "save" },
      { id: "vol1", x: 32, y: 120, w: 152, h: 52, title: "Volumes", sub: "users stopped" },
      { id: "app1", x: 32, y: 188, w: 152, h: 52, title: "Compose apps", sub: "compose file" },
      { id: "ctr1", x: 32, y: 256, w: 152, h: 52, title: "Containers", sub: "their settings" },
      { id: "img2", x: 576, y: 52, w: 152, h: 52, title: "Images", sub: "load", kind: "accent" },
      { id: "vol2", x: 576, y: 120, w: 152, h: 52, title: "Volumes", sub: "copied in", kind: "accent" },
      { id: "app2", x: 576, y: 188, w: 152, h: 52, title: "Compose apps", sub: "started", kind: "accent" },
      { id: "ctr2", x: 576, y: 256, w: 152, h: 52, title: "Containers", sub: "recreated", kind: "accent" },
    ],
    edges: [
      { from: "img1.r", to: "img2.l", label: "save straight into load" },
      { from: "vol1.r", to: "vol2.l", label: "tar between two helpers" },
      { from: "app1.r", to: "app2.l", label: "up from the same file" },
      { from: "ctr1.r", to: "ctr2.l", label: "ports, mounts, limits, health" },
    ],
    notes: [{ x: 380, y: 350, text: "Nothing is deleted from the source. What moved is stopped there.", anchor: "middle" }],
  },

  "mcp-call": {
    title: "What happens when an agent calls a tool",
    alt: "An agent calls one of Quayside's tools through quayside mcp. A tool that only reads answers at once. A tool that changes something checks the policy for that engine. Read Only refuses it. Allow Changes runs it. Ask First opens a dialog in Quayside that names the agent and what will happen: Allow runs it, and Deny, Esc or 2 minutes without an answer denies it. Removing, editing a file, exec and scaling ask every time unless the policy is Read Only.",
    width: 786,
    height: 332,
    nodes: [
      { id: "call", x: 16, y: 128, w: 140, h: 56, title: "An agent's call", sub: "via quayside mcp" },
      { id: "kind", x: 190, y: 128, w: 140, h: 56, title: "Read or change?", kind: "decision" },
      { id: "read", x: 190, y: 24, w: 140, h: 56, title: "Answers at once", sub: "engine in use", kind: "ok" },
      { id: "policy", x: 400, y: 128, w: 140, h: 56, title: "Policy", sub: "for this engine", kind: "decision" },
      { id: "refused", x: 400, y: 24, w: 140, h: 56, title: "Refused", sub: "told not to retry", kind: "danger" },
      { id: "dialog", x: 620, y: 128, w: 150, h: 56, title: "Dialog in Quayside", sub: ["names the agent,", "says what happens"], kind: "accent" },
      { id: "denied", x: 620, y: 24, w: 150, h: 56, title: "Denied", sub: "Deny, Esc, 2 min", kind: "danger" },
      { id: "runs", x: 620, y: 232, w: 150, h: 56, title: "Runs", sub: "in Recent activity", kind: "ok" },
    ],
    edges: [
      { from: "call.r", to: "kind.l" },
      { from: "kind.t", to: "read.b", label: "reads" },
      { from: "kind.r", to: "policy.l", label: "changes" },
      { from: "policy.t", to: "refused.b", label: "Read Only" },
      { from: "policy.r", to: "dialog.l", label: "Ask First" },
      { from: "policy.b", to: "runs.l", label: "Allow Changes" },
      { from: "dialog.b", to: "runs.t", label: "Allow" },
      { from: "dialog.t", to: "denied.b", label: "Deny", kind: "deny" },
    ],
    notes: [{ x: 16, y: 318, text: "Removing, editing a file, exec and scaling ask every time unless the policy is Read Only." }],
  },

  "otel-trace": {
    title: "A Docker client's restart as one trace",
    alt: "A trace with three spans. The parent span, in the quayside resource, is a Docker client's POST request to restart shop-api-1. Under it, in the wslc resource, are the wslc inspect command and then the wslc restart command it caused.",
    width: 760,
    height: 200,
    nodes: [
      { id: "req", x: 200, y: 52, w: 544, h: 32, title: "POST /containers/shop-api-1/restart", kind: "span-root", align: "left" },
      { id: "inspect", x: 232, y: 100, w: 180, h: 32, title: "wslc inspect shop-api-1", kind: "span", align: "left" },
      { id: "restart", x: 424, y: 148, w: 300, h: 32, title: "wslc restart shop-api-1", kind: "span", align: "left" },
    ],
    edges: [
      { from: "req.b@0.03", to: "inspect.l", kind: "plain", via: [[216.32, 116]] },
      { from: "req.b@0.03", to: "restart.l", kind: "plain", via: [[216.32, 164]] },
    ],
    notes: [
      { x: 16, y: 30, text: "RESOURCE", stencil: true },
      { x: 200, y: 30, text: "SPAN", stencil: true },
      { x: 744, y: 30, text: "time ->", anchor: "end" },
      { x: 16, y: 72, text: "quayside", mono: true },
      { x: 16, y: 120, text: "wslc", mono: true },
      { x: 16, y: 168, text: "wslc", mono: true },
    ],
  },

  "sandbox-egress": {
    title: "What a sandbox with listed hosts can reach",
    alt: "A program in a sandbox runs on its own kernel. With Only Listed Hosts, it reaches the network only through an egress gateway Quayside runs outside the sandbox's kernel, using the HTTP_PROXY and HTTPS_PROXY settings. The gateway lets HTTP and HTTPS through to listed hosts on ports 80 and 443 and refuses any other host. Shared folders from this computer are read-only unless marked Writable. With the network Off there's no gateway and no network.",
    width: 760,
    height: 332,
    groups: [{ x: 16, y: 24, w: 240, h: 200, label: "Sandbox, own kernel" }],
    nodes: [
      { id: "prog", x: 36, y: 60, w: 200, h: 60, title: "Your program", sub: ["HTTP_PROXY and", "HTTPS_PROXY set"] },
      { id: "folders", x: 36, y: 260, w: 200, h: 52, title: "Shared folders", sub: "on this computer", kind: "ghost" },
      { id: "gateway", x: 336, y: 62, w: 180, h: 56, title: "Egress gateway", sub: ["run by Quayside,", "outside the sandbox"], kind: "accent" },
      { id: "listed", x: 572, y: 24, w: 172, h: 52, title: "Listed hosts", sub: "ports 80 and 443", kind: "ok" },
      { id: "other", x: 572, y: 104, w: 172, h: 52, title: "Any other host", sub: "refused", kind: "danger" },
    ],
    edges: [
      { from: "prog.r", to: "gateway.l", label: "HTTP, HTTPS" },
      { from: "gateway.r", to: "listed.l", mid: 544 },
      { from: "gateway.r", to: "other.l", mid: 544, kind: "deny" },
      { from: "folders.t", to: "prog.b", label: "read-only unless Writable", kind: "dashed" },
    ],
    notes: [{ x: 336, y: 300, text: "With the network Off there's no gateway and no network at all." }],
  },

  "assistant-loop": {
    title: "How the assistant gets from a problem to an answer",
    alt: "The assistant starts from the facts Quayside found, then reads more with Quayside's tools, up to 24 steps. When it proposes a change, an approval card shows exactly what will happen. Approve makes the change, after which it checks again and gives the answer. Deny, or 2 minutes without an answer, goes straight to the answer with nothing changed.",
    width: 750,
    height: 256,
    nodes: [
      { id: "facts", x: 16, y: 48, w: 130, h: 64, title: "Quayside's facts", sub: ["state, health,", "last log lines"] },
      { id: "tools", x: 212, y: 48, w: 130, h: 64, title: "Reads more", sub: ["logs, inspect,", "stats, files"] },
      { id: "card", x: 408, y: 48, w: 130, h: 64, title: "Approval card", sub: ["exactly what", "will happen"], kind: "warn" },
      { id: "change", x: 604, y: 48, w: 130, h: 64, title: "The change", sub: ["restart, rebuild,", "edit a file"] },
      { id: "check", x: 604, y: 176, w: 130, h: 64, title: "Checks again", sub: ["app checks,", "trace, logs"] },
      { id: "answer", x: 408, y: 176, w: 130, h: 64, title: "The answer", sub: ["with each step", "you can open"], kind: "accent" },
    ],
    edges: [
      { from: "facts.r", to: "tools.l" },
      { from: "tools.t@0.3", to: "tools.t@0.7", via: [[251, 20], [303, 20]], label: "up to 24 steps", labelAt: [277, 20] },
      { from: "tools.r", to: "card.l" },
      { from: "card.r", to: "change.l", label: "Approve" },
      { from: "card.b", to: "answer.t", label: "Deny", kind: "deny" },
      { from: "change.b", to: "check.t" },
      { from: "check.l", to: "answer.r" },
    ],
  },

  "update-flow": {
    title: "How an update installs",
    alt: "Quayside checks the Stable or Preview channel, downloads the update with a progress bar you can cancel, and verifies it against Quayside's release key. It then waits for running tasks such as pulls and builds, restarts, installs and opens again. If the download or the check fails, nothing is installed and you keep the version you have.",
    width: 760,
    height: 228,
    nodes: [
      { id: "check", x: 16, y: 40, w: 120, h: 60, title: "Check", sub: ["Stable or", "Preview"] },
      { id: "download", x: 168, y: 40, w: 120, h: 60, title: "Download", sub: ["progress,", "cancellable"] },
      { id: "verify", x: 320, y: 40, w: 120, h: 60, title: "Verify", sub: ["Quayside's", "release key"], kind: "accent" },
      { id: "wait", x: 472, y: 40, w: 120, h: 60, title: "Wait", sub: ["for running", "tasks"] },
      { id: "restart", x: 624, y: 40, w: 120, h: 60, title: "Restart", sub: ["installs and", "reopens"], kind: "ok" },
      { id: "failed", x: 305, y: 156, w: 150, h: 56, title: "Nothing installed", sub: "you keep yours", kind: "danger" },
    ],
    edges: [
      { from: "check.r", to: "download.l" },
      { from: "download.r", to: "verify.l" },
      { from: "verify.r", to: "wait.l" },
      { from: "wait.r", to: "restart.l" },
      { from: "verify.b", to: "failed.t", label: "fails", kind: "deny" },
    ],
  },
};

function spec(id) {
  const s = diagrams[id];
  if (!s) throw new Error(`::diagram "${id}" isn't in website/src/diagrams.mjs`);
  return s;
}

export const diagramHtml = (id, caption) => diagramFigure(id, spec(id), caption);
export const diagramInline = (id) => diagramSvg(id, spec(id));

/** The Markdown copy: the description, then the diagram as Mermaid. */
export function diagramMarkdown(id, caption) {
  const s = spec(id);
  return `${caption ? `${caption}. ` : ""}${s.alt}\n\n\`\`\`mermaid\n${diagramMermaid(s)}\n\`\`\``;
}
