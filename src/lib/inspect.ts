/** Turns Docker- or Podman-shaped `inspect` JSON into the facts people actually look for. */

export interface EnvEntry {
  key: string;
  value: string;
  sensitive: boolean;
}

export interface MountEntry {
  type: string;
  source: string;
  /** Named volume, when the mount is one. */
  volume: string | null;
  destination: string;
  readOnly: boolean;
}

export interface NetworkEntry {
  name: string;
  ip: string | null;
  gateway: string | null;
  mac: string | null;
  aliases: string[];
}

export interface ContainerSummary {
  command: string | null;
  workingDir: string | null;
  user: string | null;
  restartPolicy: string;
  restartCount: number;
  startedAt: string | null;
  finishedAt: string | null;
  exitCode: number | null;
  cpus: number | null;
  memoryBytes: number | null;
  healthcheck: string | null;
  env: EnvEntry[];
  mounts: MountEntry[];
  networks: NetworkEntry[];
  labels: { key: string; value: string }[];
}

type Obj = Record<string, unknown>;

const obj = (v: unknown): Obj => (v && typeof v === "object" && !Array.isArray(v) ? (v as Obj) : {});
const str = (v: unknown): string | null => (typeof v === "string" && v.trim() !== "" ? v : null);
const num = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);
const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : typeof v === "string" ? [v] : []);

const SENSITIVE = /(pass(word|wd)?|secret|token|api[_-]?key|private[_-]?key|credential|auth)/i;

/** Go's zero time means "never". */
function time(v: unknown): string | null {
  const s = str(v);
  return s && !s.startsWith("0001-01-01") ? s : null;
}

function quote(arg: string) {
  return /^[\w@%+=:,./-]+$/.test(arg) ? arg : `"${arg.replace(/(["\\$`])/g, "\\$1")}"`;
}

export function summarizeContainer(raw: unknown): ContainerSummary {
  const root = obj(raw);
  const config = obj(root.Config);
  const host = obj(root.HostConfig);
  const state = obj(root.State);
  const restart = obj(host.RestartPolicy);

  const argv = [...strings(config.Entrypoint), ...strings(config.Cmd)];
  const nano = num(host.NanoCpus);
  const quota = num(host.CpuQuota);
  const period = num(host.CpuPeriod) ?? 100_000;
  const cpus = nano ? nano / 1e9 : quota && quota > 0 ? quota / period : null;
  const memory = num(host.Memory);

  const health = obj(config.Healthcheck);
  const test = strings(health.Test);
  const healthcheck = test.length === 0 || test[0] === "NONE" ? null : test[0] === "CMD-SHELL" ? test.slice(1).join(" ") : test.slice(test[0] === "CMD" ? 1 : 0).map(quote).join(" ");

  const env = strings(config.Env)
    .map((line) => {
      const i = line.indexOf("=");
      const key = i === -1 ? line : line.slice(0, i);
      return { key, value: i === -1 ? "" : line.slice(i + 1), sensitive: SENSITIVE.test(key) };
    })
    .sort((a, b) => a.key.localeCompare(b.key));

  const mounts = (Array.isArray(root.Mounts) ? root.Mounts : []).map((m) => {
    const mount = obj(m);
    const type = str(mount.Type) ?? "bind";
    const name = str(mount.Name);
    return {
      type,
      source: str(mount.Source) ?? name ?? "",
      volume: type === "volume" ? name : null,
      destination: str(mount.Destination) ?? "",
      readOnly: mount.RW === false || mount.ReadWrite === false || (typeof mount.Mode === "string" && /\bro\b/.test(mount.Mode)),
    };
  });

  const networks = Object.entries(obj(obj(root.NetworkSettings).Networks)).map(([name, value]) => {
    const n = obj(value);
    const prefix = num(n.IPPrefixLen);
    const ip = str(n.IPAddress);
    return {
      name,
      ip: ip ? (prefix ? `${ip}/${prefix}` : ip) : null,
      gateway: str(n.Gateway),
      mac: str(n.MacAddress),
      aliases: strings(n.Aliases),
    };
  });

  const labelSource = Object.keys(obj(config.Labels)).length ? obj(config.Labels) : obj(root.Labels);
  const labels = Object.entries(labelSource)
    .map(([key, value]) => ({ key, value: String(value ?? "") }))
    .sort((a, b) => a.key.localeCompare(b.key));

  return {
    command: argv.length ? argv.map(quote).join(" ") : null,
    workingDir: str(config.WorkingDir),
    user: str(config.User),
    restartPolicy: str(restart.Name) ?? "no",
    restartCount: num(root.RestartCount) ?? 0,
    startedAt: time(state.StartedAt),
    finishedAt: time(state.FinishedAt),
    exitCode: num(state.ExitCode),
    cpus,
    memoryBytes: memory && memory > 0 ? memory : null,
    healthcheck,
    env,
    mounts,
    networks,
    labels,
  };
}

