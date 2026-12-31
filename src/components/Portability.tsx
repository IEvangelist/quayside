import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleAlert, CircleCheck, Plug, RotateCw, ScanSearch, TriangleExclamationPoint, Undo2, Wrench } from "lucide-react";
import { useCallback, useId, useState, useSyncExternalStore, type ReactNode } from "react";
import { Link, ToggleButton, ToggleButtonGroup } from "react-aria-components";
import { useSearchParams } from "react-router";
import { engineNames, type EngineKind, type MovePlan } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { useT } from "../lib/i18n";
import { appPortabilityQuery, portabilityApi, useAppPortability, useDetected, useRemotesKey, type EnginePortability, type PortabilityFinding, type PortabilityReport } from "../lib/portability";
import { activeColumn, columnName, columnOf, columnsOf, portabilityRemoteApi, refreshPortability, reportColumn, unread } from "../lib/portabilityRemote";
import { countsText, ENGINES, fixesOn, shortNames, statusLamp, statusWord, verdictLamp } from "../lib/portabilityView";
import { openAddRemote } from "../lib/remoteEngines";
import { DiffView } from "./ai/DiffView";
import { preflightKey } from "./AppChecks";
import { RemoteChip } from "./RemoteEngines";
import { Section } from "./Section";
import { Snippet } from "./Snippet";
import { Lamp } from "./status";
import { Banner, Button, EmptyState, SkeletonRows } from "./ui";
import { FormDialog } from "./pageControls";

const fileName = (file: string) => file.split(/[\\/]/).pop() ?? file;

// ───────────── The last fix, for Undo ─────────────

interface LastFix {
  file: string;
  title: string;
  undo: string;
}

let lastFix: LastFix | null = null;
const listeners = new Set<() => void>();

function setLastFix(next: LastFix | null) {
  lastFix = next;
  listeners.forEach((l) => l());
}

/** The change Quayside last made to this file, while it can still be undone. Kept outside the tab, so leaving it keeps Undo. */
function useLastFix(file: string | null): LastFix | null {
  const last = useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => lastFix,
  );
  return last && last.file === file ? last : null;
}

/** Refreshes what reads the compose file after Quayside changed it: the project, its report and preflight. */
function useRefreshFile() {
  const queryClient = useQueryClient();
  const { active } = useEngine();
  return useCallback(
    (file: string) => {
      void queryClient.invalidateQueries({ queryKey: ["compose", file] });
      if (active) void queryClient.invalidateQueries({ queryKey: preflightKey(active.kind, file) });
    },
    [queryClient, active],
  );
}

function useUndoFix() {
  const t = useT();
  const { notify } = useActivity();
  const refresh = useRefreshFile();
  return useCallback(
    async (fix: LastFix) => {
      try {
        const undone = await portabilityApi.fixUndo(fix.undo);
        setLastFix(null);
        notify({ tone: "ok", title: undone.title }, "info");
      } catch (e) {
        if (lastFix?.undo === fix.undo) setLastFix(null);
        notify({ tone: "danger", title: t("portability.undo.failed", "Couldn't undo the change"), description: (e as { message: string }).message }, "failure");
      } finally {
        refresh(fix.file);
      }
    },
    [notify, refresh, t],
  );
}

/** Where a column's link goes on the app's tab. */
const tabHref = (name: string, column: string) => `/apps/${encodeURIComponent(name)}?tab=portability&engine=${encodeURIComponent(column)}`;

// ───────────── The app's header ─────────────

