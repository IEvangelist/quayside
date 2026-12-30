import { Boxes, Eraser, HardDrive, Hammer, Info, Layers, RefreshCw, TriangleExclamationPoint, type LucideIcon } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef } from "react";
import { useSearchParams } from "react-router";
import { useQueryClient } from "@tanstack/react-query";
import { Banner, Button, SkeletonRows } from "../components/ui";
import { supportOf, type PruneTarget, type UsageKind } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { T, useT, type Translate } from "../lib/i18n";
import { formatBytes } from "../lib/format";
import { useDiskUsage, usePrune } from "../lib/queries";
import { useUi } from "../lib/ui";
import { BREAKDOWN_KEY, onWindows } from "../lib/wsldoctor";
import { PageHeading } from "../components/PageHeading";
import { useAssist } from "../components/ai/Assist";
import { DataLocations } from "../components/DataLocations";
import { DataDisks } from "../components/DataDisks";

const WslDoctor = lazy(() => import("../components/WslDoctor"));

interface UsageMeta {
  label: string;
  /** "3 images". */
  count: (count: number) => string;
  /** "2 in use"; build cache entries have none. */
  active?: (count: number) => string;
  icon: LucideIcon;
  prune: PruneTarget;
  pruneLabel: string;
  confirm: { title: string; body: string };
  /** What a cleanup the command palette asked for says when there's nothing to clean up. */
  nothing: string;
}

function usageMeta(t: Translate): Record<UsageKind, UsageMeta> {
  return {
    images: {
      label: t("storage.images.label", "Images"),
      count: (count) => t("storage.images.count", { one: "{{count}} image", other: "{{count}} images" }, { count }),
      active: (count) => t("storage.images.active", "{{count}} in use", { count }),
      icon: Layers,
      prune: "unusedImages",
      pruneLabel: t("storage.images.prune", "Remove Unused"),
      confirm: {
        title: t("storage.images.confirmTitle", "Remove every unused image?"),
        body: t("storage.images.confirmBody", "Images no container uses are deleted, including tagged ones. Pinned images stay. You'll need to pull or build the others again."),
      },
      nothing: t("storage.images.nothing", "No unused images to remove"),
    },
    containers: {
      label: t("storage.containers.label", "Containers"),
      count: (count) => t("storage.containers.count", { one: "{{count}} container", other: "{{count}} containers" }, { count }),
      active: (count) => t("storage.containers.active", "{{count}} running", { count }),
      icon: Boxes,
      prune: "containers",
      pruneLabel: t("storage.containers.prune", "Remove Stopped"),
      confirm: {
        title: t("storage.containers.confirmTitle", "Remove every stopped container?"),
        body: t("storage.containers.confirmBody", "Each stopped container and its writable layer are deleted. Named volumes and images are kept."),
      },
      nothing: t("storage.containers.nothing", "No stopped containers to remove"),
    },
    volumes: {
      label: t("storage.volumes.label", "Volumes"),
      count: (count) => t("storage.volumes.count", { one: "{{count}} volume", other: "{{count}} volumes" }, { count }),
      active: (count) => t("storage.volumes.active", "{{count}} in use", { count }),
      icon: HardDrive,
      prune: "volumes",
      pruneLabel: t("storage.volumes.prune", "Remove Unused"),
      confirm: {
        title: t("storage.volumes.confirmTitle", "Remove every unused anonymous volume?"),
        body: t("storage.volumes.confirmBody", "Anonymous volumes no container uses are deleted with their data. Named volumes stay until you delete them. This can't be undone."),
      },
      nothing: t("storage.volumes.nothing", "No unused anonymous volumes to remove"),
    },
    buildCache: {
      label: t("storage.buildCache.label", "Build cache"),
      count: (count) => t("storage.buildCache.count", { one: "{{count}} cache entry", other: "{{count}} cache entries" }, { count }),
      icon: Hammer,
      prune: "buildCache",
      pruneLabel: t("storage.buildCache.prune", "Clear Cache"),
      confirm: {
        title: t("storage.buildCache.confirmTitle", "Clear the build cache?"),
        body: t("storage.buildCache.confirmBody", "Cached build steps are deleted, so your next builds run every step again."),
      },
      nothing: t("storage.buildCache.nothing", "The build cache is already empty"),
    },
  };
}

function PruneButton({ meta, disabled, asked = false, onAsked }: { meta: UsageMeta; disabled: boolean; asked?: boolean; onAsked?: () => void }) {
  const prune = usePrune(meta.prune);
  const { mutate } = prune;
  const { confirm } = useUi();
  const { notify } = useActivity();
  const ask = useCallback(async () => {
    if (await confirm({ ...meta.confirm, confirmLabel: meta.pruneLabel })) mutate();
  }, [confirm, meta, mutate]);
  // The command palette's cleanups land here with ?cleanup=<kind>, and open this confirmation once.
  const answered = useRef(false);
  useEffect(() => {
    if (!asked) {
      answered.current = false;
      return;
    }
    if (answered.current) return;
    answered.current = true;
    onAsked?.();
    if (disabled) notify({ tone: "info", title: meta.nothing }, "info");
    else void ask();
  }, [asked, disabled, ask, meta, notify, onAsked]);
  return (
    <Button
      size="sm"
      variant="quiet"
      icon={Eraser}
      isDisabled={disabled}
      isPending={prune.isPending}
      onPress={() => void ask()}
    >
      {meta.pruneLabel}
    </Button>
  );
}

