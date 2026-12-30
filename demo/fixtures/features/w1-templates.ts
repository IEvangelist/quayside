/**
 * Templates (docs/specs/w1-templates.md): the real catalog from templates/catalog.json, served the way
 * the backend shapes it; plans with free names and ports; launches that step through downloading,
 * volumes, starting and readiness over their Channel; and passwords the connection panel reveals on
 * request. A launch joins the world as a running container, or an app's containers, so its lamp, the
 * Containers list and the sidebar count follow it.
 */
import { engineNames, type EngineErrorPayload, type EngineKind, type Health, type PullProgress } from "../../../src/lib/api";
import type { Catalog, Launch, LaunchEvent, LaunchPlan, LaunchRequest, NewerTag, NewerTags, Revealed, Template, TemplateIcon, TemplateValue } from "../../../src/lib/templates";
import catalogJson from "../../../templates/catalog.json";
import { findImage } from "../images";
import { job, sender, type Handler } from "../plumbing";
import { HOUR, MIN, hex, msAgo, rng } from "../util";
import { allDefs, containerId, containerList, onMac, scenario, setState, volumes } from "../world";

export const scenarios = {
  "w1-templates-launched": "PostgreSQL, the Aspire dashboard and Kafka with a UI already launched on WSL Containers.",
  "w1-templates-arm": "A Windows PC with an Arm processor, where SQL Server and the Service Bus emulator can't run.",
  "w1-templates-fail": "Every launch fails while waiting for it to be ready: the container stops with exit code 1.",
  "w1-templates-slow": "Downloads stop part of the way, so a launch stays in progress until it's cancelled.",
  "w1-templates-offline": "No registry can be reached, so a check for newer versions finds nothing.",
};

// ───────────── The catalog, as the backend shapes it ─────────────

interface RawValue {
  id: string;
  label: string;
  value?: string;
  generate?: "password" | "secret" | "access-key" | "cluster-id";
  secret?: boolean;
  input?: TemplateValue["input"];
}

interface RawTemplate {
  id: string;
  name: string;
  category: string;
  icon: TemplateIcon;
  summary: string;
  description: string;
  image?: string;
  stack?: string;
  platforms: string[];
  size: { amd64?: number; arm64?: number };
  memory?: string;
  auth?: boolean;
  values?: RawValue[];
  ports: { id: string; label: string; container: number | "host"; preferred: number; protocol?: string }[];
  volumes?: { id: string; target: string }[];
  health?: unknown;
  open?: { port: string; path: string };
  accept?: { env: string; value: string };
  connections?: { label: string; value: string }[];
  licenses: { name: string; url: string }[];
  docs: string;
}

const RAW = catalogJson as unknown as { categories: Catalog["categories"]; templates: RawTemplate[] };
const STACKS = import.meta.glob<string>("../../../templates/stacks/*.yaml", { query: "?raw", import: "default", eager: true });
const stackText = (file: string) => Object.entries(STACKS).find(([path]) => path.endsWith(`/${file}`))?.[1] ?? "";

const is = (name: string) => scenario === `w1-templates-${name}`;
/** Apple silicon, or a Windows PC with an Arm processor. */
const arch = onMac || is("arm") ? "arm64" : "amd64";
const ARCH_NAME: Record<string, string> = { amd64: "x64", arm64: "Arm" };
const MASK = "••••••••";
const DATA = "C:\\Users\\dev\\.quayside";

function platformsText(platforms: string[]) {
  const names = ["amd64", "arm64"].filter((a) => platforms.includes(`linux/${a}`)).map((a) => ARCH_NAME[a]);
  return names.length === 0 ? "no PC Quayside runs on" : names.join(" and ");
}

