import type { PortBinding, RunSpec } from "./api";
import { devicesFromInspect, gpusFromInspect } from "./gpuInspect";
import { t } from "./i18n";
import { isolatingRuntime } from "./isolation";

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
  /** The OCI runtime the engine started it with, when it says. */
  runtime: string | null;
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
    runtime: str(host.Runtime),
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
  get no() { return t("inspect.restartPolicy.never", "Never restart"); },
  get ""() { return t("inspect.restartPolicy.never", "Never restart"); },
  get always() { return t("inspect.restartPolicy.always", "Always restart"); },
  get "unless-stopped"() { return t("inspect.restartPolicy.unlessStopped", "Restart unless stopped"); },
  get "on-failure"() { return t("inspect.restartPolicy.onFailure", "Restart on failure"); },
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

/**
 * Rebuilds the settings a container was created with, so it can be recreated with edits. Values
 * the image already provides (its environment, command, user and working directory) are left
 * out, so the new container keeps following the image's defaults for them.
 */
export function specFromContainer(container: unknown, image: unknown, ports: PortBinding[]): RunSpec {
  const root = obj(container);
  const config = obj(root.Config);
  const host = obj(root.HostConfig);
  const imageConfig = obj(obj(image).Config);
  const summary = summarizeContainer(container);

  const imageEnv = new Set(strings(imageConfig.Env));
  const imageLabels = obj(imageConfig.Labels);
  const imageCmd = strings(imageConfig.Cmd).join("\u0000");
  const cmd = strings(config.Cmd);
  const networkMode = str(host.NetworkMode);

  const seen = new Set<string>();
  const gpus = gpusFromInspect(container);
  // Devices someone added, such as a serial port; a GPU's nodes come back with `gpus`.
  const devices = devicesFromInspect(container);
  // A Podman container in a pod publishes through the pod and shares its network; recreating keeps it in the pod.
  const pod = str(root.Pod);
  // Podman's file secrets, by name. Inspect leaves out the variable ones and custom paths.
  const secrets = (Array.isArray(config.Secrets) ? (config.Secrets as unknown[]) : []).flatMap((s) => {
    const name = str(obj(s).Name);
    return name ? [{ name, env: false, target: null }] : [];
  });
  // DirectX 12 brings WSL's libraries with it; recreating passes them again.
  const gpuMount = (target: string) => gpus.gpuDriver === "directx" && target === "/usr/lib/wsl";
  const publish = ports
    .filter((p) => p.containerPort > 0)
    .map((p) => ({ hostPort: p.hostPort, containerPort: p.containerPort, protocol: (p.protocol === "udp" ? "udp" : "tcp") as "tcp" | "udp" }))
    .filter((p) => {
      const key = `${p.hostPort}-${p.containerPort}-${p.protocol}`;
      if (seen.has(key)) return false;
      seen.add(key);
      return p.hostPort != null;
    });

  return {
    image: str(config.Image) ?? str(root.Image) ?? "",
    name: (str(root.Name) ?? "").replace(/^\//, "") || undefined,
    ports: pod ? [] : publish,
    env: strings(config.Env)
      .filter((line) => !imageEnv.has(line))
      .map((line) => {
        const i = line.indexOf("=");
        return { key: i === -1 ? line : line.slice(0, i), value: i === -1 ? "" : line.slice(i + 1) };
      }),
    volumes: summary.mounts.filter((m) => m.destination && !gpuMount(m.destination)).map((m) => ({ source: m.volume ?? m.source, target: m.destination, readOnly: m.readOnly })),
    command: cmd.length && cmd.join("\u0000") !== imageCmd ? cmd.map(quote).join(" ") : undefined,
    restart: (["no", "on-failure", "always", "unless-stopped"].includes(summary.restartPolicy) ? summary.restartPolicy : "no") as RunSpec["restart"],
    cpus: summary.cpus,
    memoryBytes: summary.memoryBytes,
    labels: summary.labels.filter((l) => imageLabels[l.key] !== l.value),
    network: !pod && networkMode && !["bridge", "default"].includes(networkMode) ? networkMode : null,
    user: str(config.User) && str(config.User) !== str(imageConfig.User) ? str(config.User) : null,
    workdir: str(config.WorkingDir) && str(config.WorkingDir) !== str(imageConfig.WorkingDir) ? str(config.WorkingDir) : null,
    runtime: isolatingRuntime(summary.runtime),
    ...gpus,
    ...(devices.length ? { devices } : {}),
    ...(pod ? { pod } : {}),
    ...(secrets.length ? { secrets } : {}),
    // A Windows container keeps its isolation when it's recreated.
    ...(host.Isolation === "process" || host.Isolation === "hyperv" ? { isolation: host.Isolation } : {}),
  };
}

export interface NetworkSummary {
  driver: string | null;
  subnets: { subnet: string; gateway: string | null }[];
  internal: boolean;
  ipv6: boolean;
  createdAt: string | null;
}

/** Reads Docker-shaped (`IPAM.Config`) or Podman-shaped (`subnets`) network inspect output. */
export function summarizeNetwork(raw: unknown): NetworkSummary {
  const root = obj(raw);
  const ipam = (Array.isArray(obj(root.IPAM).Config) ? (obj(root.IPAM).Config as unknown[]) : []).map((c) => ({ subnet: str(obj(c).Subnet) ?? "", gateway: str(obj(c).Gateway) }));
  const podman = (Array.isArray(root.subnets) ? (root.subnets as unknown[]) : []).map((c) => ({ subnet: str(obj(c).subnet) ?? "", gateway: str(obj(c).gateway) }));
  return {
    driver: str(root.Driver) ?? str(root.driver),
    subnets: [...ipam, ...podman].filter((s) => s.subnet),
    internal: root.Internal === true || root.internal === true,
    ipv6: root.EnableIPv6 === true || root.ipv6_enabled === true,
    createdAt: time(root.Created ?? root.created),
  };
}
