import { Bell, CircleCheck, CircleX, Download, Hammer, LoaderCircle, Route, Upload, Keyboard, Sparkles, Wrench, X, RotateCw } from "lucide-react";
import { lazy, Suspense, useEffect, useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Link, Popover, Tab, TabList, TabPanel, Tabs, Tooltip, TooltipTrigger } from "react-aria-components";
import { layerFill, pullFraction, traceSummary, transferFraction, transferSummary, useActivity, type Job } from "../lib/activity";
import { doctorHref, imageTarget, isNetworkError, transferReference } from "../lib/doctorLinks";
import { useEngine } from "../lib/engine";
import { useUi } from "../lib/ui";
import { formatBytes, formatRelative } from "../lib/format";
import { T, t, useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { engineLamp, Lamp } from "./status";
import { RemoteStatus } from "./RemoteEngines";
import { Button, IconButton, Kbd } from "./ui";
import { RecentLog } from "./RecentLog";
import { useUpdates } from "../lib/updates";
import { useAppVersion } from "./Splash";
import { useAssist } from "./ai/Assist";
import { aiStateLine, jobFacts, useAi } from "../lib/ai";
import { mcpStateLine, useMcpStatus } from "../lib/mcp";
import { saverLamp, timeText, useSaverActive } from "../lib/resourceSaver";
import { useFeature } from "../lib/features";

/** Energy estimates' note, loaded only while its Labs flag is on. */
const EnergyStatus = lazy(() => import("./EnergyStatus"));

function useNow(active: boolean, interval = 1000) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    const id = window.setInterval(() => setNow(Date.now()), interval);
    return () => window.clearInterval(id);
  }, [active, interval]);
  return now;
}

function formatElapsed(ms: number) {
  const s = Math.max(0, Math.round(ms / 1000));
  const locale = formatLocale();
  const elapsedFormat = new Intl.NumberFormat(locale, { style: "unit", unit: "second", unitDisplay: "narrow" });
  if (s < 60) return elapsedFormat.format(s);
  const minuteFormat = new Intl.NumberFormat(locale, { style: "unit", unit: "minute", unitDisplay: "narrow" });
  return `${minuteFormat.format(Math.floor(s / 60))} ${elapsedFormat.format(s % 60)}`;
}

function pullSummary(job: Job): string {
  const layers = job.progress?.layers ?? [];
  if (layers.length === 0) return job.progress?.message ?? (job.kind === "push" ? t("activity.summary.preparing", "Preparing layers…") : t("activity.summary.resolving", "Resolving image…"));
  const done = layers.filter((l) => l.phase === "done").length;
  const phase = layers.some((l) => l.phase === "extracting")
    ? t("activity.phase.extracting", "Extracting")
    : layers.some((l) => l.phase === "downloading")
      ? job.kind === "push"
        ? t("activity.phase.uploading", "Uploading")
        : t("activity.phase.downloading", "Downloading")
      : layers.some((l) => l.phase === "verifying")
        ? t("activity.phase.verifying", "Verifying")
        : done === layers.length
          ? t("activity.phase.finishing", "Finishing")
          : t("activity.phase.waiting", "Waiting");
  return t("activity.summary.layers", { one: "{{done}} of {{count}} layer · {{phase}}", other: "{{done}} of {{count}} layers · {{phase}}" }, { count: layers.length, done, phase });
}

function buildSummary(job: Job): string {
  const steps = job.build?.steps ?? [];
  if (job.status === "succeeded") {
    const cached = steps.filter((s) => s.status === "cached").length;
    return cached
      ? t("activity.summary.builtCached", { one: "Built in {{count}} step ({{cached}} cached).", other: "Built in {{count}} steps ({{cached}} cached)." }, { count: steps.length, cached })
      : t("activity.summary.built", { one: "Built in {{count}} step.", other: "Built in {{count}} steps." }, { count: steps.length });
  }
  if (job.build?.exporting) return t("activity.summary.exporting", "Writing the image…");
  const current = [...steps].reverse().find((s) => s.status === "running") ?? steps.at(-1);
  if (!current) return t("activity.summary.reading", "Reading the Dockerfile…");
  return current.stage
    ? t("activity.summary.stepInStage", "Step {{index}} of {{total}} in {{stage}} · {{instruction}}", { index: String(current.index), total: String(current.total), stage: current.stage, instruction: current.instruction })
    : t("activity.summary.step", "Step {{index}} of {{total}} · {{instruction}}", { index: String(current.index), total: String(current.total), instruction: current.instruction });
}

