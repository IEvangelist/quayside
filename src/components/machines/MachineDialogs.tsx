/**
 * Linux machines' dialogs (docs/specs/w3-linux-machines.md): New Machine, Take Snapshot, Restore,
 * Duplicate and Delete. Each says what Quayside will do before it does anything, then shows the run
 * as a step timeline. A run keeps going in Activity when its dialog closes.
 */
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft, Camera, Check, CircleCheck, CircleX, Copy, Info, Plug, ShieldCheck, SquareTerminal, Trash, X } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { Checkbox, Dialog, FieldError, Heading, Input, Label, Modal, ModalOverlay, Radio, RadioGroup, Text, TextField } from "react-aria-components";
import { useNavigate } from "react-router";
import { useActivity } from "../../lib/activity";
import { api, toEngineError } from "../../lib/api";
import { useEngine } from "../../lib/engine";
import { formatBytes } from "../../lib/format";
import { useT, type Translate } from "../../lib/i18n";
import { formatLocale } from "../../lib/locale";
import {
  dismissRun,
  freeName,
  machineHref,
  machinesApi,
  nameProblem,
  rateText,
  snapshotTime,
  startRun,
  stepLamp,
  userProblem,
  useMachineRun,
  watchRun,
  type Ability,
  type CreatePlan,
  type Machine,
  type MachineImage,
  type MachineRun,
  type MachinesOverview,
  type MachineSnapshot,
  type Provider,
  type RestoreMode,
} from "../../lib/machines";
import { Lamp } from "../status";
import { Banner, Button, Segmented } from "../ui";

export type MachineDialog =
  | { kind: "create"; provider?: Provider }
  | { kind: "snapshot"; machine: Machine }
  | { kind: "restore"; machine: Machine; snapshot: MachineSnapshot; mode?: "new" | "inPlace" }
  | { kind: "duplicate"; machine: Machine }
  | { kind: "delete"; machine: Machine };

const selectAll = (event: { currentTarget: HTMLInputElement }) => event.currentTarget.select();

function elapsed(t: Translate, ms: number | null): string {
  if (ms == null) return "";
  return ms < 1000 ? t("machineDialogs.run.elapsed.ms", "{{value}} ms", { value: String(ms) }) : t("machineDialogs.run.elapsed.seconds", "{{value}} s", { value: (ms / 1000).toFixed(1) });
}

/** The step list's name, for screen readers. */
function stepsLabel(t: Translate, kind: MachineRun["kind"], name: string): string {
  switch (kind) {
    case "create":
      return t("machineDialogs.run.steps.create", "Steps creating {{name}}", { name });
    case "duplicate":
      return t("machineDialogs.run.steps.duplicate", "Steps copying into {{name}}", { name });
    case "snapshot":
      return t("machineDialogs.run.steps.snapshot", "Steps taking a snapshot of {{name}}", { name });
    case "restore":
      return t("machineDialogs.run.steps.restore", "Steps restoring {{name}}", { name });
  }
}

/** The review's primary button, in the provider's word for a machine. */
function createLabel(t: Translate, provider: Provider): string {
  switch (provider) {
    case "wsl":
      return t("machineDialogs.create.review.submit.distro", "Create Distro");
    case "lima":
      return t("machineDialogs.create.review.submit.instance", "Create Instance");
    case "apple":
    case "podman":
      return t("machineDialogs.create.review.submit.machine", "Create Machine");
  }
}

/** A checkbox with a line under it saying what it does. */
function Tick({ label, hint, isSelected, onChange }: { label: string; hint: string; isSelected: boolean; onChange: (v: boolean) => void }) {
  const id = useId();
  return (
    <div className="wsl-option">
      <Checkbox className="checkbox" isSelected={isSelected} onChange={onChange} aria-describedby={id}>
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
        {hint}
      </span>
    </div>
  );
}

/** Bytes moved so far as one track, or a sliding one while the total isn't known. */
export function RunTrack({ transfer, rate, label }: { transfer: { bytes: number; total: number | null }; rate: number | null; label: string }) {
  const t = useT();
  const fraction = transfer.total ? Math.min(0.99, transfer.bytes / transfer.total) : null;
  const moved = transfer.total ? t("machineDialogs.run.moved", "{{bytes}} of about {{total}}", { bytes: formatBytes(transfer.bytes), total: formatBytes(transfer.total) }) : formatBytes(transfer.bytes);
  const speed = rateText(transfer, rate);
  const text = speed ? `${moved} · ${speed}` : moved;
  const percent = fraction == null ? null : Math.round(fraction * 100);
  return (
    <div className="xfer machine-xfer">
      <div className="xfer-head">
        <span className="machine-xfer-text num">{text}</span>
        {percent != null && <span className="xfer-pct num">{percent}%</span>}
      </div>
      {fraction == null ? (
        <div className="xfer-track xfer-indeterminate" role="progressbar" aria-label={label} aria-valuetext={text}>
          <span />
        </div>
      ) : (
        <div className="xfer-track" role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent ?? 0} aria-valuetext={text}>
          <span className="xfer-seg" data-state="running" style={{ flexGrow: 1, "--fill": fraction } as CSSProperties} />
        </div>
      )}
    </div>
  );
}

const verdictLook = {
  pass: { tone: "ok", icon: CircleCheck },
  fail: { tone: "danger", icon: CircleX },
  skip: { tone: "info", icon: Info },
} as const;

