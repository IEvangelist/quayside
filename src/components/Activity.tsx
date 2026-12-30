import { Bell, LoaderCircle, Keyboard, Sparkles, RotateCw } from "lucide-react";
import { lazy, Suspense } from "react";
import { Button as AriaButton, DialogTrigger, Link, Popover, Tooltip, TooltipTrigger } from "react-aria-components";
import { traceSummary, transferSummary, useJobs, type Job } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { useUi } from "../lib/ui";
import { formatBytes } from "../lib/format";
import { T, t, useT } from "../lib/i18n";
import { engineLamp, Lamp } from "./status";
import { RemoteStatus } from "./RemoteEngines";
import { LiveUpdatesStatus } from "./LiveUpdates";
import { Kbd } from "./ui";
import { RecentLog } from "./RecentLog";
import { useUpdates } from "../lib/updates";
import { useAppVersion } from "./Splash";
import { aiStateLine, useAi } from "../lib/ai";
import { mcpStateLine, useMcpStatus } from "../lib/mcp";
import { saverLamp, timeText, useSaverActive } from "../lib/resourceSaver";
import { useFeature } from "../lib/features";
import { helpKeys, useSingleKeys } from "../lib/shortcuts";
import { afterStartup } from "./afterStartup";

/** Energy estimates' note, loaded only while its Labs flag is on. */
const EnergyStatus = lazy(() => import("./EnergyStatus"));

/** The panel and its progress tracks (ActivityPanel.tsx) load once Quayside is idle, or the first time the panel opens. */
const panel = afterStartup(() => import("./ActivityPanel").then((m) => m.ActivityPanel));
export function pullSummary(job: Job): string {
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

export function buildSummary(job: Job): string {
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
  const label = agents ? t("activity.aiIndicator.withAgents", "{{ai}}. {{agents}}", { ai: said, agents }) : said;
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
  const { setShortcutsOpen } = useUi();
  const singleKeys = useSingleKeys();
  const updates = useUpdates();
  const appVersion = useAppVersion();
  const saver = useSaverActive(activeInfo?.kind);
  const lamp = saverLamp(saver) ?? engineLamp(activeInfo?.state, connected);
  const resting = saver && saver.phase === "resting" && !saver.error ? t("activity.statusBar.resting", "Resting since {{time}}. Quayside wakes it when something needs it.", { time: timeText(saver.sinceMs) }) : null;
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
      <LiveUpdatesStatus />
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
        <AriaButton className="statusbar-button statusbar-icon" aria-label={t("activity.statusBar.shortcuts", "Keyboard shortcuts")} aria-keyshortcuts={singleKeys ? "Shift+? Control+/" : "Control+/"} onPress={() => setShortcutsOpen(true)}>
          <Keyboard size={14} aria-hidden="true" />
        </AriaButton>
        <Tooltip className="tooltip" offset={6}>
          <span className="tooltip-keys">
            <T id="activity.statusBar.shortcutsTip" message="Keyboard shortcuts {{key}}" values={{ key: <Kbd keys={helpKeys(singleKeys)} /> }} />
          </span>
        </Tooltip>
      </TooltipTrigger>
      </span>
      <span className="statusbar-divider" aria-hidden="true" />
      <JobChip open={activityOpen} onOpenChange={onActivityOpenChange} />
    </footer>
  );
}

/** The first running job's title and summary, which a pull's progress changes only as its layers move on, and how many jobs run. */
const currentLine = (jobs: Job[]) => {
  const running = jobs.filter((j) => j.status === "running");
  return running.length ? ([running[0].title, jobSummary(running[0]), running.length] as const) : null;
};

/**
 * The status bar's job chip, which opens Activity. It's the one part of the bar that reads the jobs,
 * so a job reporting progress re-renders it and the open panel, not the bar or the window.
 */
function JobChip({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const t = useT();
  const current = useJobs(currentLine);
  // Opening waits for the panel when it hasn't loaded yet, so it never opens empty.
  const Panel = panel.useLoaded(open);
  const [title, summary, running] = current ?? ["", "", 0];
  return (
    <DialogTrigger isOpen={open && !!Panel} onOpenChange={onOpenChange}>
      <AriaButton
        className="statusbar-button"
        aria-label={
          current
            ? running > 1
              ? t("activity.statusBar.busyMore", "{{title}} · {{summary}} +{{more}}, Activity", { title, summary, more: running - 1 })
              : t("activity.statusBar.busy", "{{title}} · {{summary}}, Activity", { title, summary })
            : // The visible word is part of the name in every language.
              t("activity.statusBar.idle", "{{activity}} and notifications", { activity: t("activity.panel.title", "Activity") })
        }
      >
        {current ? (
          <>
            <LoaderCircle className="lamp-spin" size={12} aria-hidden="true" />
            <span className="truncate" style={{ maxWidth: "22rem" }}>
              {title} · {summary}
            </span>
            {running > 1 && <span className="num">+{running - 1}</span>}
          </>
        ) : (
          <>
            <Bell size={12} aria-hidden="true" />
            <span>{t("activity.panel.title", "Activity")}</span>
          </>
        )}
      </AriaButton>
      <Popover className="popover popover-activity" placement="top end" offset={6}>
        {Panel && <Panel />}
      </Popover>
    </DialogTrigger>
  );
}
