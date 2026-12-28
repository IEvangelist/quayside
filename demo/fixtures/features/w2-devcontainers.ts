/**
 * Dev Containers as apps (docs/specs/w2-devcontainers.md). Everything here is behind
 * ?scenario=w2-devcontainers…, so the default world stays as other features' flows expect it:
 * storefront, running from VS Code; ml-lab's Python configuration, stopped; inventory on Compose;
 * and docs-site, opened in Quayside but not built yet. Rebuild steps through what the Dev Container
 * CLI reports over its Channel, then swaps in a new container, as the CLI does.
 */
import type { AppContainer, AppModel, ContainerState, EngineErrorPayload, EngineKind, TerminalEvent } from "../../../src/lib/api";
import type { ConfigProblem, DevAction, DevConfig, DevContainerApp, DevTools, JobEvent, OpenPlan } from "../../../src/lib/devcontainers";
import { job, sender, type Args, type Handler } from "../plumbing";
import { openTerminal, terminals } from "../terminal";
import { DAY, HOUR, MIN, hex } from "../util";
import { addContainer, allDefs, containerId, containerList, scenario, setState, type ContainerDef } from "../world";

const ID = "w2-devcontainers";

export const scenarios = {
  [ID]: "Four dev containers: storefront running from VS Code, ml-lab's Python configuration stopped, inventory on Compose, and docs-site opened in Quayside but not built yet. The Dev Container CLI is installed.",
  [`${ID}-no-cli`]: "The same dev containers, without the Dev Container CLI, so Rebuild shows how to install it.",
  [`${ID}-blocked`]: "Quayside's Docker API is off, so Rebuild can't reach WSL Containers.",
  [`${ID}-malformed`]: "docs-site's devcontainer.json is missing a comma at the end of line 8.",
  [`${ID}-fails`]: "Rebuild fails in postCreateCommand: npm ci finds no package-lock.json.",
  [`${ID}-no-code`]: "VS Code isn't installed, so Open in VS Code says so and offers the command to copy.",
  [`${ID}-empty`]: "No dev containers yet, and none opened.",
};

const mine = scenario === ID || scenario.startsWith(`${ID}-`);
const is = (name: string) => scenario === `${ID}-${name}`;
const refusal = (code: EngineErrorPayload["code"], message: string, detail: string | null = null): EngineErrorPayload => ({ code, message, detail });

const SRC = "C:\\Users\\dev\\src";
export const NOTES_DIR = `${SRC}\\notes-api`;
const INSTALL = "npm install -g @devcontainers/cli";
const CODE = "C:\\Users\\dev\\AppData\\Local\\Programs\\Microsoft VS Code\\bin\\code.cmd";

// ───────────── The dev containers ─────────────

interface Dev {
  folder: string;
  config: string;
  variant: string | null;
  text: string;
  parsed: DevConfig | null;
  problem: ConfigProblem | null;
  workspace: string;
  compose: string | null;
  service: string | null;
  /** Its containers in the world, by name. */
  containers: string[];
  openedMs: number | null;
  labeled: boolean;
}

const base = (over: Partial<DevConfig>): DevConfig => ({
  name: null,
  source: { kind: "none" },
  features: [],
  forwardPorts: [],
  appPorts: [],
  lifecycle: [],
  remoteUser: null,
  containerUser: null,
  workspaceFolder: null,
  extensions: [],
  shutdownAction: null,
  runArgs: [],
  mounts: [],
  env: [],
  hostRequirements: [],
  ...over,
});

const hook = (name: string, ...commands: (string | [string, string])[]) => ({
  hook: name,
  onHost: name === "initializeCommand",
  commands: commands.map((c) => (typeof c === "string" ? { name: null, command: c } : { name: c[0], command: c[1] })),
});

const STOREFRONT = `${SRC}\\storefront`;
const STOREFRONT_TEXT = `// Format details: https://aka.ms/devcontainer.json
{
  "name": "Storefront (Node.js 22)",
  "image": "mcr.microsoft.com/devcontainers/typescript-node:1-22-bookworm",
  "features": {
    "ghcr.io/devcontainers/features/docker-outside-of-docker:1": {},
    "ghcr.io/devcontainers/features/github-cli:1": { "version": "latest" }
  },
  "forwardPorts": [3000, 9229],
  "portsAttributes": {
    "3000": { "label": "Storefront", "onAutoForward": "notify" },
    "9229": { "label": "Node.js debugger" }
  },
  "postCreateCommand": "npm ci",
  "postStartCommand": "npm run db:migrate",
  "customizations": {
    "vscode": {
      "extensions": ["dbaeumer.vscode-eslint", "esbenp.prettier-vscode", "ms-playwright.playwright"]
    }
  },
  "remoteUser": "node", // the image's own user
}
`;

