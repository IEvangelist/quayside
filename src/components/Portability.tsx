import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleAlert, CircleCheck, RotateCw, TriangleExclamationPoint, Undo2, Wrench } from "lucide-react";
import { useCallback, useState, useSyncExternalStore, type ReactNode } from "react";
import { Link, ToggleButton, ToggleButtonGroup } from "react-aria-components";
import { useSearchParams } from "react-router";
import { engineNames, type EngineKind, type MovePlan } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { pluralize } from "../lib/format";
import { appPortabilityQuery, portabilityApi, useAppPortability, useDetected, type EnginePortability, type PortabilityFinding, type PortabilityReport } from "../lib/portability";
import { countsText, ENGINES, fixesOn, shortNames, statusLamp, statusWord, verdictLamp } from "../lib/portabilityView";
import { DiffView } from "./ai/DiffView";
import { preflightKey } from "./AppChecks";
import { Section } from "./Section";
import { Snippet } from "./Snippet";
import { Lamp } from "./status";
import { Banner, Button, EmptyState, FormDialog, SkeletonRows } from "./ui";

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
        notify({ tone: "danger", title: "Couldn't undo the change", description: (e as { message: string }).message }, "failure");
      } finally {
        refresh(fix.file);
      }
    },
    [notify, refresh],
  );
}

// ───────────── The app's header ─────────────

/** Each engine's verdict on an app, under its header, as links to its Portability tab. */
export function PortabilityChips({ name, file }: { name: string; file: string | null }) {
  const query = useAppPortability(file);
  if (!file || query.error) return null;
  const report = query.data;
  if (!report) {
    return (
      <div className="portability-chips" aria-hidden="true">
        <span className="portability-chips-label">Runs on</span>
        <span className="skeleton portability-chip-skeleton" />
        <span className="skeleton portability-chip-skeleton" />
      </div>
    );
  }
  return (
    <div className="portability-chips" role="group" aria-label={`How ${name} runs on each engine`}>
      <span className="portability-chips-label">Runs on</span>
      {report.engines.map((e) => (
        <Link
          key={e.engine}
          className="portability-chip"
          data-status={e.status}
          data-elsewhere={!e.here || undefined}
          href={`/apps/${encodeURIComponent(name)}?tab=portability&engine=${e.engine}`}
        >
          <span title={`${engineNames[e.engine]}: ${countsText(e.counts)}.${e.here ? "" : " It doesn't run on this computer; this is what one that runs it would find."}`}>
            <Lamp spec={{ ...statusLamp(e), label: `${shortNames[e.engine]}: ${statusWord(e)}` }} />
          </span>
        </Link>
      ))}
    </div>
  );
}

// ───────────── The Portability tab ─────────────

function FindingItem({ finding: f, onFix }: { finding: PortabilityFinding; onFix?: () => void }) {
  return (
    <li className="finding" data-verdict={f.verdict}>
      <div className="finding-head">
        <Lamp spec={verdictLamp[f.verdict]} />
        <span className="finding-title">{f.title}</span>
      </div>
      <p className="finding-detail">{f.detail}</p>
      <p className="finding-fix">
        <span className="finding-fix-label">Fix:</span> {f.fix}
      </p>
      {f.snippet && <Snippet text={f.snippet} label="Copy" lang="yaml" ariaLabel={`Compose to copy for ${f.title}`} />}
      {onFix && f.fixTitle && (
        <div className="finding-assist">
          <Button size="sm" icon={Wrench} onPress={onFix}>
            {f.fixTitle}…
          </Button>
        </div>
      )}
    </li>
  );
}

function EngineFindings({ report, engine: e, file, onFix }: { report: PortabilityReport; engine: EnginePortability; file: string; onFix: (fixes: string[]) => void }) {
  const fixable = fixesOn(e);
  // Make All is for when more than one finding has changes; one finding has its own button.
  const several = e.findings.filter((f) => f.fixes?.length).length > 1;
  const name = engineNames[e.engine];
  return (
    <div className="portability-findings">
      <div className="portability-findings-head">
        <h3 className="portability-findings-title">
          {report.name} on {name}
        </h3>
        <span className="subtle">{countsText(e.counts)}</span>
        <span className="toolbar-spacer" />
        {several && (
          <Button size="sm" icon={Wrench} onPress={() => onFix(fixable)}>
            Make All {fixable.length} Changes…
          </Button>
        )}
      </div>
      {e.caveat && <p className="portability-caveat">{e.caveat}</p>}
      {e.findings.length === 0 ? (
        <p className="summary-empty">
          <CircleCheck size={14} aria-hidden="true" className="net-ok-icon" /> {name} runs everything in {fileName(file)} as written.
        </p>
      ) : (
        <ul className="findings">
          {e.findings.map((f, i) => (
            <FindingItem key={`${f.key}-${i}`} finding={f} onFix={f.fixes?.length ? () => onFix(f.fixes!) : undefined} />
          ))}
        </ul>
      )}
    </div>
  );
}

