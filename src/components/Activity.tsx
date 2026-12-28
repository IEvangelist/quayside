import { Bell, CircleCheck, CircleX, Download, Hammer, LoaderCircle, Route, Upload, Keyboard, Sparkles, Wrench, X, RotateCw } from "lucide-react";
import { lazy, Suspense, useEffect, useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Link, Popover, Tab, TabList, TabPanel, Tabs, Tooltip, TooltipTrigger } from "react-aria-components";
import { layerFill, pullFraction, traceSummary, transferFraction, transferSummary, useActivity, type Job } from "../lib/activity";
import { doctorHref, imageTarget, isNetworkError, transferReference } from "../lib/doctorLinks";
import { useEngine } from "../lib/engine";
import { useUi } from "../lib/ui";
import { formatBytes, formatCount, formatRelative, pluralize } from "../lib/format";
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

const elapsedFormat = new Intl.NumberFormat(undefined, { style: "unit", unit: "second", unitDisplay: "narrow" });
const minuteFormat = new Intl.NumberFormat(undefined, { style: "unit", unit: "minute", unitDisplay: "narrow" });
function formatElapsed(ms: number) {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? elapsedFormat.format(s) : `${minuteFormat.format(Math.floor(s / 60))} ${elapsedFormat.format(s % 60)}`;
}

function pullSummary(job: Job): string {
  const layers = job.progress?.layers ?? [];
  if (layers.length === 0) return job.progress?.message ?? (job.kind === "push" ? "Preparing layers…" : "Resolving image…");
  const done = layers.filter((l) => l.phase === "done").length;
  const phase = layers.some((l) => l.phase === "extracting")
    ? "Extracting"
    : layers.some((l) => l.phase === "downloading")
      ? job.kind === "push"
        ? "Uploading"
        : "Downloading"
      : layers.some((l) => l.phase === "verifying")
        ? "Verifying"
        : done === layers.length
          ? "Finishing"
          : "Waiting";
  return `${formatCount(done)} of ${pluralize(layers.length, "layer")} · ${phase}`;
}

function buildSummary(job: Job): string {
  const steps = job.build?.steps ?? [];
  if (job.status === "succeeded") {
    const cached = steps.filter((s) => s.status === "cached").length;
    return `Built in ${pluralize(steps.length, "step")}${cached ? ` (${cached} cached)` : ""}.`;
  }
  if (job.build?.exporting) return "Writing the image…";
  const current = [...steps].reverse().find((s) => s.status === "running") ?? steps.at(-1);
  if (!current) return "Reading the Dockerfile…";
  return `Step ${current.index} of ${current.total}${current.stage ? ` in ${current.stage}` : ""} · ${current.instruction}`;
}

export function jobSummary(job: Job): string {
  if (job.kind === "build" && job.status === "failed") return job.error?.message ?? "Failed.";
  if (job.kind === "build") return buildSummary(job);
  if (job.status === "failed") return job.error?.message ?? "Failed.";
  if (job.status === "cancelled") return "Cancelled.";
  if (job.kind === "pull" && job.status === "succeeded") {
    const count = job.progress?.layers.length ?? 0;
    if (count === 0 || /up to date/i.test(job.progress?.message ?? "")) return "Already up to date.";
    return `${pluralize(count, "layer")} pulled.`;
  }
  if (job.kind === "push" && job.status === "succeeded") return `Pushed ${pluralize(job.progress?.layers.length ?? 0, "layer")}.`;
  if (job.kind === "pull" || job.kind === "push") return pullSummary(job);
  if (job.kind === "trace") return traceSummary(job);
  // A task that pulls layers: a model into Ollama or Docker Model Runner.
  if (job.kind === "task" && job.progress) return job.status === "succeeded" ? `${pluralize(job.progress.layers.length, "layer")} pulled.` : pullSummary(job);
  if (job.transfer && job.status === "succeeded") return `${formatBytes(job.transfer.bytes)} written.`;
  if (job.transfer && job.status === "running") return transferSummary(job.transfer, formatBytes);
  if (job.status === "succeeded") return "Done.";
  return job.output.at(-1) ?? "Working…";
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
  const steps = job.build?.steps ?? [];
  const current = [...steps].reverse().find((s) => s.status === "running" || s.status === "failed");
  const total = steps[0]?.total ?? 0;
  const finished = steps.filter((s) => s.status === "done" || s.status === "cached").length;
  const percent = total ? Math.round((finished / total) * 100) : 0;
  const segments: Segment[] = Array.from({ length: total }, (_, n) => {
    const step = steps.find((s) => s.index === n + 1);
    const status = step?.status ?? "queued";
    return {
      key: String(n),
      weight: 1,
      fill: status === "queued" ? 0 : status === "running" ? 0.5 : 1,
      state: status,
      title: step ? `Step ${n + 1}: ${step.instruction} (${status})` : `Step ${n + 1}: waiting`,
    };
  });
  return (
    <div className="xfer">
      <div className="xfer-head">
        <span className="xfer-pct num">{total ? `${percent}%` : "…"}</span>
        <span className="xfer-meta num">{total ? `${formatCount(finished)} of ${pluralize(total, "step")}` : "Reading the Dockerfile"}</span>
      </div>
      {total > 0 && <SegmentTrack segments={segments} label={`${job.title} progress`} valueText={buildSummary(job)} percent={percent} />}
      {current && current.output.length > 0 && <pre className="detail-block output build-output">{current.output.slice(-4).join("\n")}</pre>}
    </div>
  );
}