const ML = `${SRC}\\ml-lab`;
const ML_TEXT = `{
  "name": "ML Lab (Python 3.12)",
  "build": {
    "dockerfile": "Dockerfile",
    "context": "../..",
    "args": { "PYTHON_VERSION": "3.12" }
  },
  "features": {
    "ghcr.io/devcontainers/features/nvidia-cuda:1": { "installCudnn": true }
  },
  "runArgs": ["--gpus", "all", "--shm-size", "2g"],
  "forwardPorts": [8888, 5000],
  "portsAttributes": {
    "8888": { "label": "Jupyter" },
    "5000": { "label": "MLflow" }
  },
  "onCreateCommand": "pip install --user -r requirements.txt",
  "postStartCommand": {
    "jupyter": "jupyter lab --no-browser --ip 127.0.0.1 --port 8888",
    "mlflow": "mlflow ui --host 127.0.0.1 --port 5000"
  },
  "remoteUser": "vscode",
  "hostRequirements": { "cpus": 4, "memory": "16gb", "gpu": "optional" }
}
`;

const INVENTORY = `${SRC}\\inventory`;
const INVENTORY_TEXT = `{
  "name": "Inventory API",
  "dockerComposeFile": ["../compose.yaml", "compose.devcontainer.yaml"],
  "service": "app",
  "runServices": ["app", "db"],
  "workspaceFolder": "/workspaces/inventory",
  "shutdownAction": "stopCompose",
  "features": {
    "ghcr.io/devcontainers/features/dotnet:2": { "version": "10.0" }
  },
  "forwardPorts": ["db:5432", 5080],
  "postCreateCommand": "dotnet restore",
  "customizations": {
    "vscode": { "extensions": ["ms-dotnettools.csdevkit"] }
  },
  "remoteUser": "vscode"
}
`;

const DOCS = `${SRC}\\docs-site`;
const DOCS_LINES = [
  "{",
  '  "name": "Docs site",',
  '  "image": "mcr.microsoft.com/devcontainers/javascript-node:1-22-bookworm",',
  '  "forwardPorts": [4321],',
  '  "portsAttributes": {',
  '    "4321": { "label": "Astro dev server" }',
  "  },",
  `  "postCreateCommand": "pnpm install"${is("malformed") ? "" : ","}`,
  '  "postAttachCommand": "pnpm dev --host 127.0.0.1"',
  "}",
];
/** What the backend's JSONC reader says about the file without its comma (src-tauri/src/devcontainers/jsonc.rs). */
const DOCS_PROBLEM: ConfigProblem = {
  message: "A comma is missing at the end of this line.",
  line: 8,
  column: 38,
  excerpt: [6, 7, 8, 9].map((number) => ({ number, text: DOCS_LINES[number - 1] })),
};

const NOTES_TEXT = `{
  "name": "Notes API (Go)",
  "image": "mcr.microsoft.com/devcontainers/go:1-1.24-bookworm",
  "forwardPorts": [8080],
  "postCreateCommand": "go mod download"
}
`;

const defaultConfig = (folder: string) => `${folder}\\.devcontainer\\devcontainer.json`;

