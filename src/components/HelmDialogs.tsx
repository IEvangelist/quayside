import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  ArrowLeft,
  ArrowUpCircle,
  BadgeCheck,
  ChevronDown,
  CircleX,
  ExternalLink,
  LoaderCircle,
  PackagePlus,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  ShieldCheck,
  ShipWheel,
  SquareDot,
  SquareMinus,
  SquarePlus,
  Star,
  Trash,
  TriangleExclamationPoint,
  X,
} from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Button as AriaButton, Dialog, Heading, Input, Label, Link, ListBox, ListBoxItem, Modal, ModalOverlay, Popover, Radio, RadioGroup, Select, SelectValue, Text, TextArea, TextField, type Key } from "react-aria-components";
import { api } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import {
  changeSummary,
  helmApi,
  releaseNameFor,
  releaseNameProblem,
  statusTone,
  suggestChart,
  useHelmRepos,
  type ChangeRequest,
  type HelmPreview,
  type HelmReleaseDetail,
  type HelmRevision,
  type HubPackage,
  type ObjectChange,
  type ObjectDiff,
} from "../lib/helm";
import { T, useT, type Translate } from "../lib/i18n";
import { since } from "../lib/kube";
import { formatLocale } from "../lib/locale";
import { DiffView } from "./ai/DiffView";
import { CodeView } from "./FilePreview";
import { NoResults } from "./NoResults";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, DialogBody, IconButton, Segmented } from "./ui";
import { SwitchControl } from "./pageControls";

/**
 * Changing Helm releases (docs/kubernetes.md#helm): upgrading, rolling back and installing, each
 * shown first as a diff of the manifests Helm would render, and Helm's repositories.
 */

const message = (e: unknown) => (e as { message?: string } | null)?.message ?? String(e);

function useDebounced<T>(value: T, ms: number) {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const t = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(t);
  }, [value, ms]);
  return settled;
}

export function helmLamp(status: string): LampSpec {
  const tone = statusTone(status);
  return { tone, label: status, icon: tone === "warn" || tone === "danger" ? TriangleExclamationPoint : ShipWheel };
}

export function chartText(r: Pick<HelmRevision, "chart" | "chartVersion">): string {
  return r.chart ? `${r.chart} ${r.chartVersion ?? ""}`.trim() : "—";
}

/** Where the cluster browser shows a release. */
export function releaseHref(r: { name: string; namespace: string }): string {
  return `/kubernetes?${new URLSearchParams({ kind: "helm-releases", ns: r.namespace, name: r.name })}`;
}

function useChangeJob() {
  const t = useT();
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const client = useQueryClient();
  return (title: string, done: string, start: (jobId: string, onOutput: (line: string) => void) => Promise<unknown>, view?: { name: string; namespace: string }) =>
    runTask(engine ?? "wslc", title, (id, out) => start(id, out).then(() => undefined), {
      title: done,
      invalidate: [],
      action: view ? { label: t("helmDialogs.viewRelease", "View Release"), href: releaseHref(view) } : undefined,
      after: () => void client.invalidateQueries({ queryKey: ["kube"] }),
    });
}

// ───────────── Previews ─────────────

type PreviewRun = { status: "idle" } | { status: "running"; jobId: string } | { status: "done"; preview: HelmPreview } | { status: "failed"; error: string };

/** A dry run as a job of its own, so it can be cancelled, and is when the dialog closes. */
function usePreviewRun() {
  const [run, setRun] = useState<PreviewRun>({ status: "idle" });
  const current = useRef<string | null>(null);
  useEffect(
    () => () => {
      if (current.current) void api.cancelJob(current.current);
    },
    [],
  );
  const settle = (jobId: string, next: PreviewRun) => {
    if (current.current !== jobId) return;
    current.current = null;
    setRun(next);
  };
  return {
    run,
    start(work: (jobId: string) => Promise<HelmPreview>) {
      const jobId = crypto.randomUUID();
      current.current = jobId;
      setRun({ status: "running", jobId });
      work(jobId).then(
        (preview) => settle(jobId, { status: "done", preview }),
        (e: { code?: string }) => settle(jobId, e?.code === "cancelled" ? { status: "idle" } : { status: "failed", error: message(e) }),
      );
    },
    cancel() {
      if (current.current) void api.cancelJob(current.current);
      current.current = null;
      setRun({ status: "idle" });
    },
  };
}

/** Changed, added and removed objects: a shape and a word, tinted, as Compare marks them. */
function markFor(change: ObjectChange, t: Translate): { icon: typeof SquarePlus; label: string; change: string } {
  if (change === "added") return { icon: SquarePlus, label: t("helmDialogs.diff.added", "Added"), change: "added" };
  if (change === "removed") return { icon: SquareMinus, label: t("helmDialogs.diff.removed", "Removed"), change: "removed" };
  return { icon: SquareDot, label: t("helmDialogs.diff.changed", "Changed"), change: "modified" };
}
/** Objects shown open at first; the rest open on a click, and only then draw their lines. */
const OPEN_FIRST = 3;

function ObjectDiffItem({ o, initiallyOpen }: { o: ObjectDiff; initiallyOpen: boolean }) {
  const t = useT();
  const [open, setOpen] = useState(initiallyOpen);
  const mark = markFor(o.change, t);
  return (
    <details className="helm-diff-object" open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>
        <span className="change-mark" data-change={mark.change}>
          <mark.icon size={12} aria-hidden="true" />
          {mark.label}
        </span>
        <span className="mono truncate helm-diff-name" translate="no" title={`${o.kind}/${o.name}`}>
          {o.kind}/{o.name}
        </span>
        {o.namespace && <span className="subtle mono helm-diff-ns">{o.namespace}</span>}
        <span className="helm-diff-counts num" aria-hidden="true">
          <span data-kind="add">+{o.added}</span>
          <span data-kind="remove">−{o.removed}</span>
        </span>
        <span className="visually-hidden">
          , {t("helmDialogs.diff.lines", { one: "{{count}} line added, {{removed}} removed", other: "{{count}} lines added, {{removed}} removed" }, { count: o.added, removed: o.removed })}
        </span>
      </summary>
      {open && <DiffView file={`${o.kind.toLowerCase()}-${o.name}.yaml`} diff={o.lines} />}
    </details>
  );
}

