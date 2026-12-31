import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Ban,
  Check,
  CopyPlus,
  Cpu,
  Folder,
  Globe,
  HardDrive,
  HeartPulse,
  Layers,
  Lock,
  MemoryStick,
  Network,
  Power,
  RefreshCcw,
  Server,
  Shield,
  SquareTerminal,
  Tag,
  Terminal,
  TriangleExclamationPoint,
  User,
  Variable,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useState, type FocusEvent, type FormEvent } from "react";
import { Checkbox, Dialog, FieldError, Heading, Input, Label, Modal, ModalOverlay, Text, TextField } from "react-aria-components";
import { useLocation, useNavigate } from "react-router";
import { supportOf, type Container, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import {
  closeContainerOp,
  opsApi,
  useOpenContainerOp,
  type CommitSpec,
  type DuplicatePlan,
  type MountMode,
  type OfferedChanges,
  type PlannedMount,
} from "../lib/containerOps";
import {
  containerNameProblem,
  duplicateChanges,
  duplicateDraft,
  duplicateProblems,
  duplicateRequest,
  keptFacts,
  offeredChanges,
  portKey,
  referenceTaken,
  settingName,
  suggestedReference,
  type DuplicateDraft,
} from "../lib/containerOpsForm";
import { useEngine } from "../lib/engine";
import { useT, type Translate } from "../lib/i18n";
import { restartPolicyLabel } from "../lib/inspect";
import { useContainers, useImages, useVolumes } from "../lib/queries";
import { validateNewReference } from "./ImageActions";
import { Banner, Button, DialogBody, Segmented, SkeletonRows } from "./ui";
import { FormDialog } from "./pageControls";

/**
 * The Rename, Duplicate and Commit dialogs (docs/specs/w1-container-ops.md), loaded the first time
 * one opens. Each is mounted only while it's open, so the lists it reads stop updating when it closes.
 */
export default function ContainerOpsDialogs() {
  const opened = useOpenContainerOp();
  if (opened?.op === "rename") return <RenameDialog key={opened.key} container={opened.container} onClose={closeContainerOp} />;
  if (opened?.op === "commit") return <CommitDialog key={opened.key} container={opened.container} onClose={closeContainerOp} />;
  if (opened?.op === "duplicate") return <DuplicateDialog key={opened.key} container={opened.container} changes={opened.changes} onClose={closeContainerOp} />;
  return null;
}

interface DialogProps {
  container: Container;
  onClose: () => void;
}

/** Selects a prefilled name on focus, so typing replaces it. */
const selectAll = (event: FocusEvent<HTMLInputElement>) => event.currentTarget.select();

function CheckRow({ label, hint, isSelected, onChange }: { label: string; hint?: string; isSelected: boolean; onChange: (value: boolean) => void }) {
  return (
    <Checkbox className="checkbox" isSelected={isSelected} onChange={onChange}>
      {({ isSelected: on }) => (
        <>
          <span className="checkbox-box" aria-hidden="true">
            {on && <Check size={12} strokeWidth={3} />}
          </span>
          <span>
            {label}
            {hint && <span className="subtle"> · {hint}</span>}
          </span>
        </>
      )}
    </Checkbox>
  );
}

function RenameDialog({ container, onClose }: DialogProps) {
  const t = useT();
  const engine = useEngine().active?.kind;
  const names = (useContainers().data ?? []).map((c) => c.name);
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const [name, setName] = useState(container.name);
  const [error, setError] = useState<string | null>(null);
  const [failure, setFailure] = useState<EngineErrorPayload | null>(null);
  const [pending, setPending] = useState(false);
  const app = container.composeProject;
  return (
    <FormDialog
      isOpen
      onOpenChange={(open) => !open && !pending && onClose()}
      title={t("containerOpsDialogs.rename.title", "Rename {{name}}", { name: container.name })}
      submitLabel={t("containerOpsDialogs.rename.submit", "Rename")}
      isPending={pending}
      onSubmit={async () => {
        const problem = containerNameProblem(name, names, container.name);
        setError(problem);
        if (problem || !engine) return false;
        const next = name.trim();
        setPending(true);
        setFailure(null);
        try {
          await opsApi.rename(engine, container.id, next);
          await queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
          // A page opened by the old name follows the container to its ID, which doesn't change.
          if (pathname === `/containers/${encodeURIComponent(container.name)}`) navigate(`/containers/${encodeURIComponent(container.id)}`, { replace: true });
          notify({ tone: "ok", title: t("containerOpsDialogs.rename.done", "Renamed {{name}} to {{next}}", { name: container.name, next }) }, "success");
          onClose();
          return true;
        } catch (e) {
          setFailure(e as EngineErrorPayload);
          return false;
        } finally {
          setPending(false);
        }
      }}
    >
      {failure && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("containerOpsDialogs.rename.failed", "Couldn't rename {{name}}", { name: container.name })}>
          {failure.message}
        </Banner>
      )}
      <p className="muted" style={{ margin: 0 }}>
        {container.state === "running" ? t("containerOpsDialogs.rename.keepsRunning", "It keeps running, with the same ID, settings and files.") : t("containerOpsDialogs.rename.keeps", "It keeps its ID, settings and files.")}
      </p>
      <TextField className="field" value={name} onChange={(v) => (setName(v), setError(null))} isInvalid={!!error} autoFocus name="container-name">
        <Label className="field-label">{t("containerOpsDialogs.rename.name", "New name")}</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={selectAll} />
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
      {app && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={t("containerOpsDialogs.rename.app.title", "Part of {{app}}", { app })} quiet>
          {t("containerOpsDialogs.rename.app.body", "{{app}} finds it by name, so starting {{app}} again makes another {{name}}.", { app, name: container.name })}
        </Banner>
      )}
    </FormDialog>
  );
}