const DEVS: Dev[] = [
      {
        folder: STOREFRONT,
        config: defaultConfig(STOREFRONT),
        variant: null,
        text: STOREFRONT_TEXT,
        parsed: base({
          name: "Storefront (Node.js 22)",
          source: { kind: "image", image: "mcr.microsoft.com/devcontainers/typescript-node:1-22-bookworm" },
          features: [
            { id: "ghcr.io/devcontainers/features/docker-outside-of-docker:1", options: [] },
            { id: "ghcr.io/devcontainers/features/github-cli:1", options: [{ name: "version", value: "latest" }] },
          ],
          forwardPorts: [
            { port: 3000, host: null, label: "Storefront", protocol: null },
            { port: 9229, host: null, label: "Node.js debugger", protocol: null },
          ],
          lifecycle: [hook("postCreateCommand", "npm ci"), hook("postStartCommand", "npm run db:migrate")],
          remoteUser: "node",
          extensions: ["dbaeumer.vscode-eslint", "esbenp.prettier-vscode", "ms-playwright.playwright"],
        }),
        problem: null,
        workspace: "/workspaces/storefront",
        compose: null,
        service: null,
        containers: ["vigorous_hopper"],
        openedMs: null,
        labeled: true,
      },
      {
        folder: ML,
        config: `${ML}\\.devcontainer\\python\\devcontainer.json`,
        variant: "python",
        text: ML_TEXT,
        parsed: base({
          name: "ML Lab (Python 3.12)",
          source: { kind: "dockerfile", dockerfile: `${ML}\\.devcontainer\\python\\Dockerfile`, context: ML, target: null, args: ["PYTHON_VERSION"] },
          features: [{ id: "ghcr.io/devcontainers/features/nvidia-cuda:1", options: [{ name: "installCudnn", value: "true" }] }],
          forwardPorts: [
            { port: 8888, host: null, label: "Jupyter", protocol: null },
            { port: 5000, host: null, label: "MLflow", protocol: null },
          ],
          lifecycle: [
            hook("onCreateCommand", "pip install --user -r requirements.txt"),
            hook("postStartCommand", ["jupyter", "jupyter lab --no-browser --ip 127.0.0.1 --port 8888"], ["mlflow", "mlflow ui --host 127.0.0.1 --port 5000"]),
          ],
          remoteUser: "vscode",
          runArgs: ["--gpus", "all", "--shm-size", "2g"],
          hostRequirements: [
            { name: "cpus", value: "4" },
            { name: "gpu", value: "optional" },
            { name: "memory", value: "16gb" },
          ],
        }),
        problem: null,
        workspace: "/workspaces/ml-lab",
        compose: null,
        service: null,
        containers: ["focused_lamarr"],
        openedMs: null,
        labeled: true,
      },
      {
        folder: INVENTORY,
        config: defaultConfig(INVENTORY),
        variant: null,
        text: INVENTORY_TEXT,
        parsed: base({
          name: "Inventory API",
          source: { kind: "compose", files: [`${INVENTORY}\\compose.yaml`, `${INVENTORY}\\.devcontainer\\compose.devcontainer.yaml`], service: "app", runServices: ["app", "db"] },
          features: [{ id: "ghcr.io/devcontainers/features/dotnet:2", options: [{ name: "version", value: "10.0" }] }],
          forwardPorts: [
            { port: 5432, host: "db", label: null, protocol: null },
            { port: 5080, host: null, label: null, protocol: null },
          ],
          lifecycle: [hook("postCreateCommand", "dotnet restore")],
          remoteUser: "vscode",
          workspaceFolder: "/workspaces/inventory",
          shutdownAction: "stopCompose",
          extensions: ["ms-dotnettools.csdevkit"],
        }),
        problem: null,
        workspace: "/workspaces/inventory",
        compose: "inventory_devcontainer",
        service: "app",
        containers: ["inventory_devcontainer-app-1", "inventory_devcontainer-db-1"],
        openedMs: null,
        labeled: true,
      },
      {
        folder: DOCS,
        config: defaultConfig(DOCS),
        variant: null,
        text: `${DOCS_LINES.join("\n")}\n`,
        parsed: is("malformed")
          ? null
          : base({
              name: "Docs site",
              source: { kind: "image", image: "mcr.microsoft.com/devcontainers/javascript-node:1-22-bookworm" },
              forwardPorts: [{ port: 4321, host: null, label: "Astro dev server", protocol: null }],
              lifecycle: [hook("postCreateCommand", "pnpm install"), hook("postAttachCommand", "pnpm dev --host 127.0.0.1")],
            }),
        problem: is("malformed") ? DOCS_PROBLEM : null,
        workspace: "/workspaces/docs-site",
        compose: null,
        service: null,
        containers: [],
        openedMs: Date.now() - 2 * DAY * 1000,
        labeled: false,
      },
    ];

