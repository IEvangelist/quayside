import { AppWindow, ArrowRight, Blocks, Bot, Check, Code, Cpu, FlaskConical, Layers, Plug, Puzzle, Radar, Terminal, type LucideIcon } from "lucide-react";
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
    id: "window",
    name: "Quayside",
    icon: Layers,
    door: "window",
    text: "Containers, apps, images, builds, volumes and networks, on whichever engine you pick.",
    doc: { to: "/docs/engines", label: "Choose an engine" },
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

type Focus = { kind: "tool" | "door"; id: string } | { kind: "core" | "engine" };

interface Edge {
  id: string;
  from: string;
  to: string;
  lit: boolean;
}

interface Wire {
  id: string;
  d: string;
  lit: boolean;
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
      wires.push({ id: e.id, lit: e.lit, d: rounded(points), end: [x2, y2] });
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

export function StackMap({ engine, onEngine, order }: { engine: EngineKind; onEngine: (e: EngineKind) => void; order: EngineKind[] }) {
  const [focus, setFocus] = useState<Focus>({ kind: "tool", id: "testcontainers" });
  const [langId, setLangId] = useState("dotnet");
  const ref = useRef<HTMLDivElement>(null);
  const ordered = [...engines].sort((a, b) => order.indexOf(a.kind as EngineKind) - order.indexOf(b.kind as EngineKind));
  const engineName = engines.find((e) => e.kind === engine)!.name;
  const verified = compatibility.rows.filter((r) => r.engines[engine].status === "yes").length;

  const tool = focus.kind === "tool" ? tools.find((t) => t.id === focus.id)! : null;
  const door = focus.kind === "door" ? doors.find((d) => d.id === focus.id)! : tool ? doors.find((d) => d.id === tool.door)! : null;
  const toolLit = (t: Tool) => (tool ? t.id === tool.id : focus.kind === "door" && t.door === door!.id);
  const doorLit = (d: Door) => focus.kind === "core" || d.id === door?.id;

  const edges: Edge[] = [
    ...tools.map((t) => ({ id: `t-${t.id}`, from: `tool-${t.id}`, to: `door-${t.door}`, lit: toolLit(t) })),
    ...doors.map((d) => ({ id: `d-${d.id}`, from: `door-${d.id}`, to: "core", lit: doorLit(d) })),
    ...ordered.map((e) => ({ id: `e-${e.kind}`, from: "core", to: `engine-${e.kind}`, lit: e.kind === engine })),
  ];
  const { wires, size } = useWires(ref, edges);
  const pick = focus.kind === "tool" || focus.kind === "door" ? `${focus.kind}:${focus.id}` : focus.kind;
  const choose = (value: string) => {
    const [kind, id] = value.split(":");
    setFocus(kind === "core" ? { kind: "core" } : { kind: kind as "tool" | "door", id });
  };

  return (
    <div className="stack" data-focus={focus.kind}>
      <div className="stack-map" ref={ref}>
        <svg className="stack-wires" width={size.w} height={size.h} viewBox={`0 0 ${size.w || 1} ${size.h || 1}`} aria-hidden="true">
          {wires
            .filter((w) => !w.lit)
            .map((w) => (
              <path key={w.id} d={w.d} className="stack-wire" />
            ))}
          {wires
            .filter((w) => w.lit)
            .map((w) => (
              <g key={`${w.id}-${pick}-${engine}`} className="stack-wire-lit">
                <path d={w.d} className="stack-wire" data-lit="" />
                <circle cx={w.end[0]} cy={w.end[1]} r={3} className="stack-wire-end" />
              </g>
            ))}
        </svg>

        <div className="stack-layer stack-engines-layer" onClickCapture={() => setFocus({ kind: "engine" })}>
          <p className="stack-layer-label" id="stack-engines-label">
            Engines, one at a time
          </p>
          <RadioGroup
            className="stack-row stack-engines"
            aria-labelledby="stack-engines-label"
            value={engine}
            onChange={(v) => {
              onEngine(v as EngineKind);
              setFocus({ kind: "engine" });
            }}
            orientation="horizontal"
          >
            {ordered.map((e) => (
              <Radio key={e.kind} value={e.kind} className="stack-tile stack-engine" data-node={`engine-${e.kind}`} data-focused={(focus.kind === "engine" && e.kind === engine) || undefined}>
                <EngineLogo kind={e.kind as EngineKind} size={20} />
                <span className="stack-tile-name">{e.name}</span>
              </Radio>
            ))}
          </RadioGroup>
        </div>

        <RadioGroup className="stack-pick" aria-label="Show details for" value={focus.kind === "engine" ? null : pick} onChange={choose}>
          <div className="stack-quayside">
            <p className="stack-frame-label">Quayside</p>
            <Radio value="core" className="stack-tile stack-core" data-node="core" data-lit="">
              <Cpu size={18} aria-hidden="true" />
              <span className="stack-tile-text">
                <span className="stack-tile-name">Core</span>
                <span className="stack-tile-sub">Every call logged, secrets masked</span>
              </span>
            </Radio>
            <div className="stack-row stack-doors">
              {doors.map((d) => (
                <Radio key={d.id} value={`door:${d.id}`} className="stack-tile stack-door" data-node={`door-${d.id}`} data-lit={doorLit(d) || undefined}>
                  <d.icon size={18} aria-hidden="true" />
                  <span className="stack-tile-text">
                    <span className="stack-tile-name">{d.name}</span>
                    <span className="stack-tile-sub">{d.sub}</span>
                  </span>
                </Radio>
              ))}
            </div>
          </div>

          <div className="stack-layer">
            <div className="stack-row stack-tools">
              {tools.map((t) => (
                <Radio key={t.id} value={`tool:${t.id}`} className="stack-tile stack-tool" data-node={`tool-${t.id}`} data-lit={toolLit(t) || undefined}>
                  <t.icon size={18} aria-hidden="true" />
                  <span className="stack-tile-name">{t.name}</span>
                </Radio>
              ))}
            </div>
            <p className="stack-layer-label">Your tools</p>
          </div>
        </RadioGroup>
      </div>

      <div className="stack-readout" aria-live="polite">
        {focus.kind === "engine" ? (
          <EngineReadout engine={engine} name={engineName} verified={verified} />
        ) : focus.kind === "core" ? (
          <CoreReadout engineName={engineName} verified={verified} />
        ) : focus.kind === "door" ? (
          <DoorReadout door={door!} engine={engine} engineName={engineName} />
        ) : (
          <ToolReadout tool={tool!} door={door!} engine={engine} engineName={engineName} verified={verified} langId={langId} onLang={setLangId} />
        )}
      </div>
    </div>
  );
}

function Path({ steps }: { steps: string[] }) {
  return (
    <p className="stack-path">
      {steps.map((s, i) => (
        <span key={s} className="stack-path-step">
          {i > 0 && <ArrowRight size={14} aria-label="then" />}
          {s}
        </span>
      ))}
    </p>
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

function Count({ verified, engineName }: { verified: number; engineName: string }) {
  return (
    <p className="stack-count">
      <strong>{verified}</strong> of {compatibility.rows.length} workflows verified on {engineName}
    </p>
  );
}

function EngineReadout({ engine, name, verified }: { engine: EngineKind; name: string; verified: number }) {
  return (
    <>
      <Head kind="Engine" title={name} />
      <p>{where[engine]}. Quayside uses the engine you pick and never switches on its own.</p>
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
      <Count verified={verified} engineName={name} />
      <TextLink to="/docs/compatibility">Engine compatibility</TextLink>
    </>
  );
}

function CoreReadout({ engineName, verified }: { engineName: string; verified: number }) {
  return (
    <>
      <Head kind="Quayside" title="Core" />
      <Path steps={["Window, Docker API, MCP server", "Core", engineName]} />
      <p>Every call from every way in goes through the core. It runs the call on {engineName}, lists it in Diagnostics with how long it took, and masks secrets in what it records.</p>
      <p className="stack-note">
        <Radar size={14} aria-hidden="true" />
        It can send traces, logs and metrics over OpenTelemetry to an Aspire dashboard or your own collector.
      </p>
      <Count verified={verified} engineName={engineName} />
      <TextLink to="/docs/opentelemetry">OpenTelemetry and Aspire</TextLink>
    </>
  );
}

function DoorReadout({ door, engine, engineName }: { door: Door; engine: EngineKind; engineName: string }) {
  const users = tools.filter((t) => t.door === door.id).map((t) => t.name);
  return (
    <>
      <Head kind="Way in" title={door.name} />
      <Path steps={[door.name, "Core", engineName]} />
      <p>{door.text}</p>
      <p className="stack-route">{door.route[engine]}</p>
      <dl className="stack-facts">
        <div>
          <dt>Used by</dt>
          <dd>{users.join(", ")}</dd>
        </div>
      </dl>
      <TextLink to={door.doc.to}>{door.doc.label}</TextLink>
    </>
  );
}

function ToolReadout({ tool, door, engine, engineName, verified, langId, onLang }: { tool: Tool; door: Door; engine: EngineKind; engineName: string; verified: number; langId: string; onLang: (id: string) => void }) {
  const row = tool.row ? compatRow(tool.row) : undefined;
  const language = languages.find((l) => l.id === langId)!;
  return (
    <>
      <Head kind="Your tool" title={tool.name} />
      <Path steps={[tool.name, door.name, "Core", engineName]} />
      <p>{tool.text}</p>
      <p className="stack-route">{tool.route?.[engine] ?? door.route[engine]}</p>
      {row ? <SupportLamp support={row.engines[engine]} showNote={false} /> : tool.id === "window" ? <Count verified={verified} engineName={engineName} /> : null}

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
