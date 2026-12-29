import { useQuery } from "@tanstack/react-query";
import { CloudDownload, TriangleExclamationPoint } from "lucide-react";
import { useCallback, useEffect } from "react";
import { useLocation } from "react-router";
import { api, type ImageLayers } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { useT } from "../lib/i18n";
import { describeProgress } from "../lib/layers";
import { AUTO_READ_BYTES, fetching, isLayerReady, localLayerJob, PaneNote, ProgressBar, remoteLayerJob, useLayerJobs, useLayerStore } from "./LayerBrowser";
import { Banner, Button, SkeletonRows } from "./ui";

/** An image whose every layer some view needs: on this engine, or straight from a registry. */
export type ImageSource =
  | { kind: "local"; imageId: string; reference: string; sizeBytes: number | null }
  | { kind: "remote"; reference: string; platform: string | null };

/**
 * An image's layers, read through the same cache and Activity jobs as the Layers tab: local
 * images through the engine (on their own when `autoRead` and not huge), remote ones downloaded
 * only when asked. `complete` once every layer is ready.
 */
export function useReadLayers(source: ImageSource | null, autoRead: boolean) {
  useLayerStore();
  const engine = useActiveKind();
  const jobs = useLayerJobs();
  const location = useLocation();
  const local = source?.kind === "local";
  const imageId = source?.kind === "local" ? source.imageId : "";
  const reference = source?.reference ?? "";
  const platform = source?.kind === "remote" ? source.platform : null;
  const cached = useQuery({ queryKey: ["layers", "cached", imageId], queryFn: () => api.layersCached(imageId), enabled: local, staleTime: 30_000 });
  const remote = useQuery({
    queryKey: ["layers", "remote", reference, platform],
    queryFn: () => api.layersRemote(reference, platform),
    enabled: source?.kind === "remote",
    staleTime: 5 * 60_000,
    retry: false,
  });
  const localJob = local ? localLayerJob(engine, imageId) : undefined;
  const info: ImageLayers | null = local ? (localJob?.result ?? cached.data ?? null) : (remote.data ?? null);
  const missing = info?.layers.filter((l) => !isLayerReady(l)) ?? [];
  const complete = !!info && missing.length === 0;
  const remoteJob = missing.map((l) => fetching(l.diffId)).find(Boolean) ?? (missing.length ? remoteLayerJob(missing.map((l) => l.diffId)) : undefined);
  const job = local ? localJob : (remoteJob ?? undefined);
  const known = local ? cached.isSuccess : remote.isSuccess;

  const start = useCallback(() => {
    if (!source) return;
    if (source.kind === "local") jobs.readLocal(engine, source.imageId, source.reference, info?.layers.length ?? 0);
    else if (missing.length) jobs.fetchRemote(engine, source.reference, missing, location.pathname + location.search);
  }, [source, jobs, engine, info, missing, location]);

  const tooBig = source?.kind === "local" && (source.sizeBytes ?? 0) > AUTO_READ_BYTES;
  useEffect(() => {
    if (autoRead && local && cached.isSuccess && !complete && !localJob && !tooBig) start();
  }, [autoRead, local, cached.isSuccess, complete, localJob, tooBig, start]);

  return { info, missing, complete, known, job, start, error: local ? cached.error : remote.error, tooBig };
}

export type LayerRead = ReturnType<typeof useReadLayers>;

/** What a view says while it waits for every layer. */
export interface ReadCopy {
  /** Under the progress bar while reading. */
  waiting: string;
  /** Asking to download a remote image's layers. */
  remote: string;
  /** Asking to read a local image's layers. */
  local: string;
}

/** What's in the way of every layer being read: reading, downloading, or a button to start. Null once they are. */
export function ReadPending({ read, source, copy, compact = false }: { read: LayerRead; source: ImageSource; copy: ReadCopy; compact?: boolean }) {
  const t = useT();
  const { cancel } = useActivity();
  const job = read.job;
  if (read.error) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("layerRead.error.title", "Couldn't read {{reference}}", { reference: source.reference })}>
        {read.error.message}
      </Banner>
    );
  }
  if (!read.known) return <SkeletonRows rows={compact ? 2 : 6} label={t("layerRead.loading", "Loading layers")} />;
  if (read.complete) return null;
  if (job?.status === "running") {
    return (
      <PaneNote busy title={describeProgress(job.progress)} actions={job.jobId && <Button size="sm" onPress={() => cancel(job.jobId!)}>{t("layerRead.cancel", "Cancel")}</Button>}>
        <ProgressBar progress={job.progress} />
        {!compact && <p>{copy.waiting}</p>}
      </PaneNote>
    );
  }
  if (job?.status === "failed") {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={source.kind === "local" ? t("layerRead.failed.local", "Couldn't read this image's layers") : t("layerRead.failed.remote", "Couldn't download the layers")}
        actions={<Button size="sm" onPress={read.start}>{t("layerRead.retry", "Try Again")}</Button>}
      >
        {job.error?.message}
      </Banner>
    );
  }
  if (source.kind === "remote") {
    const bytes = read.missing.reduce((sum, l) => sum + l.size, 0);
    return (
      <PaneNote
        title={copy.remote}
        actions={
          <Button variant="primary" icon={CloudDownload} onPress={read.start}>
            {t("layerRead.remote.download", { one: "Download {{count}} Layer ({{size}})", other: "Download {{count}} Layers ({{size}})" }, { count: read.missing.length, size: formatBytes(bytes) })}
          </Button>
        }
      >
        {t("layerRead.remote.body", "Quayside reads them straight from the registry, without pulling the image, and keeps them for the Files view too.")}
      </PaneNote>
    );
  }
  return (
    <PaneNote
      title={copy.local}
      actions={
        <Button variant="primary" onPress={read.start}>
          {t("layerRead.local.read", "Read Layers")}
        </Button>
      }
    >
      {job?.status === "cancelled"
        ? t("layerRead.local.cancelled", "Reading stopped. Start again whenever you're ready.")
        : t("layerRead.local.body", "Quayside exports the image ({{size}}) through the engine and reads each layer once, without running it.", { size: formatBytes(source.sizeBytes) })}
    </PaneNote>
  );
}