export function LayerBlocks({ job }: { job: Job }) {
  const layers = job.progress?.layers ?? [];
  // A task that pulls layers pulls a model, which has nothing to extract.
  const bytesOnly = job.kind === "task";
  const fraction = pullFraction(job.progress, bytesOnly);
  if (layers.length === 0) {
    return (
      <div className="xfer">
        <div className="xfer-track xfer-indeterminate" role="progressbar" aria-label={`${job.title} progress`}>
          <span />
        </div>
      </div>
    );
  }
  const bytes = transferBytes(layers);
  const percent = Math.round((fraction ?? 0) * 100);
  const phaseLabel: Record<string, string> = { queued: "Waiting", downloading: job.kind === "push" ? "Uploading" : "Downloading", verifying: "Verifying", extracting: "Extracting", done: "Done" };
  return (
    <div className="xfer">
      <div className="xfer-head">
        <span className="xfer-pct num">{percent}%</span>
        {bytes.known && (
          <span className="xfer-meta num">
            {formatBytes(bytes.current)} of {formatBytes(bytes.total)}
          </span>
        )}
      </div>
      <div className="xfer-layers-wrap" role="progressbar" aria-label={`${job.title} progress`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent} aria-valuetext={pullSummary(job)}>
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
                  <CircleCheck size={12} aria-label="Done" />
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
  const fraction = transferFraction(job.transfer);
  const summary = transferSummary(job.transfer, formatBytes);
  if (fraction == null) {
    return (
      <div className="xfer">
        <div className="xfer-track xfer-indeterminate" role="progressbar" aria-label={`${job.title} progress`} aria-valuetext={summary}>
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
      <SegmentTrack segments={[{ key: "bytes", weight: 1, fill: fraction, state: "running", title: summary }]} label={`${job.title} progress`} valueText={summary} percent={percent} />
    </div>
  );
}

function JobRow({ job, now }: { job: Job; now: number }) {
  const { cancel } = useActivity();
  const running = job.status === "running";
  const explain = useAssist({ label: "Diagnose", subject: job.title, enabled: job.status === "failed", input: () => ({ assist: "failure", engine: job.engine, job: jobFacts(job) }) });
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
        <IconButton size="sm" label={`Cancel ${job.title}`} tooltip="Cancel" icon={X} onPress={() => cancel(job.id)} />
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
              View Trace
            </Link>
          </>
        )}
        {doctor && (
          <>
            {" "}
            <Link className="link" href={doctor}>
              Run Network Doctor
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
  const { jobs, notices, clearFinished, clearNotices } = useActivity();
  const now = useNow(jobs.some((j) => j.status === "running"));
  return (
    <Dialog className="activity" aria-label="Activity">
      <Tabs>
        <div className="activity-head">
          <Heading slot="title" className="visually-hidden">
            Activity
          </Heading>
          <TabList className="tab-list" aria-label="Activity views" style={{ borderBottom: 0 }}>
            <Tab id="jobs" className="tab">
              Activity
            </Tab>
            <Tab id="notifications" className="tab">
              Notifications
            </Tab>
          </TabList>
        </div>
        <TabPanel id="jobs" className="tab-panel" style={{ paddingTop: 0 }}>
          {jobs.length === 0 ? (
            <p className="palette-empty">Pulls and engine setup show their progress here.</p>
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
                    Clear Finished
                  </Button>
                </div>
              )}
            </>
          )}
        </TabPanel>
        <TabPanel id="notifications" className="tab-panel" style={{ paddingTop: 0 }}>
          {notices.length === 0 ? (
            <p className="palette-empty">Nothing yet. Results of your actions are kept here.</p>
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
                  Clear Notifications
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
  const ai = aiStateLine(useAi().data);
  const mcp = useMcpStatus().data;
  const agents = mcp?.enabled ? mcpStateLine(mcp) : null;
  if (!ai || (ai.tone === "idle" && !agents)) return null;
  const said = ai.tone === "idle" ? "AI is off" : ai.tone === "ok" ? `AI is ${ai.text.replace(/^Ready/, "ready")}` : "AI is almost ready";
  const label = [said, agents].filter(Boolean).join(". ");
  return (
    <TooltipTrigger delay={500}>
      <Link className="statusbar-button statusbar-icon" href="/ai" aria-label={`${label}. Open AI`}>
        <Sparkles size={14} aria-hidden="true" />
      </Link>
      <Tooltip className="tooltip" offset={6}>
        {label}
      </Tooltip>
    </TooltipTrigger>
  );
}

export function StatusBar({ activityOpen, onActivityOpenChange }: { activityOpen: boolean; onActivityOpenChange: (open: boolean) => void }) {
  const { activeInfo, connected, disconnectReason } = useEngine();
  const { jobs, runningCount } = useActivity();
  const { setShortcutsOpen } = useUi();
  const updates = useUpdates();
  const appVersion = useAppVersion();
  const saver = useSaverActive(activeInfo?.kind);
  const lamp = saverLamp(saver) ?? engineLamp(activeInfo?.state, connected);
  const resting = saver && saver.phase === "resting" && !saver.error ? `Resting since ${timeText(saver.sinceMs)}. Quayside wakes it when something needs it.` : null;
  const current = jobs.find((j) => j.status === "running");
  const version = activeInfo?.state.kind === "ready" ? activeInfo.state.version : null;
  const energy = useFeature("energy");

  return (
    <footer className="statusbar" aria-label="Status">
      {appVersion && (
        <TooltipTrigger delay={500}>
          <Link className="statusbar-button statusbar-version num" href="/settings?section=about" aria-label={`Quayside v${appVersion}. About Quayside`}>
            v{appVersion}
          </Link>
          <Tooltip className="tooltip" offset={6}>
            About Quayside
          </Tooltip>
        </TooltipTrigger>
      )}
      {appVersion && <span className="statusbar-divider" aria-hidden="true" />}
      <span className="statusbar-item" title={resting ?? disconnectReason ?? undefined}>
        <Lamp spec={lamp} size={12} hideLabel />
        <span className="truncate">
          {activeInfo ? `${activeInfo.displayName}${version ? ` ${version}` : ""}` : "No engine"} · {lamp.label}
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
          {updates.status === "ready" ? "Restart to update" : `Downloading ${updates.info?.version}`}
        </AriaButton>
      )}
      <span className="statusbar-tools">
      <AiIndicator />
      <RecentLog />
      <TooltipTrigger delay={500}>
        <AriaButton className="statusbar-button statusbar-icon" aria-label="Keyboard shortcuts" aria-keyshortcuts="Shift+? Control+/" onPress={() => setShortcutsOpen(true)}>
          <Keyboard size={14} aria-hidden="true" />
        </AriaButton>
        <Tooltip className="tooltip" offset={6}>
          <span className="tooltip-keys">
            Keyboard shortcuts <Kbd keys={["?"]} />
          </span>
        </Tooltip>
      </TooltipTrigger>
      </span>
      <span className="statusbar-divider" aria-hidden="true" />
      <DialogTrigger isOpen={activityOpen} onOpenChange={onActivityOpenChange}>
        <AriaButton
          className="statusbar-button"
          aria-label={current ? `${current.title} · ${jobSummary(current)}${runningCount > 1 ? ` +${runningCount - 1}` : ""}, Activity` : "Activity and notifications"}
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
              <span>Activity</span>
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
