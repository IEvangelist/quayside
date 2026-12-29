import { useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  BookOpen,
  Check,
  ChevronRight,
  CircleCheck,
  CircleX,
  Download,
  FlaskConical,
  FolderLock,
  HardDrive,
  KeyRound,
  Package,
  Play,
  RefreshCw,
  RotateCw,
  Route,
  ShieldCheck,
  Square,
  Trash2,
  TriangleExclamationPoint,
  UserRound,
  type LucideIcon,
} from "lucide-react";
import { useState } from "react";
import { Button as AriaButton, Checkbox, Link } from "react-aria-components";
import { useNavigate } from "react-router";
import { EngineGlyph } from "../components/art";
import { Fact, Facts } from "../components/DetailLayout";
import { stepLamp } from "../components/NetDiag";
import { Section } from "../components/Section";
import { Lamp } from "../components/status";
import { Banner, Button, ConfirmDialog, EmptyState, SkeletonRows } from "../components/ui";
import { useActivity } from "../lib/activity";
import { api, toEngineError, type EngineErrorPayload } from "../lib/api";
import { DOCS_URL } from "../lib/docs";
import { useEngine } from "../lib/engine";
import { useFeatures, isOn } from "../lib/features";
import { T, useT } from "../lib/i18n";
import type { StepStatus } from "../lib/netdiag";
import { platform } from "../lib/platform";
import { useUi } from "../lib/ui";
import {
  fit,
  fitLamp,
  verdictLamp,
  verdictSentence,
  WINDOWS_DOCS,
  WINDOWS_STATUS_KEY,
  windowsApi,
  useWindowsStatus,
  type SetupStep,
  type StepLamp,
  type WindowsStatus,
} from "../lib/windowsContainers";

const STEP_STATUS: Record<StepLamp, StepStatus> = { ok: "pass", todo: "pending", warn: "warn", fail: "fail", off: "skipped" };

// i18n-ignore-start: Windows Server's release names, which aren't translated
/** The base images most Windows apps build on, newest first, each with what it means here. */
const BASES = [
  { release: "Windows Server 2025", tag: "ltsc2025", build: 26100 },
  { release: "Windows Server 2022", tag: "ltsc2022", build: 20348 },
  { release: "Windows Server 2019", tag: "ltsc2019", build: 17763 },
];
// i18n-ignore-end

type Run = { phase: "idle" } | { phase: "running"; what: "setup" | "remove"; step: string | null; line: string } | { phase: "failed"; error: EngineErrorPayload };

/** A step of the setup timeline, in the shared step styles: its lamp, its sentence and, opened, the facts Quayside read. */
function SetupRow({ step, index, running, open, onToggle }: { step: SetupStep; index: number; running: boolean; open: boolean; onToggle: () => void }) {
  const t = useT();
  const status: StepStatus = running ? "running" : STEP_STATUS[step.lamp];
  return (
    <li className="step trace-step" data-status={status} data-open={open || undefined}>
      <AriaButton className="step-row" aria-expanded={open} onPress={onToggle}>
        <Lamp spec={stepLamp[status]} hideLabel />
        <span className="step-index num">{index}</span>
        <span className="trace-step-text">
          <span className="trace-step-title">{step.title}</span>
          <span className="trace-step-summary">{step.result}</span>
        </span>
        <ChevronRight size={14} className="step-chevron" aria-hidden="true" />
      </AriaButton>
      {open && (
        <div className="trace-detail">
          <dl className="win-facts" aria-label={t("windowsContainers.page.steps.facts", "What Quayside read for {{step}}", { step: step.title })}>
            {step.evidence.map((f) => (
              <div key={f.label} className="win-fact">
                <dt>{f.label}</dt>
                <dd className="mono" translate="no">
                  {f.value}
                </dd>
              </div>
            ))}
          </dl>
        </div>
      )}
    </li>
  );
}

