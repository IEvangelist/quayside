import { AppWindow, ArrowRight, Blocks, Bot, Check, Code, Cpu, FlaskConical, Plug, Puzzle, Radar, Terminal, User, X, type LucideIcon } from "lucide-react";
import { useEffect, useRef, useState, type RefObject } from "react";
import { Radio, RadioGroup } from "react-aria-components";
import { compatibility, compatRow, type EngineKind } from "../data";
import { engines } from "../lamps.mjs";
import { CopyButton } from "./CompatMatrix";
import { EngineLogo, SupportLamp, TextLink } from "./ui";

/** Where each engine runs, in a phrase. */
export const where: Record<EngineKind, string> = {
  wslc: "Built into WSL, on Windows",
  docker: "The docker CLI and its context, or docker in a WSL distro",
  podman: "A Podman machine, or Podman itself on Linux",
  apple: "Apple's container, on a Mac with Apple silicon",
};

type DoorId = "window" | "api" | "mcp";

interface Door {
  id: DoorId;
  name: string;
  sub: string;
  icon: LucideIcon;
  text: string;
  /** What happens to a call through this door, on each engine. */
  route: Record<EngineKind, string>;
  doc: { to: string; label: string };
}

const doors: Door[] = [
  {
    id: "window",
    name: "Window",
    sub: "React in Tauri",
    icon: AppWindow,
    text: "The app's own screens. Every list, button and dialog asks the core, like any other caller.",
    route: {
      wslc: "Quayside runs wslc for each change.",
      docker: "Quayside runs the docker CLI for each change.",
      podman: "Quayside runs podman for each change.",
      apple: "Quayside's screens use its own Docker API, which turns each request into container commands.",
    },
    doc: { to: "/docs/introduction", label: "Introduction" },
  },
  {
    id: "api",
    name: "Docker API",
    sub: "named pipe or Unix socket",
    icon: Plug,
    text: "Docker's Engine API on Quayside's own pipe, and on Windows' default Docker pipe when nothing else holds it. On macOS and Linux it's a socket in a folder only you can open.",
    route: {
      wslc: "Requests go to dockerd in the WSL Containers session. Creates and removes go through wslc, so ports reach Windows.",
      docker: "Requests go to Docker Engine through docker system dial-stdio.",
      podman: "Requests go to the Podman machine's own pipe.",
      apple: "Apple's container has no Docker API, so Quayside answers it and turns each request into container commands.",
    },
    doc: { to: "/docs/docker-api", label: "Docker API and CLI" },
  },
  {
    id: "mcp",
    name: "MCP server",
    sub: "quayside mcp, private pipe",
    icon: Bot,
    text: "quayside mcp connects an agent to Quayside over a pipe only your account can open.",
    route: {
      wslc: "Reads answer at once. A change waits for you to approve it in Quayside, then runs on WSL Containers.",
      docker: "Reads answer at once. A change waits for you to approve it in Quayside, then runs on Docker Engine.",
      podman: "Reads answer at once. A change waits for you to approve it in Quayside, then runs on Podman.",
      apple: "Reads answer at once. A change waits for you to approve it in Quayside, then runs on Apple containers.",
    },
    doc: { to: "/docs/mcp-server", label: "MCP server" },
  },
];

interface Tool {
  id: string;
  name: string;
  icon: LucideIcon;
  door: DoorId;
  text: string;
  /** A row of docs/compatibility.md whose lamp answers "does this work on that engine?". */
  row?: string;
  /** Overrides the door's route on an engine where this tool behaves differently. */
  route?: Partial<Record<EngineKind, string>>;
  doc: { to: string; label: string };
}

