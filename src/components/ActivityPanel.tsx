import { CircleCheck, CircleX, Download, Hammer, LoaderCircle, Route, Upload, Wrench, X } from "lucide-react";
import { memo, useEffect, useState } from "react";
import { Dialog, Heading, Link, Tab, TabList, TabPanel, Tabs } from "react-aria-components";
import { useNavigate } from "react-router";
import { actionApplies, transferSummary, useActivity, useJobs, useNotices, type Job, type ToastAction } from "../lib/activity";
import { layerFill, pullFraction, transferFraction } from "../lib/progress";
import { doctorHref, imageTarget, isNetworkError, transferReference } from "../lib/doctorLinks";
import { formatBytes, formatRelative } from "../lib/format";
import { useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { jobFacts } from "../lib/aiAssist";
import { useAssist } from "./ai/useAssist";
import { buildSummary, jobSummary, pullSummary } from "./Activity";
import { Button, IconButton } from "./ui";

// The Activity panel and the progress it draws. The status bar (Activity.tsx) loads this after startup, so the first paint carries only the bar.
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

/** A row renders again only when its own job changes, or once a second for its time, not for another job's progress. */
const JobRow = memo(function JobRow({ job, now }: { job: Job; now: number }) {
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
});

/**
 * A notification's button, as its toast had it, while it still does what it says. Once it doesn't,
 * the reason takes its place (WCAG 2.2.1), so nothing in the list silently stops working.
 */
function NoticeAction({ action }: { action: ToastAction }) {
  const t = useT();
  const navigate = useNavigate();
  if (!actionApplies(action)) {
    return <span className="job-detail notice-gone">{action.gone ?? t("activity.notice.gone", "{{action}} no longer applies.", { action: action.label })}</span>;
  }
  return (
    <div className="job-assist">
      <Button size="sm" onPress={() => ("href" in action ? navigate(action.href) : action.run())}>
        {action.label}
      </Button>
    </div>
  );
}

export function ActivityPanel() {
  const t = useT();
  const { clearFinished, clearNotices } = useActivity();
  const jobs = useJobs((all) => all);
  const notices = useNotices();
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
                    {n.action && <NoticeAction action={n.action} />}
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
