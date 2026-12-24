import { AppWindow, ArrowRight, Blocks, Bot, Check, Code, FlaskConical, PackageSearch, Plug, Puzzle, Radar, ScrollText, ShipWheel, Sparkles, Terminal, User, X, type LucideIcon } from "lucide-react";
import { useEffect, useRef, useState, type RefObject } from "react";
import { Radio, RadioGroup } from "react-aria-components";
import { compatRow, compatibility, type EngineKind } from "../data";
import { engines } from "../lamps.mjs";
import { CopyButton } from "./CompatMatrix";
import { EngineLogo, SupportLamp, TextLink } from "./ui";

// Every sentence below is checked against website/content/docs, docs/compatibility.md and the code
// it describes. Keep it that way: when a path changes, change its words here too.

/** Where each engine runs, in a phrase. */
export const where: Record<EngineKind, string> = {
  wslc: "Built into WSL, on Windows",
  docker: "The docker CLI and its context, or docker in a WSL distro",
  podman: "A Podman machine, or Podman itself on Linux",
  apple: "Apple's container, on a Mac with Apple silicon",
};

/** Aspire's line developer icon (microsoft/aspire-brand, logo/developer-tools/aspire-line.svg), in one ink. */
function AspireMark({ size = 18 }: { size?: number; "aria-hidden"?: boolean | "true" }) {
  return (
    <svg width={size} height={size} viewBox="0 0 128 128" fill="currentColor" aria-hidden="true">
      <path d="M63.953 6.617l.001.005c4.77.302 6.756 2.923 9.059 5.24 17.528 30.207 34.935 60.486 52.417 90.721 5.43 8.541 2.032 18.096-8.086 18.707-24.748.116-49.498.098-74.247.08h-.17c-10.542-.007-21.085-.015-31.627-.012-10.085-.106-14.109-9.2-9.236-18.016 16.798-29.22 33.717-58.369 50.537-87.574 2.595-5.65 6.074-8.385 11.352-9.151zM51.21 41.965q2.096 1.152 3.37 3.31l11.933 20.664 3.262 5.668H97.58L84.201 48.466l-.158-.237-.078-.17-17.167-29.74q-.947-1.64-2.842-1.64-1.894 0-2.841 1.639L48.116 40.824q1.59.263 3.093 1.141zm15.15 35.552l-.002-.004H37.58l11.41 18.633 5.35 8.714q.257.323.412.684 1.07 1.977 1.07 4.314 0 1.818-.36 3.276h25.812q3.273-.001 3.273-3.276 0-.825-.454-1.673L66.797 78.237l-.422-.72zm24.096 32.34q0 1.82-.36 3.277h25.768q3.242 0 3.276-3.208v-.069q0-.901-.435-1.639l-17.708-30.701H73.203l16.045 27.78.018.033q1.19 2.183 1.19 4.528zm-40.541 0q0-.821-.35-1.485l-5.61-9.14-12.333-20.138q-.951-1.55-2.726-1.58l-.053-.001h-.019q-1.88 0-2.851 1.656L9.19 108.246q-.42.71-.42 1.612 0 3.276 3.276 3.276h34.595q3.274-.001 3.274-3.276zm13.004-38.25h.04l-1.562-2.712-11.916-20.636q-.442-.748-1.133-1.123l-.05-.026-.047-.029q-1.138-.673-2.437-.323-.983.265-1.62.992v.006l-.61.915-13.256 22.936z" />
    </svg>
  );
}
type Icon = LucideIcon | typeof AspireMark;
type DoorId = "window" | "api" | "mcp";
type TargetId = "engine" | "k8s" | "registry";
type Doc = { to: string; label: string };

interface Target {
  id: Exclude<TargetId, "engine">;
  name: string;
  icon: Icon;
  text: string;
  facts: [string, string][];
  doc: Doc;
}

const targets: Target[] = [
  {
    id: "k8s",
    name: "Kubernetes",
    icon: ShipWheel,
    text: "Quayside runs the kubectl on your PATH with the context you pick, so it reaches any cluster you can, whichever engine is selected. A cluster's apps show beside your Compose apps, and you can restart, scale or delete them, read logs, forward a port and open a shell.",
    facts: [
      ["Quayside's cluster", "On Windows, Settings > Kubernetes runs a single-node k3s cluster in its own WSL distro."],
      ["kind, k3d and minikube", "They need privileged containers, so they don't run on WSL Containers or Apple containers."],
    ],
    doc: { to: "/docs/kubernetes", label: "Kubernetes" },
  },
  {
    id: "registry",
    name: "Registries",
    icon: PackageSearch,
    text: "Quayside searches Docker Hub, Quay and Microsoft's registry, lists GitHub packages and browses registries you sign in to, calling each registry's own API. You can read an image's tags, files, manifests and signatures without pulling it.",
    facts: [["Pulls and pushes", "Go through the engine you picked, like any other image change."]],
    doc: { to: "/docs/explore", label: "Explore" },
  },
];