/** A folder the Open Dev Container picker answers with: not listed until it's opened. */
const NOTES: Dev = {
  folder: NOTES_DIR,
  config: defaultConfig(NOTES_DIR),
  variant: null,
  text: NOTES_TEXT,
  parsed: base({
    name: "Notes API (Go)",
    source: { kind: "image", image: "mcr.microsoft.com/devcontainers/go:1-1.24-bookworm" },
    forwardPorts: [{ port: 8080, host: null, label: null, protocol: null }],
    lifecycle: [hook("postCreateCommand", "go mod download")],
  }),
  problem: null,
  workspace: "/workspaces/notes-api",
  compose: null,
  service: null,
  containers: [],
  openedMs: null,
  labeled: false,
};
const KNOWN = [...DEVS, NOTES];

const keyOf = (d: Pick<Dev, "folder" | "config">) => hex(`devc:${d.folder.toLowerCase()}|${d.config.toLowerCase()}`, 12);

// ───────────── Their containers ─────────────

const bind = (folder: string, target: string) => ({ type: "bind" as const, source: folder, target, rw: true });
const KEEP_ALIVE = '/bin/sh -c echo Container started; trap "exit 0" 15; while sleep 1 & wait $!; do :; done';

function devDef(name: string, over: Partial<ContainerDef>): ContainerDef {
  return {
    name,
    image: "",
    command: KEEP_ALIVE,
    state: "running",
    health: null,
    upFor: 2 * HOUR,
    createdAgo: 3 * DAY,
    ports: [],
    project: null,
    service: null,
    networks: ["bridge"],
    ips: { bridge: `172.17.0.${20 + (parseInt(hex(name, 2), 16) % 200)}` },
    env: [],
    mounts: [],
    restart: "no",
    cpu: 0.6,
    mem: 210_000_000,
    limit: 8_250_000_000,
    pids: 14,
    ...over,
  };
}

const IMAGES: Record<string, string> = {
  vigorous_hopper: "vsc-storefront-9b2e41c7d08a5f63-features-uid",
  focused_lamarr: "vsc-ml-lab-4d7f0c2a91b3e8d5-features-uid",
};

/** Whether the four dev containers are in this world: in this feature's scenarios, or when a test asks. */
let seeded = false;

/**
 * Puts the four dev containers and their containers in the world. The scenarios do it when the demo
 * loads; the polling budget test calls it, since its own scenario is about GPUs.
 */
export function seedDevContainers() {
  if (seeded) return;
  seeded = true;
  addContainer(devDef("vigorous_hopper", { image: IMAGES.vigorous_hopper, user: "node", workdir: "/workspaces/storefront", upFor: 47 * MIN, createdAgo: 4 * DAY, mounts: [bind(STOREFRONT, "/workspaces/storefront")], env: ["NODE_ENV=development"] }));
  addContainer(devDef("focused_lamarr", { image: IMAGES.focused_lamarr, state: "exited", exitCode: 0, upFor: 0, createdAgo: 9 * DAY, user: "vscode", workdir: "/workspaces/ml-lab", mounts: [bind(ML, "/workspaces/ml-lab")], cpu: 0, mem: 0, pids: 0 }));
  addContainer(
    devDef("inventory_devcontainer-app-1", {
      image: "vsc-inventory_devcontainer-app-7c1e5a90f2b4d368-features",
      project: "inventory_devcontainer",
      service: "app",
      user: "vscode",
      workdir: "/workspaces/inventory",
      upFor: 5 * HOUR,
      createdAgo: 6 * DAY,
      mounts: [bind(INVENTORY, "/workspaces/inventory")],
    }),
  );
  addContainer(
    devDef("inventory_devcontainer-db-1", {
      image: "postgres:17-alpine",
      command: "docker-entrypoint.sh postgres",
      health: "healthy",
      healthcheck: ["CMD-SHELL", "pg_isready -U inventory"],
      project: "inventory_devcontainer",
      service: "db",
      ports: [{ hostIp: null, hostPort: null, containerPort: 5432, protocol: "tcp" }],
      upFor: 5 * HOUR,
      createdAgo: 6 * DAY,
      env: ["POSTGRES_USER=inventory", "POSTGRES_DB=inventory"],
      cpu: 0.4,
      mem: 48_000_000,
      pids: 9,
    }),
  );
}
if (mine && !is("empty")) seedDevContainers();

/** Names a rebuilt container gets, as the engine picks them. */
const NEW_NAMES = ["eloquent_lovelace", "brave_hypatia", "quirky_turing", "serene_hamilton", "jolly_noether", "keen_ritchie"];
let renamed = 0;

