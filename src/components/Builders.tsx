import { useQuery } from "@tanstack/react-query";
import { Circle, CircleCheck, CircleX, Eraser, Hammer, HardDrive, LoaderCircle } from "lucide-react";
import { api, supportOf, type Builder } from "../lib/api";
import { useEngine } from "../lib/engine";
import { formatBytes, pluralize } from "../lib/format";
import { useDiskUsage, usePrune } from "../lib/queries";
import { useUi } from "../lib/ui";
import { Lamp, type LampSpec } from "./status";
import { Button, SkeletonRows } from "./ui";

export function builderLamp(status: string): LampSpec {
  switch (status) {
    case "running":
      return { tone: "ok", label: "Running", icon: CircleCheck };
    case "booting":
      return { tone: "info", label: "Starting", icon: LoaderCircle, spin: true };
    case "error":
      return { tone: "danger", label: "Unreachable", icon: CircleX };
    case "stopped":
      return { tone: "idle", label: "Stopped", icon: Circle };
    default:
      return { tone: "idle", label: "Inactive", icon: Circle };
  }
}

/** What a builder is, in one line: its driver, BuildKit version and node count. */
export function builderDetail(b: Builder): string {
  return [b.driver && `${b.driver} driver`, b.buildkit && `BuildKit ${b.buildkit}`, b.nodes > 1 && pluralize(b.nodes, "node")].filter(Boolean).join(" · ");
}

/** The engine's BuildKit builders from `docker buildx ls`, and its build cache with Clear Cache, under the build history. */
export function Builders() {
  const { activeInfo } = useEngine();
  const engine = activeInfo?.kind;
  const support = supportOf(activeInfo, "builds.cache");
  const available = support?.support === "available";
  const builders = useQuery({ queryKey: [engine, "builders"], queryFn: () => api.buildxBuilders(engine!), enabled: !!engine && available, staleTime: 30_000, retry: false });
  const usage = useDiskUsage();
  const cache = usage.data?.categories.find((c) => c.kind === "buildCache");
  const prune = usePrune("buildCache");
  const { confirm } = useUi();
  if (!engine || !support) return null;

  const clear = async () => {
    const ok = await confirm({ title: "Clear the build cache?", body: "Cached build steps are deleted, so your next builds run every step again.", confirmLabel: "Clear Cache" });
    if (ok) prune.mutate();
  };

  return (
    <section className="builders" aria-labelledby="builders-title">
      <h2 id="builders-title">Builders</h2>
      {support.support === "unsupported" ? (
        <p className="subtle">{support.reason}</p>
      ) : builders.isPending ? (
        <SkeletonRows rows={2} label="Finding builders" />
      ) : (
        <ul className="storage-rows">
          {builders.error ? (
            <li className="storage-row">
              <span className="subtle">Couldn't list builders: {builders.error.message}</span>
            </li>
          ) : (
            builders.data.map((b) => (
              <li key={b.name} className="storage-row">
                <span className="fact-icon" aria-hidden="true">
                  <Hammer size={16} />
                </span>
                <span className="storage-row-text">
                  <span className="storage-row-title">
                    <span className="mono" translate="no">
                      {b.name}
                    </span>
                    {b.current && <span className="tag builder-tag">In use</span>}
                  </span>
                  {builderDetail(b) && <span className="subtle">{builderDetail(b)}</span>}
                  {b.platforms.length > 0 && (
                    <span className="subtle mono builder-platforms" translate="no">
                      {b.platforms.join(", ")}
                    </span>
                  )}
                  {b.error && <span className="subtle builder-platforms">{b.error}</span>}
                </span>
                <span className="storage-row-size">
                  <Lamp spec={builderLamp(b.status)} />
                </span>
              </li>
            ))
          )}
          <li className="storage-row">
            <span className="fact-icon" aria-hidden="true">
              <HardDrive size={16} />
            </span>
            <span className="storage-row-text">
              <span className="storage-row-title">Build cache</span>
              <span className="subtle">{cache ? pluralize(cache.count, "cache entry", "cache entries") : usage.isPending ? "Measuring…" : "Not reported"}</span>
            </span>
            <span className="storage-row-size num">
              {cache?.sizeBytes != null ? formatBytes(cache.sizeBytes) : null}
              {(cache?.reclaimableBytes ?? 0) > 0 && <span className="storage-row-reclaim">{formatBytes(cache?.reclaimableBytes)} reclaimable</span>}
            </span>
            <Button size="sm" variant="quiet" icon={Eraser} isDisabled={!cache?.sizeBytes} isPending={prune.isPending} onPress={() => void clear()}>
              Clear Cache
            </Button>
          </li>
        </ul>
      )}
    </section>
  );
}
