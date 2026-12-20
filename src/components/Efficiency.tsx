import { useQuery } from "@tanstack/react-query";
import { ArrowRight, CloudDownload, File, Folder, FolderX, Gauge, HardDrive, Layers, Lightbulb, PackageX, Recycle, TriangleExclamationPoint, Wrench } from "lucide-react";
import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { Button as AriaButton, Link } from "react-aria-components";
import { useLocation } from "react-router";
import { api, type BuildRecord, type EfficiencyFile, type EfficiencySuggestion, type ImageEfficiency, type ImageLayers } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { compareEfficiency, describeChange, formatScore, instructionsOf, previousBuild, scoreTone, type LayerTarget } from "../lib/efficiency";
import { formatBytes, formatCount, pluralize } from "../lib/format";
import { describeProgress } from "../lib/layers";
import { useImages } from "../lib/queries";
import { CopyButton, Fact, Facts } from "./DetailLayout";
import { AUTO_READ_BYTES, fetching, Instruction, isLayerReady, localLayerJob, PaneNote, ProgressBar, remoteLayerJob, useLayerJobs, useLayerStore, useWatching } from "./LayerBrowser";
import { Section } from "./Section";
import { Banner, Button, SkeletonRows } from "./ui";

export type EfficiencySource =
  | { kind: "local"; imageId: string; reference: string; sizeBytes: number | null }
  | { kind: "remote"; reference: string; platform: string | null };

/** Rows a list shows before "Show All". */
const FIRST_ROWS = 8;

// ───────────── Reading the layers, then scoring them ─────────────

/**
 * An image's efficiency. Scoring needs every layer read, through the same cache as the Layers
 * tab: local images are read through the engine (on their own when `autoRead` and not huge),
 * remote ones download only when asked.
 */
function useEfficiency(source: EfficiencySource | null, autoRead: boolean) {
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

  const chain = info?.layers.map((l) => l.diffId) ?? [];
  const efficiency = useQuery({
    queryKey: ["layers", "efficiency", chain.join(",")],
    queryFn: () => api.layerEfficiency(chain, instructionsOf(info!)),
    enabled: complete,
    staleTime: Infinity,
    gcTime: 5 * 60_000,
    retry: false,
  });
  return { info, missing, complete, known, job, start, efficiency, error: local ? cached.error : remote.error, tooBig };
}

type Efficiency = ReturnType<typeof useEfficiency>;

/** What's in the way of a score: reading, downloading, or a button to start. Null once it's ready. */
function Pending({ eff, source, compact = false }: { eff: Efficiency; source: EfficiencySource; compact?: boolean }) {
  const { cancel } = useActivity();
  const job = eff.job;
  if (eff.error) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={`Couldn't read ${source.reference}`}>
        {eff.error.message}
      </Banner>
    );
  }
  if (!eff.known) return <SkeletonRows rows={compact ? 2 : 6} label="Loading layers" />;
  if (eff.complete) return null;
  if (job?.status === "running") {
    return (
      <PaneNote busy title={describeProgress(job.progress)} actions={job.jobId && <Button size="sm" onPress={() => cancel(job.jobId!)}>Cancel</Button>}>
        <ProgressBar progress={job.progress} />
        {!compact && <p>The score is ready as soon as every layer is read.</p>}
      </PaneNote>
    );
  }
  if (job?.status === "failed") {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={source.kind === "local" ? "Couldn't read this image's layers" : "Couldn't download the layers"} actions={<Button size="sm" onPress={eff.start}>Try Again</Button>}>
        {job.error?.message}
      </Banner>
    );
  }
  if (source.kind === "remote") {
    const bytes = eff.missing.reduce((sum, l) => sum + l.size, 0);
    return (
      <PaneNote
        title="Checking efficiency needs every layer"
        actions={
          <Button variant="primary" icon={CloudDownload} onPress={eff.start}>
            {`Download ${pluralize(eff.missing.length, "Layer")} (${formatBytes(bytes)})`}
          </Button>
        }
      >
        Quayside reads them straight from the registry, without pulling the image, and keeps them for the Files view too.
      </PaneNote>
    );
  }
  return (
    <PaneNote
      title="Check how efficiently this image is built"
      actions={
        <Button variant="primary" onPress={eff.start}>
          Read Layers
        </Button>
      }
    >
      {job?.status === "cancelled"
        ? "Reading stopped. Start again whenever you're ready."
        : `Quayside exports the image (${formatBytes(source.sizeBytes)}) through the engine and reads each layer once, without running it.`}
    </PaneNote>
  );
}