export function jobSummary(job: Job): string {
  if (job.kind === "build" && job.status === "failed") return job.error?.message ?? t("activity.summary.failed", "Failed.");
  if (job.kind === "build") return buildSummary(job);
  if (job.status === "failed") return job.error?.message ?? t("activity.summary.failed", "Failed.");
  if (job.status === "cancelled") return t("activity.summary.cancelled", "Cancelled.");
  if (job.kind === "pull" && job.status === "succeeded") {
    const count = job.progress?.layers.length ?? 0;
    if (count === 0 || /up to date/i.test(job.progress?.message ?? "")) return t("activity.summary.upToDate", "Already up to date.");
    return t("activity.summary.pulled", { one: "{{count}} layer pulled.", other: "{{count}} layers pulled." }, { count });
  }
  if (job.kind === "push" && job.status === "succeeded") return t("activity.summary.pushed", { one: "Pushed {{count}} layer.", other: "Pushed {{count}} layers." }, { count: job.progress?.layers.length ?? 0 });
  if (job.kind === "pull" || job.kind === "push") return pullSummary(job);
  if (job.kind === "trace") return traceSummary(job);
  // A task that pulls layers: a model into Ollama or Docker Model Runner.
  if (job.kind === "task" && job.progress) return job.status === "succeeded" ? t("activity.summary.pulled", { one: "{{count}} layer pulled.", other: "{{count}} layers pulled." }, { count: job.progress.layers.length }) : pullSummary(job);
  if (job.transfer && job.status === "succeeded") return t("activity.summary.written", "{{size}} written.", { size: formatBytes(job.transfer.bytes) });
  if (job.transfer && job.status === "running") return transferSummary(job.transfer, formatBytes);
  if (job.status === "succeeded") return t("activity.summary.done", "Done.");
  return job.output.at(-1) ?? t("activity.summary.working", "Working…");
}

function JobIcon({ job }: { job: Job }) {
  if (job.status === "running") return <LoaderCircle className="lamp-spin" size={16} aria-hidden="true" style={{ color: "var(--accent)" }} />;
  if (job.status === "succeeded") return <CircleCheck size={16} aria-hidden="true" style={{ color: "var(--ok)" }} />;
  if (job.status === "failed") return <CircleX size={16} aria-hidden="true" style={{ color: "var(--danger)" }} />;
  if (job.kind === "pull") return <Download size={16} aria-hidden="true" className="subtle" />;
  if (job.kind === "push") return <Upload size={16} aria-hidden="true" className="subtle" />;
  if (job.kind === "build") return <Hammer size={16} aria-hidden="true" className="subtle" />;
  if (job.kind === "trace") return <Route size={16} aria-hidden="true" className="subtle" />;
  return <Wrench size={16} aria-hidden="true" className="subtle" />;
}

type Segment = { key: string; weight: number; fill: number; state: string; title: string };

/**
 * One full-width track split into segments: layers sized by their download size, or build steps
 * equally. Done segments are solid, active ones fill as they go, extracting ones shimmer.
 */
function SegmentTrack({ segments, label, valueText, percent }: { segments: Segment[]; label: string; valueText: string; percent: number }) {
  return (
    <div className="xfer-track" role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent} aria-valuetext={valueText}>
      {segments.map((s) => (
        <span key={s.key} className="xfer-seg" data-state={s.state} style={{ flexGrow: s.weight, "--fill": s.fill } as React.CSSProperties} title={s.title} />
      ))}
    </div>
  );
}

/** Bytes moved so far and in total, counting finished layers as fully moved. */
function transferBytes(layers: NonNullable<Job["progress"]>["layers"]) {
  let current = 0;
  let total = 0;
  let known = true;
  for (const l of layers) {
    if (l.totalBytes == null) {
      known = false;
      continue;
    }
    total += l.totalBytes;
    current += l.phase === "done" || l.phase === "extracting" || l.phase === "verifying" ? l.totalBytes : Math.min(l.totalBytes, l.currentBytes ?? 0);
  }
  return { current, total, known: known && total > 0 };
}