function Tick({ isSelected, onChange, children }: { isSelected: boolean; onChange: (v: boolean) => void; children: React.ReactNode }) {
  return (
    <Checkbox className="checkbox" isSelected={isSelected} onChange={onChange}>
      {({ isSelected: on }) => (
        <>
          <span className="checkbox-box" aria-hidden="true">
            {on && <Check size={12} strokeWidth={3} />}
          </span>
          <span>{children}</span>
        </>
      )}
    </Checkbox>
  );
}

/** What Set Up changes, said before anything happens, with the button that does it. */
function ApprovalCard({ status, onSetUp }: { status: WindowsStatus; onSetUp: (hyperv: boolean) => void }) {
  const t = useT();
  const [hyperv, setHyperv] = useState(false);
  const changes = [...status.changes, ...(hyperv && status.hypervChange ? [status.hypervChange] : [])];
  const restart = changes.some((c) => c.restart);
  return (
    <section className="assist-approval win-approval" aria-labelledby="win-approval-title">
      <h2 className="assist-approval-title" id="win-approval-title">
        {t("windowsContainers.page.approval.title", "What Set Up changes")}
      </h2>
      <ol className="win-changes">
        {changes.map((c) => (
          <li key={c.text} className="win-change">
            {c.admin ? <ShieldCheck size={16} aria-hidden="true" className="win-change-icon" /> : <Download size={16} aria-hidden="true" className="win-change-icon" />}
            <span className="win-change-text">{c.text}</span>
            <span className="win-change-tags">
              {c.admin && <span className="labs-chip stencil win-chip">{t("windowsContainers.page.approval.admin", "Administrator")}</span>}
              {c.restart && <span className="labs-chip stencil win-chip" data-restart="">{t("windowsContainers.page.approval.restart", "Restart")}</span>}
            </span>
          </li>
        ))}
      </ol>
      {status.hypervChange && (
        <Tick isSelected={hyperv} onChange={setHyperv}>
          {t("windowsContainers.page.approval.hyperv", "Also turn on Hyper-V, so images built for older Windows run too, with Hyper-V isolation. Windows restarts to finish.")}
        </Tick>
      )}
      <p className="assist-disclaimer">
        {t("windowsContainers.page.approval.disclaimer", "Windows asks for administrator approval once, for everything marked Administrator. Nothing changes until you approve.")}
        {restart ? ` ${t("windowsContainers.page.approval.restartNote", "Windows then has to restart before the engine can start.")}` : ""}
      </p>
      <div className="assist-actions">
        <Button variant="primary" icon={ShieldCheck} onPress={() => onSetUp(hyperv)}>
          {t("windowsContainers.page.approval.setUp", "Set Up")}
        </Button>
      </div>
    </section>
  );
}

/** Which of the usual base images run here, and how, from this PC's build. */
function Fits({ status }: { status: WindowsStatus }) {
  const t = useT();
  return (
    <ul className="win-fits" aria-label={t("windowsContainers.page.fit.list", "Which Windows base images run on this PC")}>
      {BASES.map((b) => {
        const read = fit(status.host, "windows", null, b.build);
        return (
          <li key={b.tag} className="win-fit">
            <span className="win-fit-name">
              <strong>{b.release}</strong>
              <code className="mono subtle" translate="no">
                {/* i18n-ignore: an image reference */}
                mcr.microsoft.com/windows/servercore:{b.tag}
              </code>
            </span>
            <Lamp spec={fitLamp(read.fit, status.hyperv)} />
            <span className="subtle win-fit-reason">{read.reason}</span>
          </li>
        );
      })}
    </ul>
  );
}