interface Door {
  id: DoorId;
  name: string;
  sub: string;
  icon: Icon;
  text: string;
  reaches: TargetId[];
  /** What happens to a call through this way in, on each engine and on the other targets. */
  route: Record<EngineKind, string> & Partial<Record<Exclude<TargetId, "engine">, string>>;
  doc: Doc;
}

const policy = (subject: string) =>
  `Reads answer at once. Changes follow the policy you set for ${subject}: Ask First, the default, shows a dialog; Allow Changes lets some run without one; Read Only refuses them.`;

const doors: Door[] = [
  {
    id: "window",
    name: "Window",
    sub: "React in Tauri",
    icon: AppWindow,
    text: "Quayside's own pages, and the AI assistant and extensions that live in them.",
    reaches: ["engine", "k8s", "registry"],
    route: {
      wslc: "Quayside runs wslc for lists, logs and changes.",
      docker: "Quayside runs the docker CLI for lists, logs and changes.",
      podman: "Quayside runs podman for lists, logs and changes.",
      apple: "Quayside runs its own copy of the docker CLI against the Docker API it serves for Apple's container, which turns each request into container commands.",
      k8s: "Quayside runs kubectl with the context you picked.",
      registry: "Quayside calls the registry's API directly.",
    },
    doc: { to: "/docs/introduction", label: "Introduction" },
  },
  {
    id: "api",
    name: "Docker API",
    sub: "named pipe or Unix socket",
    icon: Plug,
    text: "Docker's Engine API, on by default. On Windows it's Quayside's own pipe, plus the default Docker pipe when nothing else holds it and Docker Desktop isn't installed. On macOS and Linux it's a socket in a folder only you can open.",
    reaches: ["engine"],
    route: {
      wslc: "Requests go to dockerd in the WSL Containers session. Creating, starting, stopping and removing containers, networks and volumes go through wslc, and lists and inspects show the ports and folders on this PC.",
      docker: "Requests go to Docker Engine through docker system dial-stdio.",
      podman: "Requests go to Podman's own API, through the Podman machine's pipe.",
      apple: "Apple's container has no Docker API, so Quayside answers it and turns each request into container commands.",
    },
    doc: { to: "/docs/docker-api", label: "Docker API and CLI" },
  },
  {
    id: "mcp",
    name: "MCP server",
    sub: "quayside mcp, private pipe",
    icon: Bot,
    text: "An agent starts quayside mcp, which reaches the running app over a named pipe or Unix socket only your account can open. Nothing listens on the network.",
    reaches: ["engine", "k8s", "registry"],
    route: {
      wslc: policy("WSL Containers"),
      docker: policy("Docker Engine"),
      podman: policy("Podman"),
      apple: policy("Apple containers"),
      k8s: policy("that Kubernetes context"),
      registry: "Reading a manifest answers at once, unless the registry isn't one your images come from. Then it asks first, under every policy.",
    },
    doc: { to: "/docs/mcp-server", label: "MCP server" },
  },
];

interface Tool {
  id: string;
  name: string;
  icon: Icon;
  doors: DoorId[];
  reaches: TargetId[];
  text: string;
  /** A row of docs/compatibility.md whose lamp answers "does this work on that engine?". */
  row?: string;
  /** Replaces the way in's route where this tool behaves differently. */
  route?: Partial<Record<EngineKind | Exclude<TargetId, "engine">, string>>;
  doc: Doc;
}