export function BuildSteps({ job }: { job: Job }) {
  const t = useT();
  const steps = job.build?.steps ?? [];
  const current = [...steps].reverse().find((s) => s.status === "running" || s.status === "failed");
  const total = steps[0]?.total ?? 0;
  const finished = steps.filter((s) => s.status === "done" || s.status === "cached").length;
  const percent = total ? Math.round((finished / total) * 100) : 0;
  const statusWord: Record<string, string> = {
    running: t("activity.steps.status.running", "running"),
    done: t("activity.steps.status.done", "done"),
    cached: t("activity.steps.status.cached", "cached"),
    failed: t("activity.steps.status.failed", "failed"),
    cancelled: t("activity.steps.status.cancelled", "cancelled"),
  };
  const segments: Segment[] = Array.from({ length: total }, (_, n) => {
    const step = steps.find((s) => s.index === n + 1);
    const status = step?.status ?? "queued";
    return {
      key: String(n),
      weight: 1,
      fill: status === "queued" ? 0 : status === "running" ? 0.5 : 1,
      state: status,
      title: step
        ? t("activity.steps.segment", "Step {{index}}: {{instruction}} ({{status}})", { index: String(n + 1), instruction: step.instruction, status: statusWord[status] ?? status })
        : t("activity.steps.waiting", "Step {{index}}: waiting", { index: String(n + 1) }),
    };
  });
  return (
    <div className="xfer">
      <div className="xfer-head">
        <span className="xfer-pct num">{total ? `${percent}%` : "…"}</span>
        <span className="xfer-meta num">
          {total ? t("activity.steps.count", { one: "{{done}} of {{count}} step", other: "{{done}} of {{count}} steps" }, { count: total, done: finished }) : t("activity.steps.reading", "Reading the Dockerfile")}
        </span>
      </div>
      {total > 0 && <SegmentTrack segments={segments} label={t("activity.track.label", "{{title}} progress", { title: job.title })} valueText={buildSummary(job)} percent={percent} />}
      {current && current.output.length > 0 && <pre className="detail-block output build-output">{current.output.slice(-4).join("\n")}</pre>}
    </div>
  );
}

export function LayerBlocks({ job }: { job: Job }) {
  const t = useT();
  const layers = job.progress?.layers ?? [];
  // A task that pulls layers pulls a model, which has nothing to extract.
  const bytesOnly = job.kind === "task";
  const fraction = pullFraction(job.progress, bytesOnly);
  if (layers.length === 0) {
    return (
      <div className="xfer">
        <div className="xfer-track xfer-indeterminate" role="progressbar" aria-label={t("activity.track.label", "{{title}} progress", { title: job.title })}>
          <span />
        </div>
      </div>
    );
  }
  const bytes = transferBytes(layers);
  const percent = Math.round((fraction ?? 0) * 100);
  const phaseLabel: Record<string, string> = {
    queued: t("activity.phase.waiting", "Waiting"),
    downloading: job.kind === "push" ? t("activity.phase.uploading", "Uploading") : t("activity.phase.downloading", "Downloading"),
    verifying: t("activity.phase.verifying", "Verifying"),
    extracting: t("activity.phase.extracting", "Extracting"),
    done: t("activity.phase.done", "Done"),
  };
  return (
    <div className="xfer">
      <div className="xfer-head">
        <span className="xfer-pct num">{percent}%</span>
        {bytes.known && (
          <span className="xfer-meta num">
            {t("activity.layers.bytes", "{{current}} of {{total}}", { current: formatBytes(bytes.current), total: formatBytes(bytes.total) })}
          </span>
        )}
      </div>
      <div className="xfer-layers-wrap" role="progressbar" aria-label={t("activity.track.label", "{{title}} progress", { title: job.title })} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent} aria-valuetext={pullSummary(job)}>
      <ol className="xfer-layers" aria-hidden="true">
        {layers.map((l) => {
          const moving = l.phase === "downloading" && l.totalBytes;
          return (
            <li key={l.id} className="xfer-layer" data-state={l.phase}>
              <span className="xfer-id mono" translate="no">
                {l.id.slice(0, 7)}
              </span>
              <span className="xfer-bar" style={{ "--fill": layerFill(l, bytesOnly) } as React.CSSProperties} />
              <span className="xfer-note num">
                {l.phase === "done" ? (
                  <CircleCheck size={12} aria-label={t("activity.phase.done", "Done")} />
                ) : moving ? (
                  `${formatBytes(l.currentBytes ?? 0)} / ${formatBytes(l.totalBytes!)}`
                ) : l.totalBytes && l.phase !== "queued" ? (
                  `${phaseLabel[l.phase]} · ${formatBytes(l.totalBytes)}`
                ) : (
                  phaseLabel[l.phase] ?? l.phase
                )}
              </span>
            </li>
          );
        })}
      </ol>
      </div>
    </div>
  );
}
/** A file being written: one track that fills by bytes, or slides while the size is unknown. */
export function TransferTrack({ job }: { job: Job }) {
  const t = useT();
  const fraction = transferFraction(job.transfer);
  const summary = transferSummary(job.transfer, formatBytes);
  if (fraction == null) {
    return (
      <div className="xfer">
        <div className="xfer-track xfer-indeterminate" role="progressbar" aria-label={t("activity.track.label", "{{title}} progress", { title: job.title })} aria-valuetext={summary}>
          <span />
        </div>
      </div>
    );
  }
  const percent = Math.round(fraction * 100);
  return (
    <div className="xfer">
      <div className="xfer-head">
        <span className="xfer-pct num">{percent}%</span>
      </div>
      <SegmentTrack segments={[{ key: "bytes", weight: 1, fill: fraction, state: "running", title: summary }]} label={t("activity.track.label", "{{title}} progress", { title: job.title })} valueText={summary} percent={percent} />
    </div>
  );
}