// ───────────── Pieces ─────────────

/** Text with `code` spans, as suggestions write commands. */
function Prose({ text }: { text: string }) {
  return (
    <>
      {text.split("`").map((part, i) =>
        i % 2 ? (
          <code key={i} className="mono" translate="no">
            {part}
          </code>
        ) : (
          part
        ),
      )}
    </>
  );
}

function LayerChip({ layer, label, removed, onPress }: { layer: number; label?: string; removed?: boolean; onPress: () => void }) {
  const text = label ?? `Layer ${layer + 1}`;
  return (
    <AriaButton className="eff-chip" data-removed={removed || undefined} onPress={onPress} aria-label={`${text}: show in Layers`}>
      {text}
    </AriaButton>
  );
}

function PathRow({ path, folder, size, detail, chips, onPress }: { path: string; folder?: boolean; size: number; detail?: ReactNode; chips?: ReactNode; onPress: () => void }) {
  const Icon = folder ? Folder : File;
  return (
    <li className="eff-row">
      <AriaButton className="eff-path" onPress={onPress} aria-label={`${path}: show in Layers`}>
        <Icon size={14} className="subtle" aria-hidden="true" />
        <span className="mono truncate" translate="no" title={path}>
          {path}
        </span>
      </AriaButton>
      {detail && <span className="eff-detail subtle">{detail}</span>}
      {chips && <span className="eff-chips">{chips}</span>}
      <span className="eff-size num">{formatBytes(size)}</span>
    </li>
  );
}

/** A list that shows its first rows and the rest on request; the lists are already capped. */
function Rows<T>({ items, label, first = FIRST_ROWS, more = 0, render }: { items: T[]; label: string; first?: number; more?: number; render: (item: T, i: number) => ReactNode }) {
  const [all, setAll] = useState(false);
  const shown = all ? items : items.slice(0, first);
  const hidden = items.length - shown.length;
  return (
    <>
      <ul className="eff-list" aria-label={label}>
        {shown.map(render)}
      </ul>
      {(hidden > 0 || all) && items.length > first && (
        <Button size="sm" variant="quiet" className="eff-more" onPress={() => setAll((v) => !v)}>
          {all ? "Show Fewer" : `Show ${formatCount(hidden)} More`}
        </Button>
      )}
      {more > 0 && (all || items.length <= first) && <p className="eff-omitted subtle">{`And ${pluralize(more, "more file")}.`}</p>}
    </>
  );
}

const SUGGESTION_ICON: Record<EfficiencySuggestion["kind"], typeof Recycle> = { cache: Recycle, buildTools: Wrench, context: PackageX };

function fileChips(f: EfficiencyFile, reveal: (t: LayerTarget) => void) {
  return (
    <>
      <LayerChip layer={f.layer} onPress={() => reveal({ path: f.path, layer: f.layer, files: "layer" })} />
      {f.removedIn != null && <LayerChip layer={f.removedIn} label={`Deleted in ${f.removedIn + 1}`} removed onPress={() => reveal({ path: f.path, layer: f.removedIn, files: "layer" })} />}
    </>
  );
}

function SuggestionCard({ s, reveal }: { s: EfficiencySuggestion; reveal: (t: LayerTarget) => void }) {
  const Icon = SUGGESTION_ICON[s.kind];
  const ignore = s.ignore.join("\n");
  return (
    <li className="eff-suggestion" data-kind={s.kind}>
      <div className="eff-suggestion-head">
        <Icon size={16} className="eff-suggestion-icon" aria-hidden="true" />
        <h3 className="eff-suggestion-title">{s.title}</h3>
        <span className="num subtle">{formatBytes(s.bytes)}</span>
      </div>
      <p className="eff-suggestion-detail">
        <Prose text={s.detail} />
      </p>
      {ignore && (
        <div className="eff-ignore">
          <span className="subtle">Add to .dockerignore</span>
          <code className="mono" translate="no">
            {ignore}
          </code>
          <CopyButton value={`${ignore}\n`} label="Copy .dockerignore lines" />
        </div>
      )}
      <Rows
        items={s.files}
        first={4}
        more={s.more}
        label={`Files for: ${s.title}`}
        render={(f) => <PathRow key={`${f.path}:${f.layer}`} path={f.path} folder={f.folder} size={f.size} chips={fileChips(f, reveal)} onPress={() => reveal({ path: f.path, layer: f.removedIn ?? f.layer, files: f.removedIn != null ? "layer" : "all" })} />}
      />
    </li>
  );
}