function EngineFacts({ status }: { status: WindowsStatus }) {
  const t = useT();
  const e = status.engine;
  const facts: [string, LucideIcon, string, string, boolean?][] = [
    [
      "version",
      Package,
      t("windowsContainers.page.engine.version", "Version"),
      // i18n-ignore: a product name and its version
      e.installed ? `Docker ${e.installed}` : t("windowsContainers.page.engine.pinned", "Docker {{version}}, when set up", { version: e.pinned }),
    ],
    ["pipe", Route, t("windowsContainers.page.engine.pipe", "Pipe"), e.pipe, true],
    ["service", KeyRound, t("windowsContainers.page.engine.service", "Service"), e.service],
    ["programs", FolderLock, t("windowsContainers.page.engine.programs", "Programs"), e.programDir, true],
    ["data", HardDrive, t("windowsContainers.page.engine.data", "Images and volumes"), e.dataRoot, true],
    ...(e.account ? ([["account", UserRound, t("windowsContainers.page.engine.account", "Account"), e.account]] as [string, LucideIcon, string, string][]) : []),
  ];
  return (
    <Facts label={t("windowsContainers.page.engine.label", "About Quayside's Windows engine")}>
      {facts.map(([key, icon, label, value, wide]) => (
        <Fact key={key} icon={icon} label={label} wide={wide}>
          <span className={key === "version" || key === "account" ? undefined : "mono"} translate="no">
            {value}
          </span>
        </Fact>
      ))}
    </Facts>
  );
}

