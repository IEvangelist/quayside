/**
 * Local models (docs/specs/w3-local-models.md): the model servers on this computer, in the shape
 * src-tauri/src/models scans them, with Test streaming a reply, Pull reporting each layer and Remove.
 *
 * With `?flags=local-models` Ollama runs with four models (one loaded, one too big for the GPU and
 * an embedding model) and LM Studio with two; Docker Model Runner, Foundry Local, Podman AI Lab and
 * llama.cpp aren't running. The notes app declares two models (Compose `models:`) that the Ollama
 * service Quayside added to it serves, so its graph shows them.
 */
import type { AppModel, ComposeProject, PullProgress } from "../../../src/lib/api";
import type { AppModelInfo, Fit, GpuSummary, Model, ModelsView, Server, TestResult } from "../../../src/lib/models";
import { flagOn } from "../params";
import { job, sender, type FeatureApp, type Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

const id = "w3-local-models";

export const flags: DemoFlag[] = [
  {
    id: "local-models",
    title: "Local models",
    summary: "Finds the model servers on this computer, pulls the models you choose and provides the models compose files declare.",
    effects: [
      { kind: "downloads", text: "Pulls the models you choose, and the ones a compose file declares" },
      { kind: "changes", text: "Runs Ollama in a container for apps with models, where Docker Model Runner isn't running" },
    ],
    docs: "local-models",
  },
];

export const scenarios = {
  [`${id}-empty`]: "Local models on, and no model server answers on this computer",
  [`${id}-exposed`]: "Ollama listens on every network interface and answers without a key, so Models warns and says how to bind it to 127.0.0.1",
  [`${id}-error`]: "Local models on, and looking for model servers fails",
  [`${id}-cpu`]: "A computer without a GPU of its own: every model runs on the CPU",
};
const is = (name: string) => scenario === `${id}-${name}`;

const MiB = 1 << 20;
const GPU: GpuSummary | undefined = is("cpu")
  ? undefined
  : onMac
    ? { name: "Apple M3 Pro", memoryBytes: 27_917_287_424, shared: true }
    : { name: "NVIDIA GeForce RTX 4070", memoryBytes: 12_878_610_432, shared: false };

/** The memory estimate src-tauri/src/models/fit.rs makes without layer shapes: weights, a tenth for the cache, buffers. */
function fitFor(m: Omit<Model, "fit">): Fit {
  if (m.loaded?.bytes) {
    const share = Math.min(1, (m.loaded.gpuBytes ?? 0) / m.loaded.bytes);
    return { lamp: share >= 0.98 ? "fits" : share > 0 ? "partly" : "cpu", needBytes: m.loaded.bytes, context: m.loaded.context, onGpu: share, measured: true };
  }
  if (!m.sizeBytes) return { lamp: "unknown", measured: false };
  const need = m.sizeBytes + Math.floor(m.sizeBytes / 10) + Math.max(Math.floor(m.sizeBytes / 20), 16 * MiB);
  const context = Math.min(m.contextLength ?? 4096, 4096);
  if (!GPU) return { lamp: "cpu", needBytes: need, context, onGpu: 0, measured: false };
  if (need <= GPU.memoryBytes) return { lamp: "fits", needBytes: need, context, onGpu: 1, measured: false };
  return { lamp: "partly", needBytes: need, context, onGpu: GPU.memoryBytes / need, measured: false };
}

const model = (m: Omit<Model, "fit">): Model => ({ ...m, fit: fitFor(m) });
const minutesFromNow = (n: number) => new Date(Date.now() + n * 60_000).toISOString();

const OLLAMA_LIBRARY: Record<string, Omit<Model, "fit" | "id" | "loaded">> = {
  "qwen3:0.6b": { family: "qwen3", parameters: "751.63M", quantization: "Q4_K_M", sizeBytes: 522_653_767, contextLength: 40_960, kind: "chat", tools: true },
  "llama3.2:1b": { family: "llama", parameters: "1.2B", quantization: "Q8_0", sizeBytes: 1_321_098_329, contextLength: 131_072, kind: "chat", tools: true },
  "gemma3:1b": { family: "gemma3", parameters: "999.89M", quantization: "Q4_K_M", sizeBytes: 815_319_791, contextLength: 32_768, kind: "chat", tools: false },
  "smollm2:360m": { family: "llama", parameters: "361.82M", quantization: "F16", sizeBytes: 725_566_512, contextLength: 8_192, kind: "chat", tools: true },
  "all-minilm:latest": { family: "bert", parameters: "22.57M", quantization: "F16", sizeBytes: 45_960_996, contextLength: 512, kind: "embedding" },
};

function ollamaModels(): Model[] {
  if (is("cpu")) {
    return [
      model({ id: "llama3.2:3b", family: "llama", parameters: "3.2B", quantization: "Q4_K_M", sizeBytes: 2_019_393_189, contextLength: 131_072, kind: "chat", tools: true, loaded: { bytes: 2_822_266_880, gpuBytes: 0, context: 4096, until: minutesFromNow(4) } }),
      model({ id: "qwen3:0.6b", ...OLLAMA_LIBRARY["qwen3:0.6b"] }),
    ];
  }
  return [
    model({ id: "llama3.2:3b", family: "llama", parameters: "3.2B", quantization: "Q4_K_M", sizeBytes: 2_019_393_189, contextLength: 131_072, kind: "chat", tools: true, loaded: { bytes: 3_281_485_824, gpuBytes: 3_281_485_824, context: 4096, until: minutesFromNow(4) } }),
    model({ id: "nomic-embed-text:latest", family: "nomic-bert", parameters: "137M", quantization: "F16", sizeBytes: 274_302_450, contextLength: 2_048, kind: "embedding" }),
    model({ id: "qwen3:30b", family: "qwen3moe", parameters: "30.5B", quantization: "Q4_K_M", sizeBytes: 18_556_701_056, contextLength: 262_144, kind: "chat", tools: true }),
    model({ id: "qwen3:8b", family: "qwen3", parameters: "8.2B", quantization: "Q4_K_M", sizeBytes: 5_225_388_164, contextLength: 40_960, kind: "chat", tools: true }),
  ];
}

const absent = (provider: Server["provider"], name: string, address: string, note?: string): Server => ({
  provider,
  name,
  state: { kind: "notFound" },
  address,
  api: address ? `${address}${provider === "modelRunner" ? "/engines/v1" : "/v1"}` : "",
  models: [],
  manages: provider === "ollama" || provider === "modelRunner",
  ms: 0,
  ...(note ? { note } : {}),
});

function initial(): Server[] {
  const ollama: Server = {
    provider: "ollama",
    name: "Ollama",
    state: { kind: "running" },
    address: "http://127.0.0.1:11434",
    api: "http://127.0.0.1:11434/v1",
    version: "0.40.26",
    models: ollamaModels(),
    process: onMac || onLinux ? "ollama" : "ollama.exe",
    manages: true,
    ms: 3,
    ...(is("exposed")
      ? {
          exposure: {
            listens: ["0.0.0.0:11434"],
            fix: "Set OLLAMA_HOST to 127.0.0.1 for the Ollama server, then quit Ollama and start it again.",
            snippet: onMac ? "launchctl setenv OLLAMA_HOST 127.0.0.1:11434" : onLinux ? "sudo systemctl edit ollama" : "setx OLLAMA_HOST 127.0.0.1:11434",
          },
        }
      : {}),
  };
  const lmStudio: Server = {
    provider: "lmStudio",
    name: "LM Studio",
    state: { kind: "running" },
    address: "http://127.0.0.1:1234",
    api: "http://127.0.0.1:1234/v1",
    models: [
      model({ id: "google/gemma-3-12b", family: "gemma3", parameters: "12B", quantization: "Q4_K_M", sizeBytes: 8_149_190_253, contextLength: 131_072, kind: "chat", tools: false, vision: true }),
      model({ id: "qwen/qwen3-4b-2507", family: "qwen3", parameters: "4B", quantization: "Q4_K_M", sizeBytes: 2_497_281_031, contextLength: 262_144, kind: "chat", tools: true, loaded: { context: 4096 } }),
    ],
    process: onMac || onLinux ? "LM Studio" : "LM Studio.exe",
    manages: false,
    ms: 5,
  };
  const missing = [
    absent("modelRunner", "Docker Model Runner", "http://127.0.0.1:12434"),
    absent("foundryLocal", "Foundry Local", "", "Quayside didn't find Foundry Local's foundry command, which says where it listens."),
    absent("aiLab", "Podman AI Lab", "http://127.0.0.1:10434"),
    absent("llamaCpp", "llama.cpp server", "http://127.0.0.1:8080"),
  ];
  if (is("empty")) return [absent("ollama", "Ollama", "http://127.0.0.1:11434"), absent("lmStudio", "LM Studio", "http://127.0.0.1:1234"), ...missing];
  return [ollama, missing[0], lmStudio, missing[1], missing[2], missing[3]];
}

let servers = initial();
const view = (): ModelsView => ({ servers, gpu: GPU, checkedMs: Date.now(), tookMs: is("empty") ? 612 : 41 });

const fail = (code: string, message: string) => Promise.reject({ code, message, detail: null });

/** The server a request names, as the backend checks it against the scan. */
function serverOf(ref: { provider: string; address: string }): Server | undefined {
  return servers.find((s) => s.provider === ref.provider && s.address === ref.address && s.state.kind === "running");
}

const REPLY = "A container image holds an app and everything it needs to run: its code, a runtime, libraries and settings, packed as read-only layers.";

/** How fast each model answers here, in tokens a second, and how long it takes to load. */
const SPEED: Record<string, [number, number]> = {
  "llama3.2:3b": [is("cpu") ? 14 : 78, 0],
  "qwen3:8b": [41, 2_400],
  "qwen3:30b": [9, 7_900],
  "qwen3:0.6b": [is("cpu") ? 36 : 152, 900],
  "qwen/qwen3-4b-2507": [64, 0],
  "google/gemma-3-12b": [27, 5_200],
};

function test(a: Record<string, unknown>): Promise<TestResult> {
  const server = serverOf(a.server as { provider: string; address: string });
  if (!server) return fail("invalidInput", "That model server isn't answering.");
  const m = server.models.find((x) => x.id === a.model);
  if (!m) return fail("command", `${server.name} doesn't have ${String(a.model)}.`);
  if (m.kind === "embedding") return fail("invalidInput", `${m.id} is an embedding model: it turns text into vectors and doesn't answer prompts.`);
  const send = sender<{ kind: "text"; text: string }>(a.onEvent);
  const [perSecond, loadMs] = SPEED[m.id] ?? [48, 1_200];
  const words = REPLY.split(/(?<= )/);
  const tokens = Math.round(words.length * 1.3);
  const firstTokenMs = loadMs + (m.loaded ? 160 : 240);
  return job<TestResult>(a.jobId as string, (resolve) => {
    let i = 0;
    let timer = window.setTimeout(function next() {
      // Batches arrive about every 100 ms, as the backend sends them.
      const batch = words.slice(i, i + 3).join("");
      i += 3;
      send({ kind: "text", text: batch });
      if (i < words.length) timer = window.setTimeout(next, 100);
      else {
        m.loaded ??= { context: 4096, until: minutesFromNow(5) };
        resolve({ prompt: "In one short sentence, what does a container image hold?", reply: REPLY, tokens, tokensPerSecond: perSecond, firstTokenMs, loadMs: loadMs || undefined, totalMs: firstTokenMs + Math.round((tokens / perSecond) * 1000), cutShort: false });
      }
    }, Math.min(firstTokenMs, 1_400));
    return () => window.clearTimeout(timer);
  });
}

/** A pull as Ollama reports it: the manifest, then each layer's bytes, then verifying. */
function pull(a: Record<string, unknown>): Promise<void> {
  const server = serverOf(a.server as { provider: string; address: string });
  if (!server) return fail("invalidInput", "That model server isn't answering.");
  if (!server.manages) return fail("unsupported", `${server.name} gets its own models. Quayside pulls into Ollama and Docker Model Runner.`);
  const name = String(a.model).trim();
  const tagged = name.includes(":") ? name : `${name}:latest`;
  const known = OLLAMA_LIBRARY[tagged] ?? OLLAMA_LIBRARY[name];
  const send = sender<PullProgress>(a.onProgress);
  if (!known) {
    return job<void>(a.jobId as string, (_resolve, reject) => {
      send({ layers: [], message: "Reading the manifest" });
      const t = window.setTimeout(() => reject({ code: "command", message: "Ollama's library has no model by that name. Check the name and tag on ollama.com/library.", detail: "pull model manifest: file does not exist" }), 500);
      return () => window.clearTimeout(t);
    });
  }
  const size = known.sizeBytes ?? 100 * MiB;
  const layers: PullProgress["layers"] = [
    { id: "a3de86cd1c13", phase: "downloading", currentBytes: 0, totalBytes: size },
    { id: "eb4402837c78", phase: "downloading", currentBytes: 0, totalBytes: 1_480 },
    { id: "d18a5cc71b84", phase: "downloading", currentBytes: 0, totalBytes: 11_338 },
    { id: "cff3f395ef37", phase: "downloading", currentBytes: 0, totalBytes: 120 },
  ];
  return job<void>(a.jobId as string, (resolve) => {
    let step = 0;
    const steps = 24;
    send({ layers: [], message: "Reading the manifest" });
    const timer = window.setInterval(() => {
      step += 1;
      for (const [i, l] of layers.entries()) {
        const share = i === 0 ? step / steps : Math.min(1, (step * 4) / steps);
        l.currentBytes = Math.round((l.totalBytes ?? 0) * share);
        l.phase = share >= 1 ? "done" : "downloading";
      }
      send({ layers: layers.map((l) => ({ ...l })), message: null });
      if (step >= steps) {
        window.clearInterval(timer);
        send({ layers: layers.map((l) => ({ ...l, phase: "done" })), message: "Pulled" });
        server.models = [...server.models.filter((m) => m.id !== tagged), model({ id: tagged, ...known })].sort((x, y) => x.id.localeCompare(y.id));
        resolve();
      }
    }, 160);
    return () => window.clearInterval(timer);
  });
}

function remove(a: Record<string, unknown>): Promise<ModelsView> | ModelsView {
  const server = serverOf(a.server as { provider: string; address: string });
  if (!server) return fail("invalidInput", "That model server isn't answering.");
  if (!server.manages) return fail("unsupported", "LM Studio removes its models from its My Models page.");
  if (!server.models.some((m) => m.id === a.model)) return fail("invalidInput", `${server.name} doesn't have ${String(a.model)}.`);
  server.models = server.models.filter((m) => m.id !== a.model);
  return view();
}

export const handlers: Record<string, Handler> = {
  models_scan: () => (is("error") ? fail("io", "Quayside couldn't read which programs listen on this computer's ports: Access is denied. (os error 5)") : view()),
  models_test: (a) => test(a),
  models_pull: (a) => pull(a),
  models_remove: (a) => remove(a),
};

// ───────────── The notes app (Compose models:) ─────────────

const NOTES_DIR = onMac || onLinux ? "/home/dev/src/notes" : "C:\\Users\\dev\\src\\notes";
const NOTES_FILE = onMac || onLinux ? `${NOTES_DIR}/compose.yaml` : `${NOTES_DIR}\\compose.yaml`;

const NOTES_COMPOSE = `# Notes with search: the api answers questions with a chat model and finds notes with an
# embedding model, under the variable names it reads. The web service uses no model.
name: notes

services:
  web:
    image: nginx:1.29-alpine
    ports: ["8090:80"]
    networks: [frontend, backend]
    depends_on: [api]
  api:
    build: ./api
    networks: [backend]
    models:
      chat:
        endpoint_var: CHAT_URL
        model_var: CHAT_MODEL
      embeddings:
        endpoint_var: EMBED_URL
        model_var: EMBED_MODEL

networks:
  frontend: {}
  backend: {}

models:
  chat:
    model: ai/qwen3:0.6B-Q4_K_M
    context_size: 8192
  embeddings:
    model: ai/all-minilm
    context_size: 512
`;

const NOTES_MODELS: AppModelInfo[] = [
  { key: "chat", model: "ai/qwen3:0.6B-Q4_K_M", usedBy: ["api"], servedBy: { kind: "ollama", service: "ollama", name: "qwen3:0.6b" }, contextSize: 8192 },
  { key: "embeddings", model: "ai/all-minilm", usedBy: ["api"], servedBy: { kind: "ollama", service: "ollama", name: "all-minilm" }, contextSize: 512 },
];

function notesApp(): AppModel {
  const container = (name: string, image: string, build: boolean, networks: string[], extra: Partial<AppModel["workloads"][number]["containers"][number]> = {}) => ({
    name,
    role: "main" as const,
    sidecarOf: null,
    containerId: null,
    containerName: `notes-${name}-1`,
    image,
    build,
    state: "running" as const,
    health: null,
    healthcheck: name === "ollama",
    exitCode: null,
    ports: [],
    networks,
    mounts: [],
    ...extra,
  });
  const workloads = [
    { name: "api", replicas: 1, containers: [container("api", "notes-api", true, ["backend"])] },
    {
      name: "ollama",
      replicas: 1,
      containers: [
        container("ollama", "docker.io/ollama/ollama:0.40.26", false, ["backend"], {
          health: "healthy",
          mounts: [{ kind: "volume", source: "quayside-ollama", volume: "quayside-ollama", target: "/root/.ollama", readOnly: false }],
        }),
      ],
    },
    {
      name: "web",
      replicas: 1,
      containers: [container("web", "nginx:1.29-alpine", false, ["frontend", "backend"], { ports: [{ hostIp: "0.0.0.0", hostPort: 8090, containerPort: 80, protocol: "tcp" }] })],
    },
  ];
  return {
    name: "notes",
    provider: "compose",
    file: NOTES_FILE,
    dir: NOTES_DIR,
    workloads,
    networks: [
      { key: "frontend", name: "notes_frontend", external: false, internal: false },
      { key: "backend", name: "notes_backend", external: false, internal: false },
    ],
    volumes: [],
    endpoints: [{ workload: "web", hostIp: "0.0.0.0", hostPort: 8090, containerPort: 80, protocol: "tcp" }],
    edges: [
      { from: "api", to: "web", kind: "dependsOn", condition: null },
      { from: "web", to: "frontend", kind: "network", condition: null },
      { from: "api", to: "backend", kind: "network", condition: null },
    ],
    status: { phase: "up", longRunning: 3, longRunningUp: 3, inits: 0, initsDone: 0, detail: null },
    running: 3,
    openedMs: Date.now() - 2 * 86_400_000,
    missing: false,
    watch: { workloads: [], issues: [] },
    models: NOTES_MODELS,
  };
}

function notesProject(): ComposeProject {
  const net = (key: string) => ({ key, aliases: [] });
  const sep = onMac || onLinux ? "/" : "\\";
  return {
    name: "notes",
    dir: NOTES_DIR,
    file: NOTES_FILE,
    services: [
      {
        name: "api",
        image: null,
        build: { context: `${NOTES_DIR}${sep}api`, dockerfile: null, args: [], target: null },
        ports: [],
        mounts: [],
        networks: [net("backend")],
        dependsOn: [],
        environment: [],
        healthcheck: null,
        networkMode: null,
      },
      {
        name: "web",
        image: "nginx:1.29-alpine",
        build: null,
        ports: [{ hostIp: null, host: 8090, container: 80, protocol: "tcp" }],
        mounts: [],
        networks: [net("frontend"), net("backend")],
        dependsOn: [{ service: "api", condition: "service_started" }],
        environment: [],
        healthcheck: null,
        networkMode: null,
      },
    ],
    networks: [
      { key: "frontend", name: "notes_frontend", external: false },
      { key: "backend", name: "notes_backend", external: false },
    ],
    volumes: [],
    skipped: [],
    profiles: [],
    activeProfiles: [],
    files: [NOTES_FILE],
    warnings: [],
    source: NOTES_COMPOSE,
  };
}

export const apps: FeatureApp[] = [{ file: NOTES_FILE, app: () => (flagOn("local-models") ? notesApp() : null), project: notesProject }];