// ───────────── The report ─────────────

export function EfficiencyReport({ e, reveal }: { e: ImageEfficiency; reveal: (t: LayerTarget) => void }) {
  const tone = scoreTone(e.score);
  const layers = useMemo(() => [...e.layers].sort((a, b) => b.bytes - a.bytes || a.layer - b.layer), [e.layers]);
  const share = e.totalBytes ? (e.wastedBytes / e.totalBytes) * 100 : 0;
  return (
    <div className="summary efficiency">
      <Facts label="Efficiency">
        <Fact icon={Gauge} label="Efficiency">
          <span className="eff-score num" data-tone={tone}>
            {formatScore(e.score)}
          </span>
          <span className="eff-meter" aria-hidden="true">
            <span className="eff-meter-fill" data-tone={tone} style={{ inlineSize: `${Math.max(0, Math.min(1, e.score)) * 100}%` }} />
          </span>
        </Fact>
        <Fact icon={Recycle} label="Wasted space">
          <span className="num">{formatBytes(e.wastedBytes)}</span>
          <span className="subtle">{e.wastedBytes ? ` · ${share < 0.1 ? "under 0.1" : share.toFixed(1)}% of the image` : " · nothing written twice"}</span>
        </Fact>
        <Fact icon={HardDrive} label="Files in the image">
          <span className="num">{formatBytes(e.bytes)}</span>
          <span className="subtle">{` · ${pluralize(e.files, "file")}`}</span>
        </Fact>
        {e.hiddenBytes > 0 && (
          <Fact icon={FolderX} label="In deleted folders">
            <span className="num">{formatBytes(e.hiddenBytes)}</span>
            <span className="subtle"> · not in the score</span>
          </Fact>
        )}
      </Facts>
      <p className="eff-note subtle">
        Scored the way Dive scores images. A file written in one layer and then changed or deleted in a later one still takes space in the layer that wrote it, so every copy counts as waste.
        {e.hiddenBytes > 0 && " Files inside folders a later step deleted take space too, though Dive doesn't count them."}
      </p>

      {e.suggestions.length > 0 && (
        <Section id="efficiency-suggestions" title="Suggestions" count={e.suggestions.length}>
          <ul className="eff-suggestions" aria-label="Suggestions">
            {e.suggestions.map((s) => (
              <SuggestionCard key={s.id} s={s} reveal={reveal} />
            ))}
          </ul>
        </Section>
      )}

      <Section id="efficiency-wasted" title="Wasted files" count={formatCount(e.wastedFiles)}>
        {e.wasted.length === 0 ? (
          <p className="eff-empty subtle">No file is written in one layer and then changed or deleted in another.</p>
        ) : (
          <Rows
            items={e.wasted}
            label="Wasted files, largest first"
            more={Math.max(0, e.wastedFiles - e.wasted.length)}
            render={(w) => {
              const last = w.sightings[w.sightings.length - 1];
              return (
                <PathRow
                  key={w.path}
                  path={w.path}
                  size={w.bytes}
                  chips={w.sightings.map((s, i) => (
                    <LayerChip
                      key={i}
                      layer={s.layer}
                      label={s.removed ? `Deleted in ${s.layer + 1}` : undefined}
                      removed={s.removed}
                      onPress={() => reveal({ path: w.path, layer: s.layer, files: "layer" })}
                    />
                  ))}
                  onPress={() => reveal({ path: w.path, layer: last.layer, files: "layer" })}
                />
              );
            }}
          />
        )}
      </Section>

      {e.hidden.length > 0 && (
        <Section id="efficiency-hidden" title="Deleted folders" count={e.hidden.length}>
          <Rows
            items={e.hidden}
            label="Folders a later layer deleted, largest first"
            render={(h) => (
              <PathRow
                key={`${h.path}:${h.removedIn}`}
                path={h.path}
                folder
                size={h.bytes}
                detail={`${pluralize(h.files, "file")}${h.opaque ? ", emptied and made again" : ""}`}
                chips={
                  <>
                    {h.layers.map((l) => (
                      <LayerChip key={l} layer={l} onPress={() => reveal({ path: h.path, layer: l, files: "all" })} />
                    ))}
                    <LayerChip layer={h.removedIn} label={`Deleted in ${h.removedIn + 1}`} removed onPress={() => reveal({ path: h.path, layer: h.removedIn, files: "layer" })} />
                  </>
                }
                onPress={() => reveal({ path: h.path, layer: h.removedIn, files: "layer" })}
              />
            )}
          />
        </Section>
      )}

      <Section id="efficiency-files" title="Largest files" count={e.largestFiles.length || undefined}>
        <Rows
          items={e.largestFiles}
          label="Largest files in the image"
          render={(f) => (
            <PathRow
              key={f.path}
              path={f.path}
              size={f.size}
              chips={<LayerChip layer={f.layer} onPress={() => reveal({ path: f.path, layer: f.layer, files: "layer" })} />}
              onPress={() => reveal({ path: f.path, layer: null, files: "all" })}
            />
          )}
        />
      </Section>

      <Section id="efficiency-folders" title="Largest folders" count={e.largestFolders.length || undefined}>
        <Rows
          items={e.largestFolders}
          label="Largest folders in the image"
          render={(f) => <PathRow key={f.path} path={f.path} folder size={f.size} detail={pluralize(f.files, "file")} onPress={() => reveal({ path: f.path, layer: null, files: "all" })} />}
        />
      </Section>

      <Section id="efficiency-layers" title="Biggest layers" count={layers.length}>
        <Rows
          items={layers}
          label="Layers, biggest first"
          render={(l) => (
            <li key={l.layer} className="eff-row">
              <AriaButton className="eff-path" onPress={() => reveal({ path: null, layer: l.layer, files: "layer" })} aria-label={`Layer ${l.layer + 1}: show in Layers`}>
                <Layers size={14} className="subtle" aria-hidden="true" />
                <span className="eff-layer-index num">{l.layer + 1}</span>
                <code className="mono truncate" translate="no" title={l.instruction || undefined}>
                  {l.instruction ? <Instruction text={l.instruction} /> : <span className="subtle">{`Layer ${l.layer + 1}`}</span>}
                </code>
              </AriaButton>
              {l.wasted > 0 && <span className="eff-detail subtle">{`${formatBytes(l.wasted)} wasted`}</span>}
              <span className="eff-size num">{formatBytes(l.bytes)}</span>
            </li>
          )}
        />
      </Section>
    </div>
  );
}

