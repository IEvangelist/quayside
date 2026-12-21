import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { ArrowLeft, ArrowLeftRight, ArrowRight, ChevronDown, ChevronRight, Copy, CornerDownRight, Download, ExternalLink, Folder, PackageSearch, SquareDot, SquareEqual, SquareMinus, SquarePlus, TriangleExclamationPoint } from "lucide-react";
import { useCallback, useDeferredValue, useEffect, useId, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Link, Tab, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { CompareDialog } from "../components/CompareDialog";
import { DetailHeader, MetaItem } from "../components/DetailLayout";
import { DiffView } from "../components/ai/DiffView";
import { FilePreview } from "../components/FilePreview";
import { Instruction, PaneNote, useWatching } from "../components/LayerBrowser";
import { ReadPending, useReadLayers, type ImageSource, type LayerRead, type ReadCopy } from "../components/LayerRead";
import { NoResults } from "../components/NoResults";
import { useListPackages, useSbomTool, useSyftInstall } from "../components/Packages";
import { Section } from "../components/Section";
import { ActionMenu, Banner, Button, EmptyState, IconButton, SearchFilter, Segmented, SkeletonRows } from "../components/ui";
import {
  api,
  type CompareEvent,
  type CompareLayers,
  type ComparePair,
  type CompareRow,
  type CompareSemantic,
  type CompareSide,
  type CompareTotals,
  type EngineErrorPayload,
  type FileEntry,
  type Image,
  type ImageLayers,
} from "../lib/api";
import { useActivity } from "../lib/activity";
import {
  CHANGE,
  compareHref,
  countChanges,
  describeWhat,
  folderOf,
  imageReference,
  listItems,
  matchesImage,
  nameOf,
  packageChange,
  packageGroups,
  parseCompareRef,
  R,
  sizeChange,
  WHAT,
  type CompareRef,
  type FileFilter,
  type ListItem,
  type PackageFilter,
} from "../lib/compare";
import { useActiveKind } from "../lib/engine";
import { fileType } from "../lib/fileTypes";
import { formatBytes, formatCount, pluralize, shortId } from "../lib/format";
import { KIND, modeString } from "../lib/layers";
import { packageType } from "../lib/packages";
import { useImages } from "../lib/queries";

// ───────────── The two images ─────────────

interface Side {
  ref: CompareRef | null;
  source: ImageSource | null;
  /** What people call it: the reference, or "Untagged" and a short ID. */
  name: string;
  /** A local reference that isn't on this engine. */
  missing: boolean;
  image: Image | null;
}

function useSide(ref: CompareRef | null, images: Image[] | undefined): Side {
  const kind = ref?.kind;
  const value = ref?.ref;
  const platform = ref?.kind === "remote" ? ref.platform : null;
  return useMemo(() => {
    if (!ref) return { ref, source: null, name: "", missing: false, image: null };
    if (ref.kind === "remote") return { ref, source: { kind: "remote", reference: ref.ref, platform: ref.platform }, name: ref.ref, missing: false, image: null };
    const image = images?.find((i) => matchesImage(i, ref.ref)) ?? null;
    if (!image) return { ref, source: null, name: ref.ref, missing: !!images, image: null };
    const reference = imageReference(image);
    return {
      ref,
      source: { kind: "local", imageId: image.id, reference: reference ?? image.id, sizeBytes: image.sizeBytes },
      name: reference ?? `Untagged ${shortId(image.id)}`,
      missing: false,
      image,
    };
  }, [kind, value, platform, images]); // eslint-disable-line react-hooks/exhaustive-deps
}

// ───────────── Running a comparison ─────────────

interface Comparison {
  status: "running" | "done" | "failed" | "cancelled";
  semantic: CompareSemantic | null;
  layers: CompareLayers | null;
  rows: CompareRow[];
  totals: CompareTotals | null;
  error: EngineErrorPayload | null;
}

/** Finished comparisons, so coming back to one (or flipping tabs) doesn't run it again. */
const finished = new Map<string, Comparison>();
const KEEP = 4;

const chainKey = (info: ImageLayers) => info.layers.map((l) => l.diffId).join(",");

/** Compares two images once both are read, streaming the files in as Quayside finds them. */
function useComparison(a: CompareSide | null, b: CompareSide | null) {
  const key = a && b ? `${a.engine ?? "remote"}:${chainKey(a.summary)}|${b.engine ?? "remote"}:${chainKey(b.summary)}` : null;
  const sides = useRef({ a, b });
  sides.current = { a, b };
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<Comparison | null>(() => (key ? (finished.get(key) ?? null) : null));

  useEffect(() => {
    const { a, b } = sides.current;
    if (!key || !a || !b) {
      setState(null);
      return;
    }
    const known = finished.get(key);
    if (known) {
      setState(known);
      return;
    }
    let live = true;
    let settled = false;
    const jobId = `compare-${crypto.randomUUID()}`;
    let current: Comparison = { status: "running", semantic: null, layers: null, rows: [], totals: null, error: null };
    setState(current);
    const onEvent = (e: CompareEvent) => {
      if (!live) return;
      if (e.kind === "summary") current = { ...current, semantic: e.semantic, layers: e.layers };
      else if (e.kind === "files") current = { ...current, rows: current.rows.concat(e.rows) };
      else current = { ...current, totals: e.totals };
      setState(current);
    };
    api.layersCompare(a, b, jobId, onEvent).then(
      () => {
        settled = true;
        if (!live) return;
        current = { ...current, status: "done" };
        finished.set(key, current);
        while (finished.size > KEEP) finished.delete(finished.keys().next().value!);
        setState(current);
      },
      (error: EngineErrorPayload) => {
        settled = true;
        if (live) setState({ ...current, status: error.code === "cancelled" ? "cancelled" : "failed", error });
      },
    );
    return () => {
      live = false;
      if (!settled) void api.cancelJob(jobId).catch(() => undefined);
    };
  }, [key, attempt]);

  const retry = useCallback(() => {
    if (key) finished.delete(key);
    setAttempt((n) => n + 1);
  }, [key]);
  return { comparison: key ? state : null, retry };
}

// ───────────── Marks ─────────────

type MarkKind = "added" | "removed" | "modified" | "shared";

const MARK: Record<MarkKind, { icon: typeof SquarePlus; label: string }> = {
  added: { icon: SquarePlus, label: "Added" },
  removed: { icon: SquareMinus, label: "Removed" },
  modified: { icon: SquareDot, label: "Changed" },
  shared: { icon: SquareEqual, label: "Shared" },
};

/** Added, removed, changed or shared: a shape and a word, tinted, never color alone. */
function Mark({ kind }: { kind: MarkKind }) {
  const { icon: Icon, label } = MARK[kind];
  return (
    <span className="change-mark" data-change={kind}>
      <Icon size={12} aria-hidden="true" />
      {label}
    </span>
  );
}

const pairMark = (p: ComparePair): MarkKind | null => (p.a === p.b ? null : p.a == null ? "added" : p.b == null ? "removed" : "modified");
const rowMark = (row: CompareRow): MarkKind => (row[R.change] === CHANGE.added ? "added" : row[R.change] === CHANGE.removed ? "removed" : "modified");

// ───────────── Summary ─────────────

const SETTING_LABELS: Record<string, string> = {
  entrypoint: "Entrypoint",
  cmd: "Command",
  user: "User",
  workdir: "Working folder",
  stopSignal: "Stop signal",
  healthcheck: "Health check",
};

const SENSITIVE = /(pass(word|wd)?|secret|token|api[_-]?key|private[_-]?key|credential|auth)/i;
const MASK = "••••••••";

function Value({ value, empty = "Not set", hidden, mono = true }: { value: string | null; empty?: string; hidden?: boolean; mono?: boolean }) {
  if (value == null) return <span className="subtle">{empty}</span>;
  if (hidden) return <span aria-label="Hidden value">{MASK}</span>;
  if (value === "") return <span className="subtle">(empty)</span>;
  if (!mono) return <span>{value}</span>;
  return (
    <code className="mono" translate="no">
      {value}
    </code>
  );
}

/** Rows of `[label, a, b]`, changed ones marked. */
function CompareTable({ names, head, rows, caption }: { names: [string, string]; head: string; rows: { key: string; label: ReactNode; a: ReactNode; b: ReactNode; mark: MarkKind | null }[]; caption: string }) {
  return (
    <div className="cmp-table-frame">
      <table className="kv cmp-table">
        <caption className="visually-hidden">{caption}</caption>
        <thead>
          <tr>
            <th scope="col">{head}</th>
            <th scope="col" className="cmp-col">
              <span className="truncate mono" title={names[0]} translate="no">
                {names[0]}
              </span>
            </th>
            <th scope="col" className="cmp-col">
              <span className="truncate mono" title={names[1]} translate="no">
                {names[1]}
              </span>
            </th>
            <th scope="col" className="cmp-mark-col">
              <span className="visually-hidden">Difference</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr key={r.key} data-change={r.mark ?? undefined}>
              <th scope="row">
                <span className="kv-key" title={typeof r.label === "string" ? r.label : undefined}>
                  {r.label}
                </span>
              </th>
              <td>{r.a}</td>
              <td>{r.b}</td>
              <td className="cmp-mark-col">{r.mark && <Mark kind={r.mark} />}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** A list of keyed values (environment, labels, ports, volumes): what differs, then the rest on request. */
function PairSection({ id, title, pairs, names, sets = false, secrets = false, empty }: { id: string; title: string; pairs: ComparePair[]; names: [string, string]; sets?: boolean; secrets?: boolean; empty: string }) {
  const [showSame, setShowSame] = useState(false);
  const [reveal, setReveal] = useState(false);
  const changed = pairs.filter((p) => p.a !== p.b);
  const same = pairs.length - changed.length;
  const shown = showSame ? [...changed, ...pairs.filter((p) => p.a === p.b)] : changed;
  const hasSecret = secrets && pairs.some((p) => SENSITIVE.test(p.key));
  const present = (v: string | null) => (v == null ? <span className="subtle">No</span> : <span>Yes</span>);
  return (
    <Section
      id={`compare-${id}`}
      title={title}
      count={changed.length ? `${formatCount(changed.length)} of ${formatCount(pairs.length)} differ` : pairs.length || undefined}
      actions={
        hasSecret && (
          <Button size="sm" variant="quiet" onPress={() => setReveal((v) => !v)}>
            {reveal ? "Hide Secrets" : "Show Secrets"}
          </Button>
        )
      }
    >
      {pairs.length === 0 ? (
        <p className="eff-empty subtle">{empty}</p>
      ) : (
        <>
          {changed.length === 0 && !showSame ? (
            <p className="eff-empty subtle">{`The same in both images (${pluralize(pairs.length, sets ? "entry" : "value", sets ? "entries" : "values")}).`}</p>
          ) : (
            <CompareTable
              names={names}
              head={sets ? "Name" : "Key"}
              caption={title}
              rows={shown.map((p) => {
                const hidden = secrets && !reveal && SENSITIVE.test(p.key);
                return {
                  key: p.key,
                  label: (
                    <code className="mono" translate="no">
                      {p.key}
                    </code>
                  ),
                  a: sets ? present(p.a) : <Value value={p.a} hidden={hidden && p.a != null} />,
                  b: sets ? present(p.b) : <Value value={p.b} hidden={hidden && p.b != null} />,
                  mark: pairMark(p),
                };
              })}
            />
          )}
          {same > 0 && changed.length > 0 && (
            <Button size="sm" variant="quiet" className="eff-more" onPress={() => setShowSame((v) => !v)}>
              {showSame ? "Hide Unchanged" : `Show ${formatCount(same)} Unchanged`}
            </Button>
          )}
        </>
      )}
    </Section>
  );
}

function SummaryView({ s, totals, names, sides }: { s: CompareSemantic; totals: CompareTotals | null; names: [string, string]; sides: [Side, Side] }) {
  const os = s.os.map((o) => o && (o.pretty || [o.name || o.id, o.version].filter(Boolean).join(" "))) as [string | null, string | null];
  const mark = (a: string | null, b: string | null): MarkKind | null => (a === b ? null : a == null ? "added" : b == null ? "removed" : "modified");
  const text = (a: string | null, b: string | null, empty = "Unknown", mono = true) => ({ a: <Value value={a} empty={empty} mono={mono} />, b: <Value value={b} empty={empty} mono={mono} />, mark: mark(a, b) });
  const number = (a: number, b: number, format: (n: number) => string) => ({
    a: <span className="num">{format(a)}</span>,
    b: (
      <span className="num">
        {format(b)}
        {a !== b && <span className="subtle">{` (${b > a ? "+" : "−"}${format(Math.abs(b - a))})`}</span>}
      </span>
    ),
    mark: a === b ? null : ("modified" as MarkKind),
  });
  const rows = [
    { key: "os", label: "Base OS", ...text(os[0], os[1], "No os-release", false) },
    { key: "platform", label: "Platform", ...text(s.platform[0], s.platform[1]) },
    { key: "bytes", label: "Size", ...number(s.bytes[0], s.bytes[1], formatBytes) },
    { key: "layers", label: "Layers", ...number(s.layers[0], s.layers[1], formatCount) },
    ...(totals ? [{ key: "files", label: "Files", ...number(totals.files[0], totals.files[1], formatCount) }] : []),
    ...s.settings.map((p) => ({ key: p.key, label: SETTING_LABELS[p.key] ?? p.key, ...text(p.a, p.b, "Not set") })),
  ];
  const unknown = !s.config[0] || !s.config[1];
  return (
    <div className="summary compare-summary">
      {unknown && (
        <Banner tone="info" icon={TriangleExclamationPoint} title="Some settings aren't known">
          {`Quayside couldn't read the run settings of ${[!s.config[0] && names[0], !s.config[1] && names[1]].filter(Boolean).join(" or ")}, so its command, environment and labels show as not set.`}
        </Banner>
      )}
      <Section id="compare-image" title="Image" count={rows.filter((r) => r.mark).length ? `${rows.filter((r) => r.mark).length} differ` : undefined}>
        <CompareTable names={names} head="Setting" caption="Image settings" rows={rows} />
        <p className="eff-note subtle">Sizes are uncompressed, as the layers sit on disk.</p>
      </Section>
      <PackagesSection sides={sides} names={names} />
      <PairSection id="env" title="Environment" pairs={s.env} names={names} secrets empty="Neither image sets environment variables." />
      <PairSection id="ports" title="Exposed ports" pairs={s.ports} names={names} sets empty="Neither image exposes ports." />
      <PairSection id="volumes" title="Volumes" pairs={s.volumes} names={names} sets empty="Neither image declares volumes." />
      <PairSection id="labels" title="Labels" pairs={s.labels} names={names} empty="Neither image has labels." />
    </div>
  );
}

// ───────────── Packages ─────────────

/** Rows the package table shows before Show More. */
const PACKAGE_ROWS = 300;

/** Asks to list a local image's packages, with the same Syft job the Packages tab runs. */
function ListPackagesPrompt({ name, reference, imageId }: { name: string; reference: string; imageId: string }) {
  const tool = useSbomTool();
  const { install, getting } = useSyftInstall();
  const { generate, busy } = useListPackages(reference, imageId);
  return (
    <li className="cmp-package-prompt">
      <span>
        {"Packages in "}
        <span className="mono" translate="no">
          {name}
        </span>
        {busy ? " are being listed…" : " haven't been listed yet."}
      </span>
      {tool.data || tool.isPending ? (
        <Button size="sm" icon={PackageSearch} isPending={busy} isDisabled={busy || !tool.data} onPress={generate}>
          List Packages
        </Button>
      ) : (
        <Button size="sm" icon={PackageSearch} isPending={getting} isDisabled={getting} onPress={() => void install()}>
          Get Syft
        </Button>
      )}
    </li>
  );
}

/** Packages added, removed or at another version, paired by type and name, from both images' saved lists. */
function PackagesSection({ sides, names }: { sides: [Side, Side]; names: [string, string] }) {
  const engine = useActiveKind();
  const ids = sides.map((s) => (s.source?.kind === "local" ? s.source.imageId : null)) as [string | null, string | null];
  const remotes = sides.map((s) => (s.source && s.source.kind !== "local" ? s.source.reference : null)) as [string | null, string | null];
  const result = useQuery({
    queryKey: [engine, "packages", "compare", ids[0] ?? "", ids[1] ?? "", remotes[0] ?? "", remotes[1] ?? ""],
    queryFn: () => api.imagePackagesCompare(engine, ids[0], ids[1], remotes[0], remotes[1]),
    staleTime: 0,
  });
  const [filter, setFilter] = useState<PackageFilter>("all");
  const [query, setQuery] = useState("");
  const [showAll, setShowAll] = useState(false);
  const diff = result.data?.diff ?? null;
  const groups = useMemo(() => (diff ? packageGroups(diff.changes, filter, query) : []), [diff, filter, query]);
  const counts = useMemo(() => {
    const c = { all: diff?.changes.length ?? 0, added: 0, removed: 0, changed: 0 };
    for (const p of diff?.changes ?? []) c[packageChange(p)]++;
    return c;
  }, [diff]);

  const body = () => {
    if (result.isPending) return <SkeletonRows rows={2} label="Loading packages" />;
    if (result.error) return <p className="eff-empty subtle">{result.error.message}</p>;
    if (!diff) {
      return (
        <>
          <p className="eff-note subtle">{"Packages are compared from the lists Syft saves on each image's Packages tab, or the SBOM a registry image's registry holds, by type and name."}</p>
          <ul className="cmp-package-prompts">
            {sides.map((side, i) =>
              result.data?.lists[i] ? (
                <li key={i} className="cmp-package-prompt">
                  <span>
                    <span className="mono" translate="no">
                      {side.name}
                    </span>
                    {` has ${pluralize(result.data.lists[i]!.packages, "package")} ${result.data.lists[i]!.fromRegistry ? "in its registry's SBOM" : "listed"}.`}
                  </span>
                </li>
              ) : side.source?.kind === "local" ? (
                <ListPackagesPrompt key={i} name={side.name} reference={side.source.reference} imageId={side.source.imageId} />
              ) : (
                <li key={i} className="cmp-package-prompt">
                  <span>
                    <span className="mono" translate="no">
                      {side.name}
                    </span>
                    {` is read from its registry. ${result.data?.notes[i] ?? "Pull it first to compare its packages."}`}
                  </span>
                </li>
              ),
            )}
          </ul>
        </>
      );
    }
    if (diff.changes.length === 0) return <p className="eff-empty subtle">{`The same packages at the same versions in both images (${pluralize(diff.unchanged, "package")}).`}</p>;
    let left = showAll ? Infinity : PACKAGE_ROWS;
    const shownGroups = groups.map((g) => {
      const take = g.changes.slice(0, Math.max(0, left));
      left -= take.length;
      return { ...g, take };
    });
    const total = groups.reduce((n, g) => n + g.changes.length, 0);
    return (
      <>
        <div className="layer-files-bar" role="search">
          <Segmented<PackageFilter>
            label="Show"
            value={filter}
            onChange={setFilter}
            options={[
              { id: "all", label: `All ${formatCount(counts.all)}` },
              { id: "added", label: `Added ${formatCount(counts.added)}` },
              { id: "removed", label: `Removed ${formatCount(counts.removed)}` },
              { id: "changed", label: `Changed ${formatCount(counts.changed)}` },
            ]}
          />
          <SearchFilter label="Filter packages" value={query} onChange={setQuery} placeholder="Filter packages…" />
        </div>
        {total === 0 ? (
          <NoResults query={query || undefined} what="packages" onClear={() => (setQuery(""), setFilter("all"))} compact />
        ) : (
          <div className="cmp-table-frame">
            <table className="kv cmp-table cmp-packages">
              <caption className="visually-hidden">Packages that differ, by type</caption>
              <thead>
                <tr>
                  <th scope="col">Package</th>
                  <th scope="col" className="cmp-col">
                    <span className="truncate mono" title={names[0]} translate="no">
                      {names[0]}
                    </span>
                  </th>
                  <th scope="col" className="cmp-col">
                    <span className="truncate mono" title={names[1]} translate="no">
                      {names[1]}
                    </span>
                  </th>
                  <th scope="col" className="cmp-mark-col">
                    <span className="visually-hidden">Difference</span>
                  </th>
                </tr>
              </thead>
              {shownGroups
                .filter((g) => g.take.length > 0)
                .map((g) => (
                  <tbody key={g.type}>
                    <tr className="cmp-group">
                      <th scope="rowgroup" colSpan={4}>
                        {`${packageType(g.type).label} · ${formatCount(g.changes.length)}`}
                      </th>
                    </tr>
                    {g.take.map((c) => {
                      const kind = packageChange(c);
                      return (
                        <tr key={`${c.type}:${c.name}`} data-change={kind === "changed" ? "modified" : kind}>
                          <th scope="row">
                            <code className="mono kv-key" title={c.name} translate="no">
                              {c.name}
                            </code>
                          </th>
                          <td>
                            <Value value={c.a} empty="Not installed" />
                          </td>
                          <td>
                            <Value value={c.b} empty="Not installed" />
                          </td>
                          <td className="cmp-mark-col">
                            <Mark kind={kind === "changed" ? "modified" : kind} />
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                ))}
            </table>
          </div>
        )}
        {total > PACKAGE_ROWS && (
          <Button size="sm" variant="quiet" className="eff-more" onPress={() => setShowAll((v) => !v)}>
            {showAll ? "Show Fewer" : `Show ${formatCount(total - PACKAGE_ROWS)} More`}
          </Button>
        )}
        <p className="eff-note subtle">{`${pluralize(diff.unchanged, "package")} the same in both. Packages pair by type and name; one listed at several versions shows them all.`}</p>
      </>
    );
  };

  return (
    <Section id="compare-packages" elementId="compare-packages" title="Packages" count={diff ? (diff.changes.length ? `${formatCount(diff.changes.length)} differ` : undefined) : undefined}>
      {body()}
    </Section>
  );
}

// ───────────── Layers ─────────────

function layerHref(side: Side, index: number) {
  const layer = `tab=layers&layer=${index + 1}&files=layer`;
  if (side.source?.kind === "local") return `/images/${encodeURIComponent(side.source.reference)}?${layer}`;
  if (side.source?.kind === "remote") return `/explore/files?ref=${encodeURIComponent(side.source.reference)}${side.source.platform ? `&platform=${encodeURIComponent(side.source.platform)}` : ""}&${layer}`;
  return undefined;
}

function LayerCell({ layer, side }: { layer: CompareLayers["pairs"][number]["a"]; side: Side }) {
  if (!layer) return <span className="subtle">—</span>;
  const label = layer.instruction || `Layer ${layer.index + 1}`;
  return (
    <Link className="cmp-layer" href={layerHref(side, layer.index)}>
      <span className="eff-layer-index num">{layer.index + 1}</span>
      <code className="mono clamp-2" translate="no" title={layer.instruction || undefined}>
        {layer.instruction ? <Instruction text={layer.instruction} /> : <span className="subtle">{label}</span>}
      </code>
      <span className="cmp-layer-size num">{formatBytes(layer.size)}</span>
    </Link>
  );
}

function LayersView({ layers, sides }: { layers: CompareLayers; sides: [Side, Side] }) {
  const t = layers.totals;
  const parts = [
    t.shared ? `${pluralize(t.shared, "shared layer")} (${formatBytes(t.sharedBytes)}), identical in both` : "No shared layers",
    t.changed && `${formatCount(t.changed)} changed`,
    t.added && `${formatCount(t.added)} added`,
    t.removed && `${formatCount(t.removed)} removed`,
  ].filter(Boolean);
  const status: Record<string, MarkKind> = { shared: "shared", changed: "modified", added: "added", removed: "removed" };
  return (
    <div className="summary compare-layers">
      <p className="layer-totals">
        <span>{parts.join(" · ")}</span>
        <span className="num">{`Only in ${sides[0].name}: ${formatBytes(t.onlyBytes[0])} · only in ${sides[1].name}: ${formatBytes(t.onlyBytes[1])}`}</span>
      </p>
      <div className="cmp-table-frame">
        <table className="kv cmp-table cmp-layers">
          <caption className="visually-hidden">Layers of both images, base first</caption>
          <thead>
            <tr>
              <th scope="col" className="cmp-mark-col">
                <span className="visually-hidden">Status</span>
              </th>
              <th scope="col" className="cmp-col">
                <span className="truncate mono" title={sides[0].name} translate="no">
                  {sides[0].name}
                </span>
              </th>
              <th scope="col" className="cmp-col">
                <span className="truncate mono" title={sides[1].name} translate="no">
                  {sides[1].name}
                </span>
              </th>
            </tr>
          </thead>
          <tbody>
            {layers.pairs.map((p, i) => (
              <tr key={i} data-change={p.status === "shared" ? undefined : status[p.status]}>
                <td className="cmp-mark-col">
                  <Mark kind={status[p.status]} />
                </td>
                <td>
                  <LayerCell layer={p.a} side={sides[0]} />
                </td>
                <td>
                  <LayerCell layer={p.b} side={sides[1]} />
                  {p.status === "changed" && p.a && p.b && <span className="cmp-delta subtle num">{sizeChange(p.a.size, p.b.size, formatBytes)}</span>}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

// ───────────── Files ─────────────

const ROW_HEIGHT = 32;

function FileList({
  rows,
  items,
  active,
  label,
  collapsed,
  onActive,
  onToggle,
  onOpen,
}: {
  rows: CompareRow[];
  items: ListItem[];
  active: number;
  label: string;
  collapsed: ReadonlySet<string>;
  onActive: (i: number) => void;
  onToggle: (folder: string) => void;
  onOpen: (row: number) => void;
}) {
  const id = useId();
  const scroller = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: items.length, getScrollElement: () => scroller.current, estimateSize: () => ROW_HEIGHT, overscan: 16 });
  const current = Math.min(Math.max(0, active), Math.max(0, items.length - 1));
  useEffect(() => {
    if (items.length) virtual.scrollToIndex(current, { align: "auto" });
  }, [current, items.length, virtual]);

  const move = (to: number) => onActive(Math.max(0, Math.min(items.length - 1, to)));
  const pageRows = Math.max(1, Math.floor((scroller.current?.clientHeight ?? 320) / ROW_HEIGHT) - 1);
  const press = (item: ListItem) => (item.kind === "folder" ? onToggle(item.folder) : onOpen(item.row));
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const item = items[current];
    if (!item) return;
    const handled = () => e.preventDefault();
    switch (e.key) {
      case "ArrowDown":
        return handled(), move(current + 1);
      case "ArrowUp":
        return handled(), move(current - 1);
      case "Home":
        return handled(), move(0);
      case "End":
        return handled(), move(items.length - 1);
      case "PageDown":
        return handled(), move(current + pageRows);
      case "PageUp":
        return handled(), move(current - pageRows);
      case "ArrowRight":
        handled();
        if (item.kind === "folder" && collapsed.has(item.folder)) onToggle(item.folder);
        else move(current + 1);
        return;
      case "ArrowLeft": {
        handled();
        if (item.kind === "folder") {
          if (!collapsed.has(item.folder)) onToggle(item.folder);
          return;
        }
        for (let i = current - 1; i >= 0; i--) if (items[i].kind === "folder") return move(i);
        return;
      }
      case "Enter":
      case " ":
        handled();
        return press(item);
    }
  };

  return (
    <div ref={scroller} className="tree cmp-files" role="tree" aria-label={label} tabIndex={0} aria-activedescendant={items.length ? `${id}-${current}` : undefined} onKeyDown={onKeyDown}>
      <div className="tree-canvas" style={{ blockSize: `${virtual.getTotalSize()}px` }}>
        {virtual.getVirtualItems().map((v) => {
          const item = items[v.index];
          const common = {
            id: `${id}-${v.index}`,
            "data-index": v.index,
            ref: virtual.measureElement,
            "data-active": v.index === current || undefined,
            className: "tree-row",
            style: { transform: `translateY(${v.start}px)`, "--depth": item.kind === "folder" ? 0 : 1 } as CSSProperties,
            onClick: () => (onActive(v.index), press(item)),
          };
          if (item.kind === "folder") {
            const open = !collapsed.has(item.folder);
            return (
              <div key={v.index} {...common} role="treeitem" aria-level={1} aria-expanded={open} data-folder>
                <ChevronRight size={14} className="tree-chevron" data-open={open || undefined} aria-hidden="true" />
                <Folder size={16} className="files-icon" aria-hidden="true" />
                <span className="tree-name truncate mono" translate="no" title={item.folder}>
                  {item.folder}
                </span>
                <span className="tree-size">{pluralize(item.count, "change")}</span>
              </div>
            );
          }
          const row = rows[item.row];
          const path = row[R.path];
          const mark = rowMark(row);
          const kind = row[R.kind];
          const type = fileType({ name: nameOf(path), kind: kind === KIND.dir ? "directory" : kind === KIND.symlink ? "link" : "file", isDir: kind === KIND.dir, mode: "" });
          const Icon = type.icon;
          const link = row[R.linkB] || row[R.linkA];
          const size =
            kind === KIND.dir
              ? ""
              : row[R.change] === CHANGE.added
                ? formatBytes(row[R.sizeB])
                : row[R.change] === CHANGE.removed
                  ? formatBytes(row[R.sizeA])
                  : row[R.what] & (WHAT.size | WHAT.content)
                    ? `${formatBytes(row[R.sizeA])} → ${formatBytes(row[R.sizeB])}`
                    : formatBytes(row[R.sizeB]);
          return (
            <div key={v.index} {...common} role="treeitem" aria-level={2} data-change={mark === "modified" ? "modified" : mark}>
              <ChevronRight size={14} className="tree-chevron" data-hidden aria-hidden="true" />
              <Icon size={16} className="files-icon" data-tone={type.tone} aria-hidden="true" />
              <span className="tree-name truncate" translate="no" title={path}>
                {nameOf(path)}
              </span>
              {kind === KIND.symlink && link && (
                <span className="tree-link mono truncate" translate="no" title={link}>
                  <CornerDownRight size={12} aria-hidden="true" />
                  {row[R.linkA] && row[R.linkB] && row[R.linkA] !== row[R.linkB] ? `${row[R.linkA]} → ${row[R.linkB]}` : link}
                </span>
              )}
              {row[R.change] === CHANGE.changed && <span className="cmp-what subtle">{describeWhat(row[R.what])}</span>}
              <Mark kind={mark} />
              <span className="tree-size num">{size}</span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

function entryFor(path: string, kind: number, size: number, mode: number): FileEntry {
  return {
    name: nameOf(path),
    kind: kind === KIND.symlink ? "link" : kind === KIND.other ? "other" : kind === KIND.dir ? "directory" : "file",
    isDir: kind === KIND.dir,
    contents: "some",
    size,
    modified: null,
    mode: modeString(kind, mode),
  };
}

/** One differing path, open in place of the list: the change, then a text diff or the file itself. */
function FileDetail({ row, sides, infos, onBack }: { row: CompareRow; sides: [Side, Side]; infos: [ImageLayers, ImageLayers]; onBack: () => void }) {
  const { notify } = useActivity();
  const path = row[R.path];
  const kind = row[R.kind];
  const change = row[R.change];
  const diffA = row[R.layerA] >= 0 ? infos[0].layers[row[R.layerA]]?.diffId : undefined;
  const diffB = row[R.layerB] >= 0 ? infos[1].layers[row[R.layerB]]?.diffId : undefined;
  const bothFiles = change === CHANGE.changed && kind === KIND.file && !(row[R.what] & WHAT.kind) && !!diffA && !!diffB;
  const contentChanged = bothFiles && !!(row[R.what] & (WHAT.content | WHAT.size));
  const diff = useQuery({
    queryKey: ["compare-file", diffA, diffB, path],
    queryFn: () => api.layersCompareFile(diffA!, diffB!, path),
    enabled: contentChanged,
    staleTime: Infinity,
    gcTime: 60_000,
    retry: false,
  });
  const tool = useQuery({ queryKey: ["compare-diff-tool"], queryFn: () => api.layersDiffTool(), enabled: contentChanged, staleTime: 60_000 });
  const back = useRef<HTMLElement>(null);
  useEffect(() => back.current?.querySelector<HTMLElement>("button")?.focus({ preventScroll: true }), [path]);
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !(e.target instanceof HTMLInputElement)) {
        e.preventDefault();
        onBack();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onBack]);

  const download = async (diffId: string) => {
    const name = nameOf(path) || "file";
    const destination = await save({ defaultPath: name, title: `Save ${name}` });
    if (!destination) return;
    await api.layerFileSave(diffId, path, destination).then(
      () => notify({ tone: "ok", title: `Saved ${name}`, description: destination, action: { label: "Show in Folder", run: () => void revealItemInDir(destination) } }, "success"),
      (e: { message: string }) => notify({ tone: "danger", title: `Couldn't save ${name}`, description: e.message }, "failure"),
    );
  };
  const openInTool = () =>
    void api
      .layersDiffOpen(diffA!, diffB!, path, [sides[0].name, sides[1].name])
      .catch((e: { message: string }) => notify({ tone: "danger", title: `Couldn't open ${nameOf(path)} in ${tool.data ?? "the diff tool"}`, description: e.message }, "failure"));

  const what = change === CHANGE.changed ? describeWhat(row[R.what]) : "";
  const facts: string[] = [];
  if (change === CHANGE.added) facts.push(`Only in ${sides[1].name}`, kind === KIND.dir ? "Empty folder" : formatBytes(row[R.sizeB]));
  else if (change === CHANGE.removed) facts.push(`Only in ${sides[0].name}`, kind === KIND.dir ? "Empty folder" : formatBytes(row[R.sizeA]));
  else {
    if (row[R.what] & (WHAT.size | WHAT.content)) facts.push(`${formatBytes(row[R.sizeA])} → ${formatBytes(row[R.sizeB])}`);
    if (row[R.what] & WHAT.mode) facts.push(`${modeString(kind, row[R.modeA])} → ${modeString(kind, row[R.modeB])}`);
    if (row[R.what] & WHAT.link) facts.push(`Link ${row[R.linkA] || "—"} → ${row[R.linkB] || "—"}`);
  }

  const body = () => {
    if (change !== CHANGE.changed) {
      const side = change === CHANGE.added ? 1 : 0;
      const diffId = side ? diffB : diffA;
      if (kind === KIND.dir) return <PaneNote title="An empty folder">{`It's only in ${sides[side].name}, with nothing inside.`}</PaneNote>;
      if (kind === KIND.symlink) return <PaneNote title={`A link to ${row[side ? R.linkB : R.linkA]}`}>{`It's only in ${sides[side].name}.`}</PaneNote>;
      if (!diffId) return null;
      return (
        <FilePreview
          key={`${diffId}:${path}`}
          source={{ kind: "layer", diffId }}
          dir={folderOf(path)}
          entry={entryFor(path, kind, side ? row[R.sizeB] : row[R.sizeA], side ? row[R.modeB] : row[R.modeA])}
          onDownload={() => void download(diffId)}
        />
      );
    }
    if (!contentChanged) {
      return <PaneNote title={`Only the ${what || "details"} changed`}>{bothFiles ? "The contents are the same in both images." : facts.join(" · ")}</PaneNote>;
    }
    if (diff.isPending) return <SkeletonRows rows={8} label="Comparing the file" />;
    if (diff.error) {
      return (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={`Couldn't compare ${nameOf(path)}`} actions={<Button size="sm" onPress={() => void diff.refetch()}>Try Again</Button>}>
          {diff.error.message}
        </Banner>
      );
    }
    const d = diff.data;
    if (d.binary) return <PaneNote title="Binary files differ">{`${formatBytes(row[R.sizeA])} in ${sides[0].name}, ${formatBytes(row[R.sizeB])} in ${sides[1].name}. Save either version to look closer.`}</PaneNote>;
    if (d.lines.length === 0) return <PaneNote title="The text is the same">Only line endings or the end of the file differ.</PaneNote>;
    return (
      <div className="cmp-diff">
        {d.truncated && (
          <Banner tone="info" icon={TriangleExclamationPoint} title="Showing the start of a long change">
            Quayside reads the first megabyte of each version and shows up to 5,000 lines.
          </Banner>
        )}
        <DiffView file={path} diff={d.lines} />
      </div>
    );
  };

  return (
    <section className="cmp-detail" aria-label={`Changes to ${path}`}>
      <header className="cmp-detail-head" ref={back}>
        <IconButton size="sm" icon={ArrowLeft} label="Back to the files" onPress={onBack} />
        <Mark kind={rowMark(row)} />
        <h3 className="cmp-detail-path mono truncate" title={path} translate="no">
          {path}
        </h3>
        <span className="toolbar-spacer" />
        {contentChanged && tool.data && (
          <Button size="sm" icon={ExternalLink} onPress={openInTool}>
            Open in {tool.data}
          </Button>
        )}
        {bothFiles && (
          <ActionMenu
            label="Save a version"
            actions={[
              { id: "a", label: `From ${sides[0].name}…`, icon: Download },
              { id: "b", label: `To ${sides[1].name}…`, icon: Download },
            ]}
            onAction={(id) => void download(id === "a" ? diffA! : diffB!)}
            trigger={
              <AriaButton className="btn btn-sm btn-quiet" aria-label="Save a version">
                <Download size={16} aria-hidden="true" />
                <span className="btn-label">Save</span>
                <ChevronDown size={14} aria-hidden="true" />
              </AriaButton>
            }
          />
        )}
        <IconButton
          size="sm"
          icon={Copy}
          label="Copy path"
          onPress={() => void navigator.clipboard.writeText(path).then(() => notify({ tone: "ok", title: "Copied path" }, "info"))}
        />
      </header>
      {facts.length > 0 && <p className="layer-totals">{[what && `Changed: ${what}`, ...facts].filter(Boolean).join(" · ")}</p>}
      <div className="cmp-detail-body">{body()}</div>
    </section>
  );
}

function FilesView({ comparison, sides, infos }: { comparison: Comparison; sides: [Side, Side]; infos: [ImageLayers, ImageLayers] }) {
  const [params, setParams] = useSearchParams();
  const filter = (["added", "removed", "changed"].includes(params.get("files") ?? "") ? params.get("files") : "all") as FileFilter;
  const [query, setQuery] = useState("");
  const deferred = useDeferredValue(query);
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const [active, setActive] = useState(0);
  const [open, setOpen] = useState<number | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const rows = comparison.rows;
  const counts = useMemo(() => countChanges(rows), [rows]);
  const all = useMemo(() => listItems(rows, filter, deferred), [rows, filter, deferred]);
  const items = useMemo(() => (collapsed.size ? all.filter((it) => it.kind === "folder" || !collapsed.has(folderOf(rows[it.row][R.path]))) : all), [all, collapsed, rows]);
  const toggle = useCallback((folder: string) => setCollapsed((s) => (s.has(folder) ? new Set([...s].filter((f) => f !== folder)) : new Set([...s, folder]))), []);
  const back = useCallback(() => {
    setOpen(null);
    requestAnimationFrame(() => list.current?.querySelector<HTMLElement>(".tree")?.focus({ preventScroll: true }));
  }, []);
  const t = comparison.totals;
  const running = comparison.status === "running";
  // Once it's done, the chips count files like the header; the list also shows the folders they're in.
  const chips = t ? { all: t.added + t.removed + t.changed, added: t.added, removed: t.removed, changed: t.changed } : counts;

  if (open !== null && rows[open]) return <FileDetail row={rows[open]} sides={sides} infos={infos} onBack={back} />;

  const summary = t
    ? [
        t.added && `${formatCount(t.added)} added (${formatBytes(t.addedBytes)})`,
        t.removed && `${formatCount(t.removed)} removed (${formatBytes(t.removedBytes)})`,
        t.changed && `${formatCount(t.changed)} changed (${sizeChange(t.changedBytes[0], t.changedBytes[1], formatBytes)})`,
        `${formatCount(t.unchanged)} the same`,
      ]
        .filter(Boolean)
        .join(" · ")
    : `Comparing… ${pluralize(rows.length, "difference")} so far`;

  return (
    <div className="cmp-files-pane" ref={list}>
      <div className="layer-files-bar" role="search">
        <Segmented<FileFilter>
          label="Show"
          value={filter}
          onChange={(f) => (setParams((p) => (f === "all" ? p.delete("files") : p.set("files", f), p), { replace: true }), setActive(0))}
          options={[
            { id: "all", label: `All ${formatCount(chips.all)}` },
            { id: "added", label: `Added ${formatCount(chips.added)}` },
            { id: "removed", label: `Removed ${formatCount(chips.removed)}` },
            { id: "changed", label: `Changed ${formatCount(chips.changed)}` },
          ]}
        />
        <SearchFilter label="Filter by path" value={query} onChange={(v) => (setQuery(v), setActive(0))} placeholder="Filter by path…" />
      </div>
      <p className="layer-totals" aria-live="polite">
        <span className="num">{summary}</span>
      </p>
      {items.length === 0 ? (
        running ? (
          <SkeletonRows rows={8} label="Comparing files" />
        ) : rows.length === 0 ? (
          <PaneNote title="The files are the same">{`Every file in ${sides[0].name} is in ${sides[1].name}, unchanged.`}</PaneNote>
        ) : (
          <NoResults query={deferred || undefined} what="differences" onClear={() => (setQuery(""), setParams((p) => (p.delete("files"), p), { replace: true }))} />
        )
      ) : (
        <FileList
          rows={rows}
          items={items}
          active={active}
          collapsed={collapsed}
          label={`Files that differ between ${sides[0].name} and ${sides[1].name}, by folder`}
          onActive={setActive}
          onToggle={toggle}
          onOpen={setOpen}
        />
      )}
    </div>
  );
}

// ───────────── The page ─────────────

function SideCard({ label, side, read, onChange }: { label: string; side: Side; read: LayerRead; onChange: () => void }) {
  const info = read.info;
  const size = side.image?.sizeBytes ?? (info ? info.layers.reduce((n, l) => n + l.size, 0) : null);
  const href = side.source?.kind === "local" ? `/images/${encodeURIComponent(side.source.reference)}` : side.source?.kind === "remote" ? layerHref(side, 0)?.replace(/&layer=1&files=layer$/, "") : undefined;
  return (
    <div className="cmp-side">
      <span className="stencil cmp-side-label">{label}</span>
      {side.ref ? (
        <>
          <span className="cmp-side-name">
            {href ? (
              <Link className="cell-link mono truncate" href={href} translate="no" aria-label={`Open ${side.name}`}>
                {side.name}
              </Link>
            ) : (
              <span className="mono truncate" translate="no">
                {side.name}
              </span>
            )}
          </span>
          <span className="cmp-side-meta subtle">
            {[side.ref.kind === "remote" ? "Registry" : "This engine", info?.platform, info && pluralize(info.layers.length, "layer"), side.ref.kind === "local" && size != null ? formatBytes(size) : null]
              .filter(Boolean)
              .join(" · ")}
          </span>
        </>
      ) : (
        <span className="cmp-side-name subtle">No image chosen</span>
      )}
      <Button size="sm" className="cmp-side-change" onPress={onChange}>
        {side.ref ? "Change…" : "Choose…"}
      </Button>
    </div>
  );
}

/** "1 file differs", "3 differ". */
const differ = (n: number, noun?: string) => `${noun ? pluralize(n, noun) : formatCount(n)} ${n === 1 ? "differs" : "differ"}`;

const readCopy = (name: string): ReadCopy => ({
  waiting: "The comparison starts as soon as both images are read.",
  remote: `Comparing needs every layer of ${name}`,
  local: `Read the layers of ${name} to compare`,
});

export function ComparePage() {
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const engine = useActiveKind();
  const images = useImages();
  const refA = parseCompareRef(params.get("a"), params.get("ap"));
  const refB = parseCompareRef(params.get("b"), params.get("bp"));
  const a = useSide(refA, images.data);
  const b = useSide(refB, images.data);
  const readA = useReadLayers(a.source, true);
  const readB = useReadLayers(b.source, true);
  useWatching(a.source?.reference ?? "");
  useWatching(b.source?.reference ?? "");
  const [picking, setPicking] = useState<"a" | "b" | null>(null);
  const sideOf = (side: Side, read: LayerRead): CompareSide | null => (read.complete && read.info ? { summary: read.info, engine: side.source?.kind === "local" ? engine : null } : null);
  const inputA = useMemo(() => sideOf(a, readA), [readA.complete, readA.info, a.source, engine]); // eslint-disable-line react-hooks/exhaustive-deps
  const inputB = useMemo(() => sideOf(b, readB), [readB.complete, readB.info, b.source, engine]); // eslint-disable-line react-hooks/exhaustive-deps
  const { comparison, retry } = useComparison(inputA, inputB);
  const tab = params.get("tab") ?? "summary";
  const names: [string, string] = [a.name, b.name];
  const sides: [Side, Side] = [a, b];

  const pick = (which: "a" | "b", ref: CompareRef) => {
    const next = which === "a" ? [ref, refB] : [refA, ref];
    setPicking(null);
    if (next[0]) navigate(compareHref(next[0], next[1]), { replace: true });
  };
  const swap = () => refA && refB && navigate(`${compareHref(refB, refA)}${tab !== "summary" ? `&tab=${tab}` : ""}`, { replace: true });

  const pending = (side: Side, read: LayerRead) => {
    if (!side.ref) return null;
    if (side.missing) {
      return (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={`${side.ref.ref} isn't on this engine`}>
          It may have been removed since. Choose another image, or read it from its registry instead.
        </Banner>
      );
    }
    if (!side.source) return <SkeletonRows rows={2} label="Loading images" />;
    if (read.complete) return null;
    return <ReadPending read={read} source={side.source} copy={readCopy(side.name)} />;
  };

  const meta = comparison?.layers && comparison.semantic && (
    <>
      <span>{`${formatCount(comparison.layers.totals.shared)} of ${pluralize(Math.max(comparison.semantic.layers[0], comparison.semantic.layers[1]), "layer")} shared`}</span>
      {comparison.totals && <MetaItem>{`${differ(comparison.totals.added + comparison.totals.removed + comparison.totals.changed, "file")}`}</MetaItem>}
    </>
  );

  const body = () => {
    if (!refA || !refB) {
      return (
        <EmptyState
          title={refA ? "Choose an image to compare with" : "Choose two images to compare"}
          actions={
            <Button variant="primary" onPress={() => setPicking(refA ? "b" : "a")}>
              Choose Image…
            </Button>
          }
        >
          Compare tags, builds or digests, on this engine or in a registry: what they run, which layers they share, and every file that differs.
        </EmptyState>
      );
    }
    const [noteA, noteB] = [pending(a, readA), pending(b, readB)];
    if (noteA || noteB) {
      return (
        <div className="cmp-pending">
          {noteA}
          {noteB}
        </div>
      );
    }
    if (!comparison) return <SkeletonRows rows={6} label="Starting the comparison" />;
    if (comparison.status === "failed" || comparison.status === "cancelled") {
      return (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't compare these images" actions={<Button size="sm" onPress={retry}>Try Again</Button>}>
          {comparison.error?.message ?? "The comparison stopped."}
        </Banner>
      );
    }
    if (!comparison.semantic || !comparison.layers) return <SkeletonRows rows={6} label="Comparing the images" />;
    const t = comparison.totals;
    const differing = t ? t.added + t.removed + t.changed : comparison.rows.length;
    return (
      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="Comparison views">
            <Tab id="summary" className="tab">
              Summary
            </Tab>
            <Tab id="layers" className="tab">
              {`Layers (${differ(comparison.layers.pairs.filter((p) => p.status !== "shared").length)})`}
            </Tab>
            <Tab id="files" className="tab">
              {t ? `Files (${differ(differing)})` : "Files…"}
            </Tab>
          </TabList>
        </div>
        <TabPanel id="summary" className="tab-panel">
          <SummaryView s={comparison.semantic} totals={t} names={names} sides={sides} />
        </TabPanel>
        <TabPanel id="layers" className="tab-panel">
          <LayersView layers={comparison.layers} sides={sides} />
        </TabPanel>
        <TabPanel id="files" className="tab-panel cmp-files-panel">
          <FilesView comparison={comparison} sides={sides} infos={[readA.info!, readB.info!]} />
        </TabPanel>
      </Tabs>
    );
  };

  return (
    <div className="page page-detail compare-page">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/images">Images</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">Compare</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <DetailHeader
        title="Compare Images"
        status={meta}
        actions={
          <Button icon={ArrowLeftRight} isDisabled={!refA || !refB} onPress={swap}>
            Swap
          </Button>
        }
      />
      <div className="cmp-sides">
        <SideCard label="From" side={a} read={readA} onChange={() => setPicking("a")} />
        <ArrowRight size={18} className="cmp-sides-arrow subtle" aria-hidden="true" />
        <SideCard label="To" side={b} read={readB} onChange={() => setPicking("b")} />
      </div>
      {body()}
      <CompareDialog
        isOpen={picking !== null}
        title="Choose an Image to Compare"
        submitLabel="Compare"
        initial={picking === "a" ? refA : picking === "b" ? refB : null}
        excludeId={(picking === "a" ? b.image?.id : a.image?.id) ?? undefined}
        onClose={() => setPicking(null)}
        onPick={(ref) => picking && pick(picking, ref)}
      />
    </div>
  );
}