/** What a change does to each object the release renders: changed first, then added and removed, with unchanged ones folded away. */
export function ObjectDiffs({ objects, label }: { objects: ObjectDiff[]; label: string }) {
  const t = useT();
  const changed = objects.filter((o) => o.change !== "unchanged");
  const unchanged = objects.filter((o) => o.change === "unchanged");
  const summary = <strong>{changeSummary(objects)}</strong>;
  return (
    <section className="helm-diff" aria-label={label}>
      <p className="helm-diff-summary">
        {unchanged.length > 0 && changed.length > 0 ? (
          <T
            id="helmDialogs.diff.summary"
            message="{{summary}}{{#subtle}}, {{count}} unchanged{{/subtle}}"
            values={{ summary, count: unchanged.length, subtle: (text) => <span className="subtle">{text}</span> }}
          />
        ) : (
          summary
        )}
      </p>
      {changed.length > 0 && (
        <ul className="helm-diff-list">
          {changed.map((o, i) => (
            <li key={`${o.kind}/${o.namespace ?? ""}/${o.name}`}>
              <ObjectDiffItem o={o} initiallyOpen={i < OPEN_FIRST} />
            </li>
          ))}
        </ul>
      )}
      {unchanged.length > 0 && (
        <details className="helm-diff-object helm-diff-unchanged">
          <summary>{t("helmDialogs.diff.unchangedObjects", { one: "{{count}} object unchanged", other: "{{count}} objects unchanged" }, { count: unchanged.length })}</summary>
          <ul className="helm-unchanged-list">
            {unchanged.map((o) => (
              <li key={`${o.kind}/${o.namespace ?? ""}/${o.name}`} className="mono" translate="no">
                {o.kind}/{o.name}
              </li>
            ))}
          </ul>
        </details>
      )}
    </section>
  );
}

function PreviewPane({ run, waiting, label, onCancel, onRetry }: { run: PreviewRun; waiting: string; label: string; onCancel: () => void; onRetry: () => void }) {
  const t = useT();
  switch (run.status) {
    case "running":
      return (
        <div className="helm-preview-wait" role="status">
          <LoaderCircle className="lamp-spin" size={16} aria-hidden="true" />
          <span>{waiting}</span>
          <Button size="sm" variant="quiet" onPress={onCancel}>
            {t("helmDialogs.cancel", "Cancel")}
          </Button>
        </div>
      );
    case "failed":
      return (
        <Banner
          tone="danger"
          icon={CircleX}
          title={t("helmDialogs.preview.failed", "Helm couldn't render the change")}
          actions={
            <Button size="sm" icon={RefreshCw} onPress={onRetry}>
              {t("helmDialogs.preview.retry", "Try Again")}
            </Button>
          }
        >
          <span className="helm-error">{run.error}</span>
        </Banner>
      );
    case "done":
      return <ObjectDiffs objects={run.preview.objects} label={label} />;
    default:
      return null;
  }
}

// ───────────── Charts and values ─────────────

/** The chart's versions, newest first, from its repository or registry. */
function VersionSelect({ chart, value, onChange, current }: { chart: string; value: string | null; onChange: (v: string) => void; current?: string | null }) {
  const t = useT();
  const versions = useQuery({ queryKey: ["helm", "versions", chart], queryFn: () => helmApi.chartVersions(chart), staleTime: 5 * 60_000, retry: false });
  const list = versions.data ?? [];
  useEffect(() => {
    if (list.length && !list.some((v) => v.version === value)) onChange(list[0].version);
  }, [list, value, onChange]);
  return (
    <div className="helm-version">
      <Select className="field" selectedKey={value} onSelectionChange={(k: Key | null) => k != null && onChange(String(k))} isDisabled={list.length === 0} placeholder={versions.isFetching ? t("helmDialogs.version.reading", "Reading the chart's versions…") : t("helmDialogs.version.none", "No versions")}>
        <Label className="field-label">{t("helmDialogs.version.label", "Version")}</Label>
        <AriaButton className="input select-trigger">
          <SelectValue className="mono">{({ selectedText, isPlaceholder }) => <span className={isPlaceholder ? "truncate subtle" : "truncate"}>{selectedText}</span>}</SelectValue>
          {versions.isFetching ? <LoaderCircle className="lamp-spin subtle" size={14} aria-hidden="true" /> : <ChevronDown size={14} aria-hidden="true" className="subtle" />}
        </AriaButton>
        <Popover className="popover" placement="bottom start">
          <ListBox className="menu helm-version-menu" items={list.map((v, i) => ({ ...v, id: v.version, newest: i === 0 }))}>
            {(v) => (
              <ListBoxItem id={v.id} className="menu-item" textValue={v.version}>
                <span className="menu-item-label mono" translate="no">
                  {v.version}
                </span>
                {v.newest && <span className="tag">{t("helmDialogs.version.newest", "Newest")}</span>}
                {v.version === current && <span className="tag">{t("helmDialogs.version.current", "Current")}</span>}
                {v.appVersion && <span className="menu-item-hint">{t("helmDialogs.version.app", "app {{version}}", { version: v.appVersion })}</span>}
              </ListBoxItem>
            )}
          </ListBox>
        </Popover>
      </Select>
      {versions.error && <p className="field-error">{message(versions.error)}</p>}
    </div>
  );
}