function Setup({ status, refetch, checking }: { status: WindowsStatus; refetch: () => Promise<void>; checking: boolean }) {
  const t = useT();
  const client = useQueryClient();
  const navigate = useNavigate();
  const { active, select, refresh } = useEngine();
  const { runTask, notify } = useActivity();
  const { confirm } = useUi();
  const [run, setRun] = useState<Run>({ phase: "idle" });
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState<"start" | "stop" | "use" | null>(null);
  const [removing, setRemoving] = useState(false);
  const [deleteData, setDeleteData] = useState(false);
  const running = run.phase === "running" ? run : null;
  const v = status.verdict;
  const inUse = active?.kind === "windows" && !active.remote;
  const look = verdictLamp(v);

  const settle = (next: WindowsStatus) => {
    client.setQueryData(WINDOWS_STATUS_KEY, next);
    void refresh();
  };

  const job = (what: "setup" | "remove", title: string, start: (jobId: string, onLine: (step: string | null, line: string) => void) => Promise<WindowsStatus>) => {
    setRun({
      phase: "running",
      what,
      step: null,
      line: what === "setup" ? t("windowsContainers.page.progress.starting", "Starting…") : t("windowsContainers.page.progress.removing", "Removing…"),
    });
    runTask("windows", title, (jobId, onOutput) =>
      start(jobId, (step, line) => {
        onOutput(line);
        setRun((r) => (r.phase === "running" ? { ...r, step: step ?? r.step, line } : r));
      }).then(
        (next) => {
          setRun({ phase: "idle" });
          settle(next);
        },
        (e: unknown) => {
          const error = toEngineError(e);
          setRun(error.code === "cancelled" ? { phase: "idle" } : { phase: "failed", error });
          throw error;
        },
      ),
      { title, invalidate: [], quiet: () => true, quietFailure: () => true },
    );
  };

  const setUp = (hyperv: boolean) =>
    job("setup", t("windowsContainers.page.job.setUp", "Set up Windows containers"), (jobId, onLine) => windowsApi.setup(jobId, hyperv, (p) => onLine(p.step, p.line)));
  const remove = (data: boolean) =>
    job("remove", t("windowsContainers.page.job.remove", "Remove Windows containers"), (jobId, onLine) => windowsApi.remove(jobId, data, (p) => onLine(p.step, p.line)));

  const service = async (start: boolean) => {
    setBusy(start ? "start" : "stop");
    try {
      settle(await windowsApi.service(start));
    } catch (e) {
      notify(
        {
          tone: "danger",
          title: start ? t("windowsContainers.page.service.startFailed", "Couldn't start the Windows engine") : t("windowsContainers.page.service.stopFailed", "Couldn't stop the Windows engine"),
          description: toEngineError(e).message,
        },
        "failure",
      );
    } finally {
      setBusy(null);
    }
  };

  const use = async () => {
    setBusy("use");
    try {
      // A stopped service starts first: your account may start it without an administrator.
      if (v.kind === "stopped") settle(await windowsApi.service(true));
      await select("windows");
      navigate("/containers");
    } catch (e) {
      notify({ tone: "danger", title: t("windowsContainers.page.use.failed", "Couldn't switch to Windows containers"), description: toEngineError(e).message }, "failure");
    } finally {
      setBusy(null);
    }
  };

  const restartWindows = async () => {
    const ok = await confirm({
      title: t("windowsContainers.page.restart.title", "Restart Windows now?"),
      body: t("windowsContainers.page.restart.body", "Windows finishes turning on its Containers feature as it starts again. Save your work in other apps first."),
      confirmLabel: t("windowsContainers.page.restart.confirm", "Restart"),
      tone: "primary",
    });
    if (ok) await api.hostRestart().catch((e: unknown) => notify({ tone: "danger", title: t("windowsContainers.page.restart.failed", "Couldn't restart Windows"), description: toEngineError(e).message }, "failure"));
  };

  const actions = (() => {
    if (running) return null;
    switch (v.kind) {
      case "ready":
        return inUse ? null : (
          <Button size="sm" variant="primary" icon={Play} isPending={busy === "use"} onPress={() => void use()}>
            {t("windowsContainers.page.use.label", "Use Windows Containers")}
          </Button>
        );
      case "stopped":
        return (
          <>
            <Button size="sm" variant="primary" icon={Play} isPending={busy === "use"} onPress={() => void use()}>
              {t("windowsContainers.page.use.label", "Use Windows Containers")}
            </Button>
            <Button size="sm" icon={Play} isPending={busy === "start"} onPress={() => void service(true)}>
              {t("windowsContainers.page.service.start", "Start Service")}
            </Button>
          </>
        );
      case "restart":
        return (
          <Button size="sm" variant="primary" icon={RotateCw} onPress={() => void restartWindows()}>
            {t("windowsContainers.page.restart.label", "Restart Windows…")}
          </Button>
        );
      default:
        return null;
    }
  })();

  const tone = v.kind === "ready" ? "ok" : v.kind === "broken" || v.kind === "held" ? "danger" : v.kind === "blocked" || v.kind === "stopped" ? "info" : "warn";
  // A held pipe is another account's or program's doing, which setting up again doesn't change.
  const offerSetUp = !running && (v.kind === "setup" || v.kind === "broken");
  const removable = v.kind !== "setup" && v.kind !== "blocked" && status.engine.installed != null;

  return (
    <>
      <p className="visually-hidden" role="status">
        {running ? running.line : `${look.label}. ${verdictSentence(v)}`}
      </p>
      <Banner tone={tone} icon={look.icon} title={`${look.label}: ${verdictSentence(v)}`} quiet actions={actions}>
        {running && (
          <p className="win-progress">
            <span className="win-progress-line">{running.line}</span>
          </p>
        )}
      </Banner>
      {run.phase === "failed" && (
        <Banner
          tone="danger"
          icon={CircleX}
          title={run.error.message}
          actions={
            <Button size="sm" onPress={() => setRun({ phase: "idle" })}>
              {t("windowsContainers.page.dismiss", "Dismiss")}
            </Button>
          }
        >
          {run.error.detail && <p className="mono win-detail">{run.error.detail}</p>}
        </Banner>
      )}
      {!running && <Untrusted status={status} />}
      {offerSetUp && <ApprovalCard status={status} onSetUp={setUp} />}

      <Section id="win-steps" title={t("windowsContainers.page.steps.title", "Setup")}>
        <ol className="steps trace-steps" aria-label={t("windowsContainers.page.steps.label", "Setting up Windows containers")} aria-busy={!!running || undefined}>
          {status.steps.map((step, i) => {
            const open = toggled[step.id] ?? step.lamp === "fail";
            return (
              <SetupRow
                key={step.id}
                step={step}
                index={i + 1}
                running={running?.what === "setup" && running.step === step.id}
                open={open}
                onToggle={() => setToggled((was) => ({ ...was, [step.id]: !open }))}
              />
            );
          })}
        </ol>
      </Section>

      {status.process && (
        <Section id="win-fit" title={t("windowsContainers.page.fit.title", "Which images run here")}>
          <p className="setting-hint win-fit-intro">
            {t("windowsContainers.page.fit.process", "Process isolation shares this PC's kernel, so an image has to be built for {{product}}'s build, {{build}}, or one Windows lets it run.", {
              product: status.host.product,
              build: String(status.host.build),
            })}{" "}
            {status.hyperv
              ? t("windowsContainers.page.fit.hypervOn", "Hyper-V isolation gives each container a small VM with the image's own kernel, so older builds run too.")
              : t("windowsContainers.page.fit.hypervOff", "Hyper-V isolation gives each container a small VM with the image's own kernel, so older builds run too, once Hyper-V is on.")}{" "}
            {t("windowsContainers.page.fit.everywhere", "Images and Explore say this for every Windows image.")}
          </p>
          <Fits status={status} />
        </Section>
      )}

      {!status.process ? null : (
        <Section
          id="win-engine"
          title={t("windowsContainers.page.engine.title", "The engine")}
          actions={
            removable && !running ? (
              <>
                {v.kind === "ready" && (
                  <Button size="sm" icon={Square} isPending={busy === "stop"} isDisabled={inUse} onPress={() => void service(false)}>
                    {t("windowsContainers.page.service.stop", "Stop Service")}
                  </Button>
                )}
                <Button size="sm" variant="quiet" icon={Trash2} isDisabled={inUse} onPress={() => setRemoving(true)}>
                  {t("windowsContainers.page.remove.label", "Remove…")}
                </Button>
              </>
            ) : null
          }
        >
          <EngineFacts status={status} />
          {inUse && removable && <p className="setting-hint">{t("windowsContainers.page.engine.inUse", "Windows containers are the engine in use. Switch to another engine to stop or remove them.")}</p>}
        </Section>
      )}

      <ConfirmDialog
        isOpen={removing}
        onOpenChange={setRemoving}
        options={{
          title: t("windowsContainers.page.remove.title", "Remove Windows containers?"),
          confirmLabel: deleteData ? t("windowsContainers.page.remove.confirmData", "Remove with Data") : t("windowsContainers.page.remove.confirm", "Remove"),
          body: (
            <div className="win-remove">
              <p>
                {t(
                  "windowsContainers.page.remove.body",
                  "Quayside removes the service {{service}} and the engine's programs, behind one administrator prompt. Windows' Containers feature stays on, since other programs may use it.",
                  { service: status.engine.service },
                )}
              </p>
              <Tick isSelected={deleteData} onChange={setDeleteData}>
                <T
                  id="windowsContainers.page.remove.deleteData"
                  message="Also delete its images, containers and volumes in {{path}}"
                  values={{ path: <span className="mono">{status.engine.dataRoot}</span> }}
                />
              </Tick>
            </div>
          ),
        }}
        onConfirm={() => remove(deleteData)}
      />
      <div className="win-foot">
        <Button size="sm" variant="quiet" icon={RefreshCw} isPending={checking} isDisabled={!!running} onPress={() => void refetch()}>
          {t("windowsContainers.page.check.again", "Check Again")}
        </Button>
      </div>
    </>
  );
}