const tools: Tool[] = [
  {
    id: "you",
    name: "You",
    icon: User,
    door: "window",
    text: "With a keyboard, mouse or screen reader, you run containers, apps, images, builds, volumes and networks in Quayside's window, on whichever engine you pick.",
    doc: { to: "/docs/accessibility", label: "Accessibility" },
  },
  {
    id: "cli",
    name: "docker CLI",
    icon: Terminal,
    door: "api",
    text: "Set DOCKER_HOST to Quayside's pipe, or use the quayside context, and docker and Buildx work on every engine.",
    row: "Docker-compatible API",
    doc: { to: "/docs/docker-api", label: "Docker API and CLI" },
  },
  {
    id: "compose",
    name: "Compose",
    icon: Blocks,
    door: "api",
    text: "An app started with docker compose shows up in Quayside with its compose file, and an app started in Quayside shows up in Compose.",
    row: "Apps started with the Compose CLI",
    doc: { to: "/docs/apps", label: "Apps" },
  },
  {
    id: "testcontainers",
    name: "Testcontainers",
    icon: FlaskConical,
    door: "api",
    text: "Ryuk, Testcontainers' clean-up container, asks to run privileged. It only needs the Docker socket, so Quayside starts it without privileges and your tests run.",
    route: {
      wslc: "Requests go to dockerd in the WSL Containers session. The .NET, Java, Go and Python samples pass 7 of 7 checks there.",
      docker: "Requests go to Docker Engine through docker system dial-stdio. A Ryuk that mounts Quayside's socket gets Docker Engine's /var/run/docker.sock instead.",
      podman: "Requests go to the Podman machine's own pipe. A create that names the bridge network gets Podman's own.",
      apple: "Quayside answers Docker's API for Apple's container. Ryuk reaches it on a Docker API Quayside opens for Apple's container networks.",
    },
    doc: { to: "/docs/docker-api", label: "Testcontainers" },
  },
  {
    id: "vscode",
    name: "VS Code",
    icon: Code,
    door: "api",
    text: "VS Code's container tools talk to Docker's API, so they list and run what's on the engine Quayside has selected.",
    doc: { to: "/docs/docker-api", label: "Docker API and CLI" },
  },
  {
    id: "extensions",
    name: "Extensions",
    icon: Puzzle,
    door: "api",
    text: "Docker Desktop extensions install from any image, and their docker calls go through Quayside's Docker API.",
    row: "Extensions",
    doc: { to: "/docs/extensions", label: "Extensions" },
  },
  {
    id: "agents",
    name: "AI agents",
    icon: Bot,
    door: "mcp",
    text: "Copilot, Claude or any MCP client sees your containers, logs and health through Quayside's MCP server, and Quayside asks you before anything changes.",
    doc: { to: "/docs/mcp-server", label: "MCP server" },
  },
];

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
 * Routes each edge from the top of its source up to the bottom of its target. A target that's wider
 * than the spread of its sources takes each wire straight up; a narrow one fans them across its edge.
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
      // A wide source, like the core, rises straight from under the target's middle.
      const under = sources.length === 1 && center >= a.left + inset && center <= a.right - inset;
      const x1 = under ? center : (a.left + a.right) / 2;
      const straight = x1 >= b.left + inset && x1 <= b.right - inset;
      const x2 = straight ? x1 : sources.length === 1 ? (b.left + b.right) / 2 : b.left + inset + ((b.right - b.left - inset * 2) * (i + 0.5)) / sources.length;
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
  const key = edges.map((e) => `${e.id}${e.lit ? 1 : 0}`).join();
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
      setSize({ w: box.width, h: box.height });
      // When the tools wrap onto more than one row, their wires would run behind the row above, so
      // the lit tiles show the path on their own.
      const toolTops = new Set([...root.querySelectorAll<HTMLElement>('[data-node^="tool-"]')].map((el) => Math.round(el.getBoundingClientRect().top)));
      setWires(routeAll(toolTops.size > 1 ? edges.filter((e) => !e.from.startsWith("tool-")) : edges, at));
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

type Focus = "engine" | "core" | "door" | "tool";