/** Each engine's verdict on an app, under its header, as links to its Portability tab. */
export function PortabilityChips({ name, file }: { name: string; file: string | null }) {
  const t = useT();
  const query = useAppPortability(file);
  if (!file || query.error) return null;
  const report = query.data;
  if (!report) {
    return (
      <div className="portability-chips" aria-hidden="true">
        <span className="portability-chips-label">{t("portability.chip.runsOn", "Runs on")}</span>
        <span className="skeleton portability-chip-skeleton" />
        <span className="skeleton portability-chip-skeleton" />
      </div>
    );
  }
  return (
    <div className="portability-chips" role="group" aria-label={t("portability.chip.group", "How {{name}} runs on each engine", { name })}>
      <span className="portability-chips-label">{t("portability.chip.runsOn", "Runs on")}</span>
      {report.engines.map((e) => {
        const tip = e.remote
          ? t("portability.chip.remote", "{{name}}, {{engine}} on {{host}}: {{counts}}.", { name: e.remote.name, engine: engineNames[e.engine], host: e.remote.label, counts: countsText(e.counts) })
          : e.here
            ? t("portability.chip.here", "{{engine}}: {{counts}}.", { engine: engineNames[e.engine], counts: countsText(e.counts) })
            : t("portability.chip.elsewhere", "{{engine}}: {{counts}}. It doesn't run on this computer; this is what one that runs it would find.", { engine: engineNames[e.engine], counts: countsText(e.counts) });
        return (
          <Link key={columnOf(e)} className="portability-chip" data-status={e.status} data-elsewhere={(!e.here && !e.remote) || undefined} data-remote={e.remote ? "" : undefined} href={tabHref(name, columnOf(e))}>
            <span title={tip}>
              <Lamp spec={{ ...statusLamp(e), label: t("portability.chip.lamp", "{{engine}}: {{status}}", { engine: e.remote ? e.remote.name : shortNames[e.engine], status: statusWord(e) }) }} />
            </span>
          </Link>
        );
      })}
    </div>
  );
}

// ───────────── The Portability tab ─────────────

export function FindingItem({ finding: f, onFix, extra }: { finding: PortabilityFinding; onFix?: () => void; extra?: ReactNode }) {
  const t = useT();
  return (
    <li className="finding" data-verdict={f.verdict}>
      <div className="finding-head">
        <Lamp spec={verdictLamp[f.verdict]} />
        <span className="finding-title">{f.title}</span>
      </div>
      <p className="finding-detail">{f.detail}</p>
      <p className="finding-fix">
        <span className="finding-fix-label">{t("portability.finding.fix", "Fix:")}</span> {f.fix}
      </p>
      {f.snippet && <Snippet text={f.snippet} label={t("portability.finding.copy", "Copy")} lang="yaml" ariaLabel={t("portability.finding.snippet", "Compose to copy for {{title}}", { title: f.title })} />}
      {((onFix && f.fixTitle) || extra) && (
        <div className="finding-assist">
          {onFix && f.fixTitle && (
            <Button size="sm" icon={Wrench} onPress={onFix}>
              {f.fixTitle}…
            </Button>
          )}
          {extra}
        </div>
      )}
    </li>
  );
}

/** Test Connection for a remote engine Quayside hasn't read the host of: opens its dialog already testing. */
function TestConnection({ column }: { column: EnginePortability }) {
  const { remotes } = useEngine();
  const t = useT();
  const view = remotes.find((r) => r.id === column.remote?.id);
  return (
    <Button size="sm" icon={Plug} isDisabled={!view} onPress={() => view && openAddRemote(view, { test: true })}>
      {t("portability.remote.test", "Test Connection…")}
    </Button>
  );
}

/** Check Images: asks each image's registry which processors it comes for, then checks again. */
export function CheckImages({ finding }: { finding: PortabilityFinding }) {
  const client = useQueryClient();
  const { notify } = useActivity();
  const t = useT();
  const [pending, setPending] = useState(false);
  const images = finding.images ?? [];
  return (
    <Button
      size="sm"
      icon={ScanSearch}
      isPending={pending}
      isDisabled={!images.length}
      onPress={async () => {
        setPending(true);
        try {
          const looked = await portabilityRemoteApi.imagePlatforms(images);
          const failed = looked.filter((l) => l.error);
          if (failed.length) {
            notify(
              {
                tone: "warn",
                title: t("portability.images.failed", { one: "Couldn't read {{count}} image's platforms", other: "Couldn't read {{count}} images' platforms" }, { count: failed.length }),
                description: failed.map((l) => t("portability.images.failedItem", "{{image}}: {{error}}", { image: l.image, error: l.error ?? "" })).join(" "),
              },
              "failure",
            );
          }
          refreshPortability(client);
        } catch (e) {
          notify({ tone: "danger", title: t("portability.images.error", "Couldn't check the images"), description: (e as { message: string }).message }, "failure");
        } finally {
          setPending(false);
        }
      }}
    >
      {t("portability.images.check", "Check Images")}
    </Button>
  );
}

/** What a finding offers besides a compose file fix: Check Images for images whose processors aren't known yet. */
export function imageCheck(f: PortabilityFinding, e: EnginePortability): ReactNode {
  return f.key === "image-platform" && f.verdict === "unchecked" && !unread(e) && f.images?.length ? <CheckImages finding={f} /> : null;
}