function removeDef(name: string) {
  const defs = allDefs();
  const at = defs.findIndex((d) => d.name === name);
  if (at >= 0) defs.splice(at, 1);
}

// ───────────── The list, as the backend shapes it ─────────────

const forgotten = new Set<string>();
const opened = new Map<string, number>();

const toHex = (text: string) => Array.from(new TextEncoder().encode(text), (b) => b.toString(16).padStart(2, "0")).join("");

function uriOf(d: Dev) {
  // As the backend writes it: everything but unreserved characters and `/` percent-encoded.
  const segment = (s: string) => encodeURIComponent(s).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);
  const path = d.workspace.split("/").map(segment).join("/");
  if (d.config.toLowerCase() === defaultConfig(d.folder).toLowerCase()) return `vscode-remote://dev-container+${toHex(d.folder)}${path}`;
  const json = JSON.stringify({ hostPath: d.folder, configFile: { scheme: "file", path: `/${d.config.replaceAll("\\", "/")}` } });
  return `vscode-remote://dev-container+${toHex(json)}${path}`;
}

const display = (d: Dev) => `${d.folder.split("\\").pop()}${d.variant ? ` (${d.variant})` : ""}`;

function live(name: string) {
  return containerList().find((c) => c.name === name);
}

function appContainer(name: string, d: Dev): AppContainer {
  const c = live(name);
  const def = allDefs().find((x) => x.name === name);
  const built = d.parsed?.source.kind === "dockerfile" || !!d.parsed?.features.length;
  return {
    name: d.compose ? (def?.service ?? name) : name,
    role: "main",
    sidecarOf: null,
    containerId: c ? c.id : null,
    containerName: c ? c.name : null,
    image: c?.image ?? (d.parsed?.source.kind === "image" ? d.parsed.source.image : null),
    build: built,
    state: c?.state ?? null,
    health: c?.health ?? null,
    healthcheck: !!def?.healthcheck,
    exitCode: c && c.state !== "running" ? (def?.exitCode ?? 0) : null,
    ports: c?.ports ?? [],
    networks: [],
    mounts: [],
  };
}

function model(d: Dev): DevContainerApp {
  const names = d.containers.filter((n) => live(n));
  const compose = d.parsed?.source.kind === "compose" ? d.parsed.source : null;
  const placeholders = compose ? [...new Set([compose.service ?? "app", ...compose.runServices])] : [display(d)];
  const workloads = names.length
    ? names.map((n) => {
        const c = appContainer(n, d);
        return { name: c.name, replicas: 1, containers: [c] };
      })
    : placeholders.map((s) => ({ name: s, replicas: 1, containers: [{ ...appContainer("", d), name: s, image: compose ? null : appContainer("", d).image }] }));
  const all = workloads.flatMap((w) => w.containers);
  const running = all.filter((c) => c.state === "running").length;
  const created = all.some((c) => c.containerId);
  const missing = false;
  const phase: AppModel["status"]["phase"] = !created ? "notStarted" : running === all.length ? "up" : running === 0 ? "stopped" : "partial";
  const openedMs = opened.get(keyOf(d)) ?? d.openedMs;
  const app: AppModel = {
    name: display(d),
    provider: "devcontainer",
    file: null,
    dir: d.folder,
    workloads,
    networks: [],
    volumes: [],
    endpoints: [],
    edges: [],
    status: { phase, longRunning: all.length, longRunningUp: running, inits: 0, initsDone: 0, detail: null },
    running,
    openedMs,
    missing,
    watch: { workloads: [], issues: [] },
  };
  return {
    ...app,
    provider: "devcontainer",
    devcontainer: {
      key: keyOf(d),
      folder: d.folder,
      configFile: d.config,
      config: d.parsed,
      problem: d.problem,
      configMissing: false,
      unreadable: null,
      variant: d.variant,
      composeProject: d.compose,
      service: d.service,
      workspaceFolder: d.workspace,
      timelineApp: d.compose ?? `dev-container-${keyOf(d)}`,
      uri: uriOf(d),
      openedMs,
      labeled: d.labeled,
    },
  };
}

/** Listed: opened here, or with a container in the world, or remembered from before (seeded worlds only). */
function listed(): Dev[] {
  return KNOWN.filter((d) => !forgotten.has(keyOf(d)) && (opened.has(keyOf(d)) || d.containers.some((n) => live(n)) || (seeded && d.openedMs != null)));
}

