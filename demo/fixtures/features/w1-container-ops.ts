/**
 * Rename, duplicate, commit and export (docs/specs/w1-container-ops.md), answered from memory so
 * each one changes what the demo shows: a renamed container keeps its ID, a copy joins the list with
 * volumes of its own, a commit adds an image, and an export streams its bytes into Activity. The
 * export's save dialog answers with a Downloads path, as a person choosing one would.
 *
 * `?os=mac` has Apple's containers, which can't rename and keep no message or author on a commit.
 */
import type { EngineErrorPayload, EngineInfo } from "../../../src/lib/api";
import type { CommitSpec, DuplicatePlan, DuplicateRequest, ExportProgress, Kept, PlannedMount, PlannedPort } from "../../../src/lib/containerOps";
import { findImage, images } from "../images";
import { job, saveAnswers, sender, type Handler } from "../plumbing";
import { allDefs, containerId, containerList, defOf, engines, nameOf, onLinux, onMac, renameContainer, scenario, setState, volumes } from "../world";
import { ago, sha } from "../util";

const ID = "w1-container-ops";

export const scenarios = {
  [`${ID}-fail`]: "The engine refuses each of Rename, Duplicate, Commit and Export, so their errors show where each one reports them.",
};

const failing = scenario === `${ID}-fail`;

type Def = ReturnType<typeof allDefs>[number];
type Capability = EngineInfo["capabilities"][number];

// As src-tauri/src/engine/ops/mod.rs reports them.
for (const engine of engines) {
  const apple = engine.kind === "apple";
  const capabilities: Capability[] = [
    apple
      ? { feature: "containers.rename", support: "unsupported", reason: "Apple containers use their name as their ID, so it can't change. Duplicate the container with a new name instead." }
      : { feature: "containers.rename", support: "available" },
    { feature: "containers.duplicate", support: "available" },
    { feature: "containers.commit", support: "available" },
    apple
      ? {
          feature: "containers.commitDetails",
          support: "unsupported",
          reason: "Apple containers keep no message or author with a committed image, and take a snapshot of a running container instead of pausing it.",
        }
      : { feature: "containers.commitDetails", support: "available" },
    { feature: "containers.export", support: "available" },
  ];
  engine.capabilities.push(...capabilities);
}

const refusal = (code: EngineErrorPayload["code"], message: string): EngineErrorPayload => ({ code, message, detail: null });

function find(id: string): Def {
  const def = defOf(id);
  if (!def) throw refusal("command", `Error: No such container: ${id}`);
  return def;
}

const NAME = /^[A-Za-z0-9][A-Za-z0-9_.-]*$/;

/** `<name>-copy`, then `-copy-2` and on, as `free_name` picks them. */
function freeName(base: string, taken: Set<string>) {
  const root = base.replace(/-copy$/, "");
  for (let n = 1; n < 1000; n++) {
    const name = n === 1 ? `${root}-copy` : `${root}-copy-${n}`;
    if (!taken.has(name)) return name;
  }
  return `${root}-copy-${taken.size + 1}`;
}

/** A volume of the copy's own, named as `volume_name` names it. */
function volumeName(copy: string, volume: string, original: string, app: string | null, taken: Set<string>) {
  const rest = volume.startsWith(original) && /^(?:[-_]|$)/.test(volume.slice(original.length)) ? volume.slice(original.length) : null;
  const short = app && volume.startsWith(`${app}_`) ? volume.slice(app.length + 1) : null;
  const base = rest !== null ? `${copy}${rest}` : short ? `${copy}-${short}` : `${copy}-${volume}`;
  for (let n = 1; n < 1000; n++) {
    const name = n === 1 ? base : `${base}-${n}`;
    if (!taken.has(name)) return name;
  }
  return base;
}

function kept(def: Def): Kept[] {
  const list: Kept[] = [{ key: "image", value: def.image }];
  if (def.env.length) list.push({ key: "env", value: String(def.env.length) });
  if (def.user) list.push({ key: "user", value: def.user });
  if (def.workdir) list.push({ key: "workdir", value: def.workdir });
  if (def.healthcheck) list.push({ key: "health", value: def.healthcheck.slice(1).join(" ") });
  if (def.restart !== "no") list.push({ key: "restart", value: def.restart });
  if (def.cpus) list.push({ key: "cpus", value: String(def.cpus) });
  if (def.memory) list.push({ key: "memory", value: String(def.memory) });
  return list;
}