export function StackMap({ engine, onEngine, order }: { engine: EngineKind; onEngine: (e: EngineKind) => void; order: EngineKind[] }) {
  // The path a call takes: one tool at most, the way in it uses, the core and the engine. What the
  // readout describes is separate, so looking at a box never undoes what's picked.
  const [toolId, setToolId] = useState<string | null>("you");
  const [doorId, setDoorId] = useState<DoorId | null>("window");
  const [focus, setFocus] = useState<Focus>("tool");
  const [langId, setLangId] = useState("dotnet");
  const ref = useRef<HTMLDivElement>(null);
  const ordered = [...engines].sort((a, b) => order.indexOf(a.kind as EngineKind) - order.indexOf(b.kind as EngineKind));
  const engineName = engines.find((e) => e.kind === engine)!.name;
  const tool = tools.find((t) => t.id === toolId) ?? null;
  const door = doors.find((d) => d.id === doorId) ?? null;
  const shown: Focus = (focus === "tool" && !tool) || (focus === "door" && !door) ? "core" : focus;

  const pickTool = (id: string) => {
    setToolId(id);
    setDoorId(tools.find((t) => t.id === id)!.door);
    setFocus("tool");
  };
  const pickDoor = (id: DoorId) => {
    setDoorId(id);
    if (tool && tool.door !== id) setToolId(null);
    setFocus("door");
  };
  const removeDoor = () => {
    setDoorId(null);
    setToolId(null);
    setFocus("core");
  };
  const removeTool = () => {
    setToolId(null);
    setFocus(door ? "door" : "core");
  };

  // Tools that could use the picked way in, while no tool is picked.
  const hinted = (t: Tool) => !tool && !!door && t.door === door.id;
  const edges: Edge[] = [
    ...tools.map((t) => ({ id: `t-${t.id}`, from: `tool-${t.id}`, to: `door-${t.door}`, lit: t.id === tool?.id, hint: hinted(t) })),
    ...doors.map((d) => ({ id: `d-${d.id}`, from: `door-${d.id}`, to: "core", lit: d.id === door?.id })),
    ...ordered.map((e) => ({ id: `e-${e.kind}`, from: "core", to: `engine-${e.kind}`, lit: e.kind === engine })),
  ];
  const { wires, size } = useWires(ref, edges);
  const pathKey = `${tool?.id}-${door?.id}-${engine}`;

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

        <div className="stack-layer" onClickCapture={() => setFocus("engine")}>
          <p className="stack-layer-label" id="stack-engines-label">
            Engines, one at a time
          </p>
          <RadioGroup
            className="stack-row stack-engines"
            aria-labelledby="stack-engines-label"
            value={engine}
            onChange={(v) => {
              onEngine(v as EngineKind);
              setFocus("engine");
            }}
            orientation="horizontal"
          >
            {ordered.map((e) => (
              <Radio key={e.kind} value={e.kind} className="stack-tile stack-engine" data-node={`engine-${e.kind}`} data-shown={(shown === "engine" && e.kind === engine) || undefined}>
                <EngineLogo kind={e.kind as EngineKind} size={20} />
                <span className="stack-tile-name">{e.name}</span>
              </Radio>
            ))}
          </RadioGroup>
        </div>

        <div className="stack-quayside">
          <p className="stack-frame-label">Quayside</p>
          <button type="button" className="stack-tile stack-core" data-node="core" data-lit="" data-shown={shown === "core" || undefined} aria-pressed={shown === "core"} onClick={() => setFocus("core")}>
            <Cpu size={18} aria-hidden="true" />
            <span className="stack-tile-text">
              <span className="stack-tile-name">Core</span>
              <span className="stack-tile-sub">Every call logged, secrets masked</span>
            </span>
          </button>
          <div onClickCapture={(e) => (e.target as HTMLElement).closest("[data-node]") && door && setFocus("door")}>
            <RadioGroup className="stack-row stack-doors" aria-label="Way in" value={door?.id ?? null} onChange={(v) => pickDoor(v as DoorId)} orientation="horizontal">
              {doors.map((d) => (
                <Radio key={d.id} value={d.id} className="stack-tile stack-door" data-node={`door-${d.id}`} data-shown={(shown === "door" && d.id === door?.id) || undefined}>
                  <d.icon size={18} aria-hidden="true" />
                  <span className="stack-tile-text">
                    <span className="stack-tile-name">{d.name}</span>
                    <span className="stack-tile-sub">{d.sub}</span>
                  </span>
                </Radio>
              ))}
            </RadioGroup>
          </div>
        </div>

        <div className="stack-layer" onClickCapture={(e) => (e.target as HTMLElement).closest("[data-node]") && tool && setFocus("tool")}>
          <RadioGroup className="stack-row stack-tools" aria-labelledby="stack-tools-label" value={tool?.id ?? null} onChange={pickTool} orientation="horizontal">
            {tools.map((t) => (
              <Radio key={t.id} value={t.id} className="stack-tile stack-tool" data-node={`tool-${t.id}`} data-hint={hinted(t) || undefined} data-shown={(shown === "tool" && t.id === tool?.id) || undefined}>
                <t.icon size={18} aria-hidden="true" />
                <span className="stack-tile-name">{t.name}</span>
              </Radio>
            ))}
          </RadioGroup>
          <p className="stack-layer-label" id="stack-tools-label">
            You and your tools
          </p>
        </div>
      </div>

      <div className="stack-readout">
        <PathBar tool={tool} door={door} engineName={engineName} shown={shown} onShow={setFocus} onRemoveTool={removeTool} onRemoveDoor={removeDoor} />
        <div className="stack-detail" aria-live="polite">
          {shown === "engine" ? (
            <EngineReadout engine={engine} name={engineName} door={door} tool={tool} />
          ) : shown === "core" ? (
            <CoreReadout engineName={engineName} door={door} engine={engine} />
          ) : shown === "door" ? (
            <DoorReadout door={door!} engine={engine} engineName={engineName} />
          ) : (
            <ToolReadout tool={tool!} door={door!} engine={engine} engineName={engineName} langId={langId} onLang={setLangId} />
          )}
        </div>
      </div>
    </div>
  );
}

