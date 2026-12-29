import { useQuery } from "@tanstack/react-query";
import { ArrowRight, File, Folder, FolderX, Gauge, HardDrive, Layers, Lightbulb, PackageX, Recycle, TriangleExclamationPoint, Wrench } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { Button as AriaButton, Link } from "react-aria-components";
import { api, type BuildRecord, type EfficiencyFile, type EfficiencySuggestion, type ImageEfficiency } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { compareEfficiency, describeChange, formatScore, instructionsOf, previousBuild, scoreTone, type LayerTarget } from "../lib/efficiency";
import { formatBytes, formatCount } from "../lib/format";
import { useT, type Translate } from "../lib/i18n";
import { useImages } from "../lib/queries";
import { CopyButton, Fact, Facts } from "./DetailLayout";
import { Instruction, useWatching } from "./LayerBrowser";
import { ReadPending, useReadLayers, type ImageSource, type LayerRead, type ReadCopy } from "./LayerRead";
import { Section } from "./Section";
import { Banner, Button, SkeletonRows } from "./ui";

export type EfficiencySource = ImageSource;

/** Rows a list shows before "Show All". */
const FIRST_ROWS = 8;

// ───────────── Reading the layers, then scoring them ─────────────

/** An image's efficiency: scoring needs every layer read, through the same cache as the Layers tab. */
function useEfficiency(source: EfficiencySource | null, autoRead: boolean) {
  const read = useReadLayers(source, autoRead);
  const { info, complete } = read;
  const chain = info?.layers.map((l) => l.diffId) ?? [];
  const efficiency = useQuery({
    queryKey: ["layers", "efficiency", chain.join(",")],
    queryFn: () => api.layerEfficiency(chain, instructionsOf(info!)),
    enabled: complete,
    staleTime: Infinity,
    gcTime: 5 * 60_000,
    retry: false,
  });
  return { ...read, efficiency };
}

const readCopy = (t: Translate): ReadCopy => ({
  waiting: t("efficiency.read.waiting", "The score is ready as soon as every layer is read."),
  remote: t("efficiency.read.remote", "Checking efficiency needs every layer"),
  local: t("efficiency.read.local", "Check how efficiently this image is built"),
});

/** What's in the way of a score: reading, downloading, or a button to start. Null once it's ready. */
function Pending({ eff, source, compact = false }: { eff: LayerRead; source: EfficiencySource; compact?: boolean }) {
  const t = useT();
  return <ReadPending read={eff} source={source} copy={readCopy(t)} compact={compact} />;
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
  const t = useT();
  const text = label ?? t("efficiency.layer.name", "Layer {{number}}", { number: String(layer + 1) });
  return (
    <AriaButton className="eff-chip" data-removed={removed || undefined} onPress={onPress} aria-label={t("efficiency.showInLayers", "{{name}}: show in Layers", { name: text })}>
      {text}
    </AriaButton>
  );
}

function PathRow({ path, folder, size, detail, chips, onPress }: { path: string; folder?: boolean; size: number; detail?: ReactNode; chips?: ReactNode; onPress: () => void }) {
  const t = useT();
  const Icon = folder ? Folder : File;
  return (
    <li className="eff-row">
      <AriaButton className="eff-path" onPress={onPress} aria-label={t("efficiency.showInLayers", "{{name}}: show in Layers", { name: path })}>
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
  const t = useT();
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
          {all ? t("efficiency.rows.fewer", "Show Fewer") : t("efficiency.rows.more", "Show {{count}} More", { count: hidden })}
        </Button>
      )}
      {more > 0 && (all || items.length <= first) && <p className="eff-omitted subtle">{t("efficiency.rows.omitted", { one: "And {{count}} more file.", other: "And {{count}} more files." }, { count: more })}</p>}
    </>
  );
}

const SUGGESTION_ICON: Record<EfficiencySuggestion["kind"], typeof Recycle> = { cache: Recycle, buildTools: Wrench, context: PackageX };

function fileChips(t: Translate, f: EfficiencyFile, reveal: (target: LayerTarget) => void) {
  return (
    <>
      <LayerChip layer={f.layer} onPress={() => reveal({ path: f.path, layer: f.layer, files: "layer" })} />
      {f.removedIn != null && <LayerChip layer={f.removedIn} label={t("efficiency.layer.deletedIn", "Deleted in {{number}}", { number: String(f.removedIn + 1) })} removed onPress={() => reveal({ path: f.path, layer: f.removedIn, files: "layer" })} />}
    </>
  );
}