/** A values editor, checked against the chart as you type: its values.schema.json, then its templates. */
function ValuesEditor({ chart, version, values, onChange, onValidity }: { chart: string; version: string; values: string; onChange: (v: string) => void; onValidity: (ok: boolean | null) => void }) {
  const t = useT();
  const [shown, setShown] = useState<"yours" | "defaults">("yours");
  const info = useQuery({ queryKey: ["helm", "chart", chart, version], queryFn: () => helmApi.chart(chart, version), staleTime: 10 * 60_000, retry: false });
  const settled = useDebounced(values, 600);
  const check = useQuery({
    queryKey: ["helm", "check", chart, version, settled],
    queryFn: () => helmApi.checkValues(chart, version, settled),
    staleTime: 60_000,
    retry: false,
    placeholderData: keepPreviousData,
  });
  const typing = settled !== values;
  const checking = typing || check.isFetching;
  const verdict = checking ? null : check.data ? check.data.ok : check.error ? false : null;
  useEffect(() => onValidity(verdict), [verdict, onValidity]);
  const schema = info.data?.hasSchema;
  return (
    <div className="helm-values-editor">
      <div className="helm-values-head">
        <span className="field-label" id="helm-values-label">
          {t("helmDialogs.values.label", "Values")}
        </span>
        <Segmented
          label={t("helmDialogs.values.show", "Values to show")}
          value={shown}
          options={[
            { id: "yours", label: t("helmDialogs.values.yours", "Yours") },
            { id: "defaults", label: t("helmDialogs.values.defaults", "Chart defaults") },
          ]}
          onChange={setShown}
        />
      </div>
      {shown === "yours" ? (
        <TextField className="field" value={values} onChange={onChange} aria-labelledby="helm-values-label">
          <TextArea className="input mono helm-values-input" spellCheck={false} rows={12} placeholder={t("helmDialogs.values.placeholder", "# YAML over the chart's defaults, like:\n{{example}}", { example: "replicas: 2" })} />
          <Text slot="description" className="field-description">
            {t("helmDialogs.values.hint", "They replace the release's last values; the chart's defaults fill in the rest.")}
          </Text>
        </TextField>
      ) : info.isPending ? (
        <p className="subtle" role="status">
          {t("helmDialogs.values.reading", "Reading the chart…")}
        </p>
      ) : info.error ? (
        <p className="field-error">{message(info.error)}</p>
      ) : (
        <CodeView text={info.data?.defaults || t("helmDialogs.values.noDefaults", "# The chart has no default values.")} lang="yaml" />
      )}
      <div className="helm-check" role="status" data-state={checking ? "checking" : verdict === true ? "ok" : verdict === false ? "problem" : "idle"}>
        {checking ? (
          <>
            <LoaderCircle className="lamp-spin" size={14} aria-hidden="true" />
            <span>{schema ? t("helmDialogs.check.checkingSchema", "Checking against the chart's {{file}}…", { file: "values.schema.json" }) : t("helmDialogs.check.checking", "Checking the values against the chart…")}</span>
          </>
        ) : check.data?.ok ? (
          <>
            <ShieldCheck size={14} aria-hidden="true" className="helm-check-icon" />
            <span>
              {schema
                ? t("helmDialogs.check.okSchema", "They fit the chart's {{file}}, and the chart renders with them.", { file: "values.schema.json" })
                : t("helmDialogs.check.ok", "The chart renders with them. It has no {{file}} to check them against.", { file: "values.schema.json" })}
            </span>
          </>
        ) : check.data ? (
          <div className="helm-check-problems">
            <span className="helm-check-title">
              <CircleX size={14} aria-hidden="true" /> {t("helmDialogs.check.problems", { "=1": "One problem", other: "{{count}} problems" }, { count: check.data.problems.length })}
            </span>
            <ul>
              {check.data.problems.map((p) => (
                <li key={p} className="mono">
                  {p}
                </li>
              ))}
            </ul>
          </div>
        ) : check.error ? (
          <span className="field-error">{message(check.error)}</span>
        ) : null}
      </div>
    </div>
  );
}

