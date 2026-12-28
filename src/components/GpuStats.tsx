import { Gpu as GpuIcon, TriangleExclamationPoint } from "lucide-react";
import { toEngineError, type Container, type EngineKind } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatPercent } from "../lib/format";
import {
  formatGpuMemory,
  GPU_SAMPLE_INTERVAL,
  gpuReach,
  gpusLabel,
  gpusPhrase,
  sampleIds,
  useContainersGpus,
  useEngineGpus,
  useGpuHistory,
  useGpuHost,
  useGpuSample,
  type ContainerGpus,
  type GpuReading,
} from "../lib/gpus";
import { platform } from "../lib/platform";
import { Chart } from "./Inspect";

/** "Every GPU · CUDA and DirectX 12", for the container's fact tile. */
export function GpuFact({ gpus, engine }: { gpus: ContainerGpus; engine: EngineKind }) {
  const status = useEngineGpus(engine);
  return (
    <>
      {gpusLabel(gpus.gpus)} · {gpuReach(gpus, status.data?.apis)}
    </>
  );
}

/** Where to see GPU use without NVIDIA's driver. */
const elsewhere: Record<typeof platform, string> = {
  windows: "Task Manager shows it under Performance > GPU.",
  macos: "Activity Monitor shows it under Window > GPU History.",
  linux: "Tools such as radeontop and intel_gpu_top show it.",
};

function GpuCharts({ reading }: { reading: GpuReading }) {
  const history = useGpuHistory(reading);
  const memoryNote = reading.memoryTotalBytes ? `of ${formatGpuMemory(reading.memoryTotalBytes)}` : undefined;
  const facts = [reading.temperatureC != null ? `${Math.round(reading.temperatureC)}\u00a0°C` : null, reading.powerW != null ? `${Math.round(reading.powerW)}\u00a0W` : null].filter(Boolean).join(" · ");
  return (
    <>
      <Chart
        label={`GPU ${reading.index} use`}
        value={formatPercent(reading.utilization)}
        samples={history.map((p) => p.utilization)}
        max={100}
        ceiling={100}
        note={facts ? `${reading.name} · ${facts}` : reading.name}
        formatScale={formatPercent}
      />
      <Chart
        label={`GPU ${reading.index} memory`}
        value={formatGpuMemory(reading.memoryUsedBytes)}
        samples={history.map((p) => p.memory)}
        max={reading.memoryTotalBytes ?? undefined}
        ceiling={reading.memoryTotalBytes ?? undefined}
        note={memoryNote}
        formatScale={formatGpuMemory}
      />
    </>
  );
}

/**
 * GPU use on a container's Stats tab: every 2 seconds while the tab is open, through `nvidia-smi`.
 * Without NVIDIA's driver it says where to look instead. A GPU's use is the whole GPU's, shared
 * with anything else using it.
 */
export function GpuStats({ container }: { container: Container }) {
  const engine = useActiveKind();
  const find = useContainersGpus([container.id]);
  const gpus = find(container.id);
  const has = gpus?.gpus != null;
  const host = useGpuHost(has);
  const status = useEngineGpus(has ? engine : null);
  const nvidia = !!host.data?.gpus.some((g) => g.vendor === "nvidia");
  const sample = useGpuSample(sampleIds(gpus), has && nvidia && container.state === "running");
  if (!gpus || !has || !host.data) return null;
  const how = `${container.name} has ${gpusPhrase(gpus.gpus)}, with ${gpuReach(gpus, status.data?.apis)}.`;
  if (!nvidia) {
    const names = host.data.gpus.map((g) => `the ${g.name}`);
    const which = names.length ? names.join(" and ") : "this computer's GPU";
    return (
      <section className="gpu-stats" aria-label="GPU use">
        <p className="gpu-stats-note">
          <GpuIcon size={14} aria-hidden="true" />
          <span>
            {how} Quayside reads GPU use with nvidia-smi, which only NVIDIA's driver has, so it can't show how busy {which} is. {elsewhere[platform]}
          </span>
        </p>
      </section>
    );
  }
  const readings = sample.data?.gpus ?? [];
  return (
    <section className="gpu-stats" aria-label="GPU use">
      {sample.data?.unavailable ? (
        <p className="gpu-stats-note">
          <TriangleExclamationPoint size={14} aria-hidden="true" />
          <span>{sample.data.unavailable}</span>
        </p>
      ) : sample.isError ? (
        <p className="gpu-stats-note">
          <TriangleExclamationPoint size={14} aria-hidden="true" />
          <span>Quayside couldn't read GPU use: {toEngineError(sample.error).message}</span>
        </p>
      ) : (
        <div className="charts">
          {readings.map((r) => (
            <GpuCharts key={r.uuid ?? r.index} reading={r} />
          ))}
        </div>
      )}
      <p className="subtle gpu-stats-caption">
        {how} GPU use is the whole GPU's, shared with anything else using it, sampled every {GPU_SAMPLE_INTERVAL / 1000} seconds while this tab is open.
      </p>
    </section>
  );
}