const tools: Tool[] = [
  {
    id: "you",
    name: "You",
    icon: User,
    doors: ["window"],
    reaches: ["engine", "k8s", "registry"],
    text: "With a keyboard, mouse or screen reader, you run containers, apps, images, builds, volumes and networks in Quayside's window.",
    doc: { to: "/docs/accessibility", label: "Accessibility" },
  },
  {
    id: "assistant",
    name: "AI assistant",
    icon: Sparkles,
    doors: ["window"],
    reaches: ["engine", "k8s", "registry"],
    text: "Quayside's own assistant, on a model you choose: GitHub Copilot, an OpenAI-compatible endpoint or a local server like Ollama. It uses the same tools as the MCP server, and every change shows you a card to approve first. Agent policies don't apply to it.",
    doc: { to: "/docs/ai", label: "AI and agents" },
  },
  {
    id: "aspire",
    name: "Aspire",
    icon: AspireMark,
    doors: ["window"],
    reaches: ["engine"],
    text: "The Deploy page runs aspire publish on your AppHost and opens the Compose file it writes as an app, so you can run exactly what will ship on your own engine before aspire deploy. Quayside can also run the Aspire dashboard as a container on that engine and send it its traces, logs and metrics.",
    doc: { to: "/docs/deploy", label: "Deploy" },
  },
  {
    id: "extensions",
    name: "Extensions",
    icon: Puzzle,
    doors: ["window", "api"],
    reaches: ["engine"],
    text: "Docker Desktop extensions show their UI in Quayside's window, which also handles their notifications, links and file pickers. Their docker calls and backends go through the Docker API, so it has to be on.",
    row: "Extensions",
    doc: { to: "/docs/extensions", label: "Extensions" },
  },
  {
    id: "cli",
    name: "docker CLI",
    icon: Terminal,
    doors: ["api"],
    reaches: ["engine"],
    text: "Set DOCKER_HOST to Quayside's pipe or use the quayside context. Quayside can download the docker CLI, Compose and Buildx for you.",
    row: "Docker-compatible API",
    route: {
      apple: "Quayside answers Docker's API for Apple's container. Builds use Apple's builder through the CLI's classic builder, because BuildKit isn't there, so Buildx doesn't work.",
    },
    doc: { to: "/docs/docker-api", label: "Docker API and CLI" },
  },
  {
    id: "compose",
    name: "Compose",
    icon: Blocks,
    doors: ["api"],
    reaches: ["engine"],
    text: "An app started with docker compose shows up in Quayside with its compose file, and one started in Quayside shows up in Compose.",
    row: "Apps started with the Compose CLI",
    doc: { to: "/docs/apps", label: "Apps" },
  },
  {
    id: "testcontainers",
    name: "Testcontainers",
    icon: FlaskConical,
    doors: ["api"],
    reaches: ["engine"],
    text: "Testcontainers finds Windows' default Docker pipe by itself when Quayside serves it. Otherwise, point DOCKER_HOST at Quayside's own pipe.",
    route: {
      wslc: "Requests go to dockerd in the WSL Containers session. Ryuk, Testcontainers' clean-up container, asks to run privileged, which WSL Containers can't do, so Quayside starts it without privileges. The .NET, Java, Go and Python samples pass all 7 checks.",
      docker: "Requests go to Docker Engine through docker system dial-stdio. A Ryuk that mounts Quayside's socket gets Docker Engine's own /var/run/docker.sock.",
      podman: "Requests go to the Podman machine's pipe. A create that names the bridge network gets Podman's default network.",
      apple: "Quayside answers Docker's API for Apple's container. Ryuk runs without the privileges it asks for and reaches a Docker API Quayside opens for Apple's container networks.",
    },
    doc: { to: "/docs/docker-api", label: "Testcontainers" },
  },
  {
    id: "vscode",
    name: "VS Code",
    icon: Code,
    doors: ["api"],
    reaches: ["engine"],
    text: "The docs list VS Code's container tools among the Docker clients that work through Quayside's Docker API. There's no recorded test of them yet.",
    doc: { to: "/docs/docker-api", label: "Docker API and CLI" },
  },
  {
    id: "agents",
    name: "AI agents",
    icon: Bot,
    doors: ["mcp"],
    reaches: ["engine", "k8s", "registry"],
    text: "GitHub Copilot, Claude or any MCP client reads your containers, apps, logs and scans through Quayside's MCP server, and changes them under the policy you set.",
    doc: { to: "/docs/mcp-server", label: "MCP server" },
  },
];

/** What a sandbox and a cloud network get on each engine, from the Sandboxes and Cloud networks docs. */
const engineFacts: Record<EngineKind, [string, string][]> = {
  wslc: [
    ["Sandboxes", "Not available: WSL Containers has no runtime with its own kernel."],
    ["Cloud networks", "A gateway container holds the IPsec or WireGuard tunnel."],
  ],
  docker: [
    ["Sandboxes", "gVisor or Kata Containers, when installed where Docker Engine runs."],
    ["Cloud networks", "A gateway container holds the IPsec or WireGuard tunnel."],
  ],
  podman: [
    ["Sandboxes", "libkrun, gVisor or Kata Containers, when installed."],
    ["Cloud networks", "A gateway container holds the IPsec or WireGuard tunnel."],
  ],
  apple: [
    ["Sandboxes", "Every container already runs in its own VM."],
    ["Cloud networks", "Not available: each container is its own VM and can't share a gateway's network."],
  ],
};

interface Language {
  id: string;
  name: string;
  host: string | null;
}

const PIPE = "npipe:////./pipe/quayside-docker";
const languages: Language[] = [
  { id: "dotnet", name: ".NET", host: "npipe://./pipe/quayside-docker" },
  { id: "java", name: "Java", host: PIPE },
  { id: "go", name: "Go", host: PIPE },
  { id: "python", name: "Python", host: PIPE },
  { id: "node", name: "Node.js", host: null },
];