function JobRow({ job, now }: { job: Job; now: number }) {
  const t = useT();
  const { cancel } = useActivity();
  const running = job.status === "running";
  const explain = useAssist({ label: t("activity.row.diagnose", "Diagnose"), subject: job.title, enabled: job.status === "failed", input: () => ({ assist: "failure", engine: job.engine, job: jobFacts(job) }) });
  const failed = job.status === "failed";
  // A pull or push that failed on the way to its registry: Network Doctor checks that way.
  const reference = failed && (job.kind === "pull" || job.kind === "push") && isNetworkError(job.error?.message) ? transferReference(job.title) : null;
  const target = reference ? imageTarget(reference) : null;
  const doctor = target ? doctorHref({ target, run: true }) : null;
  return (
    <li className="job">
      <JobIcon job={job} />
      <span className="job-title truncate">{job.title}</span>
      {running ? (
        <IconButton size="sm" label={t("activity.row.cancelLabel", "Cancel {{title}}", { title: job.title })} tooltip={t("activity.row.cancel", "Cancel")} icon={X} onPress={() => cancel(job.id)} />
      ) : (
        <span className="subtle num" style={{ fontSize: "var(--text-xs)" }}>
          {formatRelative(Math.round((job.endedAt ?? now) / 1000), now)}
        </span>
      )}
      <span className="job-detail">
        {jobSummary(job)}
        {running && <span className="subtle num"> · {formatElapsed(now - job.startedAt)}</span>}
        {job.kind === "trace" && job.trace?.href && (
          <>
            {" "}
            <Link className="link" href={job.trace.href}>
              {t("activity.row.viewTrace", "View Trace")}
            </Link>
          </>
        )}
        {doctor && (
          <>
            {" "}
            <Link className="link" href={doctor}>
              {t("activity.row.runDoctor", "Run Network Doctor")}
            </Link>
          </>
        )}
      </span>
      {running && (job.kind === "pull" || job.kind === "push" || (job.kind === "task" && job.progress)) && (
        <div className="job-progress">
          <LayerBlocks job={job} />
        </div>
      )}
      {job.kind === "build" && (running || job.status === "failed") && (
        <div className="job-progress">
          <BuildSteps job={job} />
        </div>
      )}
      {running && job.kind === "task" && job.transfer && (
        <div className="job-progress">
          <TransferTrack job={job} />
        </div>
      )}
      {(job.kind === "prepare" || job.kind === "task") && job.output.length > 0 && (running || job.status === "failed") && (
        <pre className="detail-block output job-progress">{job.output.slice(-6).join("\n")}</pre>
      )}
      {failed && explain.button && <div className="job-assist">{explain.button}</div>}
      {failed && explain.panel && <div className="job-progress">{explain.panel}</div>}
    </li>
  );
}