function plan(id: string): DuplicatePlan {
  const def = find(id);
  const name = nameOf(def);
  const list = containerList();
  const copy = freeName(name, new Set(list.map((c) => c.name)));
  const used = new Set(list.flatMap((c) => c.ports.map((p) => p.hostPort).filter((p): p is number => p != null)));
  const ports: PlannedPort[] = def.ports.map((p) => {
    let suggested: number | null = null;
    for (let n = (p.hostPort ?? 0) + 1; p.hostPort && n <= Math.min(65535, p.hostPort + 200); n++) {
      if (!used.has(n)) {
        suggested = n;
        used.add(n);
        break;
      }
    }
    return { containerPort: p.containerPort, protocol: p.protocol, hostIp: p.hostIp === "0.0.0.0" ? null : p.hostIp, hostPort: p.hostPort, suggested };
  });
  const taken = new Set(volumes.map((v) => v.name));
  const mounts: PlannedMount[] = def.mounts.map((m) => {
    if (m.type === "bind") return { kind: "bind", source: m.source, target: m.target, readOnly: !m.rw, newName: null };
    const source = m.name ?? m.source;
    const newName = volumeName(copy, source, name, def.project, taken);
    taken.add(newName);
    return { kind: "volume", source, target: m.target, readOnly: !m.rw, newName };
  });
  const leftOut: string[] = [];
  if (def.service) leftOut.push(`Network aliases (${def.service}): those names stay with ${name}, so traffic for them doesn't reach the copy.`);
  if (def.project) leftOut.push("Compose's labels: the copy is a container of its own, outside the app.");
  return {
    source: name,
    image: def.image,
    name: copy,
    running: containerList().find((c) => c.name === name)?.state === "running",
    app: def.project,
    ports,
    mounts,
    networks: def.networks.filter((n) => n !== "bridge"),
    kept: kept(def),
    leftOut,
  };
}

/** The copy, as a container of its own: the original's settings with the ports, volumes and name asked for. */
function duplicate(id: string, request: DuplicateRequest, log: (line: string) => void): string {
  const def = find(id);
  const list = containerList();
  if (!NAME.test(request.name)) throw refusal("invalidInput", `${request.name} isn't a container name. Start with a letter or number, then use letters, numbers, _ . and -.`);
  if (list.some((c) => c.name === request.name)) throw refusal("invalidInput", `A container named ${request.name} already exists. Choose another name.`);
  const mounts = def.mounts.map((m) => {
    const choice = m.type === "volume" ? request.volumes.find((v) => v.target === m.target) : undefined;
    if (!choice || choice.mode === "share" || !choice.name) return m;
    if (choice.mode === "copy") log(`Copied 214 files and folders into ${choice.name}`);
    volumes.push({ name: choice.name, driver: "local", mountpoint: `/var/lib/docker/volumes/${choice.name}/_data`, createdAt: ago(0) });
    return { ...m, name: choice.name, source: `/var/lib/docker/volumes/${choice.name}/_data` };
  });
  const copy: Def = {
    ...def,
    name: request.name,
    project: null,
    service: null,
    state: "created",
    upFor: 0,
    createdAgo: 0,
    ports: def.ports.map((p) => ({ ...p, hostPort: request.ports.find((c) => c.containerPort === p.containerPort && c.protocol === p.protocol)?.hostPort ?? null })),
    mounts,
    networks: [...def.networks],
    ips: Object.fromEntries(Object.entries(def.ips).map(([network, ip]) => [network, ip.replace(/\d+$/, (n) => String(Number(n) + 10))])),
  };
  allDefs().push(copy);
  setState(request.name, request.start ? "running" : "created");
  return containerId(request.name);
}

/** A new image from the container: its image's layers and one more with what changed inside it. */
function commit(def: Def, spec: CommitSpec): string {
  const base = findImage(def.image) ?? images[0];
  const ref = spec.reference.replace(/^docker\.io\/(library\/)?/, "");
  const at = ref.lastIndexOf(":");
  const [repository, tag] = at > ref.lastIndexOf("/") ? [ref.slice(0, at), ref.slice(at + 1)] : [ref, "latest"];
  const reference = `${repository}:${tag}`;
  // The name moves to the new image; the old one keeps its ID.
  for (const image of images) {
    if (image.reference === reference) {
      image.reference = null;
      image.def = { ...image.def, repository: null, tag: null };
    }
  }
  const files = [
    { path: "/root/.ash_history", size: 412, mode: 0o600 },
    { path: "/tmp/notes.txt", size: 2_180, mode: 0o644 },
  ];
  const step = { instruction: spec.message ?? `Committed from ${nameOf(def)}`, files };
  const layer = { step: base.def.steps.length, diffId: sha(`commit-layer:${reference}`), files, size: 3_104 };
  images.push({
    ...base,
    def: { ...base.def, repository, tag, seed: `commit:${reference}`, createdAgo: 0, registry: false, steps: [...base.def.steps, step] },
    id: sha(`commit:${reference}:${base.id}`),
    reference,
    layers: [...base.layers, layer],
    size: base.size + layer.size,
    created: ago(0),
  });
  return images[images.length - 1].id;
}