/** What each program in samples/testcontainers runs. */
const scenarios = ["PostgreSQL module", "Redis", "Random ports and waits", "exec", "Copying files", "Logs", "Networks with aliases", "Bind mounts", "Dockerfile build", "Reaching the host"];

interface Edge {
  id: string;
  from: string;
  to: string;
  lit: boolean;
  hint?: boolean;
}

interface Wire {
  id: string;
  d: string;
  lit: boolean;
  hint?: boolean;
  end: [number, number];
}

type Box = { left: number; right: number; top: number; bottom: number };
const BEND = 8;
const r1 = (n: number) => Math.round(n * 10) / 10;

/** A path through right-angled points with rounded bends, like the docs diagrams. */
function rounded(points: [number, number][]) {
  let d = `M${r1(points[0][0])} ${r1(points[0][1])}`;
  for (let i = 1; i < points.length - 1; i++) {
    const [px, py] = points[i];
    const [ax, ay] = points[i - 1];
    const [bx, by] = points[i + 1];
    const before = Math.hypot(px - ax, py - ay);
    const after = Math.hypot(bx - px, by - py);
    const r = Math.min(BEND, before / 2, after / 2);
    if (r < 0.5) continue;
    const ix = (px - ax) / before;
    const iy = (py - ay) / before;
    const ox = (bx - px) / after;
    const oy = (by - py) / after;
    d += ` L${r1(px - ix * r)} ${r1(py - iy * r)} Q${r1(px)} ${r1(py)} ${r1(px + ox * r)} ${r1(py + oy * r)}`;
  }
  const [lx, ly] = points[points.length - 1];
  return `${d} L${r1(lx)} ${r1(ly)}`;
}

/**
 * Routes each edge from the top of its source up to the bottom of its target. A wide source, like the
 * core, rises straight from under the target; a narrow target fans its incoming wires across its edge.
 */
function routeAll(edges: Edge[], at: (id: string) => Box | undefined): Wire[] {
  const byTarget = new Map<string, Edge[]>();
  for (const e of edges) byTarget.set(e.to, [...(byTarget.get(e.to) ?? []), e]);
  const wires: Wire[] = [];
  for (const [target, group] of byTarget) {
    const b = at(target);
    if (!b) continue;
    const sources = group.map((e) => ({ e, a: at(e.from) })).filter((s): s is { e: Edge; a: Box } => !!s.a);
    sources.sort((p, q) => p.a.left - q.a.left);
    const inset = Math.min(16, (b.right - b.left) / 4);
    sources.forEach(({ e, a }, i) => {
      const center = (b.left + b.right) / 2;
      const under = sources.length === 1 && center >= a.left + inset && center <= a.right - inset;
      const x1 = under ? center : (a.left + a.right) / 2;
      const straight = x1 >= b.left + inset && x1 <= b.right - inset;
      const x2 = straight ? x1 : sources.length === 1 ? center : b.left + inset + ((b.right - b.left - inset * 2) * (i + 0.5)) / sources.length;
      const y1 = a.top;
      const y2 = b.bottom;
      const my = (y1 + y2) / 2;
      const points: [number, number][] = Math.abs(x1 - x2) < 1 ? [[x1, y1], [x1, y2]] : [[x1, y1], [x1, my], [x2, my], [x2, y2]];
      wires.push({ id: e.id, lit: e.lit, hint: e.hint, d: rounded(points), end: [x2, y2] });
    });
  }
  return wires;
}