export function ActivityPanel() {
  const t = useT();
  const { jobs, notices, clearFinished, clearNotices } = useActivity();
  const now = useNow(jobs.some((j) => j.status === "running"));
  return (
    <Dialog className="activity" aria-label={t("activity.panel.title", "Activity")}>
      <Tabs>
        <div className="activity-head">
          <Heading slot="title" className="visually-hidden">
            {t("activity.panel.title", "Activity")}
          </Heading>
          <TabList className="tab-list" aria-label={t("activity.panel.views", "Activity views")} style={{ borderBottom: 0 }}>
            <Tab id="jobs" className="tab">
              {t("activity.panel.jobsTab", "Activity")}
            </Tab>
            <Tab id="notifications" className="tab">
              {t("activity.panel.notificationsTab", "Notifications")}
            </Tab>
          </TabList>
        </div>
        <TabPanel id="jobs" className="tab-panel" style={{ paddingTop: 0 }}>
          {jobs.length === 0 ? (
            <p className="palette-empty">{t("activity.panel.jobsEmpty", "Pulls and engine setup show their progress here.")}</p>
          ) : (
            <>
              <ul className="activity-list">
                {jobs.map((job) => (
                  <JobRow key={job.id} job={job} now={now} />
                ))}
              </ul>
              {jobs.some((j) => j.status !== "running") && (
                <div style={{ padding: "0 var(--s4) var(--s3)" }}>
                  <Button size="sm" variant="quiet" onPress={clearFinished}>
                    {t("activity.panel.clearFinished", "Clear Finished")}
                  </Button>
                </div>
              )}
            </>
          )}
        </TabPanel>
        <TabPanel id="notifications" className="tab-panel" style={{ paddingTop: 0 }}>
          {notices.length === 0 ? (
            <p className="palette-empty">{t("activity.panel.notificationsEmpty", "Nothing yet. Results of your actions are kept here.")}</p>
          ) : (
            <>
              <ul className="activity-list">
                {notices.map((n) => (
                  <li key={n.id} className="job">
                    {n.tone === "danger" ? (
                      <CircleX size={16} aria-hidden="true" style={{ color: "var(--danger)" }} />
                    ) : (
                      <CircleCheck size={16} aria-hidden="true" style={{ color: n.tone === "ok" ? "var(--ok)" : "var(--info)" }} />
                    )}
                    <span className="job-title">{n.title}</span>
                    <span className="subtle num" style={{ fontSize: "var(--text-xs)" }}>
                      {formatRelative(Math.round(n.time / 1000), now)}
                    </span>
                    {n.description && <span className="job-detail">{n.description}</span>}
                  </li>
                ))}
              </ul>
              <div style={{ padding: "0 var(--s4) var(--s3)" }}>
                <Button size="sm" variant="quiet" onPress={clearNotices}>
                  {t("activity.panel.clearNotifications", "Clear Notifications")}
                </Button>
              </div>
            </>
          )}
        </TabPanel>
      </Tabs>
    </Dialog>
  );
}

/**
 * A quiet sparkle among the status bar's tools while AI or the MCP server is on: its tooltip says
 * where each stands, and it opens the AI page. Nothing shows while both are off.
 */
function AiIndicator() {
  const t = useT();
  const view = useAi().data;
  const ai = aiStateLine(view);
  const mcp = useMcpStatus().data;
  const agents = mcp?.enabled ? mcpStateLine(mcp) : null;
  if (!ai || (ai.tone === "idle" && !agents)) return null;
  const said =
    ai.tone === "idle"
      ? t("activity.aiIndicator.off", "AI is off")
      : ai.tone === "ok"
        ? t("activity.aiIndicator.ready", "AI is ready: {{provider}}", { provider: view?.ready ?? "" })
        : t("activity.aiIndicator.almost", "AI is almost ready");
  const label = [said, agents].filter(Boolean).join(". ");
  return (
    <TooltipTrigger delay={500}>
      <Link className="statusbar-button statusbar-icon" href="/ai" aria-label={t("activity.aiIndicator.label", "{{status}}. Open AI", { status: label })}>
        <Sparkles size={14} aria-hidden="true" />
      </Link>
      <Tooltip className="tooltip" offset={6}>
        {label}
      </Tooltip>
    </TooltipTrigger>
  );
}

