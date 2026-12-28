import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { BookOpen, Check, ChevronRight, CircleCheck, CircleDashed, CircleSlash, CircleX, Info, LoaderCircle, PlugZap, RefreshCw, Settings2, TriangleExclamationPoint, X } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { Button as AriaButton, Checkbox, Link, Switch } from "react-aria-components";
import { useNavigate } from "react-router";
import { useActivity } from "../lib/activity";
import { api, toEngineError } from "../lib/api";
import { DOCS_URL } from "../lib/docs";
import {
  DEFAULT_OPTIONS,
  distroHint,
  distroLamp,
  verdictWord,
  WSL_KEY,
  wslApi,
  type WslAction,
  type WslDistro,
  type WslOptions,
  type WslOverview,
  type WslReport,
  type WslStepStatus,
} from "../lib/wslIntegration";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button } from "./ui";

const stepLamp: Record<WslStepStatus, LampSpec> = {
  pending: { tone: "idle", label: "Waiting", icon: CircleDashed },
  running: { tone: "info", label: "Running", icon: LoaderCircle, spin: true },
  pass: { tone: "ok", label: "Done", icon: CircleCheck },
  warn: { tone: "warn", label: "Warning", icon: TriangleExclamationPoint },
  fail: { tone: "danger", label: "Failed", icon: CircleX },
  skip: { tone: "idle", label: "Skipped", icon: CircleSlash },
};

const verdictTone = { pass: "ok", warn: "warn", fail: "danger" } as const;
const verdictIcon = { pass: CircleCheck, warn: TriangleExclamationPoint, fail: CircleX } as const;

const listLabel: Record<WslAction, string> = { turnOn: "Steps turning it on", turnOff: "Steps turning it off", test: "Test steps" };

function elapsed(ms: number | null): string {
  if (ms == null) return "";
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
}

/** A checkbox with its description under it. */
function Tick({ label, description, isSelected, isDisabled, onChange }: { label: string; description: string; isSelected: boolean; isDisabled?: boolean; onChange: (v: boolean) => void }) {
  const id = useId();
  return (
    <div className="wsl-option">
      <Checkbox className="checkbox" isSelected={isSelected} isDisabled={isDisabled} onChange={onChange} aria-describedby={id}>
        {({ isSelected: on }) => (
          <>
            <span className="checkbox-box" aria-hidden="true">
              {on && <Check size={12} strokeWidth={3} />}
            </span>
            {label}
          </>
        )}
      </Checkbox>
      <span className="wsl-option-hint" id={id}>
        {description}
      </span>
    </div>
  );
}