function useWires(ref: RefObject<HTMLDivElement | null>, edges: Edge[]) {
  const [wires, setWires] = useState<Wire[]>([]);
  const [size, setSize] = useState({ w: 0, h: 0 });
  const key = edges.map((e) => `${e.id}${e.lit ? 1 : 0}${e.hint ? 1 : 0}`).join();
  useEffect(() => {
    const root = ref.current;
    if (!root) return;
    let frame = 0;
    const measure = () => {
      frame = 0;
      const box = root.getBoundingClientRect();
      const at = (id: string): Box | undefined => {
        const r = root.querySelector<HTMLElement>(`[data-node="${id}"]`)?.getBoundingClientRect();
        return r && { left: r.left - box.left, right: r.right - box.left, top: r.top - box.top, bottom: r.bottom - box.top };
      };
      // A row that wraps would send its wires behind the row above it, so a wrapped row keeps only
      // its lit wires and the tiles show the rest.
      const wraps = (prefix: string) => new Set([...root.querySelectorAll<HTMLElement>(`[data-node^="${prefix}"]`)].map((el) => Math.round(el.getBoundingClientRect().top))).size > 1;
      const toolsWrap = wraps("tool-");
      const topWraps = wraps("top-");
      const shown = edges.filter((e) => e.lit || !((toolsWrap && e.from.startsWith("tool-")) || (topWraps && e.to.startsWith("top-"))));
      setSize({ w: box.width, h: box.height });
      setWires(routeAll(shown, at));
    };
    const schedule = () => (frame ||= requestAnimationFrame(measure));
    const observer = new ResizeObserver(schedule);
    observer.observe(root);
    measure();
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  return { wires, size };
}

type Focus = "target" | "core" | "door" | "tool";

export function StackMap({ engine, onEngine, order }: { engine: EngineKind; onEngine: (e: EngineKind) => void; order: EngineKind[] }) {
  // The path a call takes: who calls, the way in they use, the core, and what it reaches. Each layer
  // keeps its own pick; what the panel describes is separate, so looking at a box never undoes a pick.
  const [target, setTarget] = useState<TargetId>("engine");
  const [doorIds, setDoorIds] = useState<DoorId[]>(["window"]);
  const [toolId, setToolId] = useState<string | null>("you");
  const [focus, setFocus] = useState<Focus>("tool");
  const [focusDoor, setFocusDoor] = useState<DoorId>("window");
  const [langId, setLangId] = useState("dotnet");
  const ref = useRef<HTMLDivElement>(null);
  const ordered = [...engines].sort((a, b) => order.indexOf(a.kind as EngineKind) - order.indexOf(b.kind as EngineKind));
  const engineName = engines.find((e) => e.kind === engine)!.name;
  const tool = tools.find((t) => t.id === toolId) ?? null;
  const pathDoors = doors.filter((d) => doorIds.includes(d.id));
  const other = targets.find((t) => t.id === target) ?? null;
  const targetName = other?.name ?? engineName;
  const shownDoor = pathDoors.find((d) => d.id === focusDoor) ?? pathDoors[0] ?? null;
  const shown: Focus = (focus === "tool" && !tool) || (focus === "door" && !shownDoor) ? "core" : focus;

  const pickTool = (id: string) => {
    const t = tools.find((x) => x.id === id)!;
    setToolId(id);
    setDoorIds(t.doors);
    setFocusDoor(t.doors[0]);
    if (!t.reaches.includes(target)) setTarget("engine");
    setFocus("tool");
  };
  const pickDoor = (id: DoorId) => {
    if (!tool?.doors.includes(id)) {
      setToolId(null);
      setDoorIds([id]);
    }
    if (!doors.find((d) => d.id === id)!.reaches.includes(target)) setTarget("engine");
    setFocusDoor(id);
    setFocus("door");
  };
  const pickTarget = (id: TargetId) => {
    setTarget(id);
    if (tool && !tool.reaches.includes(id)) setToolId(null);
    const kept = doorIds.filter((d) => doors.find((x) => x.id === d)!.reaches.includes(id));
    if (kept.length !== doorIds.length) setDoorIds(tool?.reaches.includes(id) ? doorIds : kept);
    setFocus("target");
  };
  const removeDoors = () => {
    setDoorIds([]);
    setToolId(null);
    setFocus("core");
  };
  const removeTool = () => {
    setToolId(null);
    setFocus(doorIds.length ? "door" : "core");
  };

  // Callers and ways in that can't reach what's picked dim; ones that would complete the path are hinted.
  const toolOff = (t: Tool) => !t.reaches.includes(target);
  const doorOff = (d: Door) => !d.reaches.includes(target);
  const hinted = (t: Tool) => !tool && doorIds.length > 0 && !toolOff(t) && t.doors.some((d) => doorIds.includes(d));
  const topId = (id: string) => `top-${id}`;

  const edges: Edge[] = [
    ...tools.flatMap((t) => t.doors.map((d) => ({ id: `t-${t.id}-${d}`, from: `tool-${t.id}`, to: `door-${d}`, lit: t.id === tool?.id, hint: hinted(t) && doorIds.includes(d) }))),
    ...doors.map((d) => ({ id: `d-${d.id}`, from: `door-${d.id}`, to: "core", lit: doorIds.includes(d.id) })),
    ...ordered.map((e) => ({ id: `e-${e.kind}`, from: "core", to: topId(e.kind), lit: target === "engine" && e.kind === engine })),
    ...targets.map((t) => ({ id: `x-${t.id}`, from: "core", to: topId(t.id), lit: target === t.id })),
  ];
  const { wires, size } = useWires(ref, edges);
  const pathKey = `${tool?.id}-${doorIds.join()}-${target}-${engine}`;

  return (
    <div className="stack">
      <div className="stack-map" ref={ref}>
        <svg className="stack-wires" width={size.w} height={size.h} viewBox={`0 0 ${size.w || 1} ${size.h || 1}`} aria-hidden="true">
          {wires
            .filter((w) => !w.lit)
            .map((w) => (
              <path key={w.id} d={w.d} className="stack-wire" data-hint={w.hint || undefined} />
            ))}
          {wires
            .filter((w) => w.lit)
            .map((w) => (
              <g key={`${w.id}-${pathKey}`} className="stack-wire-lit">
                <path d={w.d} className="stack-wire" data-lit="" />
                <circle cx={w.end[0]} cy={w.end[1]} r={3} className="stack-wire-end" />
              </g>
            ))}
        </svg>

        <div className="stack-top">
          <div
            className="stack-layer stack-engines-layer"
            onClickCapture={(e) => {
              // The picked engine doesn't fire a change, so a click on it brings the path back to it.
              if ((e.target as HTMLElement).closest("[data-node]")?.getAttribute("data-node") === topId(engine)) pickTarget("engine");
            }}
          >
            <p className="stack-layer-label" id="stack-engines-label">
              Engine, one at a time
            </p>
            <RadioGroup
              className="stack-row stack-engines"
              aria-labelledby="stack-engines-label"
              value={engine}
              onChange={(v) => {
                onEngine(v as EngineKind);
                pickTarget("engine");
              }}
              orientation="horizontal"
            >
              {ordered.map((e) => (
                <Radio
                  key={e.kind}
                  value={e.kind}
                  className="stack-tile stack-engine"
                  data-node={topId(e.kind)}
                  data-onpath={(target === "engine" && e.kind === engine) || undefined}
                  data-shown={(shown === "target" && target === "engine" && e.kind === engine) || undefined}
                >
                  <EngineLogo kind={e.kind as EngineKind} size={20} />
                  <span className="stack-tile-name">{e.name}</span>
                </Radio>
              ))}
            </RadioGroup>
          </div>
          <div className="stack-layer">
            <p className="stack-layer-label" id="stack-reach-label">
              Also reached
            </p>
            <div className="stack-row stack-reach" role="group" aria-labelledby="stack-reach-label">
              {targets.map((t) => (
                <button
                  key={t.id}
                  type="button"
                  className="stack-tile stack-target"
                  data-node={topId(t.id)}
                  data-onpath={target === t.id || undefined}
                  data-shown={(shown === "target" && target === t.id) || undefined}
                  aria-pressed={target === t.id}
                  onClick={() => pickTarget(t.id)}
                >
                  <t.icon size={18} aria-hidden="true" />
                  <span className="stack-tile-name">{t.name}</span>
                </button>
              ))}
            </div>
          </div>
        </div>

        <div className="stack-quayside">
          <p className="stack-frame-label">Quayside</p>
          <button type="button" className="stack-tile stack-core" data-node="core" data-onpath="" data-shown={shown === "core" || undefined} aria-pressed={shown === "core"} onClick={() => setFocus("core")}>
            <ScrollText size={18} aria-hidden="true" />
            <span className="stack-tile-text">
              <span className="stack-tile-name">Core</span>
              <span className="stack-tile-sub">One call log, secrets masked</span>
            </span>
          </button>
          <div className="stack-row stack-doors" role="group" aria-label="Ways in">
            {doors.map((d) => (
              <button
                key={d.id}
                type="button"
                className="stack-tile stack-door"
                data-node={`door-${d.id}`}
                data-onpath={doorIds.includes(d.id) || undefined}
                data-off={doorOff(d) || undefined}
                data-shown={(shown === "door" && shownDoor?.id === d.id) || undefined}
                aria-pressed={doorIds.includes(d.id)}
                onClick={() => pickDoor(d.id)}
              >
                <d.icon size={18} aria-hidden="true" />
                <span className="stack-tile-text">
                  <span className="stack-tile-name">{d.name}</span>
                  <span className="stack-tile-sub">{d.sub}</span>
                </span>
              </button>
            ))}
          </div>
        </div>

        <div className="stack-layer">
          <div className="stack-row stack-tools" role="group" aria-labelledby="stack-tools-label">
            {tools.map((t) => (
              <button
                key={t.id}
                type="button"
                className="stack-tile stack-tool"
                data-node={`tool-${t.id}`}
                data-onpath={t.id === tool?.id || undefined}
                data-hint={hinted(t) || undefined}
                data-off={toolOff(t) || undefined}
                data-shown={(shown === "tool" && t.id === tool?.id) || undefined}
                aria-pressed={t.id === tool?.id}
                onClick={() => pickTool(t.id)}
              >
                <t.icon size={18} aria-hidden="true" />
                <span className="stack-tile-name">{t.name}</span>
              </button>
            ))}
          </div>
          <p className="stack-layer-label" id="stack-tools-label">
            You and your tools
          </p>
        </div>
      </div>

      <div className="stack-readout">
        <PathBar
          tool={tool}
          doors={pathDoors}
          targetName={targetName}
          shown={shown}
          shownDoor={shownDoor?.id}
          onShow={setFocus}
          onShowDoor={(id) => {
            setFocusDoor(id);
            setFocus("door");
          }}
          onRemoveTool={removeTool}
          onRemoveDoors={removeDoors}
        />
        <div className="stack-detail" aria-live="polite">
          {shown === "target" ? (
            other ? <OtherReadout target={other} /> : <EngineReadout engine={engine} name={engineName} />
          ) : shown === "core" ? (
            <CoreReadout targetName={targetName} doors={pathDoors} />
          ) : shown === "door" ? (
            <DoorReadout door={shownDoor!} target={target} engine={engine} targetName={targetName} />
          ) : (
            <ToolReadout tool={tool!} door={pathDoors[0]} target={target} engine={engine} targetName={targetName} langId={langId} onLang={setLangId} />
          )}
        </div>
      </div>
    </div>
  );
}

/** The picked path, from who calls to what it reaches. Each step opens its details; optional steps can go. */
function PathBar({
  tool,
  doors: pathDoors,
  targetName,
  shown,
  shownDoor,
  onShow,
  onShowDoor,
  onRemoveTool,
  onRemoveDoors,
}: {
  tool: Tool | null;
  doors: Door[];
  targetName: string;
  shown: Focus;
  shownDoor?: DoorId;
  onShow: (f: Focus) => void;
  onShowDoor: (id: DoorId) => void;
  onRemoveTool: () => void;
  onRemoveDoors: () => void;
}) {
  const Step = ({ name, current, onClick, remove }: { name: string; current: boolean; onClick: () => void; remove?: () => void }) => (
    <span className="stack-step" data-current={current || undefined}>
      <button type="button" className="stack-step-name" aria-current={current ? "true" : undefined} onClick={onClick}>
        {name}
      </button>
      {remove && (
        <button type="button" className="stack-step-remove" aria-label={`Remove ${name} from the path`} title="Remove" onClick={remove}>
          <X size={12} aria-hidden="true" />
        </button>
      )}
    </span>
  );
  const arrow = <ArrowRight className="stack-pathbar-arrow" size={14} aria-hidden="true" />;
  return (
    <nav className="stack-pathbar" aria-label="Path of a call">
      <ol>
        {tool && (
          <li>
            <Step name={tool.name} current={shown === "tool"} onClick={() => onShow("tool")} remove={onRemoveTool} />
          </li>
        )}
        {pathDoors.length > 0 && (
          <li>
            {tool && arrow}
            {pathDoors.map((d, i) => (
              <span key={d.id} className="stack-step-group">
                {i > 0 && <span className="stack-step-and">and</span>}
                <Step name={d.name} current={shown === "door" && shownDoor === d.id} onClick={() => onShowDoor(d.id)} remove={i === pathDoors.length - 1 ? onRemoveDoors : undefined} />
              </span>
            ))}
          </li>
        )}
        <li>
          {(tool || pathDoors.length > 0) && arrow}
          <Step name="Core" current={shown === "core"} onClick={() => onShow("core")} />
        </li>
        <li>
          {arrow}
          <Step name={targetName} current={shown === "target"} onClick={() => onShow("target")} />
        </li>
      </ol>
      {!tool && <p className="stack-pathbar-hint">{pathDoors.length ? `Pick who calls through the ${pathDoors[0].name}.` : "Pick a way in or who calls to finish the path."}</p>}
    </nav>
  );
}

function Head({ kind, title }: { kind: string; title: string }) {
  return (
    <header className="stack-head">
      <span className="stack-kind">{kind}</span>
      <h3>{title}</h3>
    </header>
  );
}

function Facts({ items }: { items: [string, string][] }) {
  return (
    <dl className="stack-facts">
      {items.map(([k, v]) => (
        <div key={k}>
          <dt>{k}</dt>
          <dd>{v}</dd>
        </div>
      ))}
    </dl>
  );
}

function Route({ label, text }: { label: string; text: string }) {
  return (
    <dl className="stack-facts">
      <div>
        <dt>{label}</dt>
        <dd className="stack-route">{text}</dd>
      </div>
    </dl>
  );
}

function Count({ engine, engineName }: { engine: EngineKind; engineName: string }) {
  const verified = compatibility.rows.filter((r) => r.engines[engine].status === "yes").length;
  return (
    <p className="stack-count">
      <strong>{verified}</strong> of {compatibility.rows.length} workflows verified on {engineName}
    </p>
  );
}

const routeFor = (door: Door, tool: Tool | null, target: TargetId, engine: EngineKind) => {
  const key = target === "engine" ? engine : target;
  return tool?.route?.[key] ?? door.route[key] ?? "";
};

function EngineReadout({ engine, name }: { engine: EngineKind; name: string }) {
  return (
    <>
      <Head kind="Engine" title={name} />
      <p>{where[engine]}. Quayside uses the engine you pick and doesn't switch to another on its own.</p>
      <Facts items={[["Quayside's screens", doors[0].route[engine]], ["Docker clients", doors[1].route[engine]], ...engineFacts[engine]]} />
      <Count engine={engine} engineName={name} />
      <TextLink to="/docs/compatibility">Engine compatibility</TextLink>
    </>
  );
}

function OtherReadout({ target }: { target: Target }) {
  return (
    <>
      <Head kind="Also reached" title={target.name} />
      <p>{target.text}</p>
      <Facts items={target.facts} />
      <p className="stack-note">Only Quayside's window, its assistant and agents reach it. Docker clients reach the engine alone.</p>
      <TextLink to={target.doc.to}>{target.doc.label}</TextLink>
    </>
  );
}

function CoreReadout({ targetName, doors: pathDoors }: { targetName: string; doors: Door[] }) {
  const from = pathDoors.length ? pathDoors.map((d) => `the ${d.name}`).join(" and ") : "the window, the Docker API and the MCP server";
  return (
    <>
      <Head kind="Quayside" title="Core" />
      <p>
        Calls from {from} to {targetName} land in one call log: every engine command, registry request, Docker client request and agent call, with how long it took and its secrets masked. Diagnostics shows it, and a support bundle zips it.
      </p>
      <p className="stack-note">
        <Radar size={14} aria-hidden="true" />
        Quayside can send it as OpenTelemetry to the Aspire dashboard, which it runs as a container on your engine, or to your own collector.
      </p>
      <TextLink to="/docs/diagnostics">Diagnostics</TextLink>
    </>
  );
}

function DoorReadout({ door, target, engine, targetName }: { door: Door; target: TargetId; engine: EngineKind; targetName: string }) {
  const users = tools.filter((t) => t.doors.includes(door.id)).map((t) => t.name);
  return (
    <>
      <Head kind="Way in" title={door.name} />
      <p>{door.text}</p>
      {door.reaches.includes(target) ? (
        <Route label={`To ${targetName}`} text={routeFor(door, null, target, engine)} />
      ) : (
        <p className="stack-note">It reaches the engine only, not {targetName}.</p>
      )}
      <Facts items={[["Used by", users.join(", ")]]} />
      <TextLink to={door.doc.to}>{door.doc.label}</TextLink>
    </>
  );
}

function ToolReadout({ tool, door, target, engine, targetName, langId, onLang }: { tool: Tool; door: Door; target: TargetId; engine: EngineKind; targetName: string; langId: string; onLang: (id: string) => void }) {
  const row = target === "engine" && tool.row ? compatRow(tool.row) : undefined;
  const language = languages.find((l) => l.id === langId)!;
  return (
    <>
      <Head kind={tool.id === "you" ? "Person" : "Calls in"} title={tool.name} />
      <p>{tool.text}</p>
      <Route label={`To ${targetName}`} text={routeFor(door, tool, target, engine)} />
      {row ? <SupportLamp support={row.engines[engine]} showNote={false} /> : tool.id === "you" && target === "engine" ? <Count engine={engine} engineName={targetName} /> : null}

      {tool.id === "testcontainers" && (
        <div className="stack-tc">
          <RadioGroup className="engine-tabs stack-langs" aria-label="Testcontainers language" value={langId} onChange={onLang} orientation="horizontal">
            {languages.map((l) => (
              <Radio key={l.id} value={l.id} className="engine-tab">
                {l.name}
              </Radio>
            ))}
          </RadioGroup>
          {language.host ? (
            <div className="stack-host">
              <span className="stack-host-label">DOCKER_HOST for Quayside's own pipe</span>
              <code>{language.host}</code>
              <CopyButton text={language.host} label={`Copy the DOCKER_HOST value for ${language.name}`} />
            </div>
          ) : (
            <p>Node.js can't read a pipe from DOCKER_HOST, so on Windows it needs Quayside serving the default Docker pipe, which it does when nothing else holds it and Docker Desktop isn't installed.</p>
          )}
          <p className="stack-tc-label">Each sample runs</p>
          <ul className="stack-scenarios">
            {scenarios.map((s) => (
              <li key={s}>
                <Check size={14} aria-hidden="true" />
                {s}
              </li>
            ))}
          </ul>
        </div>
      )}
      <TextLink to={tool.doc.to}>{tool.doc.label}</TextLink>
    </>
  );
}