export function StatusBar({ activityOpen, onActivityOpenChange }: { activityOpen: boolean; onActivityOpenChange: (open: boolean) => void }) {
  const t = useT();
  const { activeInfo, connected, disconnectReason } = useEngine();
  const { jobs, runningCount } = useActivity();
  const { setShortcutsOpen } = useUi();
  const updates = useUpdates();
  const appVersion = useAppVersion();
  const saver = useSaverActive(activeInfo?.kind);
  const lamp = saverLamp(saver) ?? engineLamp(activeInfo?.state, connected);
  const resting = saver && saver.phase === "resting" && !saver.error ? t("activity.statusBar.resting", "Resting since {{time}}. Quayside wakes it when something needs it.", { time: timeText(saver.sinceMs) }) : null;
  const current = jobs.find((j) => j.status === "running");
  const version = activeInfo?.state.kind === "ready" ? activeInfo.state.version : null;
  const energy = useFeature("energy");

  return (
    <footer className="statusbar" aria-label={t("activity.statusBar.label", "Status")}>
      {appVersion && (
        <TooltipTrigger delay={500}>
          <Link
            className="statusbar-button statusbar-version num"
            href="/settings?section=about"
            // The visible version is part of the name in every language.
            aria-label={t("activity.statusBar.versionLabel", "Quayside {{version}}. About Quayside", { version: t("activity.statusBar.version", "v{{version}}", { version: appVersion }) })}
          >
            {t("activity.statusBar.version", "v{{version}}", { version: appVersion })}
          </Link>
          <Tooltip className="tooltip" offset={6}>
            {t("activity.statusBar.about", "About Quayside")}
          </Tooltip>
        </TooltipTrigger>
      )}
      {appVersion && <span className="statusbar-divider" aria-hidden="true" />}
      <span className="statusbar-item" title={resting ?? disconnectReason ?? undefined}>
        <Lamp spec={lamp} size={12} hideLabel />
        <span className="truncate">
          {activeInfo ? `${activeInfo.displayName}${version ? ` ${version}` : ""}` : t("activity.statusBar.noEngine", "No engine")} · {lamp.label}
        </span>
      </span>
      <RemoteStatus />
      {energy && (
        <Suspense fallback={null}>
          <EnergyStatus />
        </Suspense>
      )}
      <span className="statusbar-spacer" />
      {(updates.status === "ready" || updates.status === "downloading") && (
        <AriaButton className="statusbar-button statusbar-update" onPress={() => updates.setDialogOpen(true)}>
          {updates.status === "ready" ? <RotateCw size={12} aria-hidden="true" /> : <LoaderCircle className="lamp-spin" size={12} aria-hidden="true" />}
          {updates.status === "ready" ? t("activity.statusBar.restart", "Restart to update") : t("activity.statusBar.downloading", "Downloading {{version}}", { version: updates.info?.version ?? "" })}
        </AriaButton>
      )}
      <span className="statusbar-tools">
      <AiIndicator />
      <RecentLog />
      <TooltipTrigger delay={500}>
        <AriaButton className="statusbar-button statusbar-icon" aria-label={t("activity.statusBar.shortcuts", "Keyboard shortcuts")} aria-keyshortcuts="Shift+? Control+/" onPress={() => setShortcutsOpen(true)}>
          <Keyboard size={14} aria-hidden="true" />
        </AriaButton>
        <Tooltip className="tooltip" offset={6}>
          <span className="tooltip-keys">
            <T id="activity.statusBar.shortcutsTip" message="Keyboard shortcuts {{key}}" values={{ key: <Kbd keys={["?"]} /> }} />
          </span>
        </Tooltip>
      </TooltipTrigger>
      </span>
      <span className="statusbar-divider" aria-hidden="true" />
      <DialogTrigger isOpen={activityOpen} onOpenChange={onActivityOpenChange}>
        <AriaButton
          className="statusbar-button"
          aria-label={
            current
              ? runningCount > 1
                ? t("activity.statusBar.busyMore", "{{title}} · {{summary}} +{{more}}, Activity", { title: current.title, summary: jobSummary(current), more: runningCount - 1 })
                : t("activity.statusBar.busy", "{{title}} · {{summary}}, Activity", { title: current.title, summary: jobSummary(current) })
              : // The visible word is part of the name in every language.
                t("activity.statusBar.idle", "{{activity}} and notifications", { activity: t("activity.panel.title", "Activity") })
          }
        >
          {current ? (
            <>
              <LoaderCircle className="lamp-spin" size={12} aria-hidden="true" />
              <span className="truncate" style={{ maxWidth: "22rem" }}>
                {current.title} · {jobSummary(current)}
              </span>
              {runningCount > 1 && <span className="num">+{runningCount - 1}</span>}
            </>
          ) : (
            <>
              <Bell size={12} aria-hidden="true" />
              <span>{t("activity.panel.title", "Activity")}</span>
            </>
          )}
        </AriaButton>
        <Popover className="popover popover-activity" placement="top end" offset={6}>
          <ActivityPanel />
        </Popover>
      </DialogTrigger>
    </footer>
  );
}