/** Turning a distro on: Quayside looks inside, lists every change, then Cancel (focused) or Turn On. */
function TurnOnCard({ distro, onCancel, onConfirm }: { distro: WslDistro; onCancel: () => void; onConfirm: (options: WslOptions) => void }) {
  const [options, setOptions] = useState<WslOptions>(distro.options ?? DEFAULT_OPTIONS);
  const titleId = useId();
  const plan = useQuery({
    queryKey: [...WSL_KEY, "plan", distro.name, options],
    queryFn: () => wslApi.plan(distro.name, options),
    staleTime: 30_000,
    retry: false,
    // A changed choice keeps the list on screen while the new one comes.
    placeholderData: (previous) => previous,
  });
  const data = plan.data;
  const set = (change: Partial<WslOptions>) => setOptions((o) => ({ ...o, ...change }));
  return (
    <div
      className="wsl-card"
      role="group"
      aria-labelledby={titleId}
      aria-busy={plan.isFetching || undefined}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onCancel();
        }
      }}
    >
      <p className="wsl-card-title" id={titleId}>
        Turn on Docker in {distro.name}?
      </p>
      {!data && !plan.error && (
        <p className="wsl-card-status" role="status">
          <LoaderCircle className="lamp-spin" size={14} aria-hidden="true" />
          Looking inside {distro.name}{distro.running ? "…" : ", which starts it…"}
        </p>
      )}
      {plan.error && (
        <p className="field-error" role="alert">
          {toEngineError(plan.error).message}
        </p>
      )}
      {data && (
        <>
          {data.blocked ? (
            <Banner tone="danger" icon={CircleX} title="Quayside can't turn it on here">
              <p className="trace-fix">{data.blocked}</p>
            </Banner>
          ) : (
            <>
              <p className="wsl-card-lead">Quayside will:</p>
              <ol className="wsl-plan" aria-label={`What turning Docker on in ${distro.name} changes`}>
                {data.steps.map((step) => (
                  <li key={step.id} className="wsl-plan-step">
                    <span className="wsl-plan-title">
                      {step.title}
                      {step.root && <span className="labs-chip stencil">Root</span>}
                    </span>
                    <span className="wsl-plan-detail">{step.detail}</span>
                  </li>
                ))}
              </ol>
            </>
          )}
          <div className="wsl-options" role="group" aria-label="Choices">
            <Tick
              label="Make quayside the current Docker context"
              description={data.replacesContext ? `docker uses it in place of ${data.replacesContext}.` : "docker uses it without --context."}
              isSelected={options.currentContext}
              onChange={(currentContext) => set({ currentContext })}
            />
            <Tick
              label="Set DOCKER_HOST in new shells"
              description="For Testcontainers and other tools that don't read Docker contexts."
              isSelected={options.dockerHost}
              onChange={(dockerHost) => set({ dockerHost })}
            />
            <Tick
              label="Answer at /var/run/docker.sock"
              description={data.rootSocket.available ? "Runs as root in the distro, for tools that only look there." : (data.rootSocket.reason ?? "Not available here.")}
              isSelected={options.rootSocket && data.rootSocket.available}
              isDisabled={!data.rootSocket.available}
              onChange={(rootSocket) => set({ rootSocket })}
            />
          </div>
          {data.notes.map((note) => (
            <p key={note} className="wsl-card-note">
              <Info size={14} aria-hidden="true" />
              {note}
            </p>
          ))}
          {!data.blocked && <p className="wsl-card-quiet">Turning it off undoes each of these.</p>}
        </>
      )}
      <div className="wsl-card-actions">
        <Button size="sm" autoFocus onPress={onCancel}>
          Cancel
        </Button>
        <Button size="sm" variant="primary" isDisabled={!data || !!data.blocked || plan.isFetching} onPress={() => onConfirm(data?.options ?? options)}>
          Turn On
        </Button>
      </div>
    </div>
  );
}

/** Turning a distro off: what Quayside changed, then Cancel (focused) or Turn Off. */
function TurnOffCard({ distro, onCancel, onConfirm }: { distro: WslDistro; onCancel: () => void; onConfirm: () => void }) {
  const titleId = useId();
  return (
    <div
      className="wsl-card"
      role="group"
      aria-labelledby={titleId}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onCancel();
        }
      }}
    >
      <p className="wsl-card-title" id={titleId}>
        Turn off Docker in {distro.name}?
      </p>
      <p className="wsl-card-lead">Quayside undoes what it changed:</p>
      <ul className="wsl-changes">
        {distro.changes.map((change) => (
          <li key={change}>{change}</li>
        ))}
      </ul>
      <p className="wsl-card-quiet">A file you've changed since stays as it is.</p>
      <div className="wsl-card-actions">
        <Button size="sm" autoFocus onPress={onCancel}>
          Cancel
        </Button>
        <Button size="sm" variant="primary" onPress={onConfirm}>
          Turn Off
        </Button>
      </div>
    </div>
  );
}