function HelmModal({ label, children, onClose }: { label: string; children: ReactNode; onClose: () => void }) {
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-full">
        <Dialog className="dialog" aria-label={label}>
          {children}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

// ───────────── Upgrading ─────────────

/** Upgrade…: a chart version, your values checked as you type, then the diff of a server-side dry run. */
export function HelmUpgradeDialog({ context, release, onClose }: { context: string; release: HelmReleaseDetail; onClose: () => void }) {
  const t = useT();
  const named = useQuery({ queryKey: ["helm", "chartsNamed", release.chart], queryFn: () => helmApi.chartsNamed(release.chart!), enabled: !!release.chart, retry: false, staleTime: 60_000 });
  const [typed, setTyped] = useState<string | null>(null);
  const suggested = suggestChart(release.chart, named.data ?? []);
  const chart = useDebounced((typed ?? suggested).trim(), 500);
  const [version, setVersion] = useState<string | null>(null);
  const [values, setValues] = useState(release.values.trim() === "{}" ? "" : release.values);
  const [valid, setValid] = useState<boolean | null>(null);
  const [step, setStep] = useState<"edit" | "review">("edit");
  const preview = usePreviewRun();
  const change = useChangeJob();
  const request: ChangeRequest = { namespace: release.namespace, release: release.name, chart, version, values, createNamespace: false };
  const review = () => {
    setStep("review");
    preview.start((jobId) => helmApi.upgradePreview(context, request, jobId));
  };
  const chartHint =
    named.isPending && release.chart
      ? t("helmDialogs.upgrade.lookingForChart", "Looking for the chart in your repositories…")
      : typed === null && suggested
        ? t("helmDialogs.upgrade.suggested", "{{chart}} from your {{repo}} repository.", { chart: release.chart ?? "", repo: suggested.split("/")[0] })
        : t("helmDialogs.upgrade.noSource", "Helm doesn't record where a chart came from. Enter {{repoChart}} from a repository you've added, an {{oci}} reference or the chart's URL.", { repoChart: "repo/chart", oci: "oci://" });
  const title = t("helmDialogs.upgrade.title", "Upgrade {{name}}", { name: release.name });
  const runs = <span className="mono">{chartText(release)}</span>;
  const target = (
    <span className="mono">
      {preview.run.status === "done" && preview.run.preview.chart ? preview.run.preview.chart : release.chart} {version}
    </span>
  );
  const targetApp = preview.run.status === "done" ? preview.run.preview.appVersion : null;

  return (
    <HelmModal label={title} onClose={onClose}>
      {step === "edit" ? (
        <form
          className="run-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (chart && version && valid !== false) review();
          }}
        >
          <div className="dialog-header">
            <Heading slot="title" className="dialog-title">
              {title}
            </Heading>
            <p className="muted">
              {release.appVersion ? (
                <T
                  id="helmDialogs.upgrade.runsApp"
                  message="It runs {{chart}}, app {{app}}, at revision {{revision}} in {{namespace}}."
                  values={{ chart: runs, app: release.appVersion, revision: String(release.revision), namespace: release.namespace }}
                />
              ) : (
                <T id="helmDialogs.upgrade.runs" message="It runs {{chart}}, at revision {{revision}} in {{namespace}}." values={{ chart: runs, revision: String(release.revision), namespace: release.namespace }} />
              )}
            </p>
          </div>
          <DialogBody>
          <TextField className="field" value={typed ?? suggested} onChange={setTyped} autoFocus={!suggested}>
            <Label className="field-label">{t("helmDialogs.chart.label", "Chart")}</Label>
            <Input className="input mono" spellCheck={false} placeholder={t("helmDialogs.upgrade.chartPlaceholder", "{{repoChart}}, {{oci}} or a URL", { repoChart: "repo/chart", oci: "oci://…" })} />
            <Text slot="description" className="field-description">
              {chartHint}
            </Text>
          </TextField>
          {chart && <VersionSelect chart={chart} value={version} onChange={setVersion} current={release.chartVersion} />}
          {chart && version && <ValuesEditor chart={chart} version={version} values={values} onChange={setValues} onValidity={setValid} />}
          </DialogBody>
          <div className="dialog-actions">
            <Button onPress={onClose}>{t("helmDialogs.cancel", "Cancel")}</Button>
            <Button type="submit" variant="primary" isDisabled={!chart || !version || valid === false}>
              {t("helmDialogs.upgrade.review", "Review Changes")}
            </Button>
          </div>
        </form>
      ) : (
        <div className="run-form">
          <div className="dialog-header">
            <Heading slot="title" className="dialog-title">
              {t("helmDialogs.upgrade.reviewTitle", "Review the upgrade of {{name}}", { name: release.name })}
            </Heading>
            <p className="muted">
              {targetApp ? (
                <T
                  id="helmDialogs.upgrade.fromToApp"
                  message="From {{from}} to {{to}}, app {{app}}. The API server checked it with a dry run; nothing has changed yet."
                  values={{ from: runs, to: target, app: targetApp }}
                />
              ) : (
                <T id="helmDialogs.upgrade.fromTo" message="From {{from}} to {{to}}. The API server checked it with a dry run; nothing has changed yet." values={{ from: runs, to: target }} />
              )}
            </p>
          </div>
          <DialogBody>
          <PreviewPane
            run={preview.run}
            label={t("helmDialogs.upgrade.diffLabel", "What upgrading {{name}} changes", { name: release.name })}
            waiting={t("helmDialogs.preview.waiting", "Rendering the chart and asking the API server for a dry run…")}
            onCancel={() => setStep("edit")}
            onRetry={review}
          />
          </DialogBody>
          <div className="dialog-actions">
            <Button
              variant="quiet"
              icon={ArrowLeft}
              onPress={() => {
                preview.cancel();
                setStep("edit");
              }}
            >
              {t("helmDialogs.back", "Back")}
            </Button>
            <span className="toolbar-spacer" />
            <Button onPress={onClose}>{t("helmDialogs.cancel", "Cancel")}</Button>
            <Button
              variant="primary"
              icon={ArrowUpCircle}
              isDisabled={preview.run.status !== "done"}
              onPress={() => {
                change(
                  t("helmDialogs.upgrade.task", "Upgrade {{name}} to {{version}}", { name: release.name, version: version ?? "" }),
                  t("helmDialogs.upgrade.done", "Upgraded {{name}} to {{version}}", { name: release.name, version: version ?? "" }),
                  (id, out) => helmApi.upgrade(context, request, id, out),
                );
                onClose();
              }}
            >
              {t("helmDialogs.upgrade.submit", "Upgrade to {{version}}", { version: version ?? "" })}
            </Button>
          </div>
        </div>
      )}
    </HelmModal>
  );
}

// ───────────── Rolling back ─────────────

