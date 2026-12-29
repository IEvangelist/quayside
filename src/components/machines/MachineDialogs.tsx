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
import { formatBytes, pluralize } from "../../lib/format";
import {
  dismissRun,
  freeName,
  machineHref,
  machinesApi,
  nameProblem,
  providerNoun,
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

function elapsed(ms: number | null): string {
  if (ms == null) return "";
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
}

const LIST_LABEL: Record<MachineRun["kind"], string> = {
  create: "Steps creating",
  duplicate: "Steps copying into",
  snapshot: "Steps taking a snapshot of",
  restore: "Steps restoring",
};

const CREATE_LABEL: Record<Provider, string> = { wsl: "Create Distro", lima: "Create Instance", apple: "Create Machine", podman: "Create Machine" };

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
  const fraction = transfer.total ? Math.min(0.99, transfer.bytes / transfer.total) : null;
  const moved = transfer.total ? `${formatBytes(transfer.bytes)} of about ${formatBytes(transfer.total)}` : formatBytes(transfer.bytes);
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
  pass: { tone: "ok", icon: CircleCheck, word: "Done" },
  fail: { tone: "danger", icon: CircleX, word: "Failed" },
  skip: { tone: "info", icon: Info, word: "Cancelled" },
} as const;

/**
 * A run as Trace a Request shows one: a verdict once it's in, then each step with its lamp, what it
 * found and how long it took, and the bytes of the step moving a file.
 */