const displayImage = (reference: string) =>
  reference
    .split("@")[0]
    .replace(/^docker\.io\/library\//, "")
    .replace(/^docker\.io\//, "");

/** The keys under a top-level section of a Compose file, such as its services or volumes. */
function sectionKeys(text: string, section: string): string[] {
  const keys: string[] = [];
  let inside = false;
  for (const line of text.split(/\r?\n/)) {
    if (!line.startsWith(" ") && line.trim()) {
      inside = line.trimEnd() === `${section}:`;
      continue;
    }
    const key = inside ? /^ {2}([^\s:#][^:]*):\s*$/.exec(line)?.[1] : undefined;
    if (key) keys.push(key);
  }
  return keys;
}

function imagesOf(t: RawTemplate): string[] {
  if (t.image) return [t.image];
  return stackText(t.stack!)
    .split(/\r?\n/)
    .map((l) => l.trimStart())
    .filter((l) => l.startsWith("image:"))
    .map((l) => l.slice(6).trim().replace(/^["']|["']$/g, ""));
}

function support(t: RawTemplate, engine: EngineKind): { support: "available" } | { support: "unsupported"; reason: string } {
  if (!t.platforms.includes(`linux/${arch}`)) return { support: "unsupported", reason: `${t.name} runs on ${platformsText(t.platforms)} only, and this computer is ${ARCH_NAME[arch]}.` };
  if (engine === "apple" && t.stack && stackText(t.stack).includes("service_healthy")) return { support: "unsupported", reason: `${t.name} waits for a health check, and Apple's containers don't run health checks.` };
  return { support: "available" };
}

function view(t: RawTemplate, engine: EngineKind): Template {
  return {
    id: t.id,
    name: t.name,
    category: t.category,
    icon: t.icon,
    summary: t.summary,
    description: t.description,
    kind: t.stack ? "stack" : "container",
    images: imagesOf(t).map(displayImage),
    platforms: t.platforms,
    platformsText: platformsText(t.platforms),
    size: t.size[arch] ?? null,
    memory: t.memory ?? null,
    auth: t.auth !== false,
    values: (t.values ?? []).map((v) => ({
      id: v.id,
      label: v.label,
      secret: !!v.secret,
      kind: v.input ? "input" : v.generate ? "generated" : "fixed",
      ...(v.value != null && !v.secret ? { value: v.value } : {}),
      ...(v.input ? { input: v.input } : {}),
    })),
    ports: t.ports.map((p) => ({ id: p.id, label: p.label, container: p.container === "host" ? null : p.container, preferred: p.preferred, protocol: p.protocol ?? "tcp" })),
    volumes: t.stack ? sectionKeys(stackText(t.stack), "volumes") : (t.volumes ?? []).map((v) => v.id),
    web: !!t.open,
    accept: !!t.accept,
    licenses: t.licenses,
    docs: t.docs,
    ...support(t, engine),
  };
}

const find = (id: string) => RAW.templates.find((t) => t.id === id);

// ───────────── Launches ─────────────

interface Stored {
  view: Launch;
  values: Record<string, string>;
  secrets: Record<string, string>;
  ports: Record<string, number>;
}

const stored: Stored[] = [];
const accepted: Record<string, number> = {};
/** Images a launch downloaded in this session. */
const pulled = new Set<string>();

const ALNUM = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";

/** Made-up passwords and keys, the same on every load so screenshots match. */
function generate(kind: NonNullable<RawValue["generate"]>, seed: string): string {
  const next = rng(seed);
  const from = (chars: string, n: number) => Array.from({ length: n }, () => chars[Math.floor(next() * chars.length)]).join("");
  switch (kind) {
    case "password":
      return `${from("ABCDEFGHJKLMNPQRSTUVWXYZ", 1)}${from("abcdefghijkmnopqrstuvwxyz", 1)}${from("23456789", 1)}${from(ALNUM, 21)}`;
    case "secret":
      return from(ALNUM, 40);
    case "access-key":
      return from("ABCDEFGHJKLMNPQRSTUVWXYZ23456789", 20);
    case "cluster-id":
      return from(`${ALNUM}-_`, 22);
  }
}

function render(text: string, look: (key: string) => string | undefined) {
  return text.replace(/\{\{|\}\}|\{([^{}]+)\}/g, (whole, key: string | undefined) => (whole === "{{" ? "{" : whole === "}}" ? "}" : (look(key!) ?? whole)));
}

const namesSecret = (text: string, secrets: Record<string, string>) => [...text.matchAll(/\{([^{}]+)\}/g)].some(([, key]) => key in secrets);

function volumeNames(t: RawTemplate, name: string, keepData: boolean): string[] {
  if (t.stack) return sectionKeys(stackText(t.stack), "volumes").map((v) => `${name}_${v}`);
  return keepData ? (t.volumes ?? []).map((v) => `${name}-${v.id}`) : [];
}

function lookup(s: Pick<Stored, "values" | "secrets" | "ports">, name: string, secret: (key: string) => string) {
  return (key: string) => (key === "name" ? name : key.startsWith("port.") ? String(s.ports[key.slice(5)] ?? "") : key in s.secrets ? secret(key) : s.values[key]);
}

function build(t: RawTemplate, engine: EngineKind, name: string, ports: Record<string, number>, options: { bind: string; keepData: boolean; inputs: Record<string, string>; createdMs: number }): Stored {
  const values: Record<string, string> = {};
  const secrets: Record<string, string> = {};
  for (const v of t.values ?? []) {
    const value = v.value ?? (v.generate ? generate(v.generate, `${engine}:${name}:${v.id}`) : (options.inputs[v.id] ?? ""));
    if (v.secret) secrets[v.id] = value;
    else values[v.id] = value;
  }
  const masked = lookup({ values, secrets, ports }, name, () => MASK);
  const kind = t.stack ? "app" : "container";
  const view: Launch = {
    id: hex(`launch:${engine}:${name}:${options.createdMs}`, 16),
    template: t.id,
    templateName: t.name,
    icon: t.icon,
    name,
    engine,
    kind,
    containerId: kind === "container" ? containerId(name) : null,
    bind: options.bind,
    ports: t.ports.map((p) => ({ id: p.id, label: p.label, host: ports[p.id], container: p.container === "host" ? ports[p.id] : p.container, protocol: p.protocol ?? "tcp" })),
    volumes: volumeNames(t, name, options.keepData),
    values: (t.values ?? []).map((v) => ({ id: v.id, label: v.label, value: v.secret ? null : values[v.id], secret: !!v.secret })),
    connections: (t.connections ?? []).map((c) => ({ label: c.label, value: render(c.value, masked), secret: namesSecret(c.value, secrets) })),
    open: t.open ? { url: `http://localhost:${ports[t.open.port]}${render(t.open.path, masked)}`, secret: namesSecret(t.open.path, secrets) } : null,
    auth: t.auth !== false,
    createdMs: options.createdMs,
  };
  return { view, values, secrets, ports };
}

type Def = ReturnType<typeof allDefs>[number];

/** Puts a launch's containers in the world, running, and its volumes in the volume list. */
function join(s: Stored, t: RawTemplate, health: Health | null) {
  const defs = allDefs();
  const services = t.stack ? sectionKeys(stackText(t.stack), "services") : [null];
  const images = imagesOf(t).map(displayImage);
  services.forEach((service, i) => {
    const name = service ? `${s.view.name}-${service}-1` : s.view.name;
    if (defs.some((d) => d.name === name)) return;
    const def: Def = {
      name,
      image: images[i] ?? images[0],
      command: "",
      state: "running",
      health: t.health || t.stack ? health : null,
      upFor: (Date.now() - s.view.createdMs) / 1000,
      createdAgo: (Date.now() - s.view.createdMs) / 1000,
      ports: i === 0 ? s.view.ports.map((p) => ({ hostIp: s.view.bind, hostPort: p.host, containerPort: p.container, protocol: p.protocol })) : [],
      project: service ? s.view.name : null,
      service,
      networks: [service ? `${s.view.name}_default` : "bridge"],
      ips: {},
      env: [],
      mounts: [],
      restart: "unless-stopped",
      cpu: 0.8,
      mem: 96_000_000,
      limit: 8_250_000_000,
      pids: 14,
    };
    defs.push(def);
    setState(name, "running");
  });
  for (const v of s.view.volumes) {
    if (!volumes.some((x) => x.name === v)) volumes.push({ name: v, driver: "local", mountpoint: `/var/lib/docker/volumes/${v}/_data`, createdAt: Math.floor(s.view.createdMs / 1000) });
  }
}

function setHealth(s: Stored, health: Health) {
  for (const d of allDefs()) if (d.name === s.view.name || d.project === s.view.name) d.health = d.health ? health : null;
  for (const d of allDefs()) if (d.name === s.view.name || d.project === s.view.name) setState(d.name, "running");
}

/** Takes a launch's containers out of the world, and its volumes too when asked. */
function leave(s: Stored, deleteData: boolean) {
  const defs = allDefs();
  for (let i = defs.length - 1; i >= 0; i--) if (defs[i].name === s.view.name || defs[i].project === s.view.name) defs.splice(i, 1);
  if (deleteData) for (let i = volumes.length - 1; i >= 0; i--) if (s.view.volumes.includes(volumes[i].name)) volumes.splice(i, 1);
}

// ───────────── Plans ─────────────

function taken(engine: EngineKind) {
  const containers = containerList();
  const names = new Set<string>([...containers.map((c) => c.name), ...containers.flatMap((c) => (c.composeProject ? [c.composeProject] : [])), ...stored.filter((s) => s.view.engine === engine).map((s) => s.view.name)]);
  const ports = new Set<number>([...containers.flatMap((c) => c.ports.flatMap((p) => (p.hostPort ? [p.hostPort] : []))), ...stored.flatMap((s) => s.view.ports.map((p) => p.host))]);
  return { names, ports, volumes: volumes.map((v) => v.name) };
}

const USUAL = new Set(RAW.templates.flatMap((t) => t.ports.map((p) => p.preferred)));

function pickPorts(t: RawTemplate, used: Set<number>): Record<string, number> {
  const picked: Record<string, number> = {};
  const busy = new Set(used);
  for (const p of t.ports) {
    let port = p.preferred;
    while (busy.has(port) || (port !== p.preferred && USUAL.has(port))) port++;
    picked[p.id] = port;
    busy.add(port);
  }
  return picked;
}

function suggest(t: RawTemplate, names: Set<string>, vols: string[]) {
  for (let i = 1; ; i++) {
    const name = i === 1 ? t.id : `${t.id}-${i}`;
    if (!names.has(name) && !volumeNames(t, name, true).some((v) => vols.includes(v))) return name;
  }
}

const downloads = (t: RawTemplate) => imagesOf(t).filter((i) => !pulled.has(i) && !findImage(displayImage(i)));

function nameProblem(name: string) {
  return /^[a-z0-9][a-z0-9-]{0,39}$/.test(name) && !name.endsWith("-") ? null : "Use up to 40 lowercase letters, digits and hyphens, starting with a letter or digit.";
}

const invalid = (message: string): EngineErrorPayload => ({ code: "invalidInput", message, detail: null });

// ───────────── Newer tags ─────────────

/** What a check for newer versions finds: a new major version of PostgreSQL and a fix for RabbitMQ. */
const NEWER: Record<string, string> = { postgres: "19.0-alpine", rabbitmq: "4.4.10-management-alpine" };

/** `docker.io/library/postgres:18.7-alpine@sha256:…` as its repository and tag. */
function splitReference(reference: string): [string, string] {
  const unpinned = reference.split("@")[0];
  const colon = unpinned.lastIndexOf(":");
  return [unpinned.slice(0, colon), unpinned.slice(colon + 1)];
}

function newerTags(): NewerTags {
  const singles = RAW.templates.filter((t) => t.image);
  if (is("offline")) return { checkedMs: Date.now(), templates: [], failed: singles.map((t) => t.id) };
  const templates = singles.flatMap((t): NewerTag[] => {
    const newer = NEWER[t.id];
    if (!newer) return [];
    const [repository, current] = splitReference(t.image!);
    return [{ template: t.id, current, newer, image: displayImage(`${repository}:${newer}`), major: current.split(".")[0] !== newer.split(".")[0] }];
  });
  return { checkedMs: Date.now(), templates, failed: [] };
}

/** The image a launch runs: the pinned one, or the newer tag a check found. */
function launchImages(t: RawTemplate, tag: string | undefined): string[] | EngineErrorPayload {
  if (!tag) return imagesOf(t);
  if (!t.image) return invalid(`${t.name} runs as an app, so it launches with the versions Quayside tested.`);
  const [repository, current] = splitReference(t.image);
  if (NEWER[t.id] !== tag) return invalid(`${t.name} launches with ${current} or a newer tag like it, not “${tag}”.`);
  return [`${repository}:${tag}`];
}

// ───────────── Launching ─────────────

/** Layer sizes for an image of `total` bytes. */
function layersOf(image: string, total: number) {
  return [0.52, 0.24, 0.14, 0.07, 0.03].map((share, i) => ({ id: hex(`${image}:${i}`, 12), size: Math.max(512, Math.round(total * share)) }));
}

function progressAt(layers: { id: string; size: number }[], tick: number, ticks: number): PullProgress {
  return {
    layers: layers.map((l, i) => {
      const start = i * 1.5;
      const p = Math.max(0, Math.min(1, (tick - start) / (ticks - 6)));
      const phase = tick < start ? "queued" : p < 1 ? "downloading" : tick < ticks - 2 + i * 0.3 ? "extracting" : "done";
      return { id: l.id, phase, currentBytes: phase === "queued" ? null : Math.round(l.size * p), totalBytes: l.size };
    }),
    message: null,
  };
}

function launch(a: Record<string, unknown>) {
  const engine = a.engine as EngineKind;
  const request = a.request as LaunchRequest;
  const send = sender<LaunchEvent>(a.onEvent);
  const t = find(request.template);
  if (!t) return Promise.reject(invalid(`Quayside has no template called ${request.template}.`));
  const why = support(t, engine);
  if (why.support === "unsupported") return Promise.reject(invalid(why.reason));
  if (t.accept && !request.acceptLicenses) return Promise.reject(invalid(`Accept ${t.name}'s licenses to launch it.`));
  const problem = nameProblem(request.name);
  if (problem) return Promise.reject(invalid(problem));
  const now = taken(engine);
  if (now.names.has(request.name)) return Promise.reject(invalid(`${request.name} is already a container or app here. Choose another name.`));
  for (const v of t.values ?? []) if (v.input && !request.inputs?.[v.id]?.trim()) return Promise.reject(invalid(`${t.name} needs your ${v.label.toLowerCase()}.`));
  const images = launchImages(t, request.tag);
  if (!Array.isArray(images)) return Promise.reject(images);
  const ports = { ...pickPorts(t, now.ports), ...request.ports };
  const bind = request.expose ? "0.0.0.0" : "127.0.0.1";
  const s = build(t, engine, request.name, ports, { bind, keepData: request.keepData, inputs: request.inputs ?? {}, createdMs: Date.now() });
  const missing = new Set(request.tag ? images.filter((i) => !pulled.has(i)) : downloads(t));
  const on = engineNames[engine];

  const steps = t.stack
    ? [
        ...images.map((image, i) => ({ id: `pull-${i}`, title: `Download ${displayImage(image)}` })),
        { id: "files", title: `Write ${s.view.name}'s Compose file` },
        { id: "start", title: `Start the app ${s.view.name}` },
        { id: "ready", title: `Wait until ${s.view.name} is ready` },
      ]
    : [
        { id: "pull", title: `Download ${displayImage(images[0])}` },
        ...(s.view.volumes.length ? [{ id: "volumes", title: s.view.volumes.length === 1 ? `Create the volume ${s.view.volumes[0]}` : `Create the volumes ${s.view.volumes.join(", ")}` }] : []),
        { id: "start", title: `Start ${s.view.name}` },
        { id: "ready", title: `Wait until ${s.view.name} is ready` },
      ];

  return job<Launch>(a.jobId as string, (resolve, reject) => {
    const timers: number[] = [];
    let joined = false;
    let finished = false;
    const undo = () => {
      if (joined) leave(s, true);
      joined = false;
    };
    const queue: [number, () => void][] = [];
    const after = (ms: number, run: () => void) => queue.push([ms, run]);
    const running = (id: string) => after(0, () => send({ kind: "step", id, status: "running", summary: null, elapsedMs: null }));
    const end = (id: string, ms: number, elapsed: number, summary: string | null = null) => after(ms, () => send({ kind: "step", id, status: "done", summary, elapsedMs: elapsed }));

    send({ kind: "steps", steps });
    images.forEach((image, i) => {
      const id = t.stack ? `pull-${i}` : "pull";
      if (!missing.has(image)) {
        after(120, () => send({ kind: "step", id, status: "skipped", summary: `Already on ${on}`, elapsedMs: null }));
        return;
      }
      running(id);
      const layers = layersOf(image, t.size[arch] ? Math.round(t.size[arch]! / images.length) : 40_000_000);
      const ticks = 18;
      const last = is("slow") ? 9 : ticks;
      for (let tick = 1; tick <= last; tick++) after(110, () => send({ kind: "pull", step: id, progress: progressAt(layers, tick, ticks) }));
      if (is("slow")) after(10 * 60_000, () => undefined);
      after(0, () => pulled.add(image));
      end(id, 160, ticks * 110 + 160);
    });
    if (t.stack) {
      running("files");
      end("files", 220, 220, `${DATA}\\templates\\${s.view.id}\\compose.yaml`);
    } else if (s.view.volumes.length) {
      running("volumes");
      end("volumes", 260, 260);
    }
    running("start");
    const services = t.stack ? sectionKeys(stackText(t.stack), "services") : [];
    for (const service of services) after(150, () => send({ kind: "log", line: ` Container ${s.view.name}-${service}-1  Started` }));
    after(380, () => {
      join(s, t, "starting");
      joined = true;
    });
    end("start", 0, 380 + services.length * 150, t.stack ? `${services.length} services` : `Published on ${s.view.ports.map((p) => `${bind}:${p.host}`).join(", ")}`);
    running("ready");
    after(900, () => {
      if (is("fail")) {
        send({ kind: "step", id: "ready", status: "failed", summary: null, elapsedMs: 900 });
        undo();
        reject({
          code: "command",
          message: `${s.view.name} stopped before it was ready (exit code 1).`,
          detail: [
            `${s.view.name}  | Starting ${t.name}`,
            `${s.view.name}  | Error: can't write to ${t.volumes?.[0]?.target ?? "/data"}: permission denied`,
            `${s.view.name}  | Exiting with code 1`,
          ].join("\n"),
        });
        return;
      }
      setHealth(s, "healthy");
      send({ kind: "step", id: "ready", status: "done", summary: null, elapsedMs: 1240 });
      stored.push(s);
      if (t.accept) accepted[t.id] = Date.now();
      finished = true;
      resolve({ ...s.view, ready: true });
    });

    const next = () => {
      const item = queue.shift();
      if (!item) return;
      timers.push(
        window.setTimeout(() => {
          item[1]();
          next();
        }, item[0]),
      );
    };
    next();
    return () => {
      timers.forEach((id) => window.clearTimeout(id));
      if (!finished) undo();
    };
  });
}

// ───────────── Already launched, in the launched scenario ─────────────

function preload(templateId: string, name: string, ports: Record<string, number>, agoSeconds: number) {
  const t = find(templateId);
  if (!t) return;
  const s = build(t, "wslc", name, ports, { bind: "127.0.0.1", keepData: true, inputs: {}, createdMs: msAgo(agoSeconds) });
  stored.push(s);
  imagesOf(t).forEach((i) => pulled.add(i));
  join(s, t, "healthy");
}

if (is("launched")) {
  preload("postgres", "postgres", { postgres: 5432 }, 26 * MIN);
  preload("aspire-dashboard", "aspire-dashboard", { ui: 18888, otlp_grpc: 4317, otlp_http: 4318 }, 3 * HOUR);
  preload("kafka-ui", "kafka-ui", { kafka: 9092, ui: 8085 }, 2 * HOUR);
}

// ───────────── Handlers ─────────────

export const handlers: Record<string, Handler> = {
  templates_catalog: (a): Catalog => ({ arch, categories: RAW.categories, templates: RAW.templates.map((t) => view(t, a.engine as EngineKind)) }),
  // Registries take a moment to answer.
  templates_newer_tags: (): Promise<NewerTags> => new Promise((resolve) => window.setTimeout(() => resolve(newerTags()), 600)),
  templates_plan: (a): LaunchPlan | Promise<never> => {
    const engine = a.engine as EngineKind;
    const t = find(a.template);
    if (!t) return Promise.reject(invalid(`Quayside has no template called ${a.template}.`));
    const now = taken(engine);
    const ports = pickPorts(t, now.ports);
    return {
      template: t.id,
      engine,
      name: suggest(t, now.names, now.volumes),
      ports: t.ports.map((p) => ({ id: p.id, label: p.label, host: ports[p.id], container: p.container === "host" ? ports[p.id] : p.container, preferred: p.preferred, protocol: p.protocol ?? "tcp" })),
      volumes: volumeNames(t, suggest(t, now.names, now.volumes), true),
      downloads: downloads(t).map(displayImage),
      acceptedMs: accepted[t.id] ?? null,
      taken: [...now.names],
      takenVolumes: now.volumes,
    };
  },
  templates_launch: (a) => launch(a),
  templates_launches: (a): Launch[] => stored.filter((s) => s.view.engine === a.engine).map((s) => s.view),
  templates_reveal: (a): Revealed | Promise<never> => {
    const s = stored.find((x) => x.view.id === a.launch && x.view.engine === a.engine);
    const t = s && find(s.view.template);
    if (!s || !t) return Promise.reject(invalid("Quayside doesn't know that launch."));
    const real = lookup(s, s.view.name, (key) => s.secrets[key]);
    return {
      values: [...Object.entries(s.values), ...Object.entries(s.secrets)].map(([key, value]) => ({ key, value })),
      connections: (t.connections ?? []).map((c) => ({ key: c.label, value: render(c.value, real) })),
      open: t.open ? `http://localhost:${s.ports[t.open.port]}${render(t.open.path, real)}` : null,
    };
  },
  templates_remove: (a) => {
    const i = stored.findIndex((x) => x.view.id === a.launch && x.view.engine === a.engine);
    if (i < 0) return null;
    const [s] = stored.splice(i, 1);
    return new Promise((resolve) =>
      window.setTimeout(() => {
        leave(s, !!a.deleteData);
        resolve(null);
      }, 400),
    );
  },
};
