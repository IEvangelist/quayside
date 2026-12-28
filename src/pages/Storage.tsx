import { Boxes, Eraser, HardDrive, Hammer, Info, Layers, RefreshCw, TriangleExclamationPoint, type LucideIcon } from "lucide-react";
import { lazy, Suspense, useMemo } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Banner, Button, SkeletonRows } from "../components/ui";
import { supportOf, type PruneTarget, type UsageKind } from "../lib/api";
import { useEngine } from "../lib/engine";
import { formatBytes, formatCount, pluralize } from "../lib/format";
import { useDiskUsage, usePrune } from "../lib/queries";
import { useUi } from "../lib/ui";
import { BREAKDOWN_KEY, onWindows } from "../lib/wsldoctor";
import { PageHeading } from "../components/PageHeading";
import { useAssist } from "../components/ai/Assist";
import { DataLocations } from "../components/DataLocations";
import { DataDisks } from "../components/DataDisks";

const WslDoctor = lazy(() => import("../components/WslDoctor"));

const meta: Record<UsageKind, { label: string; noun: string; plural?: string; activeWord: string; icon: LucideIcon; prune: PruneTarget; pruneLabel: string; confirm: { title: string; body: string } }> = {
  images: {
    label: "Images",
    noun: "image",
    activeWord: "in use",
    icon: Layers,
    prune: "unusedImages",
    pruneLabel: "Remove Unused",
    confirm: { title: "Remove every unused image?", body: "Images no container uses are deleted, including tagged ones. Pinned images stay. You'll need to pull or build the others again." },
  },
  containers: {
    label: "Containers",
    noun: "container",
    activeWord: "running",
    icon: Boxes,
    prune: "containers",
    pruneLabel: "Remove Stopped",
    confirm: { title: "Remove every stopped container?", body: "Each stopped container and its writable layer are deleted. Named volumes and images are kept." },
  },
  volumes: {
    label: "Volumes",
    noun: "volume",
    activeWord: "in use",
    icon: HardDrive,
    prune: "volumes",
    pruneLabel: "Remove Unused",
    confirm: { title: "Remove every unused volume?", body: "Volumes no container uses are deleted with all of their data. This can't be undone." },
  },
  buildCache: {
    label: "Build cache",
    noun: "cache entry",
    plural: "cache entries",
    activeWord: "in use",
    icon: Hammer,
    prune: "buildCache",
    pruneLabel: "Clear Cache",
    confirm: { title: "Clear the build cache?", body: "Cached build steps are deleted, so your next builds run every step again." },
  },
};

function PruneButton({ kind, disabled }: { kind: UsageKind; disabled: boolean }) {
  const m = meta[kind];
  const prune = usePrune(m.prune);
  const { confirm } = useUi();
  return (
    <Button
      size="sm"
      variant="quiet"
      icon={Eraser}
      isDisabled={disabled}
      isPending={prune.isPending}
      onPress={async () => {
        if (await confirm({ ...m.confirm, confirmLabel: m.pruneLabel })) prune.mutate();
      }}
    >
      {m.pruneLabel}
    </Button>
  );
}