/** A turn-on, turn-off or test as a step timeline with a verdict, as Trace a Request shows one. */
function Timeline({ report, running, onCancel, onClose, onUpdate }: { report: WslReport; running: boolean; onCancel: () => void; onClose: () => void; onUpdate: () => void }) {
  const navigate = useNavigate();
  const root = useRef<HTMLDivElement>(null);
  const verdict = report.verdict;
  const status = verdict?.status;
  const tone = status === "pass" || status === "warn" || status === "fail" ? status : null;
  const latest = [...report.steps].reverse().find((s) => s.status !== "pending" && s.status !== "running");
  const word = (tone && verdictWord[report.action][tone]) ?? "";
  const done = !!verdict;
  // Focus follows the run, to Cancel while it goes and to the verdict once it's in, which brings
  // each into view; unless the person has moved on to something else meanwhile.
  useEffect(() => {
    const el = root.current;
    const active = document.activeElement;
    if (!el || (active && active !== document.body && !el.parentElement?.contains(active))) return;
    const target = running ? ".wsl-run-cancel" : done ? ".wsl-run-close" : null;
    if (target) el.querySelector<HTMLElement>(target)?.focus();
  }, [running, done]);
  return (
    <div className="trace-result wsl-timeline" ref={root}>
      <p className="visually-hidden" role="status">
        {verdict ? `${word}. ${verdict.summary}` : latest ? `${latest.title}: ${stepLamp[latest.status].label}. ${latest.summary}` : ""}
      </p>
      {verdict && tone && (
        <Banner
          tone={verdictTone[tone]}
          icon={verdictIcon[tone]}
          title={`${word}: ${verdict.summary}`}
          quiet
          actions={
            <>
              {verdict.action === "update" && (
                <Button size="sm" variant="primary" icon={RefreshCw} onPress={onUpdate}>
                  {tone === "fail" ? "Set Up Again" : "Update Relay"}
                </Button>
              )}
              {verdict.action === "dockerApi" && (
                <Button size="sm" variant="primary" icon={Settings2} onPress={() => navigate("/settings?section=docker-api")}>
                  Docker API Settings
                </Button>
              )}
              <Button size="sm" variant="quiet" icon={X} className="wsl-run-close" onPress={onClose}>
                Close
              </Button>
            </>
          }
        >
          {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
        </Banner>
      )}
      <ol className="steps trace-steps" aria-label={`${listLabel[report.action]} for ${report.distro}`} aria-busy={running || undefined}>
        {report.steps.map((step, i) => (
          <li key={step.id} className="step trace-step" data-status={step.status}>
            <div className="step-row">
              <Lamp spec={stepLamp[step.status]} hideLabel />
              <span className="step-index num">{i + 1}</span>
              <span className="trace-step-text">
                <span className="trace-step-title">
                  {step.title}
                  {step.root && <span className="labs-chip stencil">Root</span>}
                </span>
                {(step.summary || step.detail) && <span className="trace-step-summary">{step.summary || step.detail}</span>}
              </span>
              <span className="step-time num">{elapsed(step.elapsedMs)}</span>
            </div>
          </li>
        ))}
      </ol>
      {running && (
        <div className="wsl-card-actions">
          <Button size="sm" icon={CircleX} className="wsl-run-cancel" onPress={onCancel}>
            Cancel
          </Button>
        </div>
      )}
    </div>
  );
}

type Panel = { kind: "on" } | { kind: "off" } | { kind: "report"; report: WslReport | null; job: string | null } | null;

const placeholder = (action: WslAction, distro: string): WslReport => ({ action, distro, startedMs: Date.now(), steps: [], verdict: null });

/** One distro: its name, default and WSL version, a lamp, Test and its switch, then what turning it on or off changes. */
export function WslDistroRow({ distro, overview }: { distro: WslDistro; overview: WslOverview }) {
  const client = useQueryClient();
  const { notify } = useActivity();
  const [panel, setPanel] = useState<Panel>(null);
  const [open, setOpen] = useState(false);
  const toggle = useRef<HTMLLabelElement>(null);
  const nameId = useId();
  const hintId = `${nameId}-hint`;
  const changesId = `${nameId}-changes`;
  const busy = panel?.kind === "report" && !!panel.job;

  const focusSwitch = () => requestAnimationFrame(() => toggle.current?.querySelector("input")?.focus());
  const close = () => {
    setPanel(null);
    focusSwitch();
  };
  const run = async (action: WslAction, start: (job: string, onReport: (r: WslReport) => void) => Promise<WslReport>) => {
    const job = crypto.randomUUID();
    setPanel({ kind: "report", report: placeholder(action, distro.name), job });
    try {
      const report = await start(job, (r) => setPanel((p) => (p?.kind === "report" && p.job === job ? { ...p, report: r } : p)));
      setPanel({ kind: "report", report, job: null });
    } catch (e) {
      const err = toEngineError(e);
      setPanel(null);
      if (err.code !== "cancelled") notify({ tone: "danger", title: `Couldn't ${action === "test" ? "test" : action === "turnOn" ? "turn on" : "turn off"} Docker in ${distro.name}`, description: err.message }, "failure");
      focusSwitch();
    } finally {
      void client.invalidateQueries({ queryKey: WSL_KEY });
    }
  };
  const turnOn = (options: WslOptions) => void run("turnOn", (job, onReport) => wslApi.enable(distro.name, options, job, onReport));
  const turnOff = () => void run("turnOff", (job, onReport) => wslApi.disable(distro.name, job, onReport));
  const test = () => void run("test", (job, onReport) => wslApi.test(distro.name, job, onReport));

  // A turned-off distro has nothing left to list.
  useEffect(() => {
    if (!distro.enabled) setOpen(false);
  }, [distro.enabled]);

  const lamp = distroLamp(distro);
  // A relay Quayside has a newer copy of, or one that doesn't answer, gets its fix on the row.
  const repair = distro.enabled && (distro.outdated || distro.problem) ? (distro.outdated && !distro.problem ? "Update Relay" : "Set Up Again") : null;
  return (
    <div className="wsl-distro" data-distro={distro.name} data-on={distro.enabled || undefined}>
      <div className="wsl-distro-head">
        <div className="wsl-distro-text">
          <h3 className="wsl-distro-name">
            <span id={nameId} className="wsl-distro-label">
              {distro.name}
            </span>
            {distro.default && <span className="labs-chip stencil">Default</span>}
          </h3>
          <p className="wsl-distro-hint" id={hintId}>
            {distroHint(distro, overview)}
          </p>
        </div>
        <div className="wsl-distro-controls">
          <Lamp spec={lamp} />
          {repair && !panel && (
            <Button size="sm" variant="primary" icon={RefreshCw} aria-label={`${repair} in ${distro.name}`} isDisabled={busy} onPress={() => turnOn(distro.options ?? DEFAULT_OPTIONS)}>
              {repair}
            </Button>
          )}
          {distro.enabled && (
            <Button size="sm" icon={PlugZap} aria-label={`Test ${distro.name}`} isDisabled={busy} onPress={test}>
              Test
            </Button>
          )}
          <Switch
            ref={toggle}
            className="switch"
            aria-labelledby={nameId}
            aria-describedby={hintId}
            isSelected={distro.enabled}
            isDisabled={busy}
            onChange={(on) => setPanel({ kind: on ? "on" : "off" })}
          >
            <span className="switch-track" aria-hidden="true">
              <span className="switch-thumb" />
            </span>
          </Switch>
        </div>
      </div>
      <div className="labs-flag-more">
        {distro.enabled && distro.changes.length > 0 && (
          <AriaButton
            className="labs-disclosure"
            aria-label={`What Quayside changed in ${distro.name}`}
            aria-expanded={open}
            aria-controls={open ? changesId : undefined}
            onPress={() => setOpen((o) => !o)}
          >
            <ChevronRight size={14} className="labs-disclosure-chevron" aria-hidden="true" />
            What Quayside changed
          </AriaButton>
        )}
        <Link className="link labs-docs" aria-label={`Docs for Docker inside ${distro.name}`} onPress={() => void openUrl(`${DOCS_URL}wsl-integration`)}>
          <BookOpen size={14} aria-hidden="true" />
          Docs
        </Link>
      </div>
      {open && (
        <ul className="wsl-changes" id={changesId}>
          {distro.changes.map((change) => (
            <li key={change}>{change}</li>
          ))}
        </ul>
      )}
      {panel?.kind === "on" && <TurnOnCard distro={distro} onCancel={close} onConfirm={turnOn} />}
      {panel?.kind === "off" && <TurnOffCard distro={distro} onCancel={close} onConfirm={turnOff} />}
      {panel?.kind === "report" && panel.report && (
        <Timeline
          report={panel.report}
          running={!!panel.job}
          onCancel={() => panel.job && void api.cancelJob(panel.job)}
          onClose={close}
          onUpdate={() => turnOn(distro.options ?? DEFAULT_OPTIONS)}
        />
      )}
    </div>
  );
}

/** A distro WSL no longer has, which Quayside's record still lists as turned on. */
export function MissingDistro({ name }: { name: string }) {
  const client = useQueryClient();
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  const forget = async () => {
    setBusy(true);
    try {
      client.setQueryData(WSL_KEY, await wslApi.forget(name));
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't forget ${name}`, description: toEngineError(e).message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Button size="sm" isPending={busy} aria-label={`Forget ${name}`} onPress={() => void forget()}>
      Forget
    </Button>
  );
}

/** No distros yet: what this does once there is one, and how to get one. */
export function NoDistros() {
  return (
    <div className="labs-empty">
      <span className="labs-empty-art" aria-hidden="true">
        <PlugZap size={22} />
      </span>
      <div className="labs-empty-text">
        <p className="labs-empty-title">No WSL distros yet</p>
        <p>
          Once you have one, turn Docker on in it here, and docker, Docker Compose and Testcontainers in it reach the engine selected in Quayside. To get Ubuntu, run wsl --install Ubuntu in
          PowerShell.
        </p>
        <Link className="link" onPress={() => void openUrl(`${DOCS_URL}wsl-integration`)}>
          Learn about Docker inside WSL distros
        </Link>
      </div>
    </div>
  );
}