export function RunView({ run, actions, onClose, onHide }: { run: MachineRun; actions?: ReactNode; onClose: () => void; onHide?: () => void }) {
  const root = useRef<HTMLDivElement>(null);
  const report = run.report;
  const verdict = report?.verdict ?? null;
  const look = verdict && (verdict.status === "pass" || verdict.status === "fail" || verdict.status === "skip") ? verdictLook[verdict.status] : null;
  const error = !look && !run.running ? run.error : null;
  const latest = report ? [...report.steps].reverse().find((s) => s.status !== "pending") : undefined;
  const done = !run.running;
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
        {verdict && look ? `${look.word}. ${verdict.summary}` : error ? `Failed. ${error.message}` : latest ? `${latest.title}: ${stepLamp(latest.status).label}. ${latest.summary}` : ""}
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
                Close
              </Button>
            </>
          }
        />
      )}
      {error && (
        <Banner
          tone={error.code === "cancelled" ? "info" : "danger"}
          icon={error.code === "cancelled" ? Info : CircleX}
          title={error.code === "cancelled" ? "Cancelled" : error.message}
          quiet
          actions={
            <Button size="sm" variant="quiet" icon={X} onPress={onClose}>
              Close
            </Button>
          }
        >
          {error.code !== "cancelled" && error.detail}
        </Banner>
      )}
      {report && report.steps.length > 0 && (
        <ol className="steps trace-steps" aria-label={`${LIST_LABEL[run.kind]} ${run.name}`} aria-busy={run.running || undefined}>
          {report.steps.map((step, i) => (
            <li key={step.id} className="step trace-step" data-status={step.status}>
              <div className="step-row">
                <Lamp spec={stepLamp(step.status)} hideLabel />
                <span className="step-index num">{i + 1}</span>
                <span className="trace-step-text">
                  <span className="trace-step-title">{step.title}</span>
                  {step.summary && <span className="trace-step-summary">{step.summary}</span>}
                </span>
                <span className="step-time num">{elapsed(step.elapsedMs)}</span>
              </div>
              {step.status === "running" && report.transfer && <RunTrack transfer={report.transfer} rate={run.rate} label={`${step.title} progress`} />}
            </li>
          ))}
        </ol>
      )}
      {run.running && (
        <div className="wsl-card-actions">
          {onHide && (
            <Button size="sm" variant="quiet" onPress={onHide}>
              Keep Going in the Background
            </Button>
          )}
          <Button size="sm" icon={CircleX} className="machine-run-cancel" isDisabled={!run.jobId} onPress={() => run.jobId && void api.cancelJob(run.jobId)}>
            Cancel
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
  const size = image.downloadBytes != null ? `${formatBytes(image.downloadBytes)} download` : null;
  return (
    <Radio value={image.id} className="choice machine-image" isDisabled={!image.available}>
      <span className="choice-mark" aria-hidden="true" />
      <span className="choice-text">
        <span className="machine-image-head">
          <span className="choice-title">{image.title}</span>
          {image.cached ? <span className="labs-chip stencil">Downloaded</span> : size && <span className="subtle num">{size}</span>}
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
      title: `Create ${plan.name}`,
      done: `Created ${plan.name}`,
      work: (jobId, onReport) => machinesApi.create({ provider: plan.provider, image: plan.image, name: plan.name, user: plan.user, location: plan.location }, jobId, onReport),
    });
    setPhase({ at: "run", key, plan });
  };

  if (phase.at === "run") {
    const plan = phase.plan;
    return (
      <Frame isOpen={isOpen} onClose={close} title={`Creating ${plan.name}`}>
        {run && (
          <RunView
            run={run}
            onClose={close}
            onHide={onClose}
            actions={
              <>
                <Button size="sm" variant="primary" onPress={() => (close(), navigate(machineHref(plan)))}>
                  Open {plan.name}
                </Button>
                <Button size="sm" icon={SquareTerminal} onPress={() => (close(), navigate(machineHref(plan, "terminal")))}>
                  Open Terminal
                </Button>
                {plan.provider === "wsl" && (
                  <Button size="sm" icon={Plug} onPress={() => (close(), navigate("/settings?section=wsl-distros"))}>
                    Turn On Docker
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
        title={`Create ${plan.name}?`}
        actions={
          <>
            <Button icon={ArrowLeft} onPress={() => setPhase({ at: "pick" })}>
              Back
            </Button>
            <Button variant="primary" autoFocus onPress={() => create(plan)}>
              {CREATE_LABEL[plan.provider]}
            </Button>
          </>
        }
      >
        <p className="wsl-card-lead">Quayside will:</p>
        <ol className="wsl-plan machine-plan" aria-label={`What creating ${plan.name} does`}>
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
              Quayside checks the file's SHA-256 against the one pinned in this version of Quayside before importing it, and again as WSL reads it, and stops if they differ.
              {plan.downloadBytes == null && " The file is downloaded already, so this starts at once."}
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
      title="New Linux machine"
      onSubmit={() => void review()}
      actions={
        <>
          <Button onPress={close}>Cancel</Button>
          <Button type="submit" variant="primary" isPending={pending} isDisabled={!provider || !image || !!userError}>
            Review…
          </Button>
        </>
      }
    >
      {creators.length === 0 ? (
        <Banner tone="info" icon={Info} title="Quayside can't make a machine here">
          {overview.providers.map((p) => p.create.reason ?? p.reason).find(Boolean) ?? "Nothing here makes Linux machines."}
        </Banner>
      ) : (
        <>
          {creators.length > 1 && provider && (
            <div className="field">
              <span className="field-label" aria-hidden="true">
                Kind
              </span>
              <Segmented
                label="Kind"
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
              Start from
            </span>
            {images.isPending && <p className="subtle">Reading Quayside's catalog…</p>}
            {provider && images.data?.map((i) => <ImageChoice key={i.id} image={i} provider={provider} />)}
          </RadioGroup>
          <TextField className="field" value={shownName} onChange={setName} isInvalid={!!nameError} name="machine-name">
            <Label className="field-label">Name</Label>
            <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={selectAll} />
            <FieldError className="field-error">{nameError}</FieldError>
          </TextField>
          {wsl && (
            <TextField className="field" value={user} onChange={setUser} isInvalid={!!userError} name="machine-user">
              <Label className="field-label">Your user in it</Label>
              <Input className="input mono" spellCheck={false} autoComplete="off" />
              <Text slot="description" className="field-description">
                With sudo that doesn't ask for a password. Leave it empty to start as root.
              </Text>
              <FieldError className="field-error">{userError}</FieldError>
            </TextField>
          )}
          {wsl && !more && (
            <span>
              <Button size="sm" variant="quiet" onPress={() => setMore(true)}>
                Choose Where Its Disk Goes…
              </Button>
            </span>
          )}
          {wsl && more && (
            <TextField className="field" value={location} onChange={setLocation} name="machine-location" autoFocus>
              <Label className="field-label">Folder for its disk</Label>
              <Input className="input mono" spellCheck={false} autoComplete="off" placeholder="In Quayside's data folder…" />
              <Text slot="description" className="field-description">
                An empty or new folder on a local drive. WSL keeps the distro's disk there as ext4.vhdx.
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
        title: `Snapshot ${name}`,
        done: `Took a snapshot of ${name}`,
        work: (jobId, onReport) => machinesApi.snapshot(machine.provider, name, note.trim() || null, stop && running, jobId, onReport),
      }),
    );
  };
  if (key) {
    return (
      <Frame isOpen={isOpen} onClose={close} title={`Snapshot of ${machine.name}`}>
        {run && (
          <RunView
            run={run}
            onClose={close}
            onHide={onClose}
            actions={
              <Button size="sm" variant="primary" onPress={() => (close(), navigate(machineHref(machine, "snapshots")))}>
                View Snapshots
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
      title={`Take a snapshot of ${machine.name}?`}
      onSubmit={take}
      actions={
        <>
          <Button onPress={close}>Cancel</Button>
          <Button type="submit" variant="primary" icon={Camera}>
            Take Snapshot
          </Button>
        </>
      }
    >
      <p>
        {lima
          ? `Lima saves ${machine.name}'s disk as a snapshot inside the instance.`
          : `Quayside copies ${machine.name}'s files${machine.diskBytes ? `, ${formatBytes(machine.diskBytes)} on the drive,` : ""} into a compressed file in its data folder. Restore puts them back, in place or as a new distro.`}
      </p>
      <TextField className="field" value={note} onChange={setNote} name="snapshot-note" autoFocus>
        <Label className="field-label">Note</Label>
        <Input className="input" autoComplete="off" placeholder="Before upgrading Node…" maxLength={200} />
      </TextField>
      {running && !lima && (
        <Tick
          label={`Stop ${machine.name} while it copies`}
          hint="Its files hold still, so a program writing meanwhile can't leave half a change in the copy. Quayside starts it again after."
          isSelected={stop}
          onChange={setStop}
        />
      )}
      {!lima && (
        <p className="wsl-card-note">
          <Info size={14} aria-hidden="true" />
          <span>
            {keep === 0
              ? `Quayside keeps every snapshot of ${machine.name}.`
              : full
                ? `Quayside keeps the newest ${pluralize(keep, "snapshot")} of ${machine.name}, so this one replaces the oldest.`
                : `Quayside keeps the newest ${pluralize(keep, "snapshot")} of ${machine.name}; ${count === 0 ? "this is the first" : `it has ${count} so far`}.`}
          </span>
        </p>
      )}
    </Frame>
  );
}

// ───────────── Restore ─────────────

function takenText(s: MachineSnapshot): string {
  const at = snapshotTime(s);
  return at ? at.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : s.id;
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
        title: mode === "new" ? `Restore ${machine.name} as ${target}` : `Restore ${machine.name}`,
        done: mode === "new" ? `Restored ${machine.name} as ${target}` : `Restored ${machine.name}`,
        work: (jobId, onReport) => machinesApi.restore(machine.provider, machine.name, snapshot.id, how, jobId, onReport),
      }),
    );
  };
  if (key) {
    const docker = run?.report?.verdict?.summary.includes("Settings > WSL distros");
    return (
      <Frame isOpen={isOpen} onClose={close} title={made ? `Restoring as ${made}` : `Restoring ${machine.name}`}>
        {run && (
          <RunView
            run={run}
            onClose={close}
            onHide={onClose}
            actions={
              made ? (
                <Button size="sm" variant="primary" onPress={() => (close(), navigate(machineHref({ provider: machine.provider, name: made })))}>
                  Open {made}
                </Button>
              ) : docker ? (
                <Button size="sm" variant="primary" icon={Plug} onPress={() => (close(), navigate("/settings?section=wsl-distros"))}>
                  Turn On Docker
                </Button>
              ) : null
            }
          />
        )}
      </Frame>
    );
  }
  const disk = machine.diskBytes ? `, ${formatBytes(machine.diskBytes)},` : "";
  return (
    <Frame
      isOpen={isOpen}
      onClose={close}
      title={`Restore ${machine.name} from ${takenText(snapshot)}?`}
      onSubmit={restore}
      actions={
        <>
          <Button autoFocus={mode === "inPlace"} onPress={close}>
            Cancel
          </Button>
          <Button type="submit" variant={mode === "inPlace" ? "danger" : "primary"} isDisabled={!!nameError || !allowed}>
            {mode === "inPlace" ? `Replace ${machine.name}` : "Restore"}
          </Button>
        </>
      }
    >
      {snapshot.note && <p className="machine-note">“{snapshot.note}”</p>}
      {lima ? (
        <p>Lima puts {machine.name}'s disk back as it was in the snapshot. What changed since is lost.</p>
      ) : (
        <RadioGroup className="choice-list" value={mode} onChange={(v) => setMode(v as "new" | "inPlace")} aria-label="How to restore">
          <Radio value="new" className="choice" isDisabled={!canNew.available}>
            <span className="choice-mark" aria-hidden="true" />
            <span className="choice-text">
              <span className="choice-title">As a new {providerNoun[machine.provider]}</span>
              <span className="subtle">{machine.name} stays as it is, and the snapshot becomes a second distro beside it.</span>
              {!canNew.available && canNew.reason && <span className="choice-why">{canNew.reason}</span>}
            </span>
          </Radio>
          <Radio value="inPlace" className="choice" isDisabled={!canInPlace.available}>
            <span className="choice-mark" aria-hidden="true" />
            <span className="choice-text">
              <span className="choice-title">In place of {machine.name}</span>
              <span className="subtle">
                Quayside removes {machine.name}'s disk{disk} and puts the snapshot back under the same name.
              </span>
              {!canInPlace.available && canInPlace.reason && <span className="choice-why">{canInPlace.reason}</span>}
            </span>
          </Radio>
        </RadioGroup>
      )}
      {mode === "new" && !lima && (
        <TextField className="field" value={name} onChange={setName} isInvalid={!!nameError} name="restore-name" autoFocus>
          <Label className="field-label">Name</Label>
          <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={selectAll} />
          <FieldError className="field-error">{nameError}</FieldError>
        </TextField>
      )}
      {mode === "inPlace" && !lima && (
        <Tick
          label={`Keep a snapshot of ${machine.name} as it is now`}
          hint="Taken first, so you can come back to now. If the restore fails, Quayside puts it back."
          isSelected={keepCurrent}
          onChange={setKeepCurrent}
        />
      )}
    </Frame>
  );
}

// ───────────── Duplicate ─────────────

export function DuplicateDialog({ isOpen, onClose, machine, taken }: { isOpen: boolean; onClose: () => void; machine: Machine; taken: string[] }) {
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
        title: `Copy ${machine.name} into ${target}`,
        done: `Copied ${machine.name} into ${target}`,
        work: (jobId, onReport) => machinesApi.duplicate(machine.provider, machine.name, target, stop && running, jobId, onReport),
      }),
    );
  };
  if (key && to) {
    return (
      <Frame isOpen={isOpen} onClose={close} title={`Copying ${machine.name}`}>
        {run && (
          <RunView
            run={run}
            onClose={close}
            onHide={onClose}
            actions={
              <Button size="sm" variant="primary" onPress={() => (close(), navigate(machineHref({ provider: machine.provider, name: to })))}>
                Open {to}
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
      title={`Duplicate ${machine.name}?`}
      onSubmit={duplicate}
      actions={
        <>
          <Button onPress={close}>Cancel</Button>
          <Button type="submit" variant="primary" icon={Copy} isDisabled={!!error}>
            Duplicate
          </Button>
        </>
      }
    >
      <p>
        {machine.provider === "lima"
          ? `Lima clones ${machine.name}'s disk into a new instance. ${machine.name} has to be stopped first.`
          : `Quayside copies every file in ${machine.name}${machine.diskBytes ? `, ${formatBytes(machine.diskBytes)} on the drive,` : ""} into a new distro that starts as the same user.`}
      </p>
      <TextField className="field" value={name} onChange={setName} isInvalid={!!error} name="duplicate-name" autoFocus>
        <Label className="field-label">Name of the copy</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={selectAll} />
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
      {running && machine.provider === "wsl" && (
        <Tick label={`Stop ${machine.name} while it copies`} hint="Its files hold still while they're copied. Quayside starts it again after." isSelected={stop} onChange={setStop} />
      )}
    </Frame>
  );
}

// ───────────── Delete ─────────────

export function DeleteDialog({ isOpen, onClose, machine, onDeleted }: { isOpen: boolean; onClose: () => void; machine: Machine; onDeleted: () => void }) {
  const { notify } = useActivity();
  const [snapshots, setSnapshots] = useState(false);
  const [pending, setPending] = useState(false);
  const has = machine.snapshots.count > 0 && machine.provider !== "lima";
  const remove = async () => {
    setPending(true);
    try {
      await machinesApi.remove(machine.provider, machine.name, snapshots && has);
      notify({ tone: "ok", title: `Deleted ${machine.name}` }, "success");
      onClose();
      onDeleted();
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't delete ${machine.name}`, description: toEngineError(e).message }, "failure");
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
            Delete {machine.name}?
          </Heading>
          <div className="dialog-body">
            <p>
              {disk ? `Its disk, ${disk}, goes with it` : "Its disk goes with it"}, and everything on it: files, programs and settings
              {machine.provider === "lima" ? ", and Lima's snapshots of it" : ""}. This can't be undone.
            </p>
            {has && (
              <Tick
                label={`Delete its ${pluralize(machine.snapshots.count, "snapshot")} too`}
                hint={`${formatBytes(machine.snapshots.bytes)} in Quayside's data folder. Kept, they can make a new distro later.`}
                isSelected={snapshots}
                onChange={setSnapshots}
              />
            )}
          </div>
          <div className="dialog-actions">
            <Button autoFocus onPress={onClose}>
              Cancel
            </Button>
            <Button variant="danger" icon={Trash} isPending={pending} onPress={() => void remove()}>
              Delete {machine.name}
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