/** Roll Back…: a revision to go back to, and what going back changes. */
export function HelmRollbackDialog({ context, release, revision, onClose }: { context: string; release: HelmReleaseDetail; revision: number | null; onClose: () => void }) {
  const t = useT();
  const earlier = release.history.filter((h) => h.revision !== release.revision);
  const [to, setTo] = useState<number | null>(revision ?? earlier[0]?.revision ?? null);
  const change = useChangeJob();
  const preview = useQuery({
    queryKey: ["kube", "helmRollback", context, release.namespace, release.name, to],
    queryFn: () => helmApi.rollbackPreview(context, release.namespace, release.name, to!),
    enabled: to !== null,
    retry: false,
    gcTime: 0,
  });
  const title = t("helmDialogs.rollback.title", "Roll back {{name}}", { name: release.name });
  return (
    <HelmModal label={title} onClose={onClose}>
      <div className="run-form">
        <div className="dialog-header">
          <Heading slot="title" className="dialog-title">
            {title}
          </Heading>
          <p className="muted">{t("helmDialogs.rollback.intro", "Helm makes a new revision with an earlier one's chart and values. Revision {{revision}} stays in the history.", { revision: String(release.revision) })}</p>
        </div>
        <DialogBody>
        <RadioGroup className="choice-list helm-revisions" value={to === null ? null : String(to)} onChange={(v) => setTo(Number(v))} aria-label={t("helmDialogs.rollback.revisions", "Revision to roll back to")}>
          {earlier.map((h) => (
            <Radio key={h.revision} value={String(h.revision)} className="choice helm-revision">
              <span className="choice-mark" aria-hidden="true" />
              <span className="choice-text">
                <span className="choice-title">
                  {t("helmDialogs.rollback.revision", "Revision {{revision}}", { revision: String(h.revision) })} <span className="mono subtle">{chartText(h)}</span>
                </span>
                <span className="helm-revision-facts">
                  <Lamp spec={helmLamp(h.status)} />
                  {h.updated && <span className="subtle">{since(h.updated)}</span>}
                  {h.description && <span className="subtle truncate">{h.description}</span>}
                </span>
              </span>
            </Radio>
          ))}
        </RadioGroup>
        {preview.isFetching && !preview.data ? (
          <div className="helm-preview-wait" role="status">
            <LoaderCircle className="lamp-spin" size={16} aria-hidden="true" />
            <span>{t("helmDialogs.rollback.comparing", "Comparing revision {{from}} with revision {{to}}…", { from: String(release.revision), to: String(to ?? "") })}</span>
          </div>
        ) : preview.error ? (
          <Banner tone="danger" icon={CircleX} title={t("helmDialogs.rollback.compareFailed", "Quayside couldn't compare the revisions")}>
            {message(preview.error)}
          </Banner>
        ) : preview.data ? (
          <ObjectDiffs objects={preview.data.objects} label={t("helmDialogs.rollback.diffLabel", "What rolling back to revision {{revision}} changes", { revision: String(to) })} />
        ) : null}
        </DialogBody>
        <div className="dialog-actions">
          <Button onPress={onClose}>{t("helmDialogs.cancel", "Cancel")}</Button>
          <Button
            variant="primary"
            icon={RotateCcw}
            isDisabled={to === null || !preview.data}
            onPress={() => {
              if (to === null) return;
              change(
                t("helmDialogs.rollback.task", "Roll back {{name}} to revision {{revision}}", { name: release.name, revision: String(to) }),
                t("helmDialogs.rollback.done", "Rolled {{name}} back to revision {{revision}}", { name: release.name, revision: String(to) }),
                (id, out) => helmApi.rollback(context, release.namespace, release.name, to, id, out),
              );
              onClose();
            }}
          >
            {to === null ? t("helmDialogs.rollback.submit", "Roll Back") : t("helmDialogs.rollback.submitTo", "Roll Back to {{revision}}", { revision: String(to) })}
          </Button>
        </div>
      </div>
    </HelmModal>
  );
}

// ───────────── Installing ─────────────

interface Picked {
  chart: string;
  /** The repository `helm repo add` needs first, for a chart from Artifact Hub. */
  repo: { name: string; url: string } | null;
  name: string;
  description: string | null;
}