function EngineFindings({
  report,
  engine: e,
  file,
  onFix,
  extra,
}: {
  report: PortabilityReport;
  engine: EnginePortability;
  file: string | null;
  onFix?: (fixes: string[]) => void;
  extra?: (f: PortabilityFinding, e: EnginePortability) => ReactNode;
}) {
  const t = useT();
  const fixable = fixesOn(e);
  // Make All is for when more than one finding has changes; one finding has its own button.
  const several = !!onFix && e.findings.filter((f) => f.fixes?.length).length > 1;
  const name = columnName(e);
  return (
    <div className="portability-findings">
      <div className="portability-findings-head">
        <h3 className="portability-findings-title">{t("portability.findings.title", "{{name}} on {{engine}}", { name: report.name, engine: name })}</h3>
        <span className="subtle">{countsText(e.counts)}</span>
        <span className="toolbar-spacer" />
        {unread(e) && <TestConnection column={e} />}
        {several && onFix && (
          <Button size="sm" icon={Wrench} onPress={() => onFix(fixable)}>
            {t("portability.findings.makeAll", "Make All {{count}} Changes…", { count: fixable.length })}
          </Button>
        )}
      </div>
      {e.caveat && <p className="portability-caveat">{e.caveat}</p>}
      {e.findings.length === 0 ? (
        <p className="summary-empty">
          <CircleCheck size={14} aria-hidden="true" className="net-ok-icon" />{" "}
          {file
            ? t("portability.findings.clean", "{{engine}} runs everything in {{file}} as written.", { engine: name, file: fileName(file) })
            : t("portability.container.clean", "{{engine}} runs {{name}} as it is.", { engine: name, name: report.name })}
        </p>
      ) : (
        <ul className="findings">
          {e.findings.map((f, i) => (
            <FindingItem key={`${f.key}-${i}`} finding={f} onFix={onFix && f.fixes?.length ? () => onFix(f.fixes!) : undefined} extra={extra?.(f, e)} />
          ))}
        </ul>
      )}
    </div>
  );
}

/** A column's heading in the table: the engine's short name, or a remote engine's own with its chip. */
function ColumnHead({ report, column }: { report: PortabilityReport; column: string }) {
  const e = reportColumn(report, column);
  const t = useT();
  if (e?.remote) {
    return (
      <th scope="col" title={t("portability.column.remote", "{{name}}, {{engine}} on {{host}}", { name: e.remote.name, engine: engineNames[e.engine], host: e.remote.label })}>
        <span className="portability-column-remote">
          <span className="truncate">{e.remote.name}</span>
          <RemoteChip />
        </span>
      </th>
    );
  }
  const kind = column as EngineKind;
  return (
    <th scope="col" title={engineNames[kind] ?? column}>
      {shortNames[kind] ?? column}
    </th>
  );
}