function list(): DevContainerApp[] {
  const out = listed().map(model);
  // Running ones first, then the ones opened most recently, then by name, as the backend sorts.
  return out.sort((a, b) => Number(b.running > 0) - Number(a.running > 0) || (b.devcontainer.openedMs ?? 0) - (a.devcontainer.openedMs ?? 0) || a.name.localeCompare(b.name));
}

function find(key: string): Dev {
  const d = listed().find((x) => keyOf(x) === key);
  if (!d) throw refusal("invalidInput", "That dev container isn't here anymore.");
  return d;
}

// ───────────── Rebuild, step by step ─────────────

/** The steps src-tauri/src/devcontainers/tool.rs plans for a rebuild. */
function plan(d: Dev, hasContainer: boolean) {
  const c = d.parsed;
  const steps: { id: string; title: string }[] = [];
  if (hasContainer) steps.push({ id: "remove", title: "Remove the old container" });
  const has = (name: string) => !!c?.lifecycle.some((l) => l.hook === name);
  if (has("initializeCommand")) steps.push({ id: "initialize", title: "Run initializeCommand on this computer" });
  const source = c?.source;
  steps.push(
    source?.kind === "dockerfile"
      ? { id: "image", title: "Build the image" }
      : source?.kind === "image" && !c?.features.length
        ? { id: "image", title: `Pull ${source.image}` }
        : source?.kind === "image"
          ? { id: "image", title: "Build the image with its features" }
          : source?.kind === "compose"
            ? { id: "image", title: "Build and pull the services' images" }
            : { id: "image", title: "Get the image" },
  );
  steps.push(source?.kind === "compose" ? { id: "create", title: "Start the services" } : { id: "create", title: "Create and start the container" });
  for (const name of ["onCreateCommand", "updateContentCommand", "postCreateCommand", "postStartCommand"]) if (has(name)) steps.push({ id: `hook:${name}`, title: `Run ${name}` });
  return steps;
}

/** What each step prints, and how long it pretends to take. */
function stepScript(d: Dev, id: string): { lines: string[]; ms: number; summary?: string } {
  const c = d.parsed;
  const first = (hook: string) => c?.lifecycle.find((l) => l.hook === hook)?.commands.map((x) => x.command).join(" && ") ?? "";
  switch (id) {
    case "remove":
      return { lines: [`Run: docker rm -f ${containerId(d.containers[0] ?? "").slice(0, 12)}`], ms: 640 };
    case "image":
      return {
        lines:
          c?.source.kind === "dockerfile"
            ? ["Run: docker buildx build --load -f .devcontainer/python/Dockerfile .", "#5 [2/4] RUN apt-get update && apt-get install -y build-essential", "#7 [4/4] COPY requirements.txt /tmp/", "#8 exporting to image done"]
            : [
                `Run: docker buildx build --load --build-arg BUILDKIT_INLINE_CACHE=1 -t ${IMAGES[d.containers[0]] ?? "vsc-image"} .`,
                ...(c?.features ?? []).map((f) => `#6 Installing ${f.id}`),
                "#9 exporting to image done",
              ],
        ms: c?.source.kind === "dockerfile" ? 48_300 : 21_400,
      };
    case "create":
      return { lines: [`Run: docker run --sig-proxy=false -a STDOUT -a STDERR --mount type=bind,source=${d.folder},target=${d.workspace} -l devcontainer.local_folder=${d.folder.replace(/^C:/, "c:")}`, "Container started"], ms: 1_900 };
    case "hook:postCreateCommand":
      return { lines: is("fails") ? ["npm error code EUSAGE", "npm error The `npm ci` command can only install with an existing package-lock.json or", "npm error npm-shrinkwrap.json with lockfileVersion >= 1."] : ["added 812 packages, and audited 813 packages in 18s", "found 0 vulnerabilities"], ms: 18_700, summary: first("postCreateCommand") };
    case "hook:postStartCommand":
      return { lines: ["> storefront@4.2.0 db:migrate", "Applied 3 migrations"], ms: 2_200, summary: first("postStartCommand") };
    case "hook:onCreateCommand":
      return { lines: ["Successfully installed numpy-2.3.4 pandas-2.3.3 torch-2.9.0"], ms: 64_000, summary: first("onCreateCommand") };
    default:
      return { lines: [], ms: 900 };
  }
}

