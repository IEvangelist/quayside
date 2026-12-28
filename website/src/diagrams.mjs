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

  "wsl-relay": {
    title: "Docker in a WSL distro, through the relay and the bridge to the engine",
    alt: "In a WSL distro, docker, Docker Compose and Testcontainers connect to the relay's socket, ~/.quayside/docker.sock. The relay starts quayside.exe wsl-bridge on Windows through WSL interop and carries every connection over it. The bridge opens a connection to Quayside's Docker API pipe for each one, and Quayside sends the request to the engine in use. While Docker Engine in a WSL distro is the engine, the relay connects to its socket at /mnt/wsl/quayside/docker.sock instead.",
    width: 820,
    height: 296,
    groups: [
      { x: 16, y: 32, w: 352, h: 208, label: "A WSL distro" },
      { x: 456, y: 32, w: 348, h: 208, label: "Windows" },
    ],
    nodes: [
      { id: "clients", x: 32, y: 60, w: 148, h: 64, title: "Docker clients", sub: ["docker, Compose,", "Testcontainers"] },
      { id: "relay", x: 204, y: 60, w: 148, h: 64, title: "Relay", sub: ["~/.quayside/", "docker.sock"], kind: "accent" },
      { id: "socket", x: 204, y: 160, w: 148, h: 64, title: "Docker Engine", sub: ["/mnt/wsl/quayside/", "docker.sock"], kind: "ghost" },
      { id: "bridge", x: 472, y: 60, w: 148, h: 64, title: "quayside.exe", sub: ["wsl-bridge,", "one per distro"] },
      { id: "api", x: 648, y: 60, w: 148, h: 64, title: "Docker API", sub: ["quayside-docker", "named pipe"], kind: "accent" },
      { id: "engine", x: 648, y: 160, w: 148, h: 64, title: "Engine in use", sub: ["WSL Containers,", "Docker, Podman"] },
    ],
    edges: [
      { from: "clients.r", to: "relay.l" },
      { from: "relay.r", to: "bridge.l", label: "WSL interop", kind: "accent" },
      { from: "bridge.r", to: "api.l" },
      { from: "api.b", to: "engine.t" },
      { from: "relay.b", to: "socket.t", label: "when it's the engine", kind: "dashed" },
    ],
    notes: [{ x: 16, y: 276, text: "The relay starts the bridge with the first connection, and the bridge exits after a minute without one." }],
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

  "cloud-network": {
    title: "How containers reach a private cloud network",
    alt: "Containers on the network you picked send traffic for the cloud's ranges to a gateway container Quayside runs on that network. The gateway holds an IPsec or WireGuard tunnel to the cloud's VPN gateway, which leads to private databases, endpoints and internal APIs. With private DNS set, the gateway sends names in the cloud's private zones through the tunnel to the cloud's DNS resolver, and every other name, including container names, resolves as before. Keys stay in the system's credential store and reach the gateway on standard input.",
    width: 860,
    height: 316,
    groups: [
      { x: 16, y: 32, w: 340, h: 240, label: "This PC" },
      { x: 480, y: 32, w: 364, h: 240, label: "Cloud network" },
    ],
    nodes: [
      { id: "containers", x: 32, y: 72, w: 156, h: 64, title: "Your containers", sub: ["on the network", "you picked"] },
      { id: "gateway", x: 204, y: 72, w: 136, h: 64, title: "Gateway", sub: ["a container,", "holds the tunnel"], kind: "accent" },
      { id: "dns", x: 204, y: 188, w: 136, h: 64, title: "Engine's DNS", sub: ["container names,", "public names"], kind: "ghost" },
      { id: "vpn", x: 496, y: 72, w: 156, h: 64, title: "Cloud VPN gateway", sub: ["Azure, AWS, Google", "or WireGuard server"] },
      { id: "private", x: 672, y: 72, w: 156, h: 64, title: "Private resources", sub: ["databases, endpoints,", "internal APIs"], kind: "ok" },
      { id: "resolver", x: 672, y: 188, w: 156, h: 64, title: "Private DNS", sub: ["resolver inbound", "endpoint"] },
    ],
    edges: [
      { from: "containers.r", to: "gateway.l" },
      { from: "gateway.r", to: "vpn.l", label: "IPsec or WireGuard", kind: "accent", both: true },
      { from: "vpn.r", to: "private.l" },
      { from: "vpn.b", to: "resolver.l", label: "private zones" },
      { from: "gateway.b", to: "dns.t", label: "other names", kind: "dashed" },
    ],
    notes: [{ x: 16, y: 304, text: "Keys stay in the system's credential store and reach the gateway on standard input." }],
  },

  "aspire-deploy": {
    title: "From an Aspire AppHost to a deployment",
    alt: "Publish runs aspire publish on your AppHost, which builds and starts it once and writes a Compose file and its .env to aspire-output. Run in Apps opens that file as an app on your own engine, so you can start it and check what will ship. aspire deploy, run from the AppHost folder, deploys to every target the AppHost declares: Docker Compose, Kubernetes or Azure. aspire deploy to Compose needs Docker or Podman; the Apps page runs the published file on any engine, WSL Containers included.",
    width: 820,
    height: 292,
    nodes: [
      { id: "apphost", x: 16, y: 40, w: 140, h: 64, title: "AppHost", sub: ["apphost.cs, .mts,", ".go or a project"] },
      { id: "publish", x: 212, y: 40, w: 140, h: 64, title: "aspire publish", sub: ["builds and starts", "the AppHost once"], kind: "accent" },
      { id: "compose", x: 408, y: 40, w: 150, h: 64, title: "Compose file", sub: ["in aspire-output", "with its .env"] },
      { id: "apps", x: 648, y: 40, w: 156, h: 64, title: "Your engine", sub: ["start it and check", "what will ship"], kind: "ok" },
      { id: "deploy", x: 212, y: 176, w: 140, h: 64, title: "aspire deploy", sub: ["every target the", "AppHost declares"] },
      { id: "targets", x: 408, y: 176, w: 180, h: 64, title: "Deployment targets", sub: ["Compose, Kubernetes,", "Azure"] },
    ],
    edges: [
      { from: "apphost.r", to: "publish.l" },
      { from: "publish.r", to: "compose.l" },
      { from: "compose.r", to: "apps.l", label: "Run in Apps", kind: "accent" },
      { from: "apphost.b", to: "deploy.l", label: "then, to ship" },
      { from: "deploy.r", to: "targets.l" },
    ],
    notes: [{ x: 16, y: 280, text: "aspire deploy to Compose needs Docker or Podman. The Apps page runs the published file on any engine." }],
  },

  "extension-backend": {
    title: "How an extension's UI reaches its backend",
    alt: "An extension's UI runs from its own address, name.localhost, and sends a vm.service call to Quayside. Quayside checks the call against the extension that made it, then uses its Docker API to run socat in a small alpine/socat container. That container shares the /run/guest-services volume with the backend, which listens on a socket there. The backend is a Compose project named quayside-ext- and the extension's name. Nothing listens on this PC for other programs or web pages to call.",
    width: 880,
    height: 316,
    groups: [{ x: 440, y: 32, w: 424, h: 240, label: "Engine" }],
    nodes: [
      { id: "ui", x: 16, y: 64, w: 156, h: 64, title: "Extension UI", sub: ["vm.service call,", "<name>.localhost"] },
      { id: "quayside", x: 220, y: 64, w: 172, h: 64, title: "Quayside", sub: ["checks the call, then", "uses its Docker API"], kind: "accent" },
      { id: "socat", x: 456, y: 64, w: 160, h: 64, title: "socat container", sub: ["alpine/socat, shares", "the volume"] },
      { id: "sock", x: 688, y: 64, w: 160, h: 64, title: "Backend socket", sub: "/run/guest-services" },
      { id: "backend", x: 688, y: 184, w: 160, h: 64, title: "Backend", sub: ["Compose project", "quayside-ext-<name>"] },
    ],
    edges: [
      { from: "ui.r", to: "quayside.l" },
      { from: "quayside.r", to: "socat.l", kind: "accent" },
      { from: "socat.r", to: "sock.l" },
      { from: "backend.t", to: "sock.b", label: "listens on" },
    ],
    notes: [{ x: 16, y: 300, text: "Nothing listens on this PC for other programs or web pages to call." }],
  },

  "security-scan": {
    title: "How Trivy, Grype and Syft turn an image into one report",
    alt: "Quayside reads an image through the engine's own save. Once you list an image's packages, Syft writes its SBOM and Quayside keeps it. Trivy and Grype each scan the image: from the saved SBOM when there is one, otherwise from the export. Trivy gets a copy of Syft's CycloneDX with source packages added, and Red Hat-based images are still exported for it. Their findings join into one report: a finding both report is one row, rated as severely as either rated it, with a Found By column naming the scanners.",
    width: 840,
    height: 330,
    nodes: [
      { id: "image", x: 16, y: 120, w: 140, h: 64, title: "Image", sub: "on your engine" },
      { id: "export", x: 200, y: 48, w: 160, h: 64, title: "Export", sub: ["the engine's", "own save"] },
      { id: "sbom", x: 200, y: 192, w: 160, h: 64, title: "Syft SBOM", sub: ["after List Packages,", "kept for the image"] },
      { id: "trivy", x: 440, y: 48, w: 150, h: 64, title: "Trivy", sub: ["distribution", "ratings"] },
      { id: "grype", x: 440, y: 192, w: 150, h: 64, title: "Grype", sub: "CVSS ratings" },
      { id: "report", x: 640, y: 112, w: 184, h: 80, title: "One report", sub: ["one row per finding,", "highest rating,", "Found By column"], kind: "accent" },
    ],
    edges: [
      { from: "image.r", to: "export.l", mid: 178 },
      { from: "image.r", to: "sbom.l", mid: 178, label: "Syft", labelAt: [178, 216] },
      { from: "export.r", to: "trivy.l@0.35" },
      { from: "export.r", to: "grype.l@0.25", mid: 412 },
      { from: "sbom.r", to: "trivy.l@0.75", mid: 388, kind: "dashed" },
      { from: "sbom.r", to: "grype.l@0.65", kind: "dashed" },
      { from: "trivy.r", to: "report.l@0.3" },
      { from: "grype.r", to: "report.l@0.7" },
    ],
    notes: [
      { x: 16, y: 296, text: "Dashed: Syft's SBOM, which both scanners read instead of the export once an image's packages are listed." },
      { x: 16, y: 316, text: "Trivy gets a copy with source packages added. Red Hat-based images are still exported for it." },
    ],
  },

  "k8s-app-name": {
    title: "How Quayside groups Kubernetes workloads into apps",
    alt: "For each workload, Quayside looks for the app.kubernetes.io/part-of label first and names the app by its value. Without it, the app.kubernetes.io/instance label names it, then Helm's release-name annotation. A workload with none of these joins one app named after its namespace. Labels on the workload or its pod template both count, and Services and claims join the app of the workloads they select or mount.",
    width: 680,
    height: 414,
    nodes: [
      { id: "workload", x: 16, y: 40, w: 176, h: 64, title: "A workload", sub: ["Deployment, StatefulSet,", "DaemonSet, Job, Pod"] },
      { id: "q1", x: 232, y: 44, w: 160, h: 56, title: "part-of label?", sub: "app.kubernetes.io/", kind: "decision" },
      { id: "q2", x: 232, y: 132, w: 160, h: 56, title: "instance label?", sub: "app.kubernetes.io/", kind: "decision" },
      { id: "q3", x: 232, y: 220, w: 160, h: 56, title: "Helm release?", sub: "annotation", kind: "decision" },
      { id: "n1", x: 456, y: 44, w: 176, h: 56, title: "part-of's value", kind: "accent" },
      { id: "n2", x: 456, y: 132, w: 176, h: 56, title: "instance's value", kind: "accent" },
      { id: "n3", x: 456, y: 220, w: 176, h: 56, title: "Release name", kind: "accent" },
      { id: "ns", x: 456, y: 300, w: 176, h: 56, title: "Namespace name", sub: ["the rest of the", "namespace is one app"], kind: "accent" },
    ],
    edges: [
      { from: "workload.r", to: "q1.l" },
      { from: "q1.r", to: "n1.l", label: "yes" },
      { from: "q1.b", to: "q2.t", label: "no" },
      { from: "q2.r", to: "n2.l", label: "yes" },
      { from: "q2.b", to: "q3.t", label: "no" },
      { from: "q3.r", to: "n3.l", label: "yes" },
      { from: "q3.b", to: "ns.l", label: "none" },
    ],
    notes: [
      { x: 16, y: 384, text: "Labels on the workload or its pod template both count." },
      { x: 16, y: 402, text: "Services and claims join the app of the workloads they select or mount." },
    ],
  },

  "app-start-checks": {
    title: "What happens when you start an app",
    alt: "Starting an app from its compose file runs its checks first. When they find nothing, or only warnings and notes, the app starts. When a problem will likely stop it from starting, Quayside asks first and lists each problem with its fix; Start Anyway starts the app as written. If the checks can't run at all, the app starts and the engine reports any error itself.",
    width: 800,
    height: 252,
    nodes: [
      { id: "start", x: 16, y: 96, w: 140, h: 64, title: "Start", sub: ["an app from its", "compose file"] },
      { id: "checks", x: 200, y: 100, w: 150, h: 56, title: "What checks find", kind: "decision" },
      { id: "dialog", x: 440, y: 16, w: 160, h: 64, title: "Asks first", sub: ["each problem,", "with its fix"], kind: "warn" },
      { id: "starts", x: 620, y: 96, w: 160, h: 64, title: "The app starts", sub: "as written", kind: "ok" },
    ],
    edges: [
      { from: "start.r", to: "checks.l" },
      { from: "checks.t", to: "dialog.l", label: "likely to stop it" },
      { from: "checks.r", to: "starts.l", label: "nothing, warnings, notes" },
      { from: "dialog.r", to: "starts.t", label: "Start Anyway" },
      { from: "checks.b", to: "starts.b", mid: 200, label: "can't run: the engine reports errors", kind: "dashed" },
    ],
    notes: [{ x: 16, y: 240, text: "The app's Checks tab runs the same checks without starting anything." }],
  },

  "network-trace": {
    title: "The steps of a network trace",
    alt: "A trace starts a small busybox probe in the source container's network, then looks up the target's name the way the source would, checks for a network the two share, checks which ports and addresses the target listens on, connects over TCP or sends a DNS query over UDP, and sends an HTTP request. It ends with Reachable, Reachable with a warning, or Not reachable, with what's wrong and a fix to copy.",
    width: 860,
    height: 248,
    groups: [{ x: 16, y: 32, w: 828, h: 104, label: "From inside the source's network" }],
    nodes: [
      { id: "probe", x: 32, y: 56, w: 120, h: 64, title: "Start a probe", sub: ["busybox in the", "source's network"] },
      { id: "lookup", x: 172, y: 56, w: 120, h: 64, title: "Look up", sub: ["name, as the", "source sees it"] },
      { id: "shared", x: 312, y: 56, w: 120, h: 64, title: "Shared network", sub: ["a network both", "containers share"] },
      { id: "listen", x: 452, y: 56, w: 120, h: 64, title: "Listening ports", sub: ["ports and", "addresses"] },
      { id: "connect", x: 592, y: 56, w: 120, h: 64, title: "Connect", sub: ["TCP, or a DNS", "query over UDP"] },
      { id: "http", x: 732, y: 56, w: 104, h: 64, title: "HTTP request", sub: ["status line", "and headers"] },
      { id: "ok", x: 116, y: 176, w: 180, h: 56, title: "Reachable", sub: "every step passed", lamp: "yes", kind: "ok" },
      { id: "warn", x: 320, y: 176, w: 220, h: 56, title: "Reachable, with a warning", sub: "what's wrong, a fix", lamp: "unverified", kind: "warn" },
      { id: "no", x: 564, y: 176, w: 180, h: 56, title: "Not reachable", sub: "where it stopped, a fix", lamp: "no", kind: "danger" },
    ],
    edges: [
      { from: "probe.r", to: "lookup.l" },
      { from: "lookup.r", to: "shared.l" },
      { from: "shared.r", to: "listen.l" },
      { from: "listen.r", to: "connect.l" },
      { from: "connect.r", to: "http.l" },
    ],
    notes: [{ x: 430, y: 162, text: "THE TRACE ENDS WITH ONE OF", anchor: "middle", stencil: true }],
  },

  "privacy-services": {
    title: "The services Quayside contacts, and what each one gets",
    alt: "Quayside contacts outside services only for something you turned on or asked for. GitHub, for updates and tool downloads, gets standard HTTPS requests and your token if you signed in. Container registries and their mirrors get your sign-in for each one when you browse, pull, push or check images for updates. Docker Hub's search gets your search terms. Sigstore's public services get an image's digest and signature when you check who signed it. dl.k8s.io gets HTTPS requests for kubectl. The AI provider you choose gets your question and what's on screen, which you can preview first. Windows or macOS speech recognition gets the audio when you dictate with it. The hosts of remote engines you add get SSH connections, signed in with your agent or key file. An alert rule's webhook gets the rule and what it counted when it fires, and the matching lines only if the rule says so. The MCP server, a local model and on-device dictation stay on your PC.",
    width: 620,
    height: 650,
    nodes: [
      { id: "quayside", x: 16, y: 280, w: 150, h: 80, title: "Quayside", sub: ["only when you", "turn it on or ask"], kind: "accent" },
      { id: "github", x: 336, y: 16, w: 268, h: 56, title: "GitHub", sub: "HTTPS; your token if signed in" },
      { id: "registries", x: 336, y: 84, w: 268, h: 56, title: "Registries and their mirrors", sub: "your sign-in for each one" },
      { id: "hub", x: 336, y: 152, w: 268, h: 56, title: "Docker Hub", sub: "your search terms" },
      { id: "sigstore", x: 336, y: 220, w: 268, h: 56, title: "Sigstore", sub: "an image's digest and signature" },
      { id: "k8s", x: 336, y: 288, w: 268, h: 56, title: "dl.k8s.io", sub: "HTTPS requests for kubectl" },
      { id: "ai", x: 336, y: 356, w: 268, h: 64, title: "Your AI provider", sub: ["your question and what's on", "screen, which you can preview"] },
      { id: "speech", x: 336, y: 432, w: 268, h: 56, title: "Speech recognition", sub: "audio, with Windows or macOS Speech" },
      { id: "remote", x: 336, y: 500, w: 268, h: 56, title: "Remote engines' hosts", sub: "SSH, with your agent or key file" },
      { id: "webhook", x: 336, y: 568, w: 268, h: 56, title: "Your alert webhooks", sub: "what a rule counted; lines if asked" },
    ],
    edges: [
      { from: "quayside.r", to: "github.l", mid: 230, labelAt: [283, 44], label: "updates, tools" },
      { from: "quayside.r", to: "registries.l", mid: 230, labelAt: [283, 112], label: "images" },
      { from: "quayside.r", to: "hub.l", mid: 230, labelAt: [283, 180], label: "search" },
      { from: "quayside.r", to: "sigstore.l", mid: 230, labelAt: [283, 248], label: "signatures" },
      { from: "quayside.r", to: "k8s.l", mid: 230, labelAt: [283, 316], label: "kubectl" },
      { from: "quayside.r", to: "ai.l", mid: 230, labelAt: [283, 388], label: "AI questions" },
      { from: "quayside.r", to: "speech.l", mid: 230, labelAt: [283, 460], label: "dictation" },
      { from: "quayside.r", to: "remote.l", mid: 230, labelAt: [283, 528], label: "engines" },
      { from: "quayside.r", to: "webhook.l", mid: 230, labelAt: [283, 596], label: "alert rules" },
    ],
    notes: [{ x: 16, y: 642, text: "The MCP server, a local model and on-device dictation stay on your PC." }],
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