/** Every setting the app uses against every engine, one verdict a cell. With many remote engines the table scrolls sideways in its frame, which takes focus so keys scroll it too. */
function Matrix({ report }: { report: PortabilityReport }) {
  const t = useT();
  const columns = report.columns ? columnsOf(report) : ENGINES;
  const caption = useId();
  return (
    <div className="portability-matrix-frame" role="region" aria-labelledby={caption} tabIndex={0}>
      <table className="portability-matrix" data-wide={columns.length > ENGINES.length || undefined}>
        <caption id={caption} className="visually-hidden">
          {t("portability.matrix.caption", "What each engine does with the settings {{name}} uses", { name: report.name })}
        </caption>
        <thead>
          <tr>
            <th scope="col">{t("portability.matrix.setting", "Setting")}</th>
            {columns.map((c) => (
              <ColumnHead key={c} report={report} column={c} />
            ))}
          </tr>
        </thead>
        <tbody>
          {report.rows.map((r) => (
            <tr key={r.key}>
              <th scope="row">
                <span className="portability-setting">{r.setting}</span>
                <span className="portability-services" translate="no">
                  {r.services.join(", ")}
                </span>
              </th>
              {r.verdicts.map((v, i) => (
                <td key={columns[i] ?? i} data-verdict={v}>
                  <Lamp spec={verdictLamp[v]} />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/**
 * A report as the Portability tabs show it: the engines as cards, the chosen one's findings, and the
 * table of every setting against every engine. The chosen engine is in the URL (`engine=docker`,
 * `engine=remote:<id>`), else the one in use.
 */
export function PortabilityReportView({
  report,
  intro,
  file,
  subject,
  onFix,
  extra,
}: {
  report: PortabilityReport;
  intro: ReactNode;
  file: string | null;
  /** What the table's sentence calls the subject. */
  subject: string;
  onFix?: (fixes: string[]) => void;
  extra?: (f: PortabilityFinding, e: EnginePortability) => ReactNode;
}) {
  const { active } = useEngine();
  const [params, setParams] = useSearchParams();
  const t = useT();
  const asked = params.get("engine");
  const current = activeColumn(active);
  const engine = report.engines.find((e) => columnOf(e) === asked) ?? report.engines.find((e) => columnOf(e) === current) ?? report.engines[0];
  return (
    <div className="net-stack">
      <p className="summary-empty">{intro}</p>
      <ToggleButtonGroup
        className="portability-engines"
        aria-label={t("portability.engines.label", "Engines")}
        selectionMode="single"
        disallowEmptySelection
        selectedKeys={[columnOf(engine)]}
        onSelectionChange={(keys) => {
          const next = [...keys][0];
          if (next) setParams((x) => (x.set("engine", String(next)), x), { replace: true });
        }}
      >
        {report.engines.map((e) => (
          <ToggleButton key={columnOf(e)} id={columnOf(e)} className="portability-engine" data-status={e.status} data-remote={e.remote ? "" : undefined}>
            <span className="portability-engine-name">
              <span className="truncate">{columnName(e)}</span>
              {e.remote && <RemoteChip />}
            </span>
            <Lamp spec={statusLamp(e)} />
            {e.remote ? (
              <span className="portability-engine-note mono" translate="no" title={e.remote.label}>
                {e.remote.label}
              </span>
            ) : (
              !e.here && <span className="portability-engine-note">{t("portability.engines.elsewhere", "Not on this computer")}</span>
            )}
          </ToggleButton>
        ))}
      </ToggleButtonGroup>
      <EngineFindings report={report} engine={engine} file={file} onFix={onFix} extra={extra} />
      {report.rows.length > 0 && (
        <div className="portability-findings">
          <h3 className="portability-findings-title">{t("portability.matrix.title", "Every engine")}</h3>
          <p className="summary-empty">
            {file
              ? t("portability.matrix.file", "The settings {{name}} uses that engines treat differently. Everything else in the file is the same on every engine.", { name: subject })
              : t("portability.container.table", "The settings {{name}} has that engines treat differently. Everything else about it is the same on every engine.", { name: subject })}
          </p>
          <Matrix report={report} />
        </div>
      )}
    </div>
  );
}

/** An app's Portability tab: each engine's verdict and findings, the changes Quayside can make, and the whole table. */
export function PortabilityPanel({ name, file }: { name: string; file: string | null }) {
  const t = useT();
  const query = useAppPortability(file);
  const [fixing, setFixing] = useState<string[] | null>(null);
  const last = useLastFix(file);
  const undo = useUndoFix();
  if (!file) {
    return (
      <EmptyState title={t("portability.app.noFile.title", "Nothing to check yet")}>
        {t("portability.app.noFile.body", "Quayside checks an app from its compose file. Open the file to see how {{name}} runs on each engine.", { name })}
      </EmptyState>
    );
  }
  if (query.error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("portability.app.error", "Couldn't check {{name}}", { name })}
        actions={
          <Button size="sm" onPress={() => void query.refetch()}>
            {t("portability.app.retry", "Try Again")}
          </Button>
        }
      >
        {query.error.message}
      </Banner>
    );
  }
  const report = query.data;
  if (!report) return <SkeletonRows rows={4} label={t("portability.app.loading", "Checking {{name}} against every engine", { name })} />;
  return (
    <div className="summary portability">
      {last && (
        <Banner
          tone="ok"
          icon={CircleCheck}
          title={last.title}
          actions={
            <Button size="sm" icon={Undo2} onPress={() => void undo(last)}>
              {t("portability.undo.label", "Undo")}
            </Button>
          }
        >
          {t("portability.undo.hint", "Undo puts {{file}} back as it was, unless something else changed it since.", { file: fileName(file) })}
        </Banner>
      )}
      <Section
        id="portability"
        title={t("portability.title", "Portability")}
        actions={
          <Button size="sm" variant="quiet" icon={RotateCw} isPending={query.isRefetching} onPress={() => void query.refetch()}>
            {t("portability.checkAgain", "Check Again")}
          </Button>
        }
      >
        <PortabilityReportView
          report={report}
          file={file}
          subject={name}
          intro={
            report.tookUs < 1000
              ? t("portability.app.introFast", "Quayside read {{file}} and checked the {{count}} settings it knows engines treat differently, in under a millisecond. Nothing ran on an engine.", { file: fileName(file), count: report.checked })
              : t("portability.app.intro", "Quayside read {{file}} and checked the {{count}} settings it knows engines treat differently, in {{ms}} ms. Nothing ran on an engine.", {
                  file: fileName(file),
                  count: report.checked,
                  ms: Math.round(report.tookUs / 1000),
                })
          }
          onFix={setFixing}
          extra={imageCheck}
        />
      </Section>
      <PortabilityFixDialog file={file} fixes={fixing} onClose={() => setFixing(null)} />
    </div>
  );
}

/**
 * Shows what the chosen changes do to the compose file, as a diff, and writes them only when
 * asked. The write is refused if the file changed since the diff was made.
 */
export function PortabilityFixDialog({ file, fixes, onClose }: { file: string; fixes: string[] | null; onClose: () => void }) {
  const t = useT();
  const { notify } = useActivity();
  const refresh = useRefreshFile();
  const undo = useUndoFix();
  const preview = useQuery({ queryKey: ["portability-fix", file, fixes], queryFn: () => portabilityApi.fixPreview(file, fixes!), enabled: !!fixes?.length, retry: false, gcTime: 0 });
  const apply = useMutation({
    mutationFn: (hash: string) => portabilityApi.fixApply(file, fixes!, hash),
    onSuccess: (done) => {
      const kept = { file, title: done.title, undo: done.undo };
      setLastFix(kept);
      notify(
        {
          tone: "ok",
          title: done.title,
          action: {
            label: t("portability.undo.label", "Undo"),
            run: () => void undo(kept),
            // Undo takes back only the latest change, and only once.
            applies: () => lastFix?.undo === kept.undo,
            gone: t("portability.undoGone", "This change can't be undone here any more: it was undone, or Quayside changed the file again since."),
          },
        },
        "info",
      );
    },
    onError: (e: { message: string }) => notify({ tone: "danger", title: t("portability.fix.failed", "Couldn't change the compose file"), description: e.message }, "failure"),
    onSettled: () => refresh(file),
  });
  const data = preview.data;
  const refused = data?.fixes.filter((f) => f.refused) ?? [];
  const count = (data?.fixes.length ?? 0) - refused.length;
  return (
    <FormDialog
      size="full"
      isOpen={!!fixes}
      onOpenChange={(open) => !open && onClose()}
      title={fixes && fixes.length > 1 ? t("portability.fix.titleMany", "Make {{count}} changes to {{file}}?", { count: fixes.length, file: fileName(file) }) : t("portability.fix.titleOne", "Change {{file}}?", { file: fileName(file) })}
      submitLabel={count > 1 ? t("portability.fix.submitMany", "Make {{count}} Changes", { count }) : t("portability.fix.submitOne", "Make Change")}
      isPending={apply.isPending}
      hideSubmit={!data || !!data.blocked}
      onSubmit={async () => {
        if (!data) return false;
        try {
          await apply.mutateAsync(data.hash);
          return true;
        } catch {
          return false;
        }
      }}
    >
      {preview.isPending ? (
        <SkeletonRows rows={4} label={t("portability.fix.working", "Working out the change")} />
      ) : preview.error ? (
        <Banner tone="danger" icon={CircleAlert} title={t("portability.fix.previewFailed", "Couldn't work out the change")}>
          {preview.error.message}
        </Banner>
      ) : data?.blocked ? (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={t("portability.fix.blocked", "Quayside can't make this change")}>
          {t("portability.fix.blockedBody", "{{reason}} Each finding's fix says what to change by hand.", { reason: data.blocked })}
        </Banner>
      ) : data ? (
        <>
          <p>{t("portability.fix.intro", "Quayside writes only these lines. Comments, quoting and the rest of the file stay as they are, and you can undo it afterward.")}</p>
          <DiffView file={data.file} diff={data.diff} />
          {refused.length > 0 && (
            <Banner tone="info" icon={CircleAlert} title={t("portability.fix.leftOut", { one: "{{count}} change left out", other: "{{count}} changes left out" }, { count: refused.length })} quiet>
              <ul className="reset-list">
                {refused.map((f) => (
                  <li key={f.id}>
                    {t("portability.fix.refused", "{{change}}: {{reason}}", { change: f.title, reason: f.refused ?? "" })}
                  </li>
                ))}
              </ul>
            </Banner>
          )}
        </>
      ) : null}
    </FormDialog>
  );
}

// ───────────── Asking first ─────────────

/** The blockers a switch or a move runs into, app by app. */
export function PortabilityBlockers({ lead, apps }: { lead: ReactNode; apps: { name: string; findings: PortabilityFinding[] }[] }) {
  const t = useT();
  return (
    <div className="portability-confirm">
      <p>{lead}</p>
      <ul className="findings">
        {apps.flatMap((a) =>
          a.findings.map((f, i) => (
            <li key={`${a.name}-${f.key}-${i}`} className="finding" data-verdict="blocker">
              <div className="finding-head">
                <Lamp spec={verdictLamp.blocker} />
                <span className="finding-title">
                  {t("portability.blockers.item", "{{app}}: {{finding}}", { app: a.name, finding: f.title })}
                </span>
              </div>
              <p className="finding-fix">
                <span className="finding-fix-label">{t("portability.finding.fix", "Fix:")}</span> {f.fix}
              </p>
            </li>
          )),
        )}
      </ul>
    </div>
  );
}

// ───────────── Move ─────────────

/** Each app's and container's report for Move, by `app:<name>` and `container:<name>`. */
export function useMovePortability(plan: MovePlan | undefined): Map<string, PortabilityReport> {
  const detected = useDetected();
  const remotes = useRemotesKey();
  const apps = plan?.apps.filter((a) => a.file && !a.skip) ?? [];
  const results = useQueries({ queries: apps.map((a) => appPortabilityQuery(a.file!, detected, remotes)) });
  const reports = new Map<string, PortabilityReport>();
  apps.forEach((a, i) => {
    const data = results[i]?.data;
    if (data) reports.set(`app:${a.name}`, data);
  });
  for (const c of plan?.containers ?? []) if (c.portability) reports.set(`container:${c.name}`, c.portability);
  return reports;
}

/** One app's or container's verdict on the engine it's moving to (`docker`, or `remote:<id>`), beside its checkbox. */
export function MoveVerdict({ report, target }: { report: PortabilityReport | undefined; target: string | null }) {
  const t = useT();
  const e = reportColumn(report, target);
  if (!e || !target) return null;
  const name = columnName(e);
  return (
    <span className="move-verdict">
      <Lamp spec={{ ...statusLamp(e), label: e.status === "ready" ? t("portability.move.ready", "Ready on {{engine}}", { engine: name }) : t("portability.move.status", "{{status}} on {{engine}}", { status: statusWord(e), engine: name }) }} />
    </span>
  );
}

/** What the selection runs into on the target, before anything moves. */
export function MoveReport({ items, target, name }: { items: { kind: "app" | "container"; name: string; report: PortabilityReport }[]; target: string; name: string }) {
  const t = useT();
  const found = items.flatMap((item) => {
    const findings = reportColumn(item.report, target)?.findings.filter((f) => f.verdict === "blocker" || f.verdict === "issue") ?? [];
    return findings.length ? [{ ...item, findings }] : [];
  });
  if (!found.length) return null;
  return (
    <Section id="move-portability" title={t("portability.move.title", "On {{engine}}", { engine: name })} count={found.reduce((n, i) => n + i.findings.length, 0)}>
      <div className="net-stack">
        <p className="summary-empty">{t("portability.move.hint", "What the selection runs into on {{engine}}. Blockers stop it from starting there as it is; issues change how it runs.", { engine: name })}</p>
        {found.map((item) => (
          <div key={`${item.kind}-${item.name}`} className="move-portability-item">
            <div className="portability-findings-head">
              <h3 className="portability-findings-title" translate="no">
                {item.name}
              </h3>
              <span className="toolbar-spacer" />
              {item.kind === "app" && (
                <Link className="link" href={tabHref(item.name, target)}>
                  {t("portability.move.open", "Open Portability")}
                </Link>
              )}
            </div>
            <ul className="findings">
              {item.findings.map((f, i) => (
                <FindingItem key={`${f.key}-${i}`} finding={f} />
              ))}
            </ul>
          </div>
        ))}
      </div>
    </Section>
  );
}