function CommitDialog({ container, onClose }: DialogProps) {
  const t = useT();
  const { active, activeInfo } = useEngine();
  const engine = active?.kind;
  const images = useImages().data ?? [];
  const { runTask } = useActivity();
  const [reference, setReference] = useState(() => suggestedReference(container));
  const [message, setMessage] = useState("");
  const [author, setAuthor] = useState("");
  const [pause, setPause] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const details = supportOf(activeInfo, "containers.commitDetails");
  const noDetails = details?.support === "unsupported" ? details.reason : null;
  const running = container.state === "running";
  const taken = !validateNewReference(reference) && referenceTaken(images, reference);
  return (
    <FormDialog
      isOpen
      onOpenChange={(open) => !open && onClose()}
      title={t("containerOpsDialogs.commit.title", "Commit {{name}} to an Image", { name: container.name })}
      submitLabel={t("containerOpsDialogs.commit.submit", "Commit")}
      onSubmit={() => {
        const problem = validateNewReference(reference);
        setError(problem);
        if (problem || !engine) return false;
        const ref = reference.trim();
        const spec: CommitSpec = {
          reference: ref,
          message: noDetails ? null : message.trim() || null,
          author: noDetails ? null : author.trim() || null,
          pause: !noDetails && running && pause,
        };
        runTask(engine, t("containerOpsDialogs.commit.job", "Commit {{name}} to {{reference}}", { name: container.name, reference: ref }), (jobId, onOutput) => opsApi.commit(engine, container.id, spec, jobId, onOutput), {
          title: t("containerOpsDialogs.commit.done", "Committed {{name}} to {{reference}}", { name: container.name, reference: ref }),
          action: { label: t("containerOpsDialogs.commit.view", "View Image"), href: `/images/${encodeURIComponent(ref)}` },
          invalidate: ["images"],
        });
        onClose();
        return true;
      }}
    >
      <p className="muted" style={{ margin: 0 }}>
        {t("containerOpsDialogs.commit.lede", "Saves the files in {{name}} as a new image you can run, tag or push. Volumes and mounted folders stay out of it.", { name: container.name })}
      </p>
      <TextField className="field" value={reference} onChange={(v) => (setReference(v), setError(null))} isInvalid={!!error} autoFocus name="image-name">
        <Label className="field-label">{t("containerOpsDialogs.commit.reference", "Image name")}</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={selectAll} />
        {taken && (
          <Text slot="description" className="field-description">
            {t("containerOpsDialogs.commit.taken", "An image already has this name. The name moves to the new image, and the old one stays under its ID.")}
          </Text>
        )}
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
      <TextField className="field" value={message} onChange={setMessage} isDisabled={!!noDetails} name="commit-message">
        <Label className="field-label">{t("containerOpsDialogs.commit.message.label", "Message")}</Label>
        <Input className="input" placeholder={t("containerOpsDialogs.commit.message.placeholder", "What changed…")} autoComplete="off" />
      </TextField>
      <TextField className="field" value={author} onChange={setAuthor} isDisabled={!!noDetails} name="commit-author">
        <Label className="field-label">{t("containerOpsDialogs.commit.author.label", "Author")}</Label>
        <Input className="input" placeholder={t("containerOpsDialogs.commit.author.placeholder", "Name <you@example.com>…")} autoComplete="off" />
      </TextField>
      {noDetails && <p className="field-description">{noDetails}</p>}
      {running && !noDetails && (
        <CheckRow
          label={t("containerOpsDialogs.commit.pause.label", "Pause {{name}} while saving", { name: container.name })}
          hint={t("containerOpsDialogs.commit.pause.hint", "its files can't change halfway")}
          isSelected={pause}
          onChange={setPause}
        />
      )}
    </FormDialog>
  );
}