export function StoragePage() {
  const usage = useDiskUsage();
  const queryClient = useQueryClient();
  const { activeInfo } = useEngine();
  const free = useAssist({ label: "Free Up Space", subject: activeInfo?.displayName ?? "this engine", enabled: !!activeInfo, input: () => ({ assist: "space", engine: activeInfo!.kind }) });
  const categories = usage.data?.categories ?? [];
  const known = categories.filter((c) => c.sizeBytes != null);
  const total = known.reduce((sum, c) => sum + (c.sizeBytes ?? 0), 0);
  const reclaimable = known.reduce((sum, c) => sum + (c.reclaimableBytes ?? 0), 0);
  const scale = Math.max(total, 1);

  const summary = useMemo(
    () => known.map((c) => `${meta[c.kind].label} ${formatBytes(c.sizeBytes)}`).join(", ") + (reclaimable ? `; ${formatBytes(reclaimable)} reclaimable` : ""),
    [known, reclaimable],
  );

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Storage</PageHeading>
          {usage.data && (
            <span className="page-meta">
              {formatBytes(total)} used{reclaimable > 0 ? ` · ${formatBytes(reclaimable)} reclaimable` : ""}
            </span>
          )}
        </div>
        <div className="header-actions">
          {free.button}
          <Button
            variant="quiet"
            icon={RefreshCw}
            isPending={usage.isRefetching}
            onPress={() => {
              void usage.refetch();
              if (onWindows) void queryClient.invalidateQueries({ queryKey: BREAKDOWN_KEY });
            }}
          >
            Refresh
          </Button>
        </div>
      </header>
      {free.panel}

      {usage.isPending ? (
        <SkeletonRows rows={4} label="Measuring disk usage" />
      ) : usage.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't measure disk usage" actions={<Button size="sm" onPress={() => void usage.refetch()}>Try Again</Button>}>
          {usage.error.message}
        </Banner>
      ) : (
        <>
          <section className="storage-overview" aria-label="Disk usage overview">
            <div className="storage-bar" role="img" aria-label={summary || "Nothing stored yet"}>
              {known.map((c) => {
                const size = c.sizeBytes ?? 0;
                const share = size / scale;
                if (share <= 0) return null;
                return (
                  <span key={c.kind} className="storage-seg" data-kind={c.kind} style={{ flexGrow: share, minWidth: "6px" }}>
                    <span className="storage-seg-reclaim" style={{ inlineSize: `${Math.min(100, ((c.reclaimableBytes ?? 0) / Math.max(size, 1)) * 100)}%` }} />
                  </span>
                );
              })}
              {total === 0 && <span className="storage-empty">Nothing stored yet</span>}
            </div>
            <ul className="storage-legend" aria-hidden="true">
              {known.map((c) => (
                <li key={c.kind}>
                  <span className="storage-swatch" data-kind={c.kind} />
                  {meta[c.kind].label} <span className="num">{formatBytes(c.sizeBytes)}</span>
                </li>
              ))}
              {reclaimable > 0 && (
                <li>
                  <span className="storage-swatch storage-swatch-reclaim" />
                  Reclaimable <span className="num">{formatBytes(reclaimable)}</span>
                </li>
              )}
            </ul>
          </section>

          <ul className="storage-rows">
            {categories.map((c) => {
              const m = meta[c.kind];
              const Icon = m.icon;
              const reclaim = c.reclaimableBytes ?? 0;
              const canPrune = c.kind === "buildCache" ? supportOf(activeInfo, "builds.cache")?.support === "available" && (c.sizeBytes ?? 0) > 0 : c.count > c.active && c.count > 0;
              return (
                <li key={c.kind} className="storage-row">
                  <span className="fact-icon" aria-hidden="true">
                    <Icon size={16} />
                  </span>
                  <span className="storage-row-text">
                    <span className="storage-row-title">{m.label}</span>
                    <span className="subtle">
                      {c.kind === "buildCache" ? pluralize(c.count, m.noun, m.plural) : `${pluralize(c.count, m.noun, m.plural)}${c.active ? ` · ${formatCount(c.active)} ${m.activeWord}` : ""}`}
                    </span>
                  </span>
                  <span className="storage-row-size num">
                    {c.sizeBytes == null ? <span className="subtle">Size not reported</span> : formatBytes(c.sizeBytes)}
                    {reclaim > 0 && <span className="storage-row-reclaim">{formatBytes(reclaim)} reclaimable</span>}
                  </span>
                  <PruneButton kind={c.kind} disabled={!canPrune} />
                </li>
              );
            })}
          </ul>

          {usage.data?.diskFile && (
            <Banner tone="info" icon={Info} title={`${activeInfo?.displayName ?? "The engine"} keeps ${formatBytes(usage.data.diskFile.sizeBytes)} on disk`}>
              Everything lives in one virtual disk, <span className="mono path-wrap">{usage.data.diskFile.path}</span>. Cleaning up frees space inside it for new images and
              containers; the file itself doesn't shrink on its own.{onWindows ? " Compact under WSL disks gives that space back to the drive." : ""}
            </Banner>
          )}
        </>
      )}

      {onWindows && (
        <Suspense fallback={<SkeletonRows rows={3} label="Measuring WSL's disks" />}>
          <WslDoctor />
        </Suspense>
      )}
      <DataLocations />
      <DataDisks />
    </div>
  );
}
