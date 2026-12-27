import { Blocks, Boxes, Database, Layers, Network, Palette, PanelsTopLeft, ShieldCheck, Sparkles, Stethoscope, type LucideIcon } from "lucide-react";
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
export const announcement = { version: "0.1.2", text: "AI that explains what went wrong, and an MCP server for your agent", to: "/docs/ai" };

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
    id: "networks",
    icon: Network,
    layout: "bleed",
    title: "Find out why a request fails",
    body: "The network map shows which containers share which networks. A request trace resolves the name, checks for a shared network, looks for a listener, opens a connection and reads the HTTP response, then says what's wrong in one sentence.",
    shot: "networks",
    doc: "/docs/networks",
    docLabel: "Networks",
    rows: rows("Network details, connect", "Trace a request", "Network findings", "Container DNS"),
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
    id: "images",
    icon: Layers,
    layout: "bleed",
    title: "Look inside any image",
    body: "Pulls show progress for each layer. The Layers tab lists every build step with the files it added, changed or removed, and it works on remote tags too, downloading only the layers you open.",
    shot: "image-layers",
    doc: "/docs/image-details",
    docLabel: "Image details",
    rows: rows("Image pull with live", "Browse the files in a local image", "Browse the files in a registry image", "Tag and push"),
  },
  {
    id: "ai",
    icon: Sparkles,
    layout: "tour",
    title: "Ask why, and let your agent look",
    body: "Pick GitHub Copilot, an OpenAI-compatible endpoint or a model on your PC, and Explain buttons appear next to what went wrong: a container that stopped, a failed build, a serious vulnerability. You see exactly what will be sent first. Turn on the MCP server and the agent you already use can read your containers too, asking you before it changes anything.",
    shot: "ai-answer",
    tabs: [
      ["Explain", "ai-answer"],
      ["Before it's sent", "ai-preview"],
      ["Agents", "ai-agents"],
      ["Approval", "mcp-confirm"],
    ],
    doc: "/docs/ai",
    docLabel: "AI and agents",
    rows: [],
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
];