function HubResults({ query, onPick }: { query: string; onPick: (p: HubPackage) => void }) {
  const t = useT();
  const search = useQuery({ queryKey: ["helm", "hub", query], queryFn: () => helmApi.hubSearch(query), enabled: query.length >= 2, staleTime: 10 * 60_000, retry: false, placeholderData: keepPreviousData });
  if (query.length < 2) return null;
  const hits = search.data ?? [];
  const compact = new Intl.NumberFormat(formatLocale(), { notation: "compact", maximumFractionDigits: 1 });
  return (
    <section className="pull-group helm-hub" aria-labelledby="helm-hub-title" data-stale={search.isPlaceholderData || undefined}>
      <header className="pull-group-head">
        <h3 id="helm-hub-title" className="pull-group-title">
          {/* i18n-ignore: a product name */}
          Artifact Hub
        </h3>
        {/* i18n-ignore: a host name */}
        <span className="pull-group-host mono">artifacthub.io</span>
        <span className="toolbar-spacer" />
        {search.isFetching && <LoaderCircle className="pull-spinner" size={13} aria-label={t("helmDialogs.hub.searching", "Searching")} />}
      </header>
      {search.error ? (
        <p className="pull-group-note">
          <TriangleExclamationPoint size={13} aria-hidden="true" /> {message(search.error)}
        </p>
      ) : search.isFetching && !search.data ? null : hits.length === 0 ? (
        <NoResults
          what="charts"
          fact={
            query ? (
              <T id="helmDialogs.hub.noResults.query" message="No charts match “{{query}}”." values={{ query: <span className="no-results-query">{query}</span> }} />
            ) : (
              t("helmDialogs.hub.noResults.filters", "No charts match these filters.")
            )
          }
          query={query}
          compact
        />
      ) : (
        <ListBox aria-labelledby="helm-hub-title" className="hub-list" selectionMode="none" onAction={(key) => onPick(hits.find((h) => `${h.repo}/${h.name}` === key)!)}>
          {hits.map((h) => (
            <ListBoxItem key={`${h.repo}/${h.name}`} id={`${h.repo}/${h.name}`} className="hub-item" textValue={`${h.name} from ${h.repoDisplay ?? h.repo}`}>
              <span className="hub-item-head">
                <span className="mono hub-item-name">
                  <span className="hub-item-owner">{h.repo}/</span>
                  {h.name}
                </span>
                {h.official && (
                  <span className="tag hub-official">
                    <BadgeCheck size={12} aria-hidden="true" />
                    {t("helmDialogs.hub.official", "Official")}
                  </span>
                )}
                {h.verifiedPublisher && !h.official && (
                  <span className="tag hub-official">
                    <BadgeCheck size={12} aria-hidden="true" />
                    {t("helmDialogs.hub.verified", "Verified publisher")}
                  </span>
                )}
                <span className="toolbar-spacer" />
                <span className="subtle num hub-item-stats">
                  {h.version && <span className="mono">{h.version}</span>}
                  <span aria-hidden="true"> · </span>
                  <Star size={12} aria-hidden="true" />{" "}
                  <T
                    id="helmDialogs.hub.stars"
                    message={{ one: "{{stars}}{{#hidden}} stars{{/hidden}}", other: "{{stars}}{{#hidden}} stars{{/hidden}}" }}
                    values={{ count: h.stars, stars: compact.format(h.stars), hidden: (text) => <span className="visually-hidden">{text}</span> }}
                  />
                </span>
              </span>
              {h.description && <span className="hub-item-desc">{h.description}</span>}
            </ListBoxItem>
          ))}
        </ListBox>
      )}
    </section>
  );
}

/** Find a chart: Artifact Hub, or a reference you type. */
function FindChart({ onPick, onClose }: { onPick: (p: Picked) => void; onClose: () => void }) {
  const t = useT();
  const [term, setTerm] = useState("");
  const query = useDebounced(term.trim(), 400);
  const reference = /^(oci:\/\/|https?:\/\/|\/|[A-Za-z]:\\)|^[\w.-]+\/[\w.-]+$/.test(term.trim()) ? term.trim() : null;
  return (
    <form
      className="run-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (reference) onPick({ chart: reference, repo: null, name: reference.split("/").pop() ?? reference, description: null });
      }}
    >
      <Heading slot="title" className="dialog-title">
        {t("helmDialogs.install.title", "Install a chart")}
      </Heading>
      <DialogBody>
      <TextField className="field" value={term} onChange={setTerm} autoFocus>
        <Label className="field-label">{t("helmDialogs.chart.label", "Chart")}</Label>
        <div className="pull-search">
          <Search className="pull-search-icon" size={16} aria-hidden="true" />
          <Input className="input mono" placeholder={t("helmDialogs.find.placeholder", "Search Artifact Hub, or type {{repoChart}} or {{oci}}", { repoChart: "repo/chart", oci: "oci://…" })} spellCheck={false} autoComplete="off" />
          <span className="pull-search-end">{term && <IconButton label={t("helmDialogs.find.clear", "Clear")} icon={X} size="sm" onPress={() => setTerm("")} />}</span>
        </div>
        <Text slot="description" className="field-description">
          {t("helmDialogs.find.hint", "Searching sends what you type to {{host}}. A chart from a repository you've added, an {{oci}} reference or a URL installs without searching.", { host: "artifacthub.io", oci: "oci://" })}
        </Text>
      </TextField>
      {reference ? (
        <p className="muted">
          <T id="helmDialogs.find.pressEnter" message="Press Enter to use {{reference}}." values={{ reference: <span className="mono">{reference}</span> }} />
        </p>
      ) : (
        <div className="pull-results">
          <HubResults
            query={query}
            onPick={(h) => onPick({ chart: h.chart, repo: h.needsRepo ? { name: h.repo, url: h.repoUrl } : null, name: h.name, description: h.description })}
          />
        </div>
      )}
      </DialogBody>
      <div className="dialog-actions">
        <Button onPress={onClose}>{t("helmDialogs.cancel", "Cancel")}</Button>
        <Button type="submit" variant="primary" isDisabled={!reference}>
          {t("helmDialogs.find.submit", "Use This Chart")}
        </Button>
      </div>
    </form>
  );
}

/** Adds the repository a chart from Artifact Hub is in, unless Helm has it already. */
function RepoNeeded({ repo, onReady }: { repo: { name: string; url: string }; onReady: () => void }) {
  const t = useT();
  const repos = useHelmRepos();
  const client = useQueryClient();
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const same = repos.data?.find((r) => r.name === repo.name);
  const ready = !!same && same.url.replace(/\/$/, "") === repo.url.replace(/\/$/, "");
  useEffect(() => {
    if (ready) onReady();
  }, [ready, onReady]);
  if (repos.isPending || ready) return null;
  if (same) {
    return (
      <Banner tone="warn" icon={TriangleExclamationPoint} title={t("helmDialogs.repoNeeded.elsewhereTitle", "Your {{name}} repository is somewhere else", { name: repo.name })}>
        {t("helmDialogs.repoNeeded.elsewhere", "Helm has {{name}} at {{url}}, and this chart is in {{chartUrl}}. Rename or remove yours in Repositories to install it.", { name: repo.name, url: same.url, chartUrl: repo.url })}
      </Banner>
    );
  }
  const add = () => {
    setAdding(true);
    setError(null);
    helmApi
      .repoAdd(repo.name, repo.url, crypto.randomUUID(), () => undefined)
      .then((list) => client.setQueryData(["helm", "repos"], list))
      .catch((e) => setError(message(e)))
      .finally(() => setAdding(false));
  };
  return (
    <Banner
      tone="info"
      icon={PackagePlus}
      title={t("helmDialogs.repoNeeded.addTitle", "Add the {{name}} repository first", { name: repo.name })}
      actions={
        <Button size="sm" variant="primary" icon={Plus} isPending={adding} onPress={add}>
          {t("helmDialogs.repoNeeded.add", "Add Repository")}
        </Button>
      }
    >
      <T id="helmDialogs.repoNeeded.body" message="Helm installs this chart from {{url}}, which isn't in its repositories yet." values={{ url: <span className="mono">{repo.url}</span> }} />
      {error && <span className="field-error helm-error">{error}</span>}
    </Banner>
  );
}