/** The Efficiency tab: reads the layers if needed, then shows the report. */
export function ImageEfficiency({ source, reveal }: { source: EfficiencySource; reveal: (t: LayerTarget) => void }) {
  useWatching(source.reference);
  const eff = useEfficiency(source, true);
  const pending = <Pending eff={eff} source={source} />;
  if (!eff.complete) return pending;
  if (eff.efficiency.error) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't score this image" actions={<Button size="sm" onPress={() => void eff.efficiency.refetch()}>Try Again</Button>}>
        {eff.efficiency.error.message}
      </Banner>
    );
  }
  if (!eff.efficiency.data) return <SkeletonRows rows={6} label="Scoring the image" />;
  return <EfficiencyReport e={eff.efficiency.data} reveal={reveal} />;
}

// ───────────── After a build ─────────────

/** The efficiency of the image a build made, next to the previous build of the same tag. */
export function BuildEfficiencyCard({ record }: { record: BuildRecord }) {
  const engine = useActiveKind();
  const images = useImages();
  const builds = useQuery({ queryKey: ["builds", record.engine], queryFn: () => api.builds(record.engine), staleTime: 30_000 });
  const tag = record.spec.tags[0] ?? null;
  const list = images.data ?? [];
  const current = record.imageId ? list.find((i) => i.id === record.imageId) : undefined;
  const previous = builds.data ? previousBuild(builds.data, record) : null;
  const before = previous?.imageId && previous.imageId !== record.imageId ? list.find((i) => i.id === previous.imageId) : undefined;
  const reference = (i: { id: string; repository: string | null; tag: string | null }) => (i.repository && i.tag && i.repository !== "<none>" ? `${i.repository}:${i.tag}` : i.id);
  const nowSource = useMemo<EfficiencySource | null>(() => (current ? { kind: "local", imageId: current.id, reference: reference(current), sizeBytes: current.sizeBytes } : null), [current]);
  const beforeSource = useMemo<EfficiencySource | null>(() => (before ? { kind: "local", imageId: before.id, reference: reference(before), sizeBytes: before.sizeBytes } : null), [before]);
  const now = useEfficiency(nowSource, true);
  const then = useEfficiency(beforeSource, true);
  if (record.engine !== engine || record.status !== "succeeded") return null;

  const href = current ? `/images/${encodeURIComponent(reference(current))}?tab=efficiency` : null;
  const body = () => {
    if (!record.imageId) return <p className="eff-empty subtle">Quayside didn't record which image this build made. Build it again to see how efficient it is.</p>;
    if (images.isPending) return <SkeletonRows rows={2} label="Loading images" />;
    if (!current) return <p className="eff-empty subtle">The image this build made is no longer on this engine.</p>;
    const waiting = <Pending eff={now} source={nowSource!} compact />;
    if (!now.complete) return waiting;
    const e = now.efficiency.data;
    if (!e) return now.efficiency.error ? <p className="eff-empty subtle">{now.efficiency.error.message}</p> : <SkeletonRows rows={2} label="Scoring the image" />;
    return (
      <>
        <dl className="eff-card-stats">
          <div>
            <dt>Efficiency</dt>
            <dd className="eff-score num" data-tone={scoreTone(e.score)}>
              {formatScore(e.score)}
            </dd>
          </div>
          <div>
            <dt>Wasted</dt>
            <dd className="num">{formatBytes(e.wastedBytes)}</dd>
          </div>
          <div>
            <dt>Image</dt>
            <dd className="num">{formatBytes(e.totalBytes)}</dd>
          </div>
          {e.suggestions.length > 0 && (
            <div>
              <dt>Suggestions</dt>
              <dd className="num">{e.suggestions.length}</dd>
            </div>
          )}
        </dl>
        {comparison(e)}
      </>
    );
  };

  const comparison = (e: ImageEfficiency) => {
    const name = tag ?? "this image";
    if (builds.isPending) return null;
    if (!previous) return <p className="eff-compare subtle">{`This is the first build of ${name} in the history, so there's nothing to compare with yet.`}</p>;
    if (!previous.imageId) return <p className="eff-compare subtle">{`Quayside didn't record which image the previous build of ${name} made, so there's nothing to compare with.`}</p>;
    if (previous.imageId === record.imageId) return <p className="eff-compare subtle">The previous build made the same image, so nothing changed.</p>;
    if (!before) return <p className="eff-compare subtle">{`The image from the previous build of ${name} is no longer on this engine, so there's nothing to compare with.`}</p>;
    if (!then.complete) {
      if (then.job?.status === "running") return <p className="eff-compare subtle">Reading the previous build's image to compare…</p>;
      return (
        <p className="eff-compare subtle">
          {"Compare with the previous build's image. "}
          <Button size="sm" onPress={then.start}>
            Read Its Layers
          </Button>
        </p>
      );
    }
    const old = then.efficiency.data;
    if (!old) return null;
    const parts = describeChange(compareEfficiency(e, old), formatBytes);
    return (
      <p className="eff-compare">
        <span className="subtle">Since the previous build: </span>
        {parts.map((p, i) => (
          <span key={p.text}>
            {i > 0 && ", "}
            <span data-tone={p.better == null ? undefined : p.better ? "ok" : "danger"}>{p.text}</span>
          </span>
        ))}
        <span className="subtle">{`. It was ${formatScore(old.score)} with ${formatBytes(old.wastedBytes)} wasted.`}</span>
      </p>
    );
  };

  return (
    <section className="eff-card" aria-labelledby="build-efficiency-title">
      <div className="eff-card-head">
        <Lightbulb size={16} className="subtle" aria-hidden="true" />
        <h2 id="build-efficiency-title" className="stencil">
          Efficiency
        </h2>
        <span className="toolbar-spacer" />
        {href && now.efficiency.data && (
          <Link className="link eff-card-link" href={href}>
            Details
            <ArrowRight size={14} aria-hidden="true" />
          </Link>
        )}
      </div>
      {body()}
    </section>
  );
}
