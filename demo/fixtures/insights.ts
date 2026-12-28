/** Insights for the demo: what the backend's detectors would say about the demo world. */
import type { EngineKind } from "../../src/lib/api";
import type { Insight } from "../../src/lib/insights";
import { pipeInsights } from "./features/sec-dockerapi-pipe";
import { pullInsight } from "./features/w1-proxy-engines";
import { logAlertInsights } from "./features/w2-log-queries";
import { wslInsights } from "./features/w2-wsl-doctor";
import { energyInsights } from "./features/w3-energy";

type Observed = {
  containers?: { id: string; name: string; image: string; state: string; status: string }[];
  disk?: { kind: string; reclaimableBytes: number | null }[] | null;
};

const GB = 1024 ** 3;

export function demoInsights(engine: EngineKind, observed: Observed | undefined): Insight[] {
  const containers = observed?.containers ?? [];
  const out: Insight[] = [];
  const worker = containers.find((c) => c.name === "shop-worker-1" && c.state === "running");
  if (worker) {
    out.push({
      id: "memoryGrowing:shop-worker-1",
      kind: "memoryGrowing",
      severity: "warning",
      subject: { kind: "container", id: worker.id, name: worker.name },
      title: "shop-worker-1's memory keeps growing",
      detail: "It grew from 142 MB to 388 MB over 24 minutes, about 10 MB a minute, without settling.",
      recommendation: "This looks like a leak or a cache with no bound. Check the app's caches, buffers and connection pools, and set a memory limit so it can't take the whole engine down.",
      evidence: ["Memory 142 MB → 388 MB over 24 minutes (49 samples)", "Rose in 46 of 48 intervals", "Memory it can use: 7.7 GB"],
      action: { kind: "open", href: `/containers/${encodeURIComponent(worker.id)}?tab=stats`, label: "Open Stats" },
    });
  }
  for (const c of containers) {
    const code = Number(/^Exited \((-?\d+)\)/i.exec(c.status)?.[1] ?? 0);
    if (c.state !== "exited" || !code || code === 143 || code === 130) continue;
    out.push({
      id: `crashed:${c.name}`,
      kind: "crashed",
      severity: "problem",
      subject: { kind: "container", id: c.id, name: c.name },
      title: `${c.name} stopped with exit code ${code}`,
      detail: `Exit code ${code} usually means an error in the application itself. Its status: ${c.status}.`,
      recommendation: "Read its last log lines for the error, fix it, then start it again.",
      evidence: [`Exit code: ${code}`, `Status: ${c.status}`, `Image: ${c.image}`],
      action: { kind: "open", href: `/containers/${encodeURIComponent(c.id)}?tab=logs`, label: "View Logs" },
    });
  }
  const cache = observed?.disk?.find((d) => d.kind === "buildCache")?.reclaimableBytes ?? 0;
  // Only Docker Engine reports a build cache; WSL Containers and Podman have no such row.
  if (engine === "docker" && cache >= GB) {
    out.push({
      id: "buildCache",
      kind: "buildCache",
      severity: "info",
      subject: { kind: "engine", id: "", name: "Docker Engine" },
      title: `The build cache holds ${(cache / GB).toFixed(1)} GB you can clear`,
      detail: "The engine keeps layers from earlier builds to speed up the next one. Most of it isn't used by any image now.",
      recommendation: "Clear it if you need the space. The next build of each image takes longer while the cache fills again.",
      evidence: [`Build cache: ${(cache / GB).toFixed(1)} GB reclaimable`],
      action: { kind: "prune", target: "buildCache" },
    });
  }
  const pull = pullInsight(engine);
  if (pull) out.push(pull);
  out.push(...logAlertInsights(engine));
  out.push(...wslInsights(engine));
  out.push(...pipeInsights());
  out.push(...energyInsights());
  const rank = { problem: 2, warning: 1, info: 0 };
  return out.sort((a, b) => rank[b.severity] - rank[a.severity]);
}
