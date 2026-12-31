import { Blocks, Box, Boxes, Building, Database, FlaskConical, Gauge, Layers, Network, Palette, PanelsTopLeft, ShieldCheck, ShipWheel, Sparkles, Stethoscope, type LucideIcon } from "lucide-react";
import { compatRow, type CompatRow } from "./data";

/**
 * The landing's feature run. Each feature picks a composition, so the page changes pace as it
 * goes: a full-width showcase, a tour through a container's tabs, splits whose screenshot runs off
 * the edge, then a bento of smaller panels.
 */
export type FeatureLayout = "showcase" | "tour" | "bleed" | "tile";

export interface Feature {
  id: string;
  icon: LucideIcon;
  layout: FeatureLayout;
  title: string;
  body: string;
  shot: string;
  /** Extra screenshots for the tour, as [label, shot id]. */
  tabs?: [string, string][];
  doc: string;
  docLabel: string;
  rows: CompatRow[];
  aside?: "keys" | "scanners";
  /** Tiles crop their screenshot to the panel that matters: [x%, y%, zoom]. */
  focus?: [number, number, number];
}

const rows = (...queries: string[]) => queries.map(compatRow);

/** The hero's pointer to what's new; shown only while it matches the latest release. */
export const announcement = { version: "0.12.1", text: "Quayside in six more languages, and an MCP gateway in Labs", to: "/docs/release-notes" };