/** Where a person would save an export: their Downloads folder. */
function downloads(file: string) {
  return onMac ? `/Users/dev/Downloads/${file}` : onLinux ? `/home/dev/Downloads/${file}` : `C:\\Users\\dev\\Downloads\\${file}`;
}

saveAnswers.push((options) =>
  typeof options.title === "string" && /^Export .+'s Files$/.test(options.title) && typeof options.defaultPath === "string" ? downloads(options.defaultPath) : undefined,
);

/** An export's size: the image's files and what the container wrote. Apple's engine doesn't say. */
const exportSize = (def: Def) => (findImage(def.image)?.size ?? 80_000_000) + 4_300_000;

export const handlers: Record<string, Handler> = {
  container_rename: (a) => {
    const def = find(a.id);
    const name = String(a.name ?? "").trim();
    if (!NAME.test(name)) throw refusal("invalidInput", "Start the name with a letter or number, then use letters, numbers, _ . and - only.");
    if (failing) {
      throw refusal("command", `Error response from daemon: Conflict. The container name "/${name}" is already in use by container "4d1c9e0b7a62". You have to remove (or rename) that container to be able to reuse that name.`);
    }
    if (containerList().some((c) => c.name === name && c.id !== containerId(def.name))) throw refusal("invalidInput", `A container named ${name} already exists. Choose another name.`);
    return new Promise((resolve) =>
      setTimeout(() => {
        renameContainer(a.id, name);
        resolve(null);
      }, 250),
    );
  },

  container_duplicate_plan: (a) =>
    new Promise((resolve, reject) =>
      setTimeout(() => (failing ? reject(refusal("timeout", "Docker Engine didn't answer within 30 seconds. Check that it's running, then try again.")) : resolve(plan(a.id))), 350),
    ),

  container_duplicate: (a) => {
    const send = sender<string>(a.onOutput);
    const request = a.request as DuplicateRequest;
    const mounts = find(a.id).mounts;
    const steps: (() => void)[] = [
      ...request.volumes
        .filter((v) => v.mode !== "share")
        .map((v) => () => send(v.mode === "copy" ? `Copying ${mounts.find((m) => m.target === v.target)?.name} into ${v.name}…` : `Creating ${v.name}…`)),
      () => send(`Creating ${request.name}…`),
      ...(request.start ? [() => send(`Starting ${request.name}…`)] : []),
    ];
    return job<string>(a.jobId, (resolve, reject) => {
      let i = 0;
      const timer = window.setInterval(() => {
        if (failing && i === steps.length - 1) {
          window.clearInterval(timer);
          reject(
            refusal(
              "command",
              `Error response from daemon: driver failed programming external connectivity on endpoint ${request.name}: Bind for 0.0.0.0:${request.ports[0]?.hostPort ?? 8080} failed: port is already allocated`,
            ),
          );
        } else if (i < steps.length) steps[i++]();
        else {
          window.clearInterval(timer);
          try {
            resolve(duplicate(a.id, request, send));
          } catch (e) {
            reject(e as EngineErrorPayload);
          }
        }
      }, 450);
      return () => window.clearInterval(timer);
    });
  },

  container_commit: (a) => {
    const send = sender<string>(a.onOutput);
    const def = find(a.id);
    const spec = a.spec as CommitSpec;
    return job<string>(a.jobId, (resolve, reject) => {
      const lines = [spec.pause ? `Pausing ${nameOf(def)} while its files are saved…` : `Saving ${nameOf(def)}'s files…`, "Writing the image…"];
      let i = 0;
      const timer = window.setInterval(() => {
        if (i < lines.length) send(lines[i++]);
        else {
          window.clearInterval(timer);
          if (failing) reject(refusal("command", "Error response from daemon: write /var/lib/docker/overlay2/l/QX4B2DYWJ6Z5/diff: no space left on device"));
          else {
            const id = commit(def, spec);
            send(id);
            resolve(id);
          }
        }
      }, 400);
      return () => window.clearInterval(timer);
    });
  },

  container_export: (a) => {
    const send = sender<ExportProgress>(a.onProgress);
    const def = find(a.id);
    const apple = engines.find((e) => e.kind === a.engine)?.kind === "apple";
    const total = exportSize(def);
    const written = Math.round(total * 0.987);
    const ticks = 16;
    return job<number>(a.jobId, (resolve, reject) => {
      let i = 0;
      send({ bytes: 0, total: null });
      const timer = window.setInterval(() => {
        i += 1;
        if (failing && i === 6) {
          window.clearInterval(timer);
          reject(refusal("io", `Quayside couldn't write ${a.path}: There is not enough space on the disk. (os error 112)`));
          return;
        }
        const bytes = Math.round((written * Math.min(i, ticks)) / ticks);
        send({ bytes, total: apple ? null : total });
        if (i >= ticks) {
          window.clearInterval(timer);
          resolve(bytes);
        }
      }, 250);
      return () => window.clearInterval(timer);
    });
  },
};