/** Every setting the app uses against every engine, one verdict a cell. */
function Matrix({ report }: { report: PortabilityReport }) {
  return (
    <div className="portability-matrix-frame">
      <table className="portability-matrix">
        <caption className="visually-hidden">What each engine does with the settings {report.name} uses</caption>
        <thead>
          <tr>
            <th scope="col">Setting</th>
            {ENGINES.map((k) => (
              <th scope="col" key={k} title={engineNames[k]}>
                {shortNames[k]}
              </th>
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
                <td key={ENGINES[i]} data-verdict={v}>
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

/** An app's Portability tab: each engine's verdict and findings, the changes Quayside can make, and the whole table. */
export function PortabilityPanel({ name, file }: { name: string; file: string | null }) {
  const query = useAppPortability(file);
  const { active } = useEngine();
  const [params, setParams] = useSearchParams();
  const [fixing, setFixing] = useState<string[] | null>(null);
  const last = useLastFix(file);
  const undo = useUndoFix();
  if (!file) {
    return (
      <EmptyState title="Nothing to check yet">
        Quayside checks an app from its compose file. Open the file to see how {name} runs on each engine.
      </EmptyState>
    );
  }
  if (query.error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={`Couldn't check ${name}`}
        actions={
          <Button size="sm" onPress={() => void query.refetch()}>
            Try Again
          </Button>
        }
      >
        {query.error.message}
      </Banner>
    );
  }
  const report = query.data;
  if (!report) return <SkeletonRows rows={4} label={`Checking ${name} against every engine`} />;
  const asked = params.get("engine");
  const engine = report.engines.find((e) => e.engine === asked) ?? report.engines.find((e) => e.engine === active?.kind) ?? report.engines[0];
  const ms = report.tookUs < 1000 ? "under a millisecond" : `${Math.round(report.tookUs / 1000)} ms`;
  return (
    <div className="summary portability">
      {last && (
        <Banner
          tone="ok"
          icon={CircleCheck}
          title={last.title}
          actions={
            <Button size="sm" icon={Undo2} onPress={() => void undo(last)}>
              Undo
            </Button>
          }
        >
          Undo puts {fileName(file)} back as it was, unless something else changed it since.
        </Banner>
      )}
      <Section
        id="portability"
        title="Portability"
        actions={
          <Button size="sm" variant="quiet" icon={RotateCw} isPending={query.isRefetching} onPress={() => void query.refetch()}>
            Check Again
          </Button>
        }
      >
        <div className="net-stack">
          <p className="summary-empty">
            Quayside read {fileName(file)} and checked the {report.checked} settings it knows engines treat differently, in {ms}. Nothing ran on an engine.
          </p>
          <ToggleButtonGroup
            className="portability-engines"
            aria-label="Engines"
            selectionMode="single"
            disallowEmptySelection
            selectedKeys={[engine.engine]}
            onSelectionChange={(keys) => {
              const next = [...keys][0];
              if (next) setParams((x) => (x.set("engine", String(next)), x), { replace: true });
            }}
          >
            {report.engines.map((e) => (
              <ToggleButton key={e.engine} id={e.engine} className="portability-engine" data-status={e.status}>
                <span className="portability-engine-name">{engineNames[e.engine]}</span>
                <Lamp spec={statusLamp(e)} />
                {!e.here && <span className="portability-engine-note">Not on this computer</span>}
              </ToggleButton>
            ))}
          </ToggleButtonGroup>
          <EngineFindings report={report} engine={engine} file={file} onFix={setFixing} />
          {report.rows.length > 0 && (
            <div className="portability-findings">
              <h3 className="portability-findings-title">Every engine</h3>
              <p className="summary-empty">The settings {name} uses that engines treat differently. Everything else in the file is the same on every engine.</p>
              <Matrix report={report} />
            </div>
          )}
        </div>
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
  const { notify } = useActivity();
  const refresh = useRefreshFile();
  const undo = useUndoFix();
  const preview = useQuery({ queryKey: ["portability-fix", file, fixes], queryFn: () => portabilityApi.fixPreview(file, fixes!), enabled: !!fixes?.length, retry: false, gcTime: 0 });
  const apply = useMutation({
    mutationFn: (hash: string) => portabilityApi.fixApply(file, fixes!, hash),
    onSuccess: (done) => {
      const kept = { file, title: done.title, undo: done.undo };
      setLastFix(kept);
      notify({ tone: "ok", title: done.title, action: { label: "Undo", run: () => void undo(kept) } }, "info");
    },
    onError: (e: { message: string }) => notify({ tone: "danger", title: "Couldn't change the compose file", description: e.message }, "failure"),
    onSettled: () => refresh(file),
  });
  const data = preview.data;
  const refused = data?.fixes.filter((f) => f.refused) ?? [];
  const count = (data?.fixes.length ?? 0) - refused.length;
  return (
    <FormDialog
      isOpen={!!fixes}
      onOpenChange={(open) => !open && onClose()}
      title={fixes && fixes.length > 1 ? `Make ${fixes.length} changes to ${fileName(file)}?` : `Change ${fileName(file)}?`}
      submitLabel={count > 1 ? `Make ${count} Changes` : "Make Change"}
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
        <SkeletonRows rows={4} label="Working out the change" />
      ) : preview.error ? (
        <Banner tone="danger" icon={CircleAlert} title="Couldn't work out the change">
          {preview.error.message}
        </Banner>
      ) : data?.blocked ? (
        <Banner tone="warn" icon={TriangleExclamationPoint} title="Quayside can't make this change">
          {data.blocked} Each finding's fix says what to change by hand.
        </Banner>
      ) : data ? (
        <>
          <p>Quayside writes only these lines. Comments, quoting and the rest of the file stay as they are, and you can undo it afterward.</p>
          <DiffView file={data.file} diff={data.diff} />
          {refused.length > 0 && (
            <Banner tone="info" icon={CircleAlert} title={`${pluralize(refused.length, "change")} left out`} quiet>
              <ul className="reset-list">
                {refused.map((f) => (
                  <li key={f.id}>
                    {f.title}: {f.refused}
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
                  {a.name}: {f.title}
                </span>
              </div>
              <p className="finding-fix">
                <span className="finding-fix-label">Fix:</span> {f.fix}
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
  const apps = plan?.apps.filter((a) => a.file && !a.skip) ?? [];
  const results = useQueries({ queries: apps.map((a) => appPortabilityQuery(a.file!, detected)) });
  const reports = new Map<string, PortabilityReport>();
  apps.forEach((a, i) => {
    const data = results[i]?.data;
    if (data) reports.set(`app:${a.name}`, data);
  });
  for (const c of plan?.containers ?? []) if (c.portability) reports.set(`container:${c.name}`, c.portability);
  return reports;
}

/** One app's or container's verdict on the engine it's moving to, beside its checkbox. */
export function MoveVerdict({ report, target }: { report: PortabilityReport | undefined; target: EngineKind | null }) {
  const e = target ? report?.engines.find((x) => x.engine === target) : undefined;
  if (!e || !target) return null;
  return (
    <span className="move-verdict">
      <Lamp spec={{ ...statusLamp(e), label: e.status === "ready" ? `Ready on ${engineNames[target]}` : `${statusWord(e)} on ${engineNames[target]}` }} />
    </span>
  );
}

/** What the selection runs into on the target, before anything moves. */
export function MoveReport({ items, target }: { items: { kind: "app" | "container"; name: string; report: PortabilityReport }[]; target: EngineKind }) {
  const found = items.flatMap((item) => {
    const findings = item.report.engines.find((e) => e.engine === target)?.findings.filter((f) => f.verdict === "blocker" || f.verdict === "issue") ?? [];
    return findings.length ? [{ ...item, findings }] : [];
  });
  if (!found.length) return null;
  return (
    <Section id="move-portability" title={`On ${engineNames[target]}`} count={found.reduce((n, i) => n + i.findings.length, 0)}>
      <div className="net-stack">
        <p className="summary-empty">What the selection runs into on {engineNames[target]}. Blockers stop it from starting there as it is; issues change how it runs.</p>
        {found.map((item) => (
          <div key={`${item.kind}-${item.name}`} className="move-portability-item">
            <div className="portability-findings-head">
              <h3 className="portability-findings-title" translate="no">
                {item.name}
              </h3>
              <span className="toolbar-spacer" />
              {item.kind === "app" && (
                <Link className="link" href={`/apps/${encodeURIComponent(item.name)}?tab=portability&engine=${target}`}>
                  Open Portability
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
