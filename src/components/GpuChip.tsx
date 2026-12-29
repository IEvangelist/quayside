import { Gpu as GpuIcon } from "lucide-react";
import type { EngineKind } from "../lib/api";
import { chipTitle, useEngineGpus, type ContainerGpus } from "../lib/gpus";
import { useT } from "../lib/i18n";

/**
 * A chip on a container that has GPUs; its tooltip says which and what they give it. It has a file
 * of its own because the Containers list loads at startup and the rest of the GPU UI doesn't.
 */
export function GpuChip({ gpus, engine }: { gpus: ContainerGpus | undefined; engine: EngineKind }) {
  const t = useT();
  const status = useEngineGpus(gpus?.gpus != null ? engine : null);
  if (!gpus || gpus.gpus === null) return null;
  const title = chipTitle(gpus, status.data?.apis);
  return (
    <span className="gpu-chip" title={title}>
      <GpuIcon size={12} aria-hidden="true" />
      <span aria-hidden="true">{t("gpuChip.label", "GPU")}</span>
      <span className="visually-hidden">{title}</span>
    </span>
  );
}