const KEPT_ICONS: Record<string, LucideIcon> = {
  image: Layers,
  env: Variable,
  labels: Tag,
  entrypoint: SquareTerminal,
  command: SquareTerminal,
  user: User,
  workdir: Folder,
  hostname: Server,
  terminal: Terminal,
  health: HeartPulse,
  restart: RefreshCcw,
  limits: Cpu,
  networks: Network,
  dns: Globe,
  hosts: Globe,
  capabilities: Shield,
  runtime: Cpu,
  init: Power,
  privileged: Shield,
  readOnly: Lock,
};

const modes = (t: Translate): { id: MountMode; label: string }[] => [
  { id: "share", label: t("containerOpsDialogs.mount.mode.share", "Share") },
  { id: "copy", label: t("containerOpsDialogs.mount.mode.copy", "Copy") },
  { id: "empty", label: t("containerOpsDialogs.mount.mode.empty", "Empty") },
];

function DuplicateDialog({ container, changes, onClose }: DialogProps & { changes?: OfferedChanges }) {
  const t = useT();
  const engine = useEngine().active?.kind;
  const { runTask } = useActivity();
  const containers = useContainers().data ?? [];
  const volumes = useVolumes().data ?? [];
  const plan = useQuery({
    queryKey: [engine, "duplicate-plan", container.id],
    queryFn: () => opsApi.duplicatePlan(engine!, container.id),
    enabled: !!engine,
    staleTime: Infinity,
    gcTime: 0,
    retry: false,
  });
  const [draft, setDraft] = useState<DuplicateDraft | null>(null);
  useEffect(() => {
    if (plan.data) setDraft((current) => current ?? duplicateDraft(plan.data, offeredChanges(changes?.ids ?? [])));
  }, [plan.data, changes]);
  const ready = plan.data && draft ? { plan: plan.data, draft } : null;
  const problems = ready
    ? duplicateProblems(
        ready.plan,
        ready.draft,
        containers.map((c) => c.name),
        volumes.map((v) => v.name),
      )
    : {};

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!ready || !engine || Object.keys(problems).length) return;
    const request = duplicateRequest(ready.plan, ready.draft);
    runTask(engine, t("containerOpsDialogs.duplicate.job", "Duplicate {{name}}", { name: ready.plan.source }), (jobId, onOutput) => opsApi.duplicate(engine, container.id, request, jobId, onOutput), {
      title: t("containerOpsDialogs.duplicate.done", "Duplicated {{name}} as {{copy}}", { name: ready.plan.source, copy: request.name }),
      action: { label: t("containerOpsDialogs.duplicate.view", "View Container"), href: `/containers/${encodeURIComponent(request.name)}` },
      invalidate: ["containers", "volumes"],
    });
    onClose();
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form className="run-form ops-duplicate" onSubmit={submit} noValidate>
            <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {t("containerOpsDialogs.duplicate.title", "Duplicate {{name}}", { name: container.name })}
              </Heading>
              <p className="muted mono" translate="no">
                {plan.data?.image ?? container.image}
              </p>
            </div>
            <DialogBody>
            {plan.isError && (
              <Banner tone="danger" icon={TriangleExclamationPoint} title={t("containerOpsDialogs.duplicate.readFailed", "Couldn't read {{name}}'s settings", { name: container.name })}>
                {(plan.error as unknown as EngineErrorPayload).message}
              </Banner>
            )}
            {plan.isPending && <SkeletonRows rows={3} label={t("containerOpsDialogs.duplicate.reading", "Reading {{name}}'s settings", { name: container.name })} />}
            {ready && (
              <DuplicateForm
                plan={ready.plan}
                draft={ready.draft}
                offered={changes}
                problems={problems}
                onChange={(patch) => setDraft((current) => (current ? { ...current, ...patch } : current))}
              />
            )}
            </DialogBody>
            <div className="dialog-actions">
              <Button onPress={onClose}>{t("containerOpsDialogs.duplicate.cancel", "Cancel")}</Button>
              <Button type="submit" variant="primary" icon={CopyPlus} isDisabled={!ready}>
                {t("containerOpsDialogs.duplicate.submit", "Duplicate")}
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function DuplicateForm({
  plan,
  draft,
  offered,
  problems,
  onChange,
}: {
  plan: DuplicatePlan;
  draft: DuplicateDraft;
  /** Duplicate with This Changed: what a Portability finding asked the copy to have. */
  offered?: OfferedChanges;
  problems: Record<string, string>;
  onChange: (patch: Partial<DuplicateDraft>) => void;
}) {
  const t = useT();
  const changes = duplicateChanges(draft.changes);
  // The image is under the title already, and what the copy leaves out or changes is under Changed.
  const facts = keptFacts(plan).filter((f) => f.key !== "image" && !changes.drop.includes(f.key) && !(changes.restart && f.key === "restart"));
  const copy = draft.name.trim() || t("containerOpsDialogs.duplicate.theCopy", "The copy");
  return (
    <>
      <TextField className="field" value={draft.name} onChange={(name) => onChange({ name })} isInvalid={!!problems.name} autoFocus name="copy-name">
        <Label className="field-label">{t("containerOpsDialogs.duplicate.name", "Name")}</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" onFocus={selectAll} />
        <FieldError className="field-error">{problems.name}</FieldError>
      </TextField>

      {offered && <ChangesField plan={plan} offered={offered} chosen={draft.changes} onChange={(next) => onChange({ changes: next })} />}

      {plan.ports.length > 0 && (
        <fieldset className="run-section">
          <legend className="field-label">{t("containerOpsDialogs.ports.legend", "Ports")}</legend>
          <Text className="field-description">{t("containerOpsDialogs.ports.hint", "Each keeps its address and moves to a free host port. Leave one empty for any free port.")}</Text>
          <ul className="ops-ports">
            {plan.ports.map((p) => {
              const key = portKey(p);
              const problem = problems[key];
              const address = changes.loopback ? "127.0.0.1" : p.hostIp && p.hostIp !== "0.0.0.0" && p.hostIp !== "::" ? p.hostIp : null;
              return (
                <li key={key} className="ops-port">
                  <span className="ops-port-host">
                    {address && (
                      <span className="mono subtle" translate="no">
                        {address}:
                      </span>
                    )}
                    <Input
                      className="input mono"
                      aria-label={t("containerOpsDialogs.ports.host", "Host port for {{port}}", { port: key })}
                      inputMode="numeric"
                      placeholder={t("containerOpsDialogs.ports.any", "Any…")}
                      value={draft.ports[key] ?? ""}
                      onChange={(e) => onChange({ ports: { ...draft.ports, [key]: e.target.value } })}
                      aria-invalid={!!problem || undefined}
                      aria-describedby={problem ? `ops-port-${key}` : undefined}
                    />
                  </span>
                  <span className="subtle" aria-hidden="true">
                    →
                  </span>
                  <span className="mono" translate="no">
                    {key}
                  </span>
                  <span className="subtle ops-port-was">
                    {p.hostPort ? t("containerOpsDialogs.ports.was", "{{name}} has {{port}}", { name: plan.source, port: String(p.hostPort) }) : t("containerOpsDialogs.ports.picked", "Picked by the engine")}
                  </span>
                  {problem && (
                    <p className="field-error ops-port-problem" id={`ops-port-${key}`} role="alert">
                      {problem}
                    </p>
                  )}
                </li>
              );
            })}
          </ul>
        </fieldset>
      )}

      {plan.mounts.length > 0 && (
        <fieldset className="run-section">
          <legend className="field-label">{t("containerOpsDialogs.mounts.legend", "Volumes and folders")}</legend>
          <ul className="ops-mounts">
            {plan.mounts.map((m) => (
              <MountRow
                key={m.target}
                mount={m}
                plan={plan}
                copy={copy}
                choice={draft.volumes[m.target]}
                problem={problems[`volume:${m.target}`]}
                onChoose={(choice) => onChange({ volumes: { ...draft.volumes, [m.target]: choice } })}
              />
            ))}
          </ul>
        </fieldset>
      )}

      {facts.length > 0 && (
        <section className="ops-kept" aria-labelledby="ops-kept-title">
          <h3 id="ops-kept-title" className="field-label">
            {t("containerOpsDialogs.kept.title", "Comes along")}
          </h3>
          <dl className="ops-kept-list">
            {facts.map((f) => {
              const Icon = KEPT_ICONS[f.key] ?? Layers;
              return (
                <div key={f.key} className="ops-kept-item" data-wide={f.value.length > 36 || undefined}>
                  <dt>
                    <Icon size={14} aria-hidden="true" />
                    {f.label}
                  </dt>
                  <dd className="mono truncate" translate="no" title={f.value}>
                    {f.value}
                  </dd>
                </div>
              );
            })}
          </dl>
        </section>
      )}

      {plan.leftOut.length > 0 && (
        <section className="ops-left-out" aria-labelledby="ops-left-out-title">
          <h3 id="ops-left-out-title" className="field-label">
            {t("containerOpsDialogs.leftOut.title", "Left out")}
          </h3>
          <ul>
            {plan.leftOut.map((line) => (
              <li key={line}>
                <Ban size={14} aria-hidden="true" />
                <span>{line}</span>
              </li>
            ))}
          </ul>
        </section>
      )}

      <CheckRow
        label={t("containerOpsDialogs.duplicate.start.label", "Start it after creating it")}
        hint={plan.running ? t("containerOpsDialogs.duplicate.start.running", "{{name}} is running", { name: plan.source }) : t("containerOpsDialogs.duplicate.start.stopped", "{{name}} is stopped", { name: plan.source })}
        isSelected={draft.start}
        onChange={(start) => onChange({ start })}
      />
    </>
  );
}