function SuggestionCard({ s, reveal }: { s: EfficiencySuggestion; reveal: (t: LayerTarget) => void }) {
  const t = useT();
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
          <span className="subtle">{t("efficiency.suggestion.ignore", "Add to .dockerignore")}</span>
          <code className="mono" translate="no">
            {ignore}
          </code>
          <CopyButton value={`${ignore}\n`} label={t("efficiency.suggestion.copyIgnore", "Copy .dockerignore lines")} copied={t("efficiency.suggestion.copiedIgnore", "Copied .dockerignore lines")} />
        </div>
      )}
      <Rows
        items={s.files}
        first={4}
        more={s.more}
        label={t("efficiency.suggestion.files", "Files for: {{title}}", { title: s.title })}
        render={(f) => <PathRow key={`${f.path}:${f.layer}`} path={f.path} folder={f.folder} size={f.size} chips={fileChips(t, f, reveal)} onPress={() => reveal({ path: f.path, layer: f.removedIn ?? f.layer, files: f.removedIn != null ? "layer" : "all" })} />}
      />
    </li>
  );
}

// ───────────── The report ─────────────

export function EfficiencyReport({ e, reveal }: { e: ImageEfficiency; reveal: (t: LayerTarget) => void }) {
  const t = useT();
  const tone = scoreTone(e.score);
  const layers = useMemo(() => [...e.layers].sort((a, b) => b.bytes - a.bytes || a.layer - b.layer), [e.layers]);
  const share = e.totalBytes ? (e.wastedBytes / e.totalBytes) * 100 : 0;
  return (
    <div className="summary efficiency">
      <Facts label={t("efficiency.label", "Efficiency")}>
        <Fact icon={Gauge} label={t("efficiency.label", "Efficiency")}>
          <span className="eff-score num" data-tone={tone}>
            {formatScore(e.score)}
          </span>
          <span className="eff-meter" aria-hidden="true">
            <span className="eff-meter-fill" data-tone={tone} style={{ inlineSize: `${Math.max(0, Math.min(1, e.score)) * 100}%` }} />
          </span>
        </Fact>
        <Fact icon={Recycle} label={t("efficiency.facts.wasted.label", "Wasted space")}>
          <span className="num">{formatBytes(e.wastedBytes)}</span>
          <span className="subtle">{` · ${e.wastedBytes ? (share < 0.1 ? t("efficiency.facts.wasted.underTenth", "under 0.1% of the image") : t("efficiency.facts.wasted.share", "{{percent}}% of the image", { percent: share.toFixed(1) })) : t("efficiency.facts.wasted.none", "nothing written twice")}`}</span>
        </Fact>
        <Fact icon={HardDrive} label={t("efficiency.facts.files", "Files in the image")}>
          <span className="num">{formatBytes(e.bytes)}</span>
          <span className="subtle">{` · ${t("efficiency.files.count", { one: "{{count}} file", other: "{{count}} files" }, { count: e.files })}`}</span>
        </Fact>
        {e.hiddenBytes > 0 && (
          <Fact icon={FolderX} label={t("efficiency.facts.hidden.label", "In deleted folders")}>
            <span className="num">{formatBytes(e.hiddenBytes)}</span>
            <span className="subtle">{` · ${t("efficiency.facts.hidden.note", "not in the score")}`}</span>
          </Fact>
        )}
      </Facts>
      <p className="eff-note subtle">
        {t("efficiency.note.scored", "Scored the way Dive scores images. A file written in one layer and then changed or deleted in a later one still takes space in the layer that wrote it, so every copy counts as waste.")}
        {e.hiddenBytes > 0 && ` ${t("efficiency.note.hidden", "Files inside folders a later step deleted take space too, though Dive doesn't count them.")}`}
      </p>

      {e.suggestions.length > 0 && (
        <Section id="efficiency-suggestions" title={t("efficiency.suggestions.title", "Suggestions")} count={e.suggestions.length}>
          <ul className="eff-suggestions" aria-label={t("efficiency.suggestions.title", "Suggestions")}>
            {e.suggestions.map((s) => (
              <SuggestionCard key={s.id} s={s} reveal={reveal} />
            ))}
          </ul>
        </Section>
      )}

      <Section id="efficiency-wasted" title={t("efficiency.wasted.title", "Wasted files")} count={formatCount(e.wastedFiles)}>
        {e.wasted.length === 0 ? (
          <p className="eff-empty subtle">{t("efficiency.wasted.empty", "No file is written in one layer and then changed or deleted in another.")}</p>
        ) : (
          <Rows
            items={e.wasted}
            label={t("efficiency.wasted.list", "Wasted files, largest first")}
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
                      label={s.removed ? t("efficiency.layer.deletedIn", "Deleted in {{number}}", { number: String(s.layer + 1) }) : undefined}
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
        <Section id="efficiency-hidden" title={t("efficiency.hidden.title", "Deleted folders")} count={e.hidden.length}>
          <Rows
            items={e.hidden}
            label={t("efficiency.hidden.list", "Folders a later layer deleted, largest first")}
            render={(h) => (
              <PathRow
                key={`${h.path}:${h.removedIn}`}
                path={h.path}
                folder
                size={h.bytes}
                detail={h.opaque ? t("efficiency.hidden.emptied", { one: "{{count}} file, emptied and made again", other: "{{count}} files, emptied and made again" }, { count: h.files }) : t("efficiency.files.count", { one: "{{count}} file", other: "{{count}} files" }, { count: h.files })}
                chips={
                  <>
                    {h.layers.map((l) => (
                      <LayerChip key={l} layer={l} onPress={() => reveal({ path: h.path, layer: l, files: "all" })} />
                    ))}
                    <LayerChip layer={h.removedIn} label={t("efficiency.layer.deletedIn", "Deleted in {{number}}", { number: String(h.removedIn + 1) })} removed onPress={() => reveal({ path: h.path, layer: h.removedIn, files: "layer" })} />
                  </>
                }
                onPress={() => reveal({ path: h.path, layer: h.removedIn, files: "layer" })}
              />
            )}
          />
        </Section>
      )}

      <Section id="efficiency-files" title={t("efficiency.largestFiles.title", "Largest files")} count={e.largestFiles.length || undefined}>
        <Rows
          items={e.largestFiles}
          label={t("efficiency.largestFiles.list", "Largest files in the image")}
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

      <Section id="efficiency-folders" title={t("efficiency.largestFolders.title", "Largest folders")} count={e.largestFolders.length || undefined}>
        <Rows
          items={e.largestFolders}
          label={t("efficiency.largestFolders.list", "Largest folders in the image")}
          render={(f) => <PathRow key={f.path} path={f.path} folder size={f.size} detail={t("efficiency.files.count", { one: "{{count}} file", other: "{{count}} files" }, { count: f.files })} onPress={() => reveal({ path: f.path, layer: null, files: "all" })} />}
        />
      </Section>

      <Section id="efficiency-layers" title={t("efficiency.layers.title", "Biggest layers")} count={layers.length}>
        <Rows
          items={layers}
          label={t("efficiency.layers.list", "Layers, biggest first")}
          render={(l) => (
            <li key={l.layer} className="eff-row">
              <AriaButton className="eff-path" onPress={() => reveal({ path: null, layer: l.layer, files: "layer" })} aria-label={t("efficiency.showInLayers", "{{name}}: show in Layers", { name: t("efficiency.layer.name", "Layer {{number}}", { number: String(l.layer + 1) }) })}>
                <Layers size={14} className="subtle" aria-hidden="true" />
                <span className="eff-layer-index num">{l.layer + 1}</span>
                <code className="mono truncate" translate="no" title={l.instruction || undefined}>
                  {l.instruction ? <Instruction text={l.instruction} /> : <span className="subtle">{t("efficiency.layer.name", "Layer {{number}}", { number: String(l.layer + 1) })}</span>}
                </code>
              </AriaButton>
              {l.wasted > 0 && <span className="eff-detail subtle">{t("efficiency.layers.wasted", "{{size}} wasted", { size: formatBytes(l.wasted) })}</span>}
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
  const t = useT();
  const pending = <Pending eff={eff} source={source} />;
  if (!eff.complete) return pending;
  if (eff.efficiency.error) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("efficiency.error.title", "Couldn't score this image")} actions={<Button size="sm" onPress={() => void eff.efficiency.refetch()}>{t("efficiency.error.retry", "Try Again")}</Button>}>
        {eff.efficiency.error.message}
      </Banner>
    );
  }
  if (!eff.efficiency.data) return <SkeletonRows rows={6} label={t("efficiency.scoring", "Scoring the image")} />;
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
  const t = useT();
  if (record.engine !== engine || record.status !== "succeeded") return null;

  const href = current ? `/images/${encodeURIComponent(reference(current))}?tab=efficiency` : null;
  const body = () => {
    if (!record.imageId) return <p className="eff-empty subtle">{t("efficiency.card.noRecord", "Quayside didn't record which image this build made. Build it again to see how efficient it is.")}</p>;
    if (images.isPending) return <SkeletonRows rows={2} label={t("efficiency.card.loadingImages", "Loading images")} />;
    if (!current) return <p className="eff-empty subtle">{t("efficiency.card.gone", "The image this build made is no longer on this engine.")}</p>;
    const waiting = <Pending eff={now} source={nowSource!} compact />;
    if (!now.complete) return waiting;
    const e = now.efficiency.data;
    if (!e) return now.efficiency.error ? <p className="eff-empty subtle">{now.efficiency.error.message}</p> : <SkeletonRows rows={2} label={t("efficiency.scoring", "Scoring the image")} />;
    return (
      <>
        <dl className="eff-card-stats">
          <div>
            <dt>{t("efficiency.label", "Efficiency")}</dt>
            <dd className="eff-score num" data-tone={scoreTone(e.score)}>
              {formatScore(e.score)}
            </dd>
          </div>
          <div>
            <dt>{t("efficiency.card.wasted", "Wasted")}</dt>
            <dd className="num">{formatBytes(e.wastedBytes)}</dd>
          </div>
          <div>
            <dt>{t("efficiency.card.image", "Image")}</dt>
            <dd className="num">{formatBytes(e.totalBytes)}</dd>
          </div>
          {e.suggestions.length > 0 && (
            <div>
              <dt>{t("efficiency.suggestions.title", "Suggestions")}</dt>
              <dd className="num">{e.suggestions.length}</dd>
            </div>
          )}
        </dl>
        {e.score < 0.9 && (
          <Banner tone="warn" icon={TriangleExclamationPoint} title={t("efficiency.card.below.title", "Below 90%, where Dive's CI check fails")} quiet>
            {t("efficiency.card.below.stored", "{{size}} is stored more than once or deleted by a later step.", { size: formatBytes(e.wastedBytes) })}
            {` ${e.suggestions.length > 0 ? t("efficiency.card.below.suggestions", { one: "{{count}} suggestion on the Efficiency tab say what to change.", other: "{{count}} suggestions on the Efficiency tab say what to change." }, { count: e.suggestions.length }) : t("efficiency.card.below.files", "The Efficiency tab lists the files responsible.")}`}
          </Banner>
        )}
        {comparison(e)}
      </>
    );
  };

  const comparison = (e: ImageEfficiency) => {
    if (builds.isPending) return null;
    if (!previous) return <p className="eff-compare subtle">{tag != null ? t("efficiency.compare.first", "This is the first build of {{name}} in the history, so there's nothing to compare with yet.", { name: tag }) : t("efficiency.compare.firstUntagged", "This is the first build of this image in the history, so there's nothing to compare with yet.")}</p>;
    if (!previous.imageId) return <p className="eff-compare subtle">{tag != null ? t("efficiency.compare.noRecord", "Quayside didn't record which image the previous build of {{name}} made, so there's nothing to compare with.", { name: tag }) : t("efficiency.compare.noRecordUntagged", "Quayside didn't record which image the previous build of this image made, so there's nothing to compare with.")}</p>;
    if (previous.imageId === record.imageId) return <p className="eff-compare subtle">{t("efficiency.compare.same", "The previous build made the same image, so nothing changed.")}</p>;
    if (!before) return <p className="eff-compare subtle">{tag != null ? t("efficiency.compare.gone", "The image from the previous build of {{name}} is no longer on this engine, so there's nothing to compare with.", { name: tag }) : t("efficiency.compare.goneUntagged", "The image from the previous build of this image is no longer on this engine, so there's nothing to compare with.")}</p>;
    if (!then.complete) {
      if (then.job?.status === "running") return <p className="eff-compare subtle">{t("efficiency.compare.reading", "Reading the previous build's image to compare…")}</p>;
      return (
        <p className="eff-compare subtle">
          {`${t("efficiency.compare.offer", "Compare with the previous build's image.")} `}
          <Button size="sm" onPress={then.start}>
            {t("efficiency.compare.read", "Read Its Layers")}
          </Button>
        </p>
      );
    }
    const old = then.efficiency.data;
    if (!old) return null;
    const parts = describeChange(compareEfficiency(e, old), formatBytes);
    return (
      <p className="eff-compare">
        <span className="subtle">{`${t("efficiency.compare.since", "Since the previous build:")} `}</span>
        {parts.map((p, i) => (
          <span key={p.text}>
            {i > 0 && ", "}
            <span data-tone={p.better == null ? undefined : p.better ? "ok" : "danger"}>{p.text}</span>
          </span>
        ))}
        <span className="subtle">{`. ${t("efficiency.compare.before", "It was {{score}} with {{size}} wasted.", { score: formatScore(old.score), size: formatBytes(old.wastedBytes) })}`}</span>
      </p>
    );
  };

  return (
    <section className="eff-card" aria-labelledby="build-efficiency-title">
      <div className="eff-card-head">
        <Lightbulb size={16} className="subtle" aria-hidden="true" />
        <h2 id="build-efficiency-title" className="stencil">
          {t("efficiency.label", "Efficiency")}
        </h2>
        <span className="toolbar-spacer" />
        {href && now.efficiency.data && (
          <Link className="link eff-card-link" href={href}>
            {t("efficiency.card.details", "Details")}
            <ArrowRight size={14} aria-hidden="true" />
          </Link>
        )}
      </div>
      {body()}
    </section>
  );
}