/**
 * What the setup or removal that just ran did with folders it didn't trust: a data root someone
 * else made first, or a link, moved aside and kept for you to look through, or left in place.
 * Stays until dismissed or the timeline is read again.
 */
function Untrusted({ status }: { status: WindowsStatus }) {
  const t = useT();
  const client = useQueryClient();
  const notes = status.notes ?? [];
  if (notes.length === 0) return null;
  const dismiss = () => client.setQueryData<WindowsStatus>(WINDOWS_STATUS_KEY, (s) => (s ? { ...s, notes: [] } : s));
  return (
    <Banner
      tone="warn"
      icon={FolderLock}
      title={t("windows.untrusted.title", "Quayside didn't use folders others could change")}
      actions={
        <Button size="sm" onPress={dismiss}>
          {t("windows.untrusted.dismiss", "Dismiss")}
        </Button>
      }
    >
      <ul className="win-untrusted">
        {notes.map((note) => (
          <li key={note}>{note}</li>
        ))}
      </ul>
    </Banner>
  );
}

/** Windows containers: the setup timeline, what Set Up changes, which images run here and the engine itself. */
export function WindowsContainersPage() {
  const t = useT();
  const features = useFeatures();
  const on = platform === "windows" && isOn(features.data, "windows-containers");
  const query = useWindowsStatus(on);
  const client = useQueryClient();
  const { notify } = useActivity();
  const [checking, setChecking] = useState(false);
  /** Reads everything again, Windows' features included, rather than from the last ten minutes. */
  const refetch = async () => {
    setChecking(true);
    try {
      client.setQueryData(WINDOWS_STATUS_KEY, await windowsApi.status(true));
    } catch (e) {
      notify({ tone: "danger", title: t("windowsContainers.page.check.failed", "Couldn't check this PC for Windows containers"), description: toEngineError(e).message }, "failure");
    } finally {
      setChecking(false);
    }
  };
  const host = query.data?.host;

  return (
    <div className="page win-page">
      <header className="page-header">
        <div className="page-title">
          <h1 className="page-heading">
            <span className="page-heading-icon win-heading-icon" aria-hidden="true">
              <EngineGlyph kind="windows" size={32} />
            </span>
            {t("windowsContainers.page.title", "Windows containers")}
          </h1>
          {host && (
            <span className="page-meta">
              {t("windowsContainers.page.host", "{{product}}, build {{build}}, {{arch}}", {
                product: host.release ? `${host.product} ${host.release}` : host.product,
                build: `${host.build}.${host.revision}`,
                arch: host.arch === "arm64" ? "Arm64" : "x64",
              })}
            </span>
          )}
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={BookOpen} onPress={() => void openUrl(`${DOCS_URL}${WINDOWS_DOCS}`)}>
            {t("windowsContainers.page.openDocs", "Open in Docs")}
          </Button>
        </div>
      </header>

      {platform !== "windows" ? (
        <EmptyState title={t("windowsContainers.page.notWindows.title", "Windows containers run on Windows")}>
          <p>
            {t(
              "windowsContainers.page.notWindows.body",
              "They run Windows images with Docker's Windows engine, which needs Windows 10 or 11 Pro, Enterprise or Education, or Windows Server.",
            )}
          </p>
        </EmptyState>
      ) : !on ? (
        <EmptyState
          title={t("windowsContainers.page.off.title", "Windows containers are off")}
          actions={
            <Link className="btn btn-primary" href="/settings?section=labs&confirm=windows-containers">
              <FlaskConical size={14} aria-hidden="true" />
              <span className="btn-label">{t("windowsContainers.page.off.turnOn", "Turn On in Labs")}</span>
            </Link>
          }
        >
          <p>
            {t(
              "windowsContainers.page.off.body",
              "Turned on, Quayside sets up Docker's Windows engine as a service of its own, so Windows containers run beside your Linux engine, and you switch between them without restarting anything. Windows asks for administrator approval once, when you set it up.",
            )}
          </p>
        </EmptyState>
      ) : query.isPending ? (
        <SkeletonRows rows={5} label={t("windowsContainers.page.check.loading", "Checking this PC for Windows containers")} />
      ) : query.error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("windowsContainers.page.check.error", "Quayside couldn't check this PC: {{error}}", { error: toEngineError(query.error).message })}
          actions={
            <Button size="sm" icon={RefreshCw} isPending={checking} onPress={() => void refetch()}>
              {t("windowsContainers.page.check.again", "Check Again")}
            </Button>
          }
        />
      ) : (
        <Setup status={query.data} refetch={refetch} checking={checking} />
      )}
      {on && query.data?.verdict.kind === "ready" && (
        <p className="setting-hint win-ok">
          <CircleCheck size={14} aria-hidden="true" /> {t("windowsContainers.page.readyHint", "Pick Windows Containers in the engine switcher at any time; each engine keeps its own containers and images.")}
        </p>
      )}
    </div>
  );
}