/**
 * A run as Trace a Request shows one: a verdict once it's in, then each step with its lamp, what it
 * found and how long it took, and the bytes of the step moving a file.
 */
export function RunView({ run, actions, onClose, onHide }: { run: MachineRun; actions?: ReactNode; onClose: () => void; onHide?: () => void }) {
  const t = useT();
  const root = useRef<HTMLDivElement>(null);
  const report = run.report;
  const verdict = report?.verdict ?? null;
  const look = verdict && (verdict.status === "pass" || verdict.status === "fail" || verdict.status === "skip") ? verdictLook[verdict.status] : null;
  const error = !look && !run.running ? run.error : null;
  const latest = report ? [...report.steps].reverse().find((s) => s.status !== "pending") : undefined;
  const done = !run.running;
  const status =
    verdict && look
      ? verdict.status === "pass"
        ? t("machineDialogs.run.status.done", "Done. {{summary}}", { summary: verdict.summary })
        : verdict.status === "fail"
          ? t("machineDialogs.run.status.failed", "Failed. {{summary}}", { summary: verdict.summary })
          : t("machineDialogs.run.status.cancelled", "Cancelled. {{summary}}", { summary: verdict.summary })
      : error
        ? t("machineDialogs.run.status.failed", "Failed. {{summary}}", { summary: error.message })
        : latest
          ? t("machineDialogs.run.status.step", "{{step}}: {{state}}. {{summary}}", { step: latest.title, state: stepLamp(latest.status).label, summary: latest.summary })
          : "";
  // Focus follows the run: Cancel while it goes, then the verdict's first action, unless the person
  // has moved on to something else meanwhile.
  useEffect(() => {
    const el = root.current;
    const active = document.activeElement;
    if (!el || (active && active !== document.body && !el.closest(".modal, .page")?.contains(active))) return;
    const target = done ? el.querySelector<HTMLElement>(".banner-actions button") : el.querySelector<HTMLElement>(".machine-run-cancel");
    target?.focus();
  }, [done]);
  return (
    <div className="trace-result machine-run" ref={root}>
      <p className="visually-hidden" role="status">
        {status}
      </p>
      {verdict && look && (
        <Banner
          tone={look.tone}
          icon={look.icon}
          title={verdict.summary}
          quiet
          actions={
            <>
              {verdict.status === "pass" && actions}
              <Button size="sm" variant="quiet" icon={X} onPress={onClose}>
                {t("machineDialogs.run.close", "Close")}
              </Button>
            </>
          }
        />
      )}
      {error && (
        <Banner
          tone={error.code === "cancelled" ? "info" : "danger"}
          icon={error.code === "cancelled" ? Info : CircleX}
          title={error.code === "cancelled" ? t("machineDialogs.run.cancelled", "Cancelled") : error.message}
          quiet
          actions={
            <Button size="sm" variant="quiet" icon={X} onPress={onClose}>
              {t("machineDialogs.run.close", "Close")}
            </Button>
          }
        >
          {error.code !== "cancelled" && error.detail}
        </Banner>
      )}
      {report && report.steps.length > 0 && (
        <ol className="steps trace-steps" aria-label={stepsLabel(t, run.kind, run.name)} aria-busy={run.running || undefined}>
          {report.steps.map((step, i) => (
            <li key={step.id} className="step trace-step" data-status={step.status}>
              <div className="step-row">
                <Lamp spec={stepLamp(step.status)} hideLabel />
                <span className="step-index num">{i + 1}</span>
                <span className="trace-step-text">
                  <span className="trace-step-title">{step.title}</span>
                  {step.summary && <span className="trace-step-summary">{step.summary}</span>}
                </span>
                <span className="step-time num">{elapsed(t, step.elapsedMs)}</span>
              </div>
              {step.status === "running" && report.transfer && (
                <RunTrack transfer={report.transfer} rate={run.rate} label={t("machineDialogs.run.progress", "{{step}} progress", { step: step.title })} />
              )}
            </li>
          ))}
        </ol>
      )}
      {run.running && (
        <div className="wsl-card-actions">
          {onHide && (
            <Button size="sm" variant="quiet" onPress={onHide}>
              {t("machineDialogs.run.hide", "Keep Going in the Background")}
            </Button>
          )}
          <Button size="sm" icon={CircleX} className="machine-run-cancel" isDisabled={!run.jobId} onPress={() => run.jobId && void api.cancelJob(run.jobId)}>
            {t("machineDialogs.common.cancel", "Cancel")}
          </Button>
        </div>
      )}
    </div>
  );
}

/**
 * A dialog's frame, wide enough for a step timeline. With `onSubmit`, its body and actions are a
 * form, so Enter in a field does the primary action.
 */