/** Install…: Artifact Hub or a chart reference, a name, a namespace and values, then what installing makes. */
export function HelmInstallDialog({ context, namespace, onClose }: { context: string; namespace: string | null; onClose: () => void }) {
  const t = useT();
  const [picked, setPicked] = useState<Picked | null>(null);
  const [repoReady, setRepoReady] = useState(false);
  const [name, setName] = useState("");
  const [ns, setNs] = useState(namespace ?? "default");
  const [createNamespace, setCreateNamespace] = useState(true);
  const [version, setVersion] = useState<string | null>(null);
  const [values, setValues] = useState("");
  const [valid, setValid] = useState<boolean | null>(null);
  const [step, setStep] = useState<"find" | "edit" | "review">("find");
  const preview = usePreviewRun();
  const change = useChangeJob();
  const ready = !!picked && (!picked.repo || repoReady);
  const nameProblem = releaseNameProblem(name);
  const request: ChangeRequest = { namespace: ns.trim(), release: name.trim(), chart: picked?.chart ?? "", version, values, createNamespace };
  const review = () => {
    setStep("review");
    preview.start((jobId) => helmApi.installPreview(context, request, jobId));
  };
  const onRepoReady = useRef(() => setRepoReady(true)).current;

  return (
    <HelmModal label={t("helmDialogs.install.title", "Install a chart")} onClose={onClose}>
      {step === "find" || !picked ? (
        <FindChart
          onClose={onClose}
          onPick={(p) => {
            setPicked(p);
            setName(releaseNameFor(p.name));
            setVersion(null);
            setRepoReady(false);
            setStep("edit");
          }}
        />
      ) : step === "edit" ? (
        <form
          className="run-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (ready && version && !nameProblem && ns.trim() && valid !== false) review();
          }}
        >
          <div className="dialog-header">
            <Heading slot="title" className="dialog-title">
              <T id="helmDialogs.install.heading" message="Install {{name}}" values={{ name: <span className="mono">{picked.name}</span> }} />
            </Heading>
            <p className="muted">
              <span className="mono">{picked.chart}</span>
              {picked.description ? `: ${picked.description}` : ""}
            </p>
          </div>
          <DialogBody>
          {picked.repo && <RepoNeeded repo={picked.repo} onReady={onRepoReady} />}
          <div className="helm-install-names">
            <TextField className="field" value={name} onChange={setName} isInvalid={!!name && !!nameProblem}>
              <Label className="field-label">{t("helmDialogs.install.releaseName", "Release name")}</Label>
              <Input className="input mono" spellCheck={false} />
              {name && nameProblem && <p className="field-error">{nameProblem}</p>}
            </TextField>
            <TextField className="field" value={ns} onChange={setNs}>
              <Label className="field-label">{t("helmDialogs.install.namespace", "Namespace")}</Label>
              <Input className="input mono" spellCheck={false} />
            </TextField>
          </div>
          <div className="kcs-switch">
            <span className="kcs-switch-text">
              <span>{t("helmDialogs.install.createNamespace", "Create the namespace if it's missing")}</span>
            </span>
            <SwitchControl label={t("helmDialogs.install.createNamespace", "Create the namespace if it's missing")} isSelected={createNamespace} onChange={setCreateNamespace} />
          </div>
          {ready && <VersionSelect chart={picked.chart} value={version} onChange={setVersion} />}
          {ready && version && <ValuesEditor chart={picked.chart} version={version} values={values} onChange={setValues} onValidity={setValid} />}
          </DialogBody>
          <div className="dialog-actions">
            <Button variant="quiet" icon={ArrowLeft} onPress={() => setStep("find")}>
              {t("helmDialogs.back", "Back")}
            </Button>
            <span className="toolbar-spacer" />
            <Button onPress={onClose}>{t("helmDialogs.cancel", "Cancel")}</Button>
            <Button type="submit" variant="primary" isDisabled={!ready || !version || !!nameProblem || !ns.trim() || valid === false}>
              {t("helmDialogs.install.review", "Review")}
            </Button>
          </div>
        </form>
      ) : (
        <div className="run-form">
          <div className="dialog-header">
            <Heading slot="title" className="dialog-title">
              {t("helmDialogs.install.reviewTitle", "Review installing {{name}}", { name })}
            </Heading>
            <p className="muted">
              <T
                id="helmDialogs.install.into"
                message="{{chart}} into {{namespace}} on context {{context}}. The API server checked it with a dry run; nothing has changed yet."
                values={{
                  chart: (
                    <span className="mono">
                      {picked.chart} {version}
                    </span>
                  ),
                  namespace: ns,
                  context,
                }}
              />
            </p>
          </div>
          <DialogBody>
          <PreviewPane
            run={preview.run}
            label={t("helmDialogs.install.diffLabel", "What installing {{name}} makes", { name })}
            waiting={t("helmDialogs.preview.waiting", "Rendering the chart and asking the API server for a dry run…")}
            onCancel={() => setStep("edit")}
            onRetry={review}
          />
          </DialogBody>
          <div className="dialog-actions">
            <Button
              variant="quiet"
              icon={ArrowLeft}
              onPress={() => {
                preview.cancel();
                setStep("edit");
              }}
            >
              {t("helmDialogs.back", "Back")}
            </Button>
            <span className="toolbar-spacer" />
            <Button onPress={onClose}>{t("helmDialogs.cancel", "Cancel")}</Button>
            <Button
              variant="primary"
              icon={PackagePlus}
              isDisabled={preview.run.status !== "done"}
              onPress={() => {
                const target = { name: request.release, namespace: request.namespace };
                change(t("helmDialogs.install.task", "Install {{name}}", { name: target.name }), t("helmDialogs.install.done", "Installed {{name}}", { name: target.name }), (id, out) => helmApi.install(context, request, id, out), target);
                onClose();
              }}
            >
              {t("helmDialogs.install.submit", "Install")}
            </Button>
          </div>
        </div>
      )}
    </HelmModal>
  );
}