export function StoragePage() {
  const t = useT();
  const meta = useMemo(() => usageMeta(t), [t]);
  const usage = useDiskUsage();
  const queryClient = useQueryClient();
  const { activeInfo } = useEngine();
  const { notify } = useActivity();
  const [params, setParams] = useSearchParams();
  const cleanup = params.get("cleanup");
  const asked = cleanup && cleanup in meta ? (cleanup as UsageKind) : null;
  const answered = useCallback(() => setParams((p) => (p.delete("cleanup"), p), { replace: true }), [setParams]);
  const free = useAssist({
    label: t("storage.assist.label", "Free Up Space"),
    subject: activeInfo?.displayName ?? t("storage.assist.subject", "this engine"),
    enabled: !!activeInfo,
    input: () => ({ assist: "space", engine: activeInfo!.kind }),
  });
  const categories = usage.data?.categories ?? [];
  const known = categories.filter((c) => c.sizeBytes != null);
  const total = known.reduce((sum, c) => sum + (c.sizeBytes ?? 0), 0);
  const reclaimable = known.reduce((sum, c) => sum + (c.reclaimableBytes ?? 0), 0);
  const scale = Math.max(total, 1);

  const summary = useMemo(() => {
    const sizes = known.map((c) => `${meta[c.kind].label} ${formatBytes(c.sizeBytes)}`).join(", ");
    return reclaimable ? t("storage.summary.reclaimable", "{{sizes}}; {{size}} reclaimable", { sizes, size: formatBytes(reclaimable) }) : sizes;
  }, [known, reclaimable, meta, t]);

  // A cleanup the palette asked for on a kind this engine doesn't report has nothing to remove.
  const unreported = !!asked && !!usage.data && !categories.some((c) => c.kind === asked);
  useEffect(() => {
    if (!unreported || !asked) return;
    answered();
    notify({ tone: "info", title: meta[asked].nothing }, "info");
  }, [unreported, asked, answered, notify, meta]);

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>{t("storage.title", "Storage")}</PageHeading>
          {usage.data && (
            <span className="page-meta">
              {t("storage.used", "{{size}} used", { size: formatBytes(total) })}
              {reclaimable > 0 ? ` · ${t("storage.reclaimable", "{{size}} reclaimable", { size: formatBytes(reclaimable) })}` : ""}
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
            {t("storage.refresh", "Refresh")}
          </Button>
        </div>
      </header>
      {free.panel}

      {usage.isPending ? (
        <SkeletonRows rows={4} label={t("storage.loading", "Measuring disk usage")} />
      ) : usage.error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("storage.error.title", "Couldn't measure disk usage")}
          actions={
            <Button size="sm" onPress={() => void usage.refetch()}>
              {t("storage.error.retry", "Try Again")}
            </Button>
          }
        >
          {usage.error.message}
        </Banner>
      ) : (
        <>
          <section className="storage-overview" aria-label={t("storage.overview.label", "Disk usage overview")}>
            <div className="storage-bar" role="img" aria-label={summary || t("storage.overview.empty", "Nothing stored yet")}>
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
              {total === 0 && <span className="storage-empty">{t("storage.overview.empty", "Nothing stored yet")}</span>}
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
                  {t("storage.overview.reclaimable", "Reclaimable")} <span className="num">{formatBytes(reclaimable)}</span>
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
                    <span className="subtle">{m.active && c.active ? `${m.count(c.count)} · ${m.active(c.active)}` : m.count(c.count)}</span>
                  </span>
                  <span className="storage-row-size num">
                    {c.sizeBytes == null ? <span className="subtle">{t("storage.row.sizeUnknown", "Size not reported")}</span> : formatBytes(c.sizeBytes)}
                    {reclaim > 0 && <span className="storage-row-reclaim">{t("storage.reclaimable", "{{size}} reclaimable", { size: formatBytes(reclaim) })}</span>}
                  </span>
                  <PruneButton meta={m} disabled={!canPrune} asked={asked === c.kind} onAsked={answered} />
                </li>
              );
            })}
          </ul>

          {usage.data?.diskFile && (
            <Banner
              tone="info"
              icon={Info}
              title={
                activeInfo
                  ? t("storage.diskFile.title", "{{engine}} keeps {{size}} on disk", { engine: activeInfo.displayName, size: formatBytes(usage.data.diskFile.sizeBytes) })
                  : t("storage.diskFile.titleEngine", "The engine keeps {{size}} on disk", { size: formatBytes(usage.data.diskFile.sizeBytes) })
              }
            >
              <T
                id="storage.diskFile.body"
                message="Everything lives in one virtual disk, {{path}}. Cleaning up frees space inside it for new images and containers; the file itself doesn't shrink on its own."
                values={{ path: <span className="mono path-wrap">{usage.data.diskFile.path}</span> }}
              />
              {onWindows ? ` ${t("storage.diskFile.compact", "Compact under WSL disks gives that space back to the drive.")}` : ""}
            </Banner>
          )}
        </>
      )}

      {onWindows && (
        <Suspense fallback={<SkeletonRows rows={3} label={t("storage.wsl.loading", "Measuring WSL's disks")} />}>
          <WslDoctor />
        </Suspense>
      )}
      <DataLocations />
      <DataDisks />
    </div>
  );
}