function Frame({ isOpen, onClose, title, children, actions, onSubmit }: { isOpen: boolean; onClose: () => void; title: string; children: ReactNode; actions?: ReactNode; onSubmit?: () => void }) {
  const inner = (
    <>
      <Heading slot="title" className="dialog-title">
        {title}
      </Heading>
      <div className="dialog-body">{children}</div>
      {actions && <div className="dialog-actions">{actions}</div>}
    </>
  );
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog machine-dialog">
          {onSubmit ? (
            <form
              className="dialog"
              style={{ padding: 0 }}
              onSubmit={(e) => {
                e.preventDefault();
                onSubmit();
              }}
            >
              {inner}
            </form>
          ) : (
            inner
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Marks a run as on screen while its dialog shows it, so finishing doesn't toast too. */
function useWatched(key: string | null) {
  useEffect(() => {
    if (!key) return;
    watchRun(key, true);
    return () => watchRun(key, false);
  }, [key]);
}

/** Starts runs as Activity jobs, filed under the engine in use as every job is. */
function useStart() {
  const { runTask } = useActivity();
  const { active } = useEngine();
  return (options: Omit<Parameters<typeof startRun>[1], "engine">) => startRun(runTask, { ...options, engine: active?.kind ?? "docker" });
}

// ───────────── New Machine ─────────────

type CreatePhase = { at: "pick" } | { at: "review"; plan: CreatePlan } | { at: "run"; key: string; plan: CreatePlan };

function ImageChoice({ image, provider }: { image: MachineImage; provider: Provider }) {
  const t = useT();
  const size = image.downloadBytes != null ? t("machineDialogs.create.image.download", "{{size}} download", { size: formatBytes(image.downloadBytes) }) : null;
  return (
    <Radio value={image.id} className="choice machine-image" isDisabled={!image.available}>
      <span className="choice-mark" aria-hidden="true" />
      <span className="choice-text">
        <span className="machine-image-head">
          <span className="choice-title">{image.title}</span>
          {image.cached ? <span className="labs-chip stencil">{t("machineDialogs.create.image.downloaded", "Downloaded")}</span> : size && <span className="subtle num">{size}</span>}
        </span>
        <span className="subtle">{image.summary}</span>
        {!image.available && image.reason ? (
          <span className="choice-why">
            <Info size={14} aria-hidden="true" />
            {image.reason}
          </span>
        ) : (
          provider !== "wsl" && (
            <span className="subtle mono machine-image-source" translate="no">
              {image.source}
            </span>
          )
        )}
      </span>
    </Radio>
  );
}

export function CreateDialog({ isOpen, onClose, overview, provider: wanted }: { isOpen: boolean; onClose: () => void; overview: MachinesOverview; provider?: Provider }) {
  const t = useT();
  const navigate = useNavigate();
  const start = useStart();
  const creators = overview.providers.filter((p) => p.available && p.create.available);
  const [provider, setProvider] = useState<Provider | null>(() => creators.find((p) => p.provider === wanted)?.provider ?? creators[0]?.provider ?? null);
  const images = useQuery({ queryKey: ["machine-images", provider], queryFn: () => machinesApi.images(provider!), enabled: isOpen && !!provider, staleTime: 30_000 });
  const [imageId, setImageId] = useState<string | null>(null);
  const image = images.data?.find((i) => i.id === imageId && i.available) ?? images.data?.find((i) => i.available);
  const taken = useMemo(() => overview.machines.filter((m) => m.provider === provider).map((m) => m.name), [overview.machines, provider]);
  const [name, setName] = useState<string | null>(null);
  const shownName = name ?? (image ? freeName(image.name, taken) : "");
  const [user, setUser] = useState(overview.suggestedUser);
  const [location, setLocation] = useState("");
  const [more, setMore] = useState(false);
  const [phase, setPhase] = useState<CreatePhase>({ at: "pick" });
  const [problem, setProblem] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const run = useMachineRun(phase.at === "run" ? phase.key : null);
  useWatched(phase.at === "run" ? phase.key : null);
  const wsl = provider === "wsl";
  const nameError = name != null ? nameProblem(shownName, taken) : null;
  const userError = wsl ? userProblem(user) : null;

  const close = () => {
    if (phase.at === "run" && run && !run.running) dismissRun(phase.key);
    onClose();
  };

  const review = async () => {
    if (!provider || !image || pending) return;
    if (nameProblem(shownName, taken) || userError) {
      setName(shownName);
      return;
    }
    setPending(true);
    setProblem(null);
    try {
      const plan = await machinesApi.plan({ provider, image: image.id, name: shownName.trim(), user: wsl ? user.trim() || null : null, location: wsl && location.trim() ? location.trim() : null });
      setPhase({ at: "review", plan });
    } catch (e) {
      setProblem(toEngineError(e).message);
    } finally {
      setPending(false);
    }
  };

  const create = (plan: CreatePlan) => {
    const key = start({
      kind: "create",
      provider: plan.provider,
      name: plan.name,
      title: t("machineDialogs.create.task", "Create {{name}}", { name: plan.name }),
      done: t("machineDialogs.create.done", "Created {{name}}", { name: plan.name }),
      work: (jobId, onReport) => machinesApi.create({ provider: plan.provider, image: plan.image, name: plan.name, user: plan.user, location: plan.location }, jobId, onReport),
    });
    setPhase({ at: "run", key, plan });
  };

  if (phase.at === "run") {
    const plan = phase.plan;
    return (
      <Frame isOpen={isOpen} onClose={close} title={t("machineDialogs.create.run.title", "Creating {{name}}", { name: plan.name })}>
        {run && (
          <RunView
            run={run}
            onClose={close}
            onHide={onClose}
            actions={
              <>
                <Button size="sm" variant="primary" onPress={() => (close(), navigate(machineHref(plan)))}>
                  {t("machineDialogs.common.open", "Open {{name}}", { name: plan.name })}
                </Button>
                <Button size="sm" icon={SquareTerminal} onPress={() => (close(), navigate(machineHref(plan, "terminal")))}>
                  {t("machineDialogs.create.run.terminal", "Open Terminal")}
                </Button>
                {plan.provider === "wsl" && (
                  <Button size="sm" icon={Plug} onPress={() => (close(), navigate("/settings?section=wsl-distros"))}>
                    {t("machineDialogs.common.turnOnDocker", "Turn On Docker")}
                  </Button>
                )}
              </>
            }
          />
        )}
      </Frame>
    );
  }

  if (phase.at === "review") {
    const plan = phase.plan;
    return (
      <Frame
        isOpen={isOpen}
        onClose={close}
        title={t("machineDialogs.create.review.title", "Create {{name}}?", { name: plan.name })}
        actions={
          <>
            <Button icon={ArrowLeft} onPress={() => setPhase({ at: "pick" })}>
              {t("machineDialogs.create.review.back", "Back")}
            </Button>
            <Button variant="primary" autoFocus onPress={() => create(plan)}>
              {createLabel(t, plan.provider)}
            </Button>
          </>
        }
      >
        <p className="wsl-card-lead">{t("machineDialogs.create.review.lead", "Quayside will:")}</p>
        <ol className="wsl-plan machine-plan" aria-label={t("machineDialogs.create.review.steps", "What creating {{name}} does", { name: plan.name })}>
          {plan.steps.map((step) => (
            <li key={step.id} className="wsl-plan-step">
              <span className="wsl-plan-title">{step.title}</span>
              <span className="wsl-plan-detail mono" translate="no">
                {step.detail}
              </span>
            </li>
          ))}
        </ol>
        {plan.sha256 && (
          <p className="wsl-card-note">
            <ShieldCheck size={14} aria-hidden="true" />
            <span>
              {t(
                "machineDialogs.create.review.verify",
                "Quayside checks the file's SHA-256 against the one pinned in this version of Quayside before importing it, and again as WSL reads it, and stops if they differ.",
              )}
              {plan.downloadBytes == null && ` ${t("machineDialogs.create.review.cached", "The file is downloaded already, so this starts at once.")}`}
            </span>
          </p>
        )}
      </Frame>
    );
  }

  return (
    <Frame
      isOpen={isOpen}
      onClose={close}
      title={t("machineDialogs.create.title", "New Linux machine")}
      onSubmit={() => void review()}
      actions={
        <>
          <Button onPress={close}>{t("machineDialogs.common.cancel", "Cancel")}</Button>
          <Button type="submit" variant="primary" isPending={pending} isDisabled={!provider || !image || !!userError}>
            {t("machineDialogs.create.submit", "Review…")}
          </Button>
        </>
      }
    >
      {creators.length === 0 ? (
        <Banner tone="info" icon={Info} title={t("machineDialogs.create.unavailable.title", "Quayside can't make a machine here")}>
          {overview.providers.map((p) => p.create.reason ?? p.reason).find(Boolean) ?? t("machineDialogs.create.unavailable.body", "Nothing here makes Linux machines.")}
        </Banner>
      ) : (
        <>
          {creators.length > 1 && provider && (
            <div className="field">
              <span className="field-label" aria-hidden="true">
                {t("machineDialogs.create.kind.label", "Kind")}
              </span>
              <Segmented
                label={t("machineDialogs.create.kind.label", "Kind")}
                value={provider}
                options={creators.map((p) => ({ id: p.provider, label: p.label }))}
                onChange={(p) => {
                  setProvider(p);
                  setImageId(null);
                  setName(null);
                }}
              />
            </div>
          )}
          <RadioGroup className="choice-list machine-images" value={image?.id ?? null} onChange={(id) => (setImageId(id), setName(null))} aria-labelledby="machine-image-label">
            <span id="machine-image-label" className="field-label">
              {t("machineDialogs.create.image.label", "Start from")}
            </span>
            {images.isPending && <p className="subtle">{t("machineDialogs.create.image.loading", "Reading Quayside's catalog…")}</p>}
            {provider && images.data?.map((i) => <ImageChoice key={i.id} image={i} provider={provider} />)}
          </RadioGroup>
          <TextField className="field" value={shownName} onChange={setName} isInvalid={!!nameError} name="machine-name">
            <Label className="field-label">{t("machineDialogs.common.name", "Name")}</Label>
            <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={selectAll} />
            <FieldError className="field-error">{nameError}</FieldError>
          </TextField>
          {wsl && (
            <TextField className="field" value={user} onChange={setUser} isInvalid={!!userError} name="machine-user">
              <Label className="field-label">{t("machineDialogs.create.user.label", "Your user in it")}</Label>
              <Input className="input mono" spellCheck={false} autoComplete="off" />
              <Text slot="description" className="field-description">
                {t("machineDialogs.create.user.hint", "With {{sudo}} that doesn't ask for a password. Leave it empty to start as {{root}}.", { sudo: "sudo", root: "root" })}
              </Text>
              <FieldError className="field-error">{userError}</FieldError>
            </TextField>
          )}
          {wsl && !more && (
            <span>
              <Button size="sm" variant="quiet" onPress={() => setMore(true)}>
                {t("machineDialogs.create.location.choose", "Choose Where Its Disk Goes…")}
              </Button>
            </span>
          )}
          {wsl && more && (
            <TextField className="field" value={location} onChange={setLocation} name="machine-location" autoFocus>
              <Label className="field-label">{t("machineDialogs.create.location.label", "Folder for its disk")}</Label>
              <Input className="input mono" spellCheck={false} autoComplete="off" placeholder={t("machineDialogs.create.location.placeholder", "In Quayside's data folder…")} />
              <Text slot="description" className="field-description">
                {t("machineDialogs.create.location.hint", "An empty or new folder on a local drive. WSL keeps the distro's disk there as {{file}}.", { file: "ext4.vhdx" })}
              </Text>
            </TextField>
          )}
          {problem && (
            <p className="field-error" role="alert">
              {problem}
            </p>
          )}
        </>
      )}
    </Frame>
  );
}

// ───────────── Take Snapshot ─────────────

export function SnapshotDialog({ isOpen, onClose, machine, keep, count }: { isOpen: boolean; onClose: () => void; machine: Machine; keep: number; count: number }) {
  const t = useT();
  const navigate = useNavigate();
  const start = useStart();
  const [note, setNote] = useState("");
  const [stop, setStop] = useState(false);
  const [key, setKey] = useState<string | null>(null);
  const run = useMachineRun(key);
  useWatched(key);
  const running = machine.state === "running";
  const lima = machine.provider === "lima";
  const close = () => {
    if (key && run && !run.running) dismissRun(key);
    onClose();
  };
  const take = () => {
    const name = machine.name;
    setKey(
      start({
        kind: "snapshot",
        provider: machine.provider,
        name,
        title: t("machineDialogs.snapshot.task", "Snapshot {{name}}", { name }),
        done: t("machineDialogs.snapshot.done", "Took a snapshot of {{name}}", { name }),
        work: (jobId, onReport) => machinesApi.snapshot(machine.provider, name, note.trim() || null, stop && running, jobId, onReport),
      }),
    );
  };
  if (key) {
    return (
      <Frame isOpen={isOpen} onClose={close} title={t("machineDialogs.snapshot.run.title", "Snapshot of {{name}}", { name: machine.name })}>
        {run && (
          <RunView
            run={run}
            onClose={close}
            onHide={onClose}
            actions={
              <Button size="sm" variant="primary" onPress={() => (close(), navigate(machineHref(machine, "snapshots")))}>
                {t("machineDialogs.snapshot.run.view", "View Snapshots")}
              </Button>
            }
          />
        )}
      </Frame>
    );
  }
  const full = keep > 0 && count >= keep;
  return (
    <Frame
      isOpen={isOpen}
      onClose={close}
      title={t("machineDialogs.snapshot.title", "Take a snapshot of {{name}}?", { name: machine.name })}
      onSubmit={take}
      actions={
        <>
          <Button onPress={close}>{t("machineDialogs.common.cancel", "Cancel")}</Button>
          <Button type="submit" variant="primary" icon={Camera}>
            {t("machineDialogs.snapshot.submit", "Take Snapshot")}
          </Button>
        </>
      }
    >
      <p>
        {lima
          ? t("machineDialogs.snapshot.body.lima", "Lima saves {{name}}'s disk as a snapshot inside the instance.", { name: machine.name })
          : machine.diskBytes
            ? t("machineDialogs.snapshot.body.size", "Quayside copies {{name}}'s files, {{size}} on the drive, into a compressed file in its data folder. Restore puts them back, in place or as a new distro.", {
                name: machine.name,
                size: formatBytes(machine.diskBytes),
              })
            : t("machineDialogs.snapshot.body.plain", "Quayside copies {{name}}'s files into a compressed file in its data folder. Restore puts them back, in place or as a new distro.", { name: machine.name })}
      </p>
      <TextField className="field" value={note} onChange={setNote} name="snapshot-note" autoFocus>
        <Label className="field-label">{t("machineDialogs.snapshot.note.label", "Note")}</Label>
        <Input className="input" autoComplete="off" placeholder={t("machineDialogs.snapshot.note.placeholder", "Before upgrading Node…")} maxLength={200} />
      </TextField>
      {running && !lima && (
        <Tick
          label={t("machineDialogs.common.stop", "Stop {{name}} while it copies", { name: machine.name })}
          hint={t("machineDialogs.snapshot.stop.hint", "Its files hold still, so a program writing meanwhile can't leave half a change in the copy. Quayside starts it again after.")}
          isSelected={stop}
          onChange={setStop}
        />
      )}
      {!lima && (
        <p className="wsl-card-note">
          <Info size={14} aria-hidden="true" />
          <span>
            {keep === 0
              ? t("machineDialogs.snapshot.keep.all", "Quayside keeps every snapshot of {{name}}.", { name: machine.name })
              : full
                ? t(
                    "machineDialogs.snapshot.keep.full",
                    {
                      one: "Quayside keeps the newest {{count}} snapshot of {{name}}, so this one replaces the oldest.",
                      other: "Quayside keeps the newest {{count}} snapshots of {{name}}, so this one replaces the oldest.",
                    },
                    { count: keep, name: machine.name },
                  )
                : count === 0
                  ? t(
                      "machineDialogs.snapshot.keep.first",
                      { one: "Quayside keeps the newest {{count}} snapshot of {{name}}; this is the first.", other: "Quayside keeps the newest {{count}} snapshots of {{name}}; this is the first." },
                      { count: keep, name: machine.name },
                    )
                  : t(
                      "machineDialogs.snapshot.keep.some",
                      { one: "Quayside keeps the newest {{count}} snapshot of {{name}}; it has {{taken}} so far.", other: "Quayside keeps the newest {{count}} snapshots of {{name}}; it has {{taken}} so far." },
                      { count: keep, name: machine.name, taken: count },
                    )}
          </span>
        </p>
      )}
    </Frame>
  );
}

// ───────────── Restore ─────────────

function takenText(s: MachineSnapshot): string {
  const at = snapshotTime(s);
  return at ? at.toLocaleString(formatLocale(), { dateStyle: "medium", timeStyle: "short" }) : s.id;
}

export function RestoreDialog({
  isOpen,
  onClose,
  machine,
  snapshot,
  taken,
  canInPlace,
  canNew,
  mode: initial,
}: {
  isOpen: boolean;
  onClose: () => void;
  machine: Machine;
  snapshot: MachineSnapshot;
  /** Names machines of this kind already have. */
  taken: string[];
  canInPlace: Ability;
  canNew: Ability;
  mode?: "new" | "inPlace";
}) {
  const t = useT();
  const navigate = useNavigate();
  const start = useStart();
  const lima = machine.provider === "lima";
  const [mode, setMode] = useState<"new" | "inPlace">(lima ? "inPlace" : (initial ?? (canNew.available ? "new" : "inPlace")));
  const [name, setName] = useState(() => freeName(`${machine.name}-restored`, taken));
  const [keepCurrent, setKeepCurrent] = useState(true);
  const [key, setKey] = useState<string | null>(null);
  const [made, setMade] = useState<string | null>(null);
  const run = useMachineRun(key);
  useWatched(key);
  const nameError = mode === "new" ? nameProblem(name, taken) : null;
  const allowed = mode === "new" ? canNew.available : canInPlace.available;
  const close = () => {
    if (key && run && !run.running) dismissRun(key);
    onClose();
  };
  const restore = () => {
    if (nameError || !allowed) return;
    const target = mode === "new" ? name.trim() : machine.name;
    const how: RestoreMode = mode === "new" ? { mode: "new", name: target } : { mode: "inPlace", keepCurrent: keepCurrent && !lima };
    setMade(mode === "new" ? target : null);
    setKey(
      start({
        kind: "restore",
        provider: machine.provider,
        name: target,
        title: mode === "new" ? t("machineDialogs.restore.task.new", "Restore {{name}} as {{target}}", { name: machine.name, target }) : t("machineDialogs.restore.task.inPlace", "Restore {{name}}", { name: machine.name }),
        done: mode === "new" ? t("machineDialogs.restore.done.new", "Restored {{name}} as {{target}}", { name: machine.name, target }) : t("machineDialogs.restore.done.inPlace", "Restored {{name}}", { name: machine.name }),
        work: (jobId, onReport) => machinesApi.restore(machine.provider, machine.name, snapshot.id, how, jobId, onReport),
      }),
    );
  };
  if (key) {
    const docker = run?.report?.verdict?.summary.includes("Settings > WSL distros");
    return (
      <Frame
        isOpen={isOpen}
        onClose={close}
        title={made ? t("machineDialogs.restore.run.title.new", "Restoring as {{name}}", { name: made }) : t("machineDialogs.restore.run.title.inPlace", "Restoring {{name}}", { name: machine.name })}
      >
        {run && (
          <RunView
            run={run}
            onClose={close}
            onHide={onClose}
            actions={
              made ? (
                <Button size="sm" variant="primary" onPress={() => (close(), navigate(machineHref({ provider: machine.provider, name: made })))}>
                  {t("machineDialogs.common.open", "Open {{name}}", { name: made })}
                </Button>
              ) : docker ? (
                <Button size="sm" variant="primary" icon={Plug} onPress={() => (close(), navigate("/settings?section=wsl-distros"))}>
                  {t("machineDialogs.common.turnOnDocker", "Turn On Docker")}
                </Button>
              ) : null
            }
          />
        )}
      </Frame>
    );
  }
  const disk = machine.diskBytes ? formatBytes(machine.diskBytes) : null;
  return (
    <Frame
      isOpen={isOpen}
      onClose={close}
      title={t("machineDialogs.restore.title", "Restore {{name}} from {{time}}?", { name: machine.name, time: takenText(snapshot) })}
      onSubmit={restore}
      actions={
        <>
          <Button autoFocus={mode === "inPlace"} onPress={close}>
            {t("machineDialogs.common.cancel", "Cancel")}
          </Button>
          <Button type="submit" variant={mode === "inPlace" ? "danger" : "primary"} isDisabled={!!nameError || !allowed}>
            {mode === "inPlace" ? t("machineDialogs.restore.submit.inPlace", "Replace {{name}}", { name: machine.name }) : t("machineDialogs.restore.submit.new", "Restore")}
          </Button>
        </>
      }
    >
      {snapshot.note && <p className="machine-note">{t("machineDialogs.restore.note", "“{{note}}”", { note: snapshot.note })}</p>}
      {lima ? (
        <p>{t("machineDialogs.restore.lima", "Lima puts {{name}}'s disk back as it was in the snapshot. What changed since is lost.", { name: machine.name })}</p>
      ) : (
        <RadioGroup className="choice-list" value={mode} onChange={(v) => setMode(v as "new" | "inPlace")} aria-label={t("machineDialogs.restore.mode.label", "How to restore")}>
          <Radio value="new" className="choice" isDisabled={!canNew.available}>
            <span className="choice-mark" aria-hidden="true" />
            <span className="choice-text">
              <span className="choice-title">
                {t(
                  "machineDialogs.restore.mode.new.title",
                  { wsl: "As a new WSL distro", podman: "As a new Podman machine", lima: "As a new Lima instance", apple: "As a new Apple container machine", other: "As a new machine" },
                  { select: machine.provider },
                )}
              </span>
              <span className="subtle">{t("machineDialogs.restore.mode.new.hint", "{{name}} stays as it is, and the snapshot becomes a second distro beside it.", { name: machine.name })}</span>
              {!canNew.available && canNew.reason && <span className="choice-why">{canNew.reason}</span>}
            </span>
          </Radio>
          <Radio value="inPlace" className="choice" isDisabled={!canInPlace.available}>
            <span className="choice-mark" aria-hidden="true" />
            <span className="choice-text">
              <span className="choice-title">{t("machineDialogs.restore.mode.inPlace.title", "In place of {{name}}", { name: machine.name })}</span>
              <span className="subtle">
                {disk
                  ? t("machineDialogs.restore.mode.inPlace.hint.size", "Quayside removes {{name}}'s disk, {{size}}, and puts the snapshot back under the same name.", { name: machine.name, size: disk })
                  : t("machineDialogs.restore.mode.inPlace.hint.plain", "Quayside removes {{name}}'s disk and puts the snapshot back under the same name.", { name: machine.name })}
              </span>
              {!canInPlace.available && canInPlace.reason && <span className="choice-why">{canInPlace.reason}</span>}
            </span>
          </Radio>
        </RadioGroup>
      )}
      {mode === "new" && !lima && (
        <TextField className="field" value={name} onChange={setName} isInvalid={!!nameError} name="restore-name" autoFocus>
          <Label className="field-label">{t("machineDialogs.common.name", "Name")}</Label>
          <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={selectAll} />
          <FieldError className="field-error">{nameError}</FieldError>
        </TextField>
      )}
      {mode === "inPlace" && !lima && (
        <Tick
          label={t("machineDialogs.restore.keepCurrent.label", "Keep a snapshot of {{name}} as it is now", { name: machine.name })}
          hint={t("machineDialogs.restore.keepCurrent.hint", "Taken first, so you can come back to now. If the restore fails, Quayside puts it back.")}
          isSelected={keepCurrent}
          onChange={setKeepCurrent}
        />
      )}
    </Frame>
  );
}

// ───────────── Duplicate ─────────────

export function DuplicateDialog({ isOpen, onClose, machine, taken }: { isOpen: boolean; onClose: () => void; machine: Machine; taken: string[] }) {
  const t = useT();
  const navigate = useNavigate();
  const start = useStart();
  const [name, setName] = useState(() => freeName(`${machine.name}-copy`, taken));
  const [stop, setStop] = useState(false);
  const [key, setKey] = useState<string | null>(null);
  const [to, setTo] = useState<string | null>(null);
  const run = useMachineRun(key);
  useWatched(key);
  const error = nameProblem(name, taken);
  const running = machine.state === "running";
  const close = () => {
    if (key && run && !run.running) dismissRun(key);
    onClose();
  };
  const duplicate = () => {
    if (error) return;
    const target = name.trim();
    setTo(target);
    setKey(
      start({
        kind: "duplicate",
        provider: machine.provider,
        name: target,
        title: t("machineDialogs.duplicate.task", "Copy {{name}} into {{target}}", { name: machine.name, target }),
        done: t("machineDialogs.duplicate.done", "Copied {{name}} into {{target}}", { name: machine.name, target }),
        work: (jobId, onReport) => machinesApi.duplicate(machine.provider, machine.name, target, stop && running, jobId, onReport),
      }),
    );
  };
  if (key && to) {
    return (
      <Frame isOpen={isOpen} onClose={close} title={t("machineDialogs.duplicate.run.title", "Copying {{name}}", { name: machine.name })}>
        {run && (
          <RunView
            run={run}
            onClose={close}
            onHide={onClose}
            actions={
              <Button size="sm" variant="primary" onPress={() => (close(), navigate(machineHref({ provider: machine.provider, name: to })))}>
                {t("machineDialogs.common.open", "Open {{name}}", { name: to })}
              </Button>
            }
          />
        )}
      </Frame>
    );
  }
  return (
    <Frame
      isOpen={isOpen}
      onClose={close}
      title={t("machineDialogs.duplicate.title", "Duplicate {{name}}?", { name: machine.name })}
      onSubmit={duplicate}
      actions={
        <>
          <Button onPress={close}>{t("machineDialogs.common.cancel", "Cancel")}</Button>
          <Button type="submit" variant="primary" icon={Copy} isDisabled={!!error}>
            {t("machineDialogs.duplicate.submit", "Duplicate")}
          </Button>
        </>
      }
    >
      <p>
        {machine.provider === "lima"
          ? t("machineDialogs.duplicate.body.lima", "Lima clones {{name}}'s disk into a new instance. {{name}} has to be stopped first.", { name: machine.name })
          : machine.diskBytes
            ? t("machineDialogs.duplicate.body.size", "Quayside copies every file in {{name}}, {{size}} on the drive, into a new distro that starts as the same user.", {
                name: machine.name,
                size: formatBytes(machine.diskBytes),
              })
            : t("machineDialogs.duplicate.body.plain", "Quayside copies every file in {{name}} into a new distro that starts as the same user.", { name: machine.name })}
      </p>
      <TextField className="field" value={name} onChange={setName} isInvalid={!!error} name="duplicate-name" autoFocus>
        <Label className="field-label">{t("machineDialogs.duplicate.name.label", "Name of the copy")}</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={selectAll} />
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
      {running && machine.provider === "wsl" && (
        <Tick
          label={t("machineDialogs.common.stop", "Stop {{name}} while it copies", { name: machine.name })}
          hint={t("machineDialogs.duplicate.stop.hint", "Its files hold still while they're copied. Quayside starts it again after.")}
          isSelected={stop}
          onChange={setStop}
        />
      )}
    </Frame>
  );
}

// ───────────── Delete ─────────────

export function DeleteDialog({ isOpen, onClose, machine, onDeleted }: { isOpen: boolean; onClose: () => void; machine: Machine; onDeleted: () => void }) {
  const t = useT();
  const { notify } = useActivity();
  const [snapshots, setSnapshots] = useState(false);
  const [pending, setPending] = useState(false);
  const has = machine.snapshots.count > 0 && machine.provider !== "lima";
  const remove = async () => {
    setPending(true);
    try {
      await machinesApi.remove(machine.provider, machine.name, snapshots && has);
      notify({ tone: "ok", title: t("machineDialogs.delete.done", "Deleted {{name}}", { name: machine.name }) }, "success");
      onClose();
      onDeleted();
    } catch (e) {
      notify({ tone: "danger", title: t("machineDialogs.delete.failed", "Couldn't delete {{name}}", { name: machine.name }), description: toEngineError(e).message }, "failure");
    } finally {
      setPending(false);
    }
  };
  const disk = machine.diskBytes ? formatBytes(machine.diskBytes) : null;
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal">
        <Dialog className="dialog" role="alertdialog">
          <Heading slot="title" className="dialog-title">
            {t("machineDialogs.delete.title", "Delete {{name}}?", { name: machine.name })}
          </Heading>
          <div className="dialog-body">
            <p>
              {machine.provider === "lima"
                ? disk
                  ? t("machineDialogs.delete.body.limaSize", "Its disk, {{size}}, goes with it, and everything on it: files, programs and settings, and Lima's snapshots of it.", { size: disk })
                  : t("machineDialogs.delete.body.lima", "Its disk goes with it, and everything on it: files, programs and settings, and Lima's snapshots of it.")
                : disk
                  ? t("machineDialogs.delete.body.size", "Its disk, {{size}}, goes with it, and everything on it: files, programs and settings.", { size: disk })
                  : t("machineDialogs.delete.body.plain", "Its disk goes with it, and everything on it: files, programs and settings.")}{" "}
              {t("machineDialogs.delete.undone", "This can't be undone.")}
            </p>
            {has && (
              <Tick
                label={t("machineDialogs.delete.snapshots.label", { one: "Delete its {{count}} snapshot too", other: "Delete its {{count}} snapshots too" }, { count: machine.snapshots.count })}
                hint={t("machineDialogs.delete.snapshots.hint", "{{size}} in Quayside's data folder. Kept, they can make a new distro later.", { size: formatBytes(machine.snapshots.bytes) })}
                isSelected={snapshots}
                onChange={setSnapshots}
              />
            )}
          </div>
          <div className="dialog-actions">
            <Button autoFocus onPress={onClose}>
              {t("machineDialogs.common.cancel", "Cancel")}
            </Button>
            <Button variant="danger" icon={Trash} isPending={pending} onPress={() => void remove()}>
              {t("machineDialogs.delete.submit", "Delete {{name}}", { name: machine.name })}
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** What a page knows about a machine's snapshots, for the dialogs that need it. */
export interface SnapshotFacts {
  keep: number;
  count: number;
  canNew: Ability;
  canInPlace: Ability;
}

/** The one dialog the page has open. */
export function MachineDialogHost({
  dialog,
  overview,
  facts,
  onClose,
  onDeleted,
}: {
  dialog: MachineDialog | null;
  overview: MachinesOverview | undefined;
  facts?: SnapshotFacts;
  onClose: () => void;
  onDeleted?: (m: Machine) => void;
}) {
  if (!dialog || !overview) return null;
  const taken = (provider: Provider) => overview.machines.filter((m) => m.provider === provider).map((m) => m.name);
  switch (dialog.kind) {
    case "create":
      return <CreateDialog isOpen onClose={onClose} overview={overview} provider={dialog.provider} />;
    case "snapshot":
      return <SnapshotDialog isOpen onClose={onClose} machine={dialog.machine} keep={facts?.keep ?? 5} count={facts?.count ?? dialog.machine.snapshots.count} />;
    case "restore":
      return (
        <RestoreDialog
          isOpen
          onClose={onClose}
          machine={dialog.machine}
          snapshot={dialog.snapshot}
          taken={taken(dialog.machine.provider)}
          canInPlace={facts?.canInPlace ?? dialog.machine.can.restore}
          canNew={facts?.canNew ?? { available: dialog.machine.provider === "wsl", reason: null }}
          mode={dialog.mode}
        />
      );
    case "duplicate":
      return <DuplicateDialog isOpen onClose={onClose} machine={dialog.machine} taken={taken(dialog.machine.provider)} />;
    case "delete":
      return <DeleteDialog isOpen onClose={onClose} machine={dialog.machine} onDeleted={() => onDeleted?.(dialog.machine)} />;
  }
}