// ───────────── Repositories ─────────────

/** Helm's chart repositories: add, remove, and fetch their indexes again. */
export function HelmReposDialog({ onClose }: { onClose: () => void }) {
  const t = useT();
  const repos = useHelmRepos();
  const client = useQueryClient();
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const set = (list: unknown) => client.setQueryData(["helm", "repos"], list);
  const add = () => {
    setBusy(true);
    setError(null);
    helmApi
      .repoAdd(name.trim(), url.trim(), crypto.randomUUID(), () => undefined)
      .then((list) => {
        set(list);
        setName("");
        setUrl("");
      })
      .catch((e) => setError(message(e)))
      .finally(() => setBusy(false));
  };
  const remove = (repo: string) =>
    void helmApi
      .repoRemove(repo)
      .then(set)
      .catch((e) => setError(message(e)));
  const list = repos.data ?? [];
  const title = t("helmDialogs.repos.title", "Helm repositories");
  return (
    <HelmModal label={title} onClose={onClose}>
      <div className="run-form">
        <div className="dialog-header">
          <Heading slot="title" className="dialog-title">
            {title}
          </Heading>
          <p className="muted">{t("helmDialogs.repos.intro", "Where Helm finds charts by {{repoChart}}. Charts in OCI registries need none.", { repoChart: "repo/chart" })}</p>
        </div>
        <DialogBody>
        {repos.isPending ? (
          <p className="subtle" role="status">
            {t("helmDialogs.repos.reading", "Reading Helm's repositories…")}
          </p>
        ) : repos.error ? (
          <p className="field-error">{message(repos.error)}</p>
        ) : list.length === 0 ? (
          <p className="muted">{t("helmDialogs.repos.none", "None yet. Add one here, or install a chart from Artifact Hub, which adds its repository.")}</p>
        ) : (
          <ul className="helm-repos" aria-label={t("helmDialogs.repos.list", "Repositories")}>
            {list.map((r) => (
              <li key={r.name} className="helm-repo">
                <span className="mono helm-repo-name" translate="no">
                  {r.name}
                </span>
                <Link className="link mono truncate helm-repo-url" onPress={() => void openUrl(r.url)}>
                  {r.url}
                  <ExternalLink size={12} aria-hidden="true" />
                </Link>
                <IconButton label={t("helmDialogs.repos.remove", "Remove {{name}}", { name: r.name })} icon={Trash} size="sm" onPress={() => remove(r.name)} />
              </li>
            ))}
          </ul>
        )}
        <form
          className="helm-repo-add"
          onSubmit={(e) => {
            e.preventDefault();
            if (name.trim() && url.trim()) add();
          }}
        >
          <TextField className="field" value={name} onChange={setName}>
            <Label className="field-label">{t("helmDialogs.repos.name", "Name")}</Label>
            {/* i18n-ignore: an example repository name */}
            <Input className="input mono" spellCheck={false} placeholder="bitnami" />
          </TextField>
          <TextField className="field" value={url} onChange={setUrl}>
            <Label className="field-label">{t("helmDialogs.repos.address", "Address")}</Label>
            {/* i18n-ignore: an example address */}
            <Input className="input mono" spellCheck={false} placeholder="https://charts.bitnami.com/bitnami" />
          </TextField>
          <Button type="submit" icon={Plus} isPending={busy} isDisabled={!name.trim() || !url.trim()}>
            {t("helmDialogs.repos.add", "Add")}
          </Button>
        </form>
        {error && (
          <Banner tone="danger" icon={CircleX} title={t("helmDialogs.repos.failed", "Helm didn't take that")}>
            <span className="helm-error">{error}</span>
          </Banner>
        )}
        </DialogBody>
        <div className="dialog-actions">
          <Button
            variant="quiet"
            icon={RefreshCw}
            isDisabled={list.length === 0}
            onPress={() =>
              runTask(engine ?? "wslc", t("helmDialogs.repos.update", "Update Helm repositories"), (id, out) => helmApi.repoUpdate(id, out), {
                title: t("helmDialogs.repos.updated", "Helm's repositories are up to date"),
                invalidate: [],
              })
            }
          >
            {t("helmDialogs.repos.updateAll", "Update All")}
          </Button>
          <span className="toolbar-spacer" />
          <Button variant="primary" onPress={onClose}>
            {t("helmDialogs.repos.done", "Done")}
          </Button>
        </div>
      </div>
    </HelmModal>
  );
}