export const restartPolicyLabel: Record<string, string> = {
  no: "Never restart",
  "": "Never restart",
  always: "Always restart",
  "unless-stopped": "Restart unless stopped",
  "on-failure": "Restart on failure",
};

export interface ImageSummary {
  id: string;
  tags: string[];
  digest: string | null;
  platform: string | null;
  createdAt: string | null;
  sizeBytes: number | null;
  entrypoint: string | null;
  command: string | null;
  workingDir: string | null;
  user: string | null;
  exposedPorts: string[];
  volumes: string[];
  env: EnvEntry[];
  labels: { key: string; value: string }[];
  layers: string[];
  description: string | null;
  version: string | null;
  source: string | null;
  authors: string | null;
  baseImage: string | null;
  license: string | null;
}

export function summarizeImage(raw: unknown): ImageSummary {
  const root = obj(raw);
  const config = obj(root.Config);
  const labels = Object.entries(obj(config.Labels))
    .map(([key, value]) => ({ key, value: String(value ?? "").trim() }))
    .sort((a, b) => a.key.localeCompare(b.key));
  const label = (...keys: string[]) => keys.map((k) => labels.find((l) => l.key === k)?.value).find((v) => v) ?? null;
  const url = label("org.opencontainers.image.source", "org.opencontainers.image.url");
  const arch = str(root.Architecture);
  const variant = str(root.Variant);
  const argvText = (v: unknown) => {
    const a = strings(v);
    return a.length ? a.map(quote).join(" ") : null;
  };
  return {
    id: str(root.Id) ?? "",
    tags: strings(root.RepoTags),
    digest: strings(root.RepoDigests)[0]?.split("@")[1] ?? null,
    platform: str(root.Os) && arch ? `${root.Os}/${arch}${variant ? `/${variant}` : ""}` : null,
    createdAt: time(root.Created),
    sizeBytes: num(root.Size),
    entrypoint: argvText(config.Entrypoint),
    command: argvText(config.Cmd),
    workingDir: str(config.WorkingDir),
    user: str(config.User),
    exposedPorts: Object.keys(obj(config.ExposedPorts)).sort((a, b) => parseInt(a) - parseInt(b)),
    volumes: Object.keys(obj(config.Volumes)),
    env: strings(config.Env)
      .map((line) => {
        const i = line.indexOf("=");
        const key = i === -1 ? line : line.slice(0, i);
        return { key, value: i === -1 ? "" : line.slice(i + 1), sensitive: SENSITIVE.test(key) };
      })
      .sort((a, b) => a.key.localeCompare(b.key)),
    labels,
    layers: strings(obj(root.RootFS).Layers),
    description: label("org.opencontainers.image.description", "description"),
    version: label("org.opencontainers.image.version", "version"),
    source: url && /^https?:\/\//.test(url) ? url : null,
    authors: label("org.opencontainers.image.authors", "maintainer"),
    baseImage: label("org.opencontainers.image.base.name"),
    license: label("org.opencontainers.image.licenses"),
  };
}