/** The picked path, from the tool to the engine. Each step opens its details; optional steps can go. */
function PathBar({
  tool,
  door,
  engineName,
  shown,
  onShow,
  onRemoveTool,
  onRemoveDoor,
}: {
  tool: Tool | null;
  door: Door | null;
  engineName: string;
  shown: Focus;
  onShow: (f: Focus) => void;
  onRemoveTool: () => void;
  onRemoveDoor: () => void;
}) {
  const steps: { focus: Focus; name: string; remove?: () => void }[] = [
    ...(tool ? [{ focus: "tool" as const, name: tool.name, remove: onRemoveTool }] : []),
    ...(door ? [{ focus: "door" as const, name: door.name, remove: onRemoveDoor }] : []),
    { focus: "core", name: "Core" },
    { focus: "engine", name: engineName },
  ];
  return (
    <nav className="stack-pathbar" aria-label="Path of a call">
      <ol>
        {steps.map((s, i) => (
          <li key={s.focus}>
            {i > 0 && <ArrowRight className="stack-pathbar-arrow" size={14} aria-hidden="true" />}
            <span className="stack-step" data-current={shown === s.focus || undefined}>
              <button type="button" className="stack-step-name" aria-current={shown === s.focus ? "true" : undefined} onClick={() => onShow(s.focus)}>
                {s.name}
              </button>
              {s.remove && (
                <button type="button" className="stack-step-remove" aria-label={`Remove ${s.name} from the path`} title="Remove" onClick={s.remove}>
                  <X size={12} aria-hidden="true" />
                </button>
              )}
            </span>
          </li>
        ))}
      </ol>
      {!tool && <p className="stack-pathbar-hint">{door ? `Pick a tool that uses the ${door.name}.` : "Pick a way in or a tool to finish the path."}</p>}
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

function Count({ engine, engineName }: { engine: EngineKind; engineName: string }) {
  const verified = compatibility.rows.filter((r) => r.engines[engine].status === "yes").length;
  return (
    <p className="stack-count">
      <strong>{verified}</strong> of {compatibility.rows.length} workflows verified on {engineName}
    </p>
  );
}

const routeOf = (door: Door, tool: Tool | null, engine: EngineKind) => tool?.route?.[engine] ?? door.route[engine];

function EngineReadout({ engine, name, door, tool }: { engine: EngineKind; name: string; door: Door | null; tool: Tool | null }) {
  const row = tool?.row ? compatRow(tool.row) : undefined;
  return (
    <>
      <Head kind="Engine" title={name} />
      <p>{where[engine]}. Quayside uses the engine you pick and never switches on its own.</p>
      {door ? (
        <dl className="stack-facts">
          <div>
            <dt>{tool ? `${tool.name} on ${name}` : `Through the ${door.name}`}</dt>
            <dd className="stack-route">{routeOf(door, tool, engine)}</dd>
          </div>
        </dl>
      ) : (
        <dl className="stack-facts">
          <div>
            <dt>Docker clients</dt>
            <dd>{doors[1].route[engine]}</dd>
          </div>
          <div>
            <dt>Quayside's screens</dt>
            <dd>{doors[0].route[engine]}</dd>
          </div>
        </dl>
      )}
      {row && <SupportLamp support={row.engines[engine]} showNote={false} />}
      <Count engine={engine} engineName={name} />
      <TextLink to="/docs/compatibility">Engine compatibility</TextLink>
    </>
  );
}

function CoreReadout({ engineName, door, engine }: { engineName: string; door: Door | null; engine: EngineKind }) {
  return (
    <>
      <Head kind="Quayside" title="Core" />
      <p>
        Every call from {door ? `the ${door.name}` : "the window, the Docker API and the MCP server"} goes through the core. It runs the call on {engineName}, lists it in Diagnostics with how long it took, and masks secrets in what it records.
      </p>
      <p className="stack-note">
        <Radar size={14} aria-hidden="true" />
        It can send traces, logs and metrics over OpenTelemetry to an Aspire dashboard or your own collector.
      </p>
      <Count engine={engine} engineName={engineName} />
      <TextLink to="/docs/opentelemetry">OpenTelemetry and Aspire</TextLink>
    </>
  );
}

function DoorReadout({ door, engine, engineName }: { door: Door; engine: EngineKind; engineName: string }) {
  const users = tools.filter((t) => t.door === door.id).map((t) => t.name);
  return (
    <>
      <Head kind="Way in" title={door.name} />
      <p>{door.text}</p>
      <dl className="stack-facts">
        <div>
          <dt>On {engineName}</dt>
          <dd className="stack-route">{door.route[engine]}</dd>
        </div>
        <div>
          <dt>Used by</dt>
          <dd>{users.join(", ")}</dd>
        </div>
      </dl>
      <TextLink to={door.doc.to}>{door.doc.label}</TextLink>
    </>
  );
}

function ToolReadout({ tool, door, engine, engineName, langId, onLang }: { tool: Tool; door: Door; engine: EngineKind; engineName: string; langId: string; onLang: (id: string) => void }) {
  const row = tool.row ? compatRow(tool.row) : undefined;
  const language = languages.find((l) => l.id === langId)!;
  return (
    <>
      <Head kind={tool.id === "you" ? "Person" : "Your tool"} title={tool.name} />
      <p>{tool.text}</p>
      <dl className="stack-facts">
        <div>
          <dt>On {engineName}</dt>
          <dd className="stack-route">{routeOf(door, tool, engine)}</dd>
        </div>
      </dl>
      {row ? <SupportLamp support={row.engines[engine]} showNote={false} /> : tool.id === "you" ? <Count engine={engine} engineName={engineName} /> : null}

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
              <span className="stack-host-label">DOCKER_HOST on Windows</span>
              <code>{language.host}</code>
              <CopyButton text={language.host} label={`Copy the DOCKER_HOST value for ${language.name}`} />
            </div>
          ) : (
            <p>Node.js can't read a pipe from DOCKER_HOST, so on Windows it uses the default Docker pipe, which Quayside serves when nothing else does.</p>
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
