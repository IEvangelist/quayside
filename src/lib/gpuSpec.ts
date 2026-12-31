/** A container's GPUs as its run spec says them. No React here: `gpuInspect.ts` reads them from inspect output for `inspect.ts`. */

export type GpuDriver = "nvidia" | "cdi" | "directx" | "dri";
/** No GPU, every GPU, a number of them, or the ones named (indexes, UUIDs or CDI names). */
export type Gpus = null | "all" | number | string[];

/** Whether `value` names a CDI device: `vendor.com/class=name`. */
export function isCdiName(value: string): boolean {
  const at = value.indexOf("=");
  if (at <= 0 || value.startsWith("/")) return false;
  const kind = value.slice(0, at);
  const slash = kind.indexOf("/");
  return slash > 0 && kind.slice(0, slash).includes(".") && slash < kind.length - 1 && at < value.length - 1;
}