/**
 * Duplicate with This Changed: each change a container's Portability finding asked of the copy, on
 * by default. Clearing one copies that setting as it is.
 */
function ChangesField({ plan, offered, chosen, onChange }: { plan: DuplicatePlan; offered: OfferedChanges; chosen: string[]; onChange: (next: string[]) => void }) {
  const t = useT();
  const ids = offeredChanges(offered.ids);
  if (!ids.length) return null;
  const was = plan.kept.find((k) => k.key === "restart")?.value ?? "no";
  const describe = (id: string): { label: string; hint?: string } => {
    const at = id.indexOf(":");
    const value = at < 0 ? "" : id.slice(at + 1);
    if (id === "loopback") return { label: t("containerOps.duplicate.change.loopback", "Publish its ports on 127.0.0.1 only") };
    if (id.startsWith("drop:")) return { label: t("containerOps.duplicate.change.drop", "Leave out {{setting}}", { setting: settingName(value) }) };
    return {
      label: t("containerOps.duplicate.change.restart", "Restart policy: {{policy}}", { policy: restartPolicyLabel[value] ?? value }),
      hint: t("containerOps.duplicate.change.restartWas", "{{name}} has {{policy}}", { name: plan.source, policy: restartPolicyLabel[was] ?? was }),
    };
  };
  return (
    <div role="group" className="ops-changes" aria-labelledby="ops-changes-title">
      <h3 id="ops-changes-title" className="field-label">
        {t("containerOps.duplicate.changes.title", "Changed for {{engine}}", { engine: offered.for })}
      </h3>
      <p className="field-description">
        {t("containerOps.duplicate.changes.hint", "Portability found these keep {{name}} from running as it is on {{engine}}. Clear one to copy that setting as it is.", {
          name: plan.source,
          engine: offered.for,
        })}
      </p>
      <div className="ops-changes-list">
        {ids.map((id) => {
          const { label, hint } = describe(id);
          return <CheckRow key={id} label={label} hint={hint} isSelected={chosen.includes(id)} onChange={(on) => onChange(on ? [...chosen, id] : chosen.filter((c) => c !== id))} />;
        })}
      </div>
    </div>
  );
}