export const features: Feature[] = [
  {
    id: "containers",
    icon: Boxes,
    layout: "bleed",
    title: "Run, stop and change containers",
    body: "Run any image with its ports, environment, volumes and limits set in one dialog. Each row in Containers starts, stops or restarts its container and opens its ports, and Edit changes the settings of one that already exists.",
    shot: "run-dialog",
    doc: "/docs/containers",
    docLabel: "Containers",
    rows: rows("List containers with state", "Start, stop, restart, kill, remove", "Pause and resume", "Edit ports, env, volumes", "Health checks"),
  },
  {
    id: "logs",
    icon: PanelsTopLeft,
    layout: "tour",
    title: "One container, every view",
    body: "Open a container to follow its logs, work in a shell, browse its files or watch its usage. The log viewer merges stdout and stderr, parses JSON and logfmt lines, keeps ANSI colors and folds each stack trace into the entry that logged it.",
    shot: "container-logs",
    tabs: [
      ["Logs", "container-logs"],
      ["Terminal", "container-terminal"],
      ["Files", "container-files"],
      ["Network", "container-network"],
      ["Stats", "container-stats"],
    ],
    doc: "/docs/container-details",
    docLabel: "Container details",
    rows: rows("Follow logs with timestamps", "Interactive exec terminal", "Browse container files", "Download and upload files", "Live CPU, memory"),
  },
  {
    id: "every-engine",
    icon: Gauge,
    layout: "bleed",
    title: "Every engine, here or on another computer",
    body: "Docker Engine or Podman on a build server can be the engine, over SSH, after you've compared its host key. The Engines page shows each engine on this computer and remote with what runs on it, Find on Every Engine searches them all, and Move Here brings an app over once Portability has said what won't run there.",
    shot: "engines-at-a-glance",
    doc: "/docs/engines",
    docLabel: "Engines",
    rows: rows("Remote engines over SSH", "Every engine at once", "Check how an app or container runs on every engine"),
  },
  {
    id: "apps",
    icon: Blocks,
    layout: "showcase",
    title: "Compose files, drawn",
    body: "Open a compose.yaml and Quayside draws its services, the networks they share and the order they start in, with live health on each node. Bring the whole app up or down, sync code changes into running containers with Watch, and export the graph as PNG, SVG or Mermaid.",
    shot: "app-graph",
    doc: "/docs/apps",
    docLabel: "Apps",
    rows: rows("Watch and rebuild", "Event stream"),
  },
  {
    id: "networks",
    icon: Network,
    layout: "bleed",
    title: "Find out why a request fails",
    body: "The network map shows which containers share which networks. A request trace resolves the name, checks for a shared network, looks for a listener, opens a connection and reads the HTTP response, then says what's wrong in one sentence.",
    shot: "networks",
    doc: "/docs/networks",
    docLabel: "Networks",
    rows: rows("Network details, connect", "Trace a request", "Connections", "Network findings", "Container DNS"),
  },
  {
    id: "images",
    icon: Layers,
    layout: "tour",
    title: "Look inside any image",
    body: "Pulls show progress for each layer. The Layers tab lists every build step with the files it added, changed or removed, and it works on remote tags too, downloading only the layers you open. Check for Updates asks the registry what a tag names now, and the Updates tab shows what the newer image changes and who signed it before you take it.",
    shot: "image-layers",
    tabs: [
      ["Layers", "image-layers"],
      ["Updates", "image-updates-tab"],
      ["Trust", "image-trust"],
    ],
    doc: "/docs/image-details",
    docLabel: "Image details",
    rows: rows("Image pull with live", "Browse the files in a local image", "Browse the files in a registry image", "Tag and push", "Image updates"),
  },
  {
    id: "sandboxes",
    icon: Box,
    layout: "bleed",
    title: "Sandboxes for coding agents",
    body: "Start Claude Code, Codex CLI, GitHub Copilot CLI, OpenCode, Gemini CLI or Aider on a kernel of its own, with your project folder and only the hosts it needs. The flight recorder keeps its commands, requests and file changes, and a host that isn't on its list asks you first. No account needed.",
    shot: "sandbox-recorder",
    doc: "/docs/sandboxes",
    docLabel: "Sandboxes",
    rows: rows("Sandboxes for coding agents", "microVM sandboxes"),
  },
  {
    id: "ai",
    icon: Sparkles,
    layout: "tour",
    title: "Ask why, and let your agent look",
    body: "Pick GitHub Copilot, an OpenAI-compatible endpoint or a model on your PC, and Explain buttons appear next to what went wrong: a container that stopped, a failed build, a serious vulnerability. You see exactly what will be sent first. Turn on the MCP server and the agent you already use can read your containers too, asking you before it changes anything. With the MCP gateway in Labs, it reaches other MCP servers through Quayside, which runs local ones in sandboxes of their own.",
    shot: "ai-answer",
    tabs: [
      ["Explain", "ai-answer"],
      ["Before it's sent", "ai-preview"],
      ["Agents", "ai-agents"],
      ["Approval", "mcp-confirm"],
      ["MCP gateway", "mcp-gateway"],
    ],
    doc: "/docs/ai",
    docLabel: "AI and agents",
    rows: [],
  },
  {
    id: "kubernetes",
    icon: ShipWheel,
    layout: "bleed",
    title: "Kubernetes on every OS",
    body: "Quayside's own k3s cluster runs in containers on Docker Engine or Podman, or in a WSL distro on Windows. Browse every kind with each pod's CPU and memory, upgrade and roll back Helm releases with the API server's dry-run diff, and turn a Compose app into Kubernetes objects with every change of meaning listed.",
    shot: "kube-metrics",
    doc: "/docs/kubernetes",
    docLabel: "Kubernetes",
    rows: rows("Quayside's cluster in containers", "Kubernetes metrics", "Helm: history", "Compose to Kubernetes"),
  },
  {
    id: "security",
    icon: ShieldCheck,
    layout: "tile",
    title: "Vulnerability scans that stay local",
    body: "Quayside downloads Trivy, Grype and Syft for you and runs them on your machine. Trivy and Grype find known vulnerabilities, and Syft lists each image's packages and writes its SBOM. Results group each image's findings by severity, mark the ones with a fix and show which images are in use.",
    shot: "security",
    focus: [30, 6, 1.3],
    doc: "/docs/security",
    docLabel: "Security",
    rows: [],
    aside: "scanners",
  },
  {
    id: "storage",
    icon: Database,
    layout: "tile",
    title: "Disk space, accounted for",
    body: "See what images, containers and volumes take up. Each cleanup lists exactly what it will delete and asks first.",
    shot: "storage",
    focus: [60, 8, 1.4],
    doc: "/docs/storage",
    docLabel: "Storage",
    rows: [],
  },
  {
    id: "diagnostics",
    icon: Stethoscope,
    layout: "tile",
    title: "A record of every engine command",
    body: "Each command is timed and logged with secrets masked, and a support bundle zips the log, health checks and versions in one click.",
    shot: "diagnostics",
    focus: [55, 6, 1.4],
    doc: "/docs/diagnostics",
    docLabel: "Diagnostics",
    rows: [],
  },
  {
    id: "yours",
    icon: Palette,
    layout: "tile",
    title: "Ten palettes, all keyboard",
    body: "Every theme meets WCAG 2.2 AA, Quayside follows Windows high contrast, and Ctrl+K reaches every action and every container.",
    shot: "settings-appearance",
    focus: [40, 10, 1.3],
    doc: "/docs/accessibility",
    docLabel: "Accessibility",
    rows: [],
    aside: "keys",
  },
  {
    id: "labs",
    icon: FlaskConical,
    layout: "tile",
    title: "Labs, off until you turn them on",
    body: "Windows containers, local domains over HTTPS, USB devices, Resource saver, Linux machines, local models and more. Each says what it changes on your computer before you turn it on.",
    shot: "settings-labs",
    focus: [45, 12, 1.3],
    doc: "/docs/labs",
    docLabel: "Labs",
    rows: [],
  },
  {
    id: "organizations",
    icon: Building,
    layout: "tile",
    title: "Settings your organization manages",
    body: "Lock or preset any setting and Labs feature with Group Policy, Intune, a macOS profile or a Linux file, limit registries, require signed images and carry everything to computers without internet.",
    shot: "settings-organization",
    focus: [55, 12, 2],
    doc: "/docs/managed-settings",
    docLabel: "Managed settings",
    rows: [],
  },
];
