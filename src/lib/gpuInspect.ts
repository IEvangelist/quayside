import { isCdiName, type GpuDriver, type Gpus } from "./gpuSpec";

/** A container's GPUs and devices read from its inspect output, for its page. No React here: `inspect.ts` uses it. */

const obj = (v: unknown): Record<string, unknown> => (v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {});
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);

/**
 * A container's GPUs from its inspect output, as `from_inspect` in `engine/gpus.rs` reads it:
 * Docker's device requests, CDI devices (Podman keeps their names in its create command), then
 * WSL's `/dev/dxg` and `/dev/dri`. WSL Containers' inspect doesn't say; `useContainersGpus` does.
 */
export function gpusFromInspect(inspect: unknown): { gpus: Gpus; gpuDriver: GpuDriver | null } {
  const root = obj(inspect);
  const host = obj(root.HostConfig);
  const strings = (v: unknown) => list(v).map(String).filter(Boolean);
  const cdiGpus = (ids: string[]): Gpus => {
    const unique = [...new Set(ids)];
    return unique.length === 1 && unique[0].endsWith("=all") ? "all" : unique;
  };
  for (const request of list(host.DeviceRequests).map(obj)) {
    const ids = strings(request.DeviceIDs);
    if (request.Driver === "cdi" && ids.length) return { gpus: cdiGpus(ids), gpuDriver: "cdi" };
    const gpu = request.Driver === "nvidia" || list(request.Capabilities).some((set) => strings(set).includes("gpu"));
    if (!gpu) continue;
    const count = typeof request.Count === "number" ? request.Count : 0;
    return { gpus: ids.length ? ids : count > 0 ? count : "all", gpuDriver: "nvidia" };
  }
  const devices = list(host.Devices).map((d) => {
    const path = obj(d).PathOnHost;
    return typeof path === "string" ? path : "";
  });
  const created = strings(obj(root.Config).CreateCommand);
  const cdi = devices.filter(isCdiName);
  created.forEach((arg, i) => {
    const flag = created[i - 1];
    if ((flag === "--device" || flag === "--gpus") && isCdiName(arg)) cdi.push(arg);
    else if (flag === "--gpus" && arg === "all") cdi.push("nvidia.com/gpu=all");
    const inline = arg.match(/^--(?:device|gpus)=(.+)$/)?.[1];
    if (inline && isCdiName(inline)) cdi.push(inline);
  });
  if (cdi.length) return { gpus: cdiGpus(cdi), gpuDriver: "cdi" };
  const nvidia = devices.flatMap((d) => d.match(/^\/dev\/nvidia(\d+)$/)?.[1] ?? []);
  if (nvidia.length) return { gpus: nvidia, gpuDriver: "nvidia" };
  if (devices.includes("/dev/dxg")) return { gpus: "all", gpuDriver: "directx" };
  if (devices.some((d) => d === "/dev/dri" || d.startsWith("/dev/dri/"))) return { gpus: "all", gpuDriver: "dri" };
  return { gpus: null, gpuDriver: null };
}

/** A GPU's own device node or CDI name, which comes back with `gpus` rather than as a device someone added. */
export function isGpuDevice(path: string): boolean {
  return path === "/dev/dxg" || path === "/dev/dri" || path.startsWith("/dev/dri/") || path.startsWith("/dev/nvidia") || isCdiName(path);
}

/**
 * The devices someone gave a container, as the run spec writes them (`/dev/ttyUSB0`, or
 * `/dev/ttyUSB0:/dev/ttyACM0` when it's named differently inside), without its GPUs' nodes.
 */
export function devicesFromInspect(inspect: unknown): string[] {
  return list(obj(obj(inspect).HostConfig).Devices).flatMap((d) => {
    const m = obj(d);
    const host = typeof m.PathOnHost === "string" ? m.PathOnHost : "";
    if (!host || isGpuDevice(host)) return [];
    const inside = typeof m.PathInContainer === "string" && m.PathInContainer ? m.PathInContainer : host;
    const permissions = typeof m.CgroupPermissions === "string" ? m.CgroupPermissions : "";
    if (permissions && permissions !== "rwm") return [`${host}:${inside}:${permissions}`];
    return [inside === host ? host : `${host}:${inside}`];
  });
}