function MountRow({
  mount,
  plan,
  copy,
  choice,
  problem,
  onChoose,
}: {
  mount: PlannedMount;
  plan: DuplicatePlan;
  copy: string;
  choice: { mode: MountMode; name: string } | undefined;
  problem: string | undefined;
  onChoose: (choice: { mode: MountMode; name: string }) => void;
}) {
  const t = useT();
  const Icon = mount.kind === "bind" ? Folder : mount.kind === "tmpfs" ? MemoryStick : HardDrive;
  const source =
    mount.kind === "volume" || mount.kind === "bind" ? (
      <span className="mono ops-mount-source truncate" translate="no" title={mount.source}>
        {mount.source}
      </span>
    ) : (
      <span className="subtle ops-mount-source">{mount.kind === "tmpfs" ? t("containerOpsDialogs.mount.tmpfs", "Memory, starts empty") : t("containerOpsDialogs.mount.anonymous", "A new volume of its own, empty")}</span>
    );
  return (
    <li className="ops-mount">
      <Icon className="ops-mount-icon" size={16} aria-hidden="true" />
      <span className="ops-mount-what">
        <span className="mono ops-mount-target" translate="no">
          {mount.target}
        </span>
        {source}
      </span>
      {mount.kind === "volume" && choice ? (
        <Segmented<MountMode> label={t("containerOpsDialogs.mount.how", "How {{copy}} gets {{source}}", { copy, source: mount.source })} value={choice.mode} options={modes(t)} onChange={(mode) => onChoose({ ...choice, mode })} />
      ) : (
        <span className="subtle ops-mount-mode">
          {mount.kind === "bind" ? (mount.readOnly ? t("containerOpsDialogs.mount.sharedReadOnly", "Shared, read-only") : t("containerOpsDialogs.mount.shared", "Shared")) : t("containerOpsDialogs.mount.new", "New")}
        </span>
      )}
      {mount.kind === "volume" && choice?.mode === "share" && !mount.readOnly && plan.running && (
        <p className="ops-note" data-tone="warn">
          <TriangleExclamationPoint size={14} aria-hidden="true" />
          <span>{t("containerOpsDialogs.mount.shareWarning", "Both containers write to it. For a database, choose Copy or Empty.")}</span>
        </p>
      )}
      {mount.kind === "volume" && choice && choice.mode !== "share" && (
        <TextField className="field ops-mount-name" value={choice.name} onChange={(name) => onChoose({ ...choice, name })} isInvalid={!!problem} name={`volume-${mount.target}`}>
          <Label className="field-label-sm">
            {choice.mode === "copy" ? t("containerOpsDialogs.mount.copyName", "New volume, a copy of {{source}}", { source: mount.source }) : t("containerOpsDialogs.mount.emptyName", "New empty volume")}
          </Label>
          <Input className="input mono" spellCheck={false} autoComplete="off" />
          <FieldError className="field-error">{problem}</FieldError>
        </TextField>
      )}
    </li>
  );
}