const GAP = 220;

function rebuild(d: Dev, jobId: string | undefined, send: (e: JobEvent) => void): Promise<null> {
  // As the backend does: remembered first, so it stays listed while it has no container.
  opened.set(keyOf(d), Date.now());
  const had = d.containers.filter((n) => live(n));
  // What the old containers were, so the new ones come up the same way.
  const originals = had.flatMap((n) => allDefs().filter((x) => x.name === n));
  const steps = plan(d, had.length > 0);
  const fails = is("fails") && d.folder === STOREFRONT;
  return job<null>(jobId, (resolve, reject) => {
    const timers: number[] = [];
    let at = GAP;
    const later = (fn: () => void) => timers.push(window.setTimeout(fn, (at += GAP)));
    later(() => send({ kind: "steps", steps }));
    for (const step of steps) {
      const script = stepScript(d, step.id);
      const failing = fails && step.id === "hook:postCreateCommand";
      later(() => send({ kind: "step", id: step.id, status: "running", summary: script.summary ?? null, elapsedMs: null }));
      if (script.lines.length) later(() => send({ kind: "log", lines: script.lines }));
      if (step.id === "remove") later(() => had.forEach(removeDef));
      if (step.id === "create") {
        later(() => {
          const fresh = { upFor: 0, createdAgo: 0, state: "running" as ContainerState };
          if (d.compose) {
            // Compose recreates each service under the same name.
            for (const orig of originals) addContainer({ ...orig, ...fresh });
            return;
          }
          // The CLI's new container gets a name of the engine's choosing.
          const name = NEW_NAMES[renamed++ % NEW_NAMES.length];
          const image = d.parsed?.source.kind === "image" && !d.parsed.features.length ? d.parsed.source.image : `vsc-${d.folder.split("\\").pop()}-${hex(d.config, 16)}-features-uid`;
          addContainer(originals[0] ? { ...originals[0], ...fresh, name } : devDef(name, { image, user: d.parsed?.remoteUser ?? undefined, workdir: d.workspace, mounts: [bind(d.folder, d.workspace)], ...fresh }));
          d.containers = [name];
        });
      }
      if (failing) {
        later(() => {
          send({ kind: "step", id: step.id, status: "failed", summary: "postCreateCommand from devcontainer.json failed.", elapsedMs: script.ms });
          for (const rest of steps.slice(steps.indexOf(step) + 1)) send({ kind: "step", id: rest.id, status: "skipped", summary: "Didn't run", elapsedMs: null });
          reject(
            refusal(
              "command",
              "postCreateCommand from devcontainer.json failed.",
              "The postCreateCommand in the devcontainer.json failed.\n\nnpm error code EUSAGE\nnpm error The `npm ci` command can only install with an existing package-lock.json or\nnpm error npm-shrinkwrap.json with lockfileVersion >= 1.",
            ),
          );
        });
        return () => timers.forEach((t) => window.clearTimeout(t));
      }
      later(() => send({ kind: "step", id: step.id, status: "done", summary: null, elapsedMs: script.ms }));
    }
    later(() => resolve(null));
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

function act(d: Dev, action: DevAction, jobId: string | undefined, send: (e: JobEvent) => void): Promise<null> {
  if (action === "rebuild") return rebuild(d, jobId, send);
  const names = d.containers.filter((n) => live(n));
  return job<null>(jobId, (resolve) => {
    const timer = window.setTimeout(() => {
      if (action === "remove") names.forEach(removeDef);
      else names.forEach((n) => setState(containerId(n), (action === "start" ? "running" : "exited") as ContainerState));
      resolve(null);
    }, 420);
    return () => window.clearTimeout(timer);
  });
}

// ───────────── Tools ─────────────

function tools(engine: EngineKind): DevTools {
  const via = engine === "wslc" ? "Quayside's Docker API" : engine === "podman" ? "Podman's podman CLI" : "Docker Engine's docker CLI";
  return {
    cli: is("no-cli") ? null : { path: "C:\\Users\\dev\\AppData\\Roaming\\npm\\node_modules\\@devcontainers\\cli\\devcontainer.js", version: "0.93.0" },
    node: { path: "C:\\Program Files\\nodejs\\node.exe", version: "22.21.1" },
    code: is("no-code") ? null : { path: CODE, version: null },
    via: is("blocked") ? null : via,
    blocked: is("blocked") ? "Rebuild reaches WSL Containers through Quayside's Docker API, which is off. Turn it on in Settings > Docker API." : null,
    install: INSTALL,
  };
}

const fullPath = (value: unknown, what: string) => {
  const text = String(value ?? "").trim();
  if (!/^[a-z]:[\\/]|^\\\\|^\//i.test(text)) throw refusal("invalidInput", `That ${what} isn't a full path.`);
  return text;
};

// ───────────── Handlers ─────────────

export const handlers: Record<string, Handler> = {
  devcontainers_list: (a: Args) => (a.engine ? list() : []),
  devcontainer_open_folder: (a: Args) => {
    const path = fullPath(a.path, "folder");
    // The project's folder, from it, its .devcontainer folder, or a devcontainer.json in either.
    const folder = path
      .replace(/[\\/]+$/, "")
      .replace(/[\\/]\.devcontainer(?:[\\/][^\\/]+)*$/i, "")
      .replace(/[\\/]\.?devcontainer\.json$/i, "");
    const found = KNOWN.filter((d) => d.folder.toLowerCase() === folder.toLowerCase());
    if (!found.length) {
      throw refusal(
        "invalidInput",
        `There's no devcontainer.json in ${folder}. Quayside looks for .devcontainer/devcontainer.json, .devcontainer.json and .devcontainer/<name>/devcontainer.json.`,
      );
    }
    for (const d of found) {
      forgotten.delete(keyOf(d));
      opened.set(keyOf(d), Date.now());
    }
    return found.map(keyOf);
  },
  devcontainer_forget: (a: Args) => {
    const key = String(a.key);
    opened.delete(key);
    const d = KNOWN.find((x) => keyOf(x) === key);
    if (d) d.openedMs = null;
    forgotten.add(key);
    return true;
  },
  devcontainer_tools: (a: Args) => tools(a.engine as EngineKind),
  devcontainer_open_vscode: (a: Args): OpenPlan => {
    const folder = fullPath(a.folder, "folder");
    const config = fullPath(a.config, "devcontainer.json");
    if (!/devcontainer\.json$/i.test(config)) throw refusal("invalidInput", "Open a devcontainer.json.");
    const workspace = String(a.workspace ?? "");
    if (!workspace.startsWith("/")) throw refusal("invalidInput", "The folder inside the container has to be a full path, like /workspaces/app.");
    if (is("no-code")) throw refusal("unsupported", "Quayside can't find VS Code. Install it, or put its code command on your PATH.");
    const d = KNOWN.find((x) => x.folder.toLowerCase() === folder.toLowerCase() && x.config.toLowerCase() === config.toLowerCase());
    const uri = d ? uriOf(d) : `vscode-remote://dev-container+${toHex(folder)}${workspace}`;
    return { uri, program: CODE, args: ["--folder-uri", uri], command: `code --folder-uri "${uri}"` };
  },
  devcontainer_config_text: (a: Args) => {
    const path = fullPath(a.path, "devcontainer.json");
    const d = KNOWN.find((x) => x.config.toLowerCase() === path.toLowerCase());
    if (!d) throw refusal("invalidInput", "Quayside only reads devcontainer.json files here.");
    return d.text;
  },
  devcontainer_job: (a: Args) => {
    const op = a.op as { action: DevAction; key: string; noCache?: boolean };
    const d = find(op.key);
    if (op.action === "rebuild") {
      const t = tools(a.engine as EngineKind);
      if (!t.cli) throw refusal("unsupported", `Rebuild uses the Dev Container CLI, which isn't installed. Install it with ${INSTALL}.`);
      if (t.blocked) throw refusal("unsupported", t.blocked);
      if (!d.parsed) throw refusal("invalidInput", "Fix devcontainer.json first: Rebuild needs a configuration it can read.");
    }
    return act(d, op.action, a.jobId as string | undefined, sender<JobEvent>(a.onEvent));
  },
  devcontainer_terminal_open: (a: Args) => {
    const send = sender<TerminalEvent>(a.onEvent);
    terminals.get(a.sessionId)?.close();
    terminals.set(a.sessionId, openTerminal(String(a.id), send));
    return null;
  },
};

/** The Open Dev Container picker answers with a Go project that isn't listed yet. */
export const dialogs: Record<string, () => unknown> = {
  "Open a Folder with a Dev Container": () => NOTES_DIR,
};
