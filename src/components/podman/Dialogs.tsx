import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  ArrowRight,
  Ban,
  Check,
  Copy,
  Download,
  Eye,
  EyeOff,
  FileCode,
  FolderOpen,
  Group,
  HardDrive,
  Info,
  KeyRound,
  Network,
  Play,
  Plug,
  Plus,
  Save,
  ServerCog,
  ShieldExclamationPoint,
  TriangleExclamationPoint,
  type LucideIcon,
} from "lucide-react";
import { useId, useMemo, useState, type FormEvent, type ReactNode } from "react";
import {
  Checkbox,
  CheckboxGroup,
  Dialog,
  FieldError,
  Heading,
  Input,
  Label,
  Modal,
  ModalOverlay,
  Radio,
  RadioGroup,
  Text,
  TextArea,
  TextField,
} from "react-aria-components";
import type { Container, EngineErrorPayload, EngineKind } from "../../lib/api";
import { useActivity } from "../../lib/activity";
import { useSettled } from "../../lib/endpoints";
import { useEngine } from "../../lib/engine";
import { formatBytes } from "../../lib/format";
import { T, useT } from "../../lib/i18n";
import {
  EXAMPLE_YAML,
  looksInfra,
  nameProblem,
  planCounts,
  podOf,
  podmanApi,
  podmanSupport,
  SECRET_MAX,
  startsWhen,
  usePods,
  useQuadletStatus,
  useSecrets,
  YAML_MAX,
  type KubePlan,
  type PodPlan,
  type QuadletHost,
  type UnitPreview,
} from "../../lib/podman";
import { closePodmanDialog, useOpenPodmanDialog } from "../../lib/podmanOpen";
import { useContainers } from "../../lib/queries";
import { useUi } from "../../lib/ui";
import { CodeView, textHash } from "../FilePreview";
import { containerLamp, Lamp } from "../status";
import { Banner, Button, cx, DialogBody, type DialogSize, IconButton, modalClass, Segmented, SkeletonRows } from "../ui";
import { FormDialog } from "../pageControls";

/**
 * Podman's dialogs (docs/specs/w2-podman-extras.md), loaded the first time one opens. Each reads
 * what it needs only while it's open, says what will change before anything does, and runs the
 * change as a job in Activity.
 */
export default function PodmanDialogs() {
  const opened = useOpenPodmanDialog();
  const engine = useEngine().active?.kind;
  if (!opened || !engine) return null;
  const close = closePodmanDialog;
  switch (opened.kind) {
    case "play":
      return <PlayDialog key={opened.key} engine={engine} initial={opened.yaml} onClose={close} />;
    case "generate":
      return <GenerateDialog key={opened.key} engine={engine} names={opened.names} title={opened.title} onClose={close} />;
    case "createPod":
      return <CreatePodDialog key={opened.key} engine={engine} initial={opened.containers} onClose={close} />;
    case "secret":
      return <SecretDialog key={opened.key} engine={engine} onClose={close} />;
    case "quadlet":
      return <QuadletDialog key={opened.key} engine={engine} initial={opened.container} onClose={close} />;
    case "checkpoint":
      return <CheckpointDialog key={opened.key} engine={engine} container={opened.container} onClose={close} />;
    case "restore":
      return <RestoreDialog key={opened.key} engine={engine} container={opened.container} onClose={close} />;
  }
}

interface Props {
  engine: EngineKind;
  onClose: () => void;
}

const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;
const safeFileName = (name: string) => name.replace(/[\\/:*?"<>|]+/g, "-");
const errorOf = (e: unknown) => e as EngineErrorPayload;

function CheckRow({ label, hint, isSelected, isDisabled, onChange }: { label: string; hint?: string; isSelected: boolean; isDisabled?: boolean; onChange: (value: boolean) => void }) {
  return (
    <Checkbox className="checkbox" isSelected={isSelected} isDisabled={isDisabled} onChange={onChange}>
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

/** `→` for sight, "to" for a screen reader, between a host port and the port it goes to. */
function To() {
  const t = useT();
  return (
    <>
      <span aria-hidden="true"> → </span>
      <span className="visually-hidden"> {t("podmanDialogs.ports.to", "to")} </span>
    </>
  );
}

/** One line of what a dialog is about to do, with its glyph. */
function Step({ icon: Icon, tone, children }: { icon: LucideIcon; tone?: "warn" | "danger"; children: ReactNode }) {
  return (
    <li className="podman-step" data-tone={tone}>
      <Icon size={14} aria-hidden="true" />
      <span>{children}</span>
    </li>
  );
}

function Problems({ title, list }: { title: string; list: string[] }) {
  if (list.length === 0) return null;
  return (
    <Banner tone="danger" icon={TriangleExclamationPoint} title={title}>
      {list.length === 1 ? (
        list[0]
      ) : (
        <ul className="podman-problems">
          {list.map((p) => (
            <li key={p}>{p}</li>
          ))}
        </ul>
      )}
    </Banner>
  );
}

/** A dialog whose buttons stay in view while its body scrolls: wide, or full for YAML. */
function WideDialog({ title, sub, onClose, onSubmit, children, actions, className, size = "wide" }: { title: string; sub?: ReactNode; onClose: () => void; onSubmit: (e: FormEvent) => void; children: ReactNode; actions: ReactNode; className?: string; size?: DialogSize }) {
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className={cx(modalClass(size), className)}>
        <Dialog className="dialog">
          <form className="run-form podman-form" onSubmit={onSubmit} noValidate>
            <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {title}
              </Heading>
              {sub && <p className="muted podman-sub">{sub}</p>}
            </div>
            <DialogBody>{children}</DialogBody>
            <div className="dialog-actions">{actions}</div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

// ───────────── Play Kubernetes YAML ─────────────

function PlayDialog({ engine, initial, onClose }: Props & { initial?: string }) {
  const t = useT();
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();
  const [yaml, setYaml] = useState(initial ?? "");
  const [file, setFile] = useState<string | null>(null);
  const [replace, setReplace] = useState(false);
  const [start, setStart] = useState(true);
  const [readError, setReadError] = useState<string | null>(null);
  const settled = useSettled(yaml, 500);
  const tooBig = settled.length > YAML_MAX;
  const plan = useQuery({
    queryKey: [engine, "kube-plan", replace, settled.length, textHash(settled)],
    queryFn: () => podmanApi.kubePlan(engine, settled, replace),
    enabled: settled.trim().length > 0 && !tooBig,
    retry: false,
    staleTime: 10_000,
    gcTime: 0,
    placeholderData: keepPreviousData,
  });
  const current = plan.data && !plan.isPlaceholderData && settled === yaml && !tooBig ? plan.data : null;
  const makes = current ? current.pods.length + current.volumes.length + current.secrets.length > 0 : false;
  const ready = !!current && current.problems.length === 0 && makes;

  const openFile = async () => {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const path = await open({ title: t("podmanDialogs.play.openTitle", "Open Kubernetes YAML"), filters: [{ name: t("podmanDialogs.common.yamlFilter", "Kubernetes YAML"), extensions: ["yaml", "yml", "json"] }] });
    if (typeof path !== "string") return;
    try {
      setYaml(await podmanApi.kubeRead(path));
      setFile(path);
      setReadError(null);
    } catch (e) {
      setReadError(errorOf(e).message);
    }
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!ready || !current) return;
    const names = current.pods.map((p) => p.name);
    const request = { yaml, replace, start };
    const task = names.length === 1 ? t("podmanDialogs.play.task", "Play {{pod}}", { pod: names[0] }) : t("podmanDialogs.play.title", "Play Kubernetes YAML");
    runTask(engine, task, (jobId, onOutput) => podmanApi.kubePlay(engine, request, jobId, onOutput), {
      title:
        names.length === 1
          ? t("podmanDialogs.play.done.pod", "Played {{pod}}", { pod: names[0] })
          : names.length
            ? t("podmanDialogs.play.done.pods", { one: "Played {{count}} pod", other: "Played {{count}} pods" }, { count: names.length })
            : t("podmanDialogs.play.done.yaml", "Played the Kubernetes YAML"),
      action:
        names.length === 1
          ? { label: t("podmanDialogs.common.viewPod", "View Pod"), href: `/pods/${encodeURIComponent(names[0])}` }
          : { label: t("podmanDialogs.play.viewPods", "View Pods"), href: "/pods" },
      invalidate: ["pods", "containers", "volumes", "secrets", "images", "timeline"],
    });
    setActivityOpen(true);
    onClose();
  };

  return (
    <WideDialog
      title={t("podmanDialogs.play.title", "Play Kubernetes YAML")}
      className="podman-play"
      size="full"
      sub={t(
        "podmanDialogs.play.description",
        "Podman runs Pods, Deployments, DaemonSets and Jobs as pods, with the volumes, ConfigMaps and Secrets they use. Quayside reads the YAML first and says what it makes; nothing runs until you press Play.",
      )}
      onClose={onClose}
      onSubmit={submit}
      actions={
        <>
          <Button onPress={onClose}>{t("podmanDialogs.common.cancel", "Cancel")}</Button>
          <Button type="submit" variant="primary" icon={Play} isDisabled={!ready}>
            {t("podmanDialogs.play.submit", "Play")}
          </Button>
        </>
      }
    >
      <div className="podman-bar">
        <Button size="sm" icon={FolderOpen} onPress={() => void openFile()}>
          {t("podmanDialogs.play.openFile", "Open File…")}
        </Button>
        {!yaml.trim() && (
          <Button size="sm" variant="quiet" icon={FileCode} onPress={() => setYaml(EXAMPLE_YAML)}>
            {t("podmanDialogs.play.useExample", "Use an Example")}
          </Button>
        )}
        {file && (
          <span className="subtle mono truncate podman-file" title={file} translate="no">
            {fileName(file)}
          </span>
        )}
      </div>
      {readError && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("podmanDialogs.play.openFailed", "Couldn't open the file")}>
          {readError}
        </Banner>
      )}
      <TextField className="field podman-yaml" value={yaml} onChange={setYaml} isInvalid={tooBig} autoFocus>
        {/* i18n-ignore: a format's name, the same in every language */}
        <Label className="field-label">YAML</Label>
        {/* i18n-ignore: example YAML */}
        <TextArea className="input mono" spellCheck={false} rows={10} placeholder="apiVersion: v1&#10;kind: Pod&#10;…" />
        <FieldError className="field-error">{t("podmanDialogs.play.tooBig", "Quayside plays YAML of 1 MB or less.")}</FieldError>
      </TextField>
      <PlayPlan plan={plan.data} pending={plan.isFetching || settled !== yaml} error={plan.error} empty={!yaml.trim()} replace={replace} />
      <div className="podman-checks">
        <CheckRow
          label={t("podmanDialogs.play.replace.label", "Replace pods that already exist")}
          hint={t("podmanDialogs.play.replace.hint", "Removes them first, then makes them again")}
          isSelected={replace}
          onChange={setReplace}
        />
        <CheckRow label={t("podmanDialogs.play.start.label", "Start the pods once they're made")} isSelected={start} onChange={setStart} />
      </div>
    </WideDialog>
  );
}

function PlayPlan({ plan, pending, error, empty, replace }: { plan: KubePlan | undefined; pending: boolean; error: EngineErrorPayload | null; empty: boolean; replace: boolean }) {
  const t = useT();
  const titleId = useId();
  if (empty) return <p className="subtle podman-hint">{t("podmanDialogs.play.plan.empty", "Paste YAML, open a file or use the example. What it makes shows here as you type.")}</p>;
  if (error && !pending) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("podmanDialogs.play.plan.readFailed", "Couldn't read the YAML")}>
        {error.message}
      </Banner>
    );
  }
  if (!plan) return <SkeletonRows rows={2} label={t("podmanDialogs.play.plan.reading", "Reading the YAML")} />;
  const counts = planCounts(plan);
  const pods = t("podmanDialogs.play.plan.count.pods", { one: "{{count}} pod", other: "{{count}} pods" }, { count: counts.pods });
  const containers = t("podmanDialogs.play.plan.count.containers", { one: "{{count}} container", other: "{{count}} containers" }, { count: counts.containers });
  const volumes = t("podmanDialogs.play.plan.count.volumes", { one: "{{count}} volume", other: "{{count}} volumes" }, { count: counts.volumes });
  const summary =
    counts.pods && counts.volumes
      ? t("podmanDialogs.play.plan.summary.podsAndVolumes", "Makes {{pods}} with {{containers}} and {{volumes}}.", { pods, containers, volumes })
      : counts.pods
        ? t("podmanDialogs.play.plan.summary.pods", "Makes {{pods}} with {{containers}}.", { pods, containers })
        : counts.volumes
          ? t("podmanDialogs.play.plan.summary.volumes", "Makes {{volumes}}.", { volumes })
          : null;
  return (
    <section className="podman-plan" aria-labelledby={titleId} aria-busy={pending || undefined} data-stale={pending || undefined}>
      <h3 id={titleId} className="field-label">
        {t("podmanDialogs.play.plan.title", "What it makes")}
      </h3>
      <Problems title={t("podmanDialogs.play.plan.problems", "Podman can't play this yet")} list={plan.problems} />
      {summary && <p className="podman-summary">{summary}</p>}
      <ul className="podman-pods">
        {plan.pods.map((p) => (
          <li key={p.name} className="podman-pod">
            <div className="podman-pod-head">
              <Group size={14} aria-hidden="true" />
              <span className="mono podman-pod-name" translate="no">
                {p.name}
              </span>
              <span className="subtle">{t("podmanDialogs.play.plan.from", "from {{kind}} {{source}}", { kind: p.kind, source: p.source })}</span>
              {p.exists && (
                <span className="tag" data-tone="warn">
                  {replace ? t("podmanDialogs.play.plan.replaces", "Replaces the one that exists") : t("podmanDialogs.play.plan.exists", "Exists")}
                </span>
              )}
            </div>
            <ul className="podman-pod-members">
              {p.containers.map((c) => (
                <li key={c.name}>
                  <span className="mono" translate="no">
                    {c.name}
                  </span>
                  <span className="subtle mono truncate" translate="no" title={c.image}>
                    {c.image}
                  </span>
                  {c.init && <span className="tag">{t("podmanDialogs.play.plan.init", "Runs first")}</span>}
                </li>
              ))}
            </ul>
            {p.ports.length > 0 && (
              <ul className="podman-ports" aria-label={t("podmanDialogs.play.plan.ports", "Ports {{pod}} publishes", { pod: p.name })}>
                {p.ports.map((port) => (
                  <li key={`${port.hostPort}/${port.protocol}`} className="tag" data-tone={port.takenBy ? "warn" : undefined}>
                    {port.hostIp && port.hostIp !== "0.0.0.0" && port.hostIp !== "::" ? `${port.hostIp}:` : ""}
                    {port.hostPort}
                    <To />
                    {port.containerPort}/{port.protocol}
                    {port.takenBy ? ` · ${t("podmanDialogs.play.plan.portTaken", "{{container}} has it", { container: port.takenBy })}` : ""}
                  </li>
                ))}
              </ul>
            )}
          </li>
        ))}
      </ul>
      <ul className="podman-steps">
        {plan.volumes.map((v) => (
          <Step key={`v-${v.name}`} icon={HardDrive}>
            {v.exists ? (
              <T id="podmanDialogs.play.plan.step.volumeUses" message="Uses the volume {{name}}" values={{ name: <span className="mono">{v.name}</span> }} />
            ) : (
              <T id="podmanDialogs.play.plan.step.volumeCreates" message="Creates the volume {{name}}" values={{ name: <span className="mono">{v.name}</span> }} />
            )}
          </Step>
        ))}
        {plan.secrets.map((s) => (
          <Step key={`s-${s.name}`} icon={KeyRound} tone={s.exists && !replace ? "danger" : undefined}>
            {!s.exists ? (
              <T id="podmanDialogs.play.plan.step.secretMakes" message="Makes the secret {{name}}" values={{ name: <span className="mono">{s.name}</span> }} />
            ) : replace ? (
              <T id="podmanDialogs.play.plan.step.secretReplaces" message="Replaces the secret {{name}}" values={{ name: <span className="mono">{s.name}</span> }} />
            ) : (
              <T id="podmanDialogs.play.plan.step.secretExists" message="Makes the secret {{name}}, which exists" values={{ name: <span className="mono">{s.name}</span> }} />
            )}
          </Step>
        ))}
        {plan.configMaps.length > 0 && (
          <Step icon={FileCode}>
            <T
              id="podmanDialogs.play.plan.step.configMaps"
              message={{ one: "Gives the containers the ConfigMap {{names}}", other: "Gives the containers the ConfigMaps {{names}}" }}
              values={{ count: plan.configMaps.length, names: <span className="mono">{plan.configMaps.join(", ")}</span> }}
            />
          </Step>
        )}
        {plan.pulls.length > 0 && (
          <Step icon={Download}>
            <T id="podmanDialogs.play.plan.step.pulls" message="Pulls {{images}}" values={{ images: <span className="mono">{plan.pulls.join(", ")}</span> }} />
          </Step>
        )}
        {plan.warnings.map((w) => (
          <Step key={w} icon={TriangleExclamationPoint} tone="warn">
            {w}
          </Step>
        ))}
        {plan.host.map((h) => (
          <Step key={`h-${h}`} icon={ShieldExclamationPoint} tone="warn">
            {h}
          </Step>
        ))}
        {plan.skipped.map((s) => (
          <Step key={s} icon={Ban}>
            {s}
          </Step>
        ))}
      </ul>
    </section>
  );
}

// ───────────── Generate Kubernetes YAML ─────────────

function GenerateDialog({ engine, names, title, onClose }: Props & { names: string[]; title: string }) {
  const t = useT();
  const { notify } = useActivity();
  const [kind, setKind] = useState<"pod" | "deployment">("pod");
  const [service, setService] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const request = useMemo(() => ({ names, service, kind }), [names, service, kind]);
  const yaml = useQuery({ queryKey: [engine, "kube-generate", request], queryFn: () => podmanApi.kubeGenerate(engine, request), retry: false, staleTime: 0, gcTime: 0 });

  const copy = async () => {
    if (!yaml.data) return;
    await navigator.clipboard.writeText(yaml.data);
    notify({ tone: "ok", title: t("podmanDialogs.generate.copied", "Copied the Kubernetes YAML") }, "info");
  };
  const save = async () => {
    const { save: ask } = await import("@tauri-apps/plugin-dialog");
    const chosen = await ask({
      title: t("podmanDialogs.generate.saveTitle", "Save {{name}}'s Kubernetes YAML", { name: title }),
      defaultPath: `${safeFileName(title)}.yaml`,
      filters: [{ name: t("podmanDialogs.common.yamlFilter", "Kubernetes YAML"), extensions: ["yaml", "yml"] }],
    });
    if (!chosen) return;
    const path = /\.ya?ml$/i.test(chosen) ? chosen : `${chosen}.yaml`;
    try {
      const bytes = await podmanApi.kubeSave(engine, request, path);
      setSaveError(null);
      notify(
        {
          tone: "ok",
          title: t("podmanDialogs.generate.saved", "Saved {{file}}", { file: fileName(path) }),
          description: formatBytes(bytes),
          action: { label: t("podmanDialogs.common.showInFolder", "Show in Folder"), run: () => void revealItemInDir(path) },
        },
        "success",
      );
    } catch (e) {
      setSaveError(errorOf(e).message);
    }
  };

  return (
    <WideDialog
      title={t("podmanDialogs.generate.title", "Kubernetes YAML for {{name}}", { name: title })}
      // i18n-ignore: a command
      sub={t("podmanDialogs.generate.description", "What {{command}} writes, to keep, share or play on another computer or a cluster.", { command: "podman kube generate" })}
      className="podman-generate"
      size="full"
      onClose={onClose}
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
      actions={
        <>
          <Button onPress={onClose}>{t("podmanDialogs.common.close", "Close")}</Button>
          <Button icon={Copy} isDisabled={!yaml.data} onPress={() => void copy()}>
            {t("podmanDialogs.generate.copy", "Copy")}
          </Button>
          <Button type="submit" variant="primary" icon={Save} isDisabled={!yaml.data}>
            {t("podmanDialogs.generate.save", "Save…")}
          </Button>
        </>
      }
    >
      <div className="podman-bar">
        <Segmented
          label={t("podmanDialogs.generate.kind.label", "Write it as")}
          value={kind}
          onChange={setKind}
          options={[
            // i18n-ignore-start: Kubernetes kinds, named as the YAML names them
            { id: "pod", label: "Pod" },
            { id: "deployment", label: "Deployment" },
            // i18n-ignore-end
          ]}
        />
        <CheckRow label={t("podmanDialogs.generate.service.label", "Add a Service for its ports")} isSelected={service} onChange={setService} />
      </div>
      {saveError && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("podmanDialogs.generate.saveFailed", "Couldn't save the YAML")}>
          {saveError}
        </Banner>
      )}
      {yaml.isPending ? (
        <SkeletonRows rows={6} label={t("podmanDialogs.generate.writing", "Writing the YAML")} />
      ) : yaml.error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("podmanDialogs.generate.failed", "Couldn't write YAML for {{name}}", { name: title })}
          actions={
            <Button size="sm" onPress={() => void yaml.refetch()}>
              {t("podmanDialogs.generate.retry", "Try Again")}
            </Button>
          }
        >
          {yaml.error.message}
        </Banner>
      ) : (
        <div className="podman-code" role="region" aria-label={t("podmanDialogs.generate.title", "Kubernetes YAML for {{name}}", { name: title })} tabIndex={0}>
          <CodeView text={yaml.data} lang="yaml" />
        </div>
      )}
      <p className="field-description">{t("podmanDialogs.generate.envWarning", "Environment variables come along with their values, so read it before you share it.")}</p>
    </WideDialog>
  );
}

// ───────────── Create a pod ─────────────

function CreatePodDialog({ engine, initial, onClose }: Props & { initial?: string[] }) {
  const t = useT();
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();
  const containers = useContainers().data;
  const pods = usePods().data;
  const [typed, setTyped] = useState<string | null>(null);
  const [picked, setPicked] = useState<string[]>(initial ?? []);
  const [submitted, setSubmitted] = useState(false);
  const eligible = useMemo(
    () => (containers ?? []).filter((c) => !looksInfra(c) && !podOf(pods, c) && !/-before-(pod|quadlet)(-\d+)?$/.test(c.name)),
    [containers, pods],
  );
  const chosen = eligible.filter((c) => picked.includes(c.id));
  const suggestion = chosen[0] ? (chosen.every((c) => c.composeProject && c.composeProject === chosen[0].composeProject) ? `${chosen[0].composeProject}-pod` : `${chosen[0].name}-pod`) : "";
  // The suggestion follows the containers until a name is typed, in the same render as a pick, so
  // typing never lands on a suggestion that arrives a moment later.
  const name = typed ?? suggestion;
  const problem = nameProblem(name, "pod", (pods ?? []).map((p) => p.name));
  const settledName = useSettled(name.trim(), 400);
  const plan = useQuery({
    queryKey: [engine, "pod-plan", settledName, picked],
    queryFn: () => podmanApi.podPlan(engine, { name: settledName, containers: picked }),
    enabled: picked.length > 0 && !nameProblem(settledName, "pod"),
    retry: false,
    gcTime: 0,
    placeholderData: keepPreviousData,
  });
  const current = plan.data && !plan.isPlaceholderData && settledName === name.trim() ? plan.data : null;
  const ready = !!current && current.problems.length === 0 && !problem;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    setSubmitted(true);
    if (!ready || !current) return;
    const request = { name: name.trim(), containers: picked };
    runTask(engine, t("podmanDialogs.createPod.task", "Make pod {{name}}", { name: request.name }), (jobId, onOutput) => podmanApi.podCreate(engine, request, jobId, onOutput), {
      title: t("podmanDialogs.createPod.done", "Made pod {{name}}", { name: request.name }),
      action: { label: t("podmanDialogs.common.viewPod", "View Pod"), href: `/pods/${encodeURIComponent(request.name)}` },
      invalidate: ["pods", "containers", "timeline"],
    });
    setActivityOpen(true);
    onClose();
  };

  return (
    <WideDialog
      title={t("podmanDialogs.createPod.title", "Create a Pod")}
      className="podman-create"
      sub={t(
        "podmanDialogs.createPod.description",
        "Containers in a pod share one network, so they reach each other on localhost, and start and stop together. Podman can't move a container into a pod, so Quayside makes a copy of each in the pod and keeps the original, stopped, until you remove it.",
      )}
      onClose={onClose}
      onSubmit={submit}
      actions={
        <>
          <Button onPress={onClose}>{t("podmanDialogs.common.cancel", "Cancel")}</Button>
          <Button type="submit" variant="primary" icon={Plus} isDisabled={submitted && !ready}>
            {t("podmanDialogs.createPod.submit", "Make Pod")}
          </Button>
        </>
      }
    >
      <TextField
        className="field"
        value={name}
        onChange={setTyped}
        isInvalid={submitted && !!problem}
        name="pod-name"
        autoFocus
      >
        <Label className="field-label">{t("podmanDialogs.common.name", "Name")}</Label>
        {/* i18n-ignore: an example pod name */}
        <Input className="input mono" spellCheck={false} autoComplete="off" placeholder="shop-pod…" />
        <FieldError className="field-error">{problem}</FieldError>
      </TextField>
      {containers === undefined ? (
        <SkeletonRows rows={3} label={t("podmanDialogs.createPod.loading", "Loading containers")} />
      ) : eligible.length === 0 ? (
        <p className="muted">{t("podmanDialogs.createPod.noContainers", "Every container is already in a pod. Run one first, then make a pod from it.")}</p>
      ) : (
        <CheckboxGroup className="field" value={picked} onChange={setPicked} isInvalid={submitted && picked.length === 0}>
          <Label className="field-label">{t("podmanDialogs.createPod.containers.label", "Containers")}</Label>
          <div className="podman-pick">
            {eligible.map((c) => (
              <Checkbox key={c.id} value={c.id} className="checkbox podman-pick-item">
                {({ isSelected }) => (
                  <>
                    <span className="checkbox-box" aria-hidden="true">
                      {isSelected && <Check size={12} strokeWidth={3} />}
                    </span>
                    <span className="mono truncate podman-pick-name" translate="no">
                      {c.name}
                    </span>
                    <Lamp spec={containerLamp(c)} hideLabel size={12} />
                    <span className="subtle mono truncate" translate="no">
                      {c.image}
                    </span>
                  </>
                )}
              </Checkbox>
            ))}
          </div>
          <FieldError className="field-error">{t("podmanDialogs.createPod.containers.required", "Choose at least one container.")}</FieldError>
        </CheckboxGroup>
      )}
      {picked.length > 0 &&
        (nameProblem(settledName, "pod") ? (
          <p className="subtle podman-hint">{t("podmanDialogs.createPod.nameFirst", "Name the pod to see what changes.")}</p>
        ) : plan.error && !plan.isFetching ? (
          <Banner tone="danger" icon={TriangleExclamationPoint} title={t("podmanDialogs.createPod.planFailed", "Couldn't plan the pod")}>
            {plan.error.message}
          </Banner>
        ) : plan.data ? (
          <PodPlanView plan={plan.data} stale={!current} />
        ) : (
          <SkeletonRows rows={2} label={t("podmanDialogs.createPod.reading", "Reading the containers' settings")} />
        ))}
    </WideDialog>
  );
}

function PodPlanView({ plan, stale }: { plan: PodPlan; stale: boolean }) {
  const t = useT();
  const titleId = useId();
  return (
    <section className="podman-plan" aria-labelledby={titleId} aria-busy={stale || undefined} data-stale={stale || undefined}>
      <h3 id={titleId} className="field-label">
        {t("podmanDialogs.createPod.plan.title", "What changes")}
      </h3>
      <Problems title={t("podmanDialogs.createPod.plan.problems", "Quayside can't make this pod yet")} list={plan.problems} />
      <ul className="podman-steps">
        <Step icon={Group}>
          {plan.start ? (
            <T id="podmanDialogs.createPod.plan.makesAndStarts" message="Makes the pod {{name}} and starts it" values={{ name: <span className="mono">{plan.name}</span> }} />
          ) : (
            <T id="podmanDialogs.createPod.plan.makes" message="Makes the pod {{name}}" values={{ name: <span className="mono">{plan.name}</span> }} />
          )}
        </Step>
        {plan.members.map((m) => (
          <Step key={m.id} icon={ArrowRight}>
            {m.running ? (
              <T
                id="podmanDialogs.createPod.plan.member.running"
                message="{{name}} moves in: Quayside stops it, keeps it as {{kept}} and copies it into the pod under its own name"
                values={{ name: <span className="mono">{m.name}</span>, kept: <span className="mono">{m.keptAs}</span> }}
              />
            ) : (
              <T
                id="podmanDialogs.createPod.plan.member.stopped"
                message="{{name}} moves in: Quayside keeps it as {{kept}} and copies it into the pod under its own name"
                values={{ name: <span className="mono">{m.name}</span>, kept: <span className="mono">{m.keptAs}</span> }}
              />
            )}
          </Step>
        ))}
        {plan.ports.length > 0 && (
          <Step icon={Plug}>
            <T
              id="podmanDialogs.createPod.plan.ports"
              message="The pod publishes {{ports}}"
              values={{
                ports: plan.ports.map((p, i) => (
                  <span key={`${p.hostPort}-${p.containerPort}/${p.protocol}`}>
                    {i > 0 ? ", " : ""}
                    <span className="mono">
                      {p.hostPort ?? t("podmanDialogs.createPod.plan.anyPort", "any")}
                      <To />
                      {p.containerPort}/{p.protocol}
                    </span>{" "}
                    ({p.from})
                  </span>
                )),
              }}
            />
          </Step>
        )}
        {plan.networks.length > 0 && (
          <Step icon={Network}>
            <T id="podmanDialogs.createPod.plan.networks" message="On {{networks}}" values={{ networks: <span className="mono">{plan.networks.join(", ")}</span> }} />
          </Step>
        )}
        {plan.notes.map((n) => (
          <Step key={n} icon={Info}>
            {n}
          </Step>
        ))}
      </ul>
    </section>
  );
}

// ───────────── New secret ─────────────

function SecretDialog({ engine, onClose }: Props) {
  const t = useT();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const taken = (useSecrets().data ?? []).map((s) => s.name);
  const [name, setName] = useState("");
  const [value, setValue] = useState("");
  const [show, setShow] = useState(false);
  const [errors, setErrors] = useState<{ name?: string | null; value?: string | null }>({});
  const [failure, setFailure] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  return (
    <FormDialog
      isOpen
      onOpenChange={(open) => !open && !pending && onClose()}
      title={t("podmanDialogs.secret.title", "New Secret")}
      submitLabel={t("podmanDialogs.secret.submit", "Create Secret")}
      isPending={pending}
      onSubmit={async () => {
        const bytes = new TextEncoder().encode(value).length;
        const next = {
          name: nameProblem(name, "secret", taken),
          value:
            value.length === 0
              ? t("podmanDialogs.secret.value.required", "Enter the secret's value.")
              : bytes > SECRET_MAX
                ? t("podmanDialogs.secret.value.tooBig", "Podman takes secrets of 500 KB or less.")
                : null,
        };
        setErrors(next);
        if (next.name || next.value) return false;
        setPending(true);
        setFailure(null);
        try {
          await podmanApi.secretCreate(engine, name.trim(), value);
          setValue("");
          void queryClient.invalidateQueries({ queryKey: [engine, "secrets"] });
          notify({ tone: "ok", title: t("podmanDialogs.secret.created", "Created secret {{name}}", { name: name.trim() }) }, "success");
          onClose();
          return true;
        } catch (e) {
          setFailure(errorOf(e).message);
          return false;
        } finally {
          setPending(false);
        }
      }}
    >
      {failure && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("podmanDialogs.secret.failed", "Couldn't create the secret")}>
          {failure}
        </Banner>
      )}
      <TextField className="field" value={name} onChange={(v) => (setName(v), setErrors((e) => ({ ...e, name: null })))} isInvalid={!!errors.name} name="secret-name" autoFocus>
        <Label className="field-label">{t("podmanDialogs.common.name", "Name")}</Label>
        {/* i18n-ignore: an example secret name */}
        <Input className="input mono" spellCheck={false} autoComplete="off" placeholder="db-password…" />
        <FieldError className="field-error">{errors.name}</FieldError>
      </TextField>
      <TextField className="field" value={value} onChange={(v) => (setValue(v), setErrors((e) => ({ ...e, value: null })))} isInvalid={!!errors.value} name="secret-value" type={show ? "text" : "password"}>
        <Label className="field-label">{t("podmanDialogs.secret.value.label", "Value")}</Label>
        <span className="podman-secret-input">
          <Input className="input mono" spellCheck={false} autoComplete="new-password" autoCorrect="off" autoCapitalize="off" />
          <IconButton
            size="sm"
            icon={show ? EyeOff : Eye}
            label={show ? t("podmanDialogs.secret.value.hide", "Hide the value") : t("podmanDialogs.secret.value.show", "Show the value")}
            onPress={() => setShow((s) => !s)}
          />
        </span>
        <Text slot="description" className="field-description">
          {t(
            "podmanDialogs.secret.value.hint",
            "Quayside hands it to Podman once and keeps no copy: not in its logs, its call log or Diagnostics. Podman's file driver stores it unencrypted where Podman keeps its data.",
          )}
        </Text>
        <FieldError className="field-error">{errors.value}</FieldError>
      </TextField>
      <p className="subtle podman-hint">
        {t("podmanDialogs.secret.usage", "Give it to a container in the Run dialog, as a file in {{path}} or an environment variable.", { path: "/run/secrets" })}
      </p>
    </FormDialog>
  );
}

// ───────────── Quadlet ─────────────

function QuadletDialog({ engine, initial, onClose }: Props & { initial?: Container }) {
  const t = useT();
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();
  const status = useQuadletStatus();
  const containers = useContainers().data;
  const pods = usePods().data;
  const [picked, setPicked] = useState<string>(initial?.id ?? "");
  const [atLogin, setAtLogin] = useState(true);
  const [replace, setReplace] = useState(true);
  const choices = useMemo(
    () => (containers ?? []).filter((c) => !looksInfra(c) && !podOf(pods, c) && !/-before-(pod|quadlet)(-\d+)?$/.test(c.name)),
    [containers, pods],
  );
  const container = (containers ?? []).find((c) => c.id === picked) ?? initial;
  const supported = status.data?.support === "available";
  const preview = useQuery({
    queryKey: [engine, "quadlet-preview", picked, atLogin],
    queryFn: () => podmanApi.quadletPreview(engine, picked, atLogin),
    enabled: !!picked && supported,
    retry: false,
    gcTime: 0,
    placeholderData: keepPreviousData,
  });
  const current = preview.data && !preview.isPlaceholderData ? preview.data : null;
  const ready = !!current && current.problems.length === 0;
  const when = startsWhen(status.data);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!ready || !current) return;
    const request = { container: picked, replace, atLogin };
    const names = { container: current.container, service: current.service };
    runTask(engine, t("podmanDialogs.quadlet.task", "Run {{container}} as {{service}}", names), (jobId, onOutput) => podmanApi.quadletInstall(engine, request, jobId, onOutput), {
      title: replace ? t("podmanDialogs.quadlet.done.running", "{{container}} runs as {{service}}", names) : t("podmanDialogs.quadlet.done.written", "Wrote {{file}}", { file: current.file }),
      action: { label: t("podmanDialogs.quadlet.viewUnits", "View Units"), href: "/pods?tab=units" },
      invalidate: ["quadlet", "containers", "timeline"],
    });
    setActivityOpen(true);
    onClose();
  };

  return (
    <WideDialog
      title={container ? t("podmanDialogs.quadlet.titleFor", "Run {{name}} as a systemd Service", { name: container.name }) : t("podmanDialogs.quadlet.title", "Run a Container as a systemd Service")}
      className="podman-quadlet"
      sub={t(
        "podmanDialogs.quadlet.description",
        {
          machine: "Quadlet turns a unit file into a systemd service that runs the container, so it starts when the machine starts and comes back when it stops the way its restart policy says, with or without Quayside.",
          boot: "Quadlet turns a unit file into a systemd service that runs the container, so it starts at boot and comes back when it stops the way its restart policy says, with or without Quayside.",
          other: "Quadlet turns a unit file into a systemd service that runs the container, so it starts at login and comes back when it stops the way its restart policy says, with or without Quayside.",
        },
        { select: when },
      )}
      onClose={onClose}
      onSubmit={submit}
      actions={
        <>
          <Button onPress={onClose}>{t("podmanDialogs.common.cancel", "Cancel")}</Button>
          <Button type="submit" variant="primary" icon={ServerCog} isDisabled={!ready}>
            {replace ? t("podmanDialogs.quadlet.submit.start", "Write and Start") : t("podmanDialogs.quadlet.submit.write", "Write Unit")}
          </Button>
        </>
      }
    >
      {status.isPending ? (
        <SkeletonRows rows={2} label={t("podmanDialogs.quadlet.checking", "Checking for systemd")} />
      ) : status.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("podmanDialogs.quadlet.checkFailed", "Couldn't check for systemd")}>
          {status.error.message}
        </Banner>
      ) : status.data.support === "unsupported" ? (
        <Banner tone="info" icon={Info} title={t("podmanDialogs.quadlet.unavailable", "Quadlet isn't available here")}>
          {status.data.reason}
        </Banner>
      ) : (
        <>
          {!initial && (
            <RadioGroup className="field podman-choose" value={picked} onChange={setPicked}>
              <Label className="field-label">{t("podmanDialogs.quadlet.container.label", "Container")}</Label>
              <div className="podman-pick">
                {choices.map((c) => (
                  <Radio key={c.id} value={c.id} className="podman-pick-item podman-radio">
                    <span className="podman-radio-mark" aria-hidden="true" />
                    <span className="mono truncate podman-pick-name" translate="no">
                      {c.name}
                    </span>
                    <Lamp spec={containerLamp(c)} hideLabel size={12} />
                    <span className="subtle mono truncate" translate="no">
                      {c.image}
                    </span>
                  </Radio>
                ))}
              </div>
            </RadioGroup>
          )}
          {picked &&
            (preview.error && !preview.isFetching ? (
              <Banner tone="danger" icon={TriangleExclamationPoint} title={t("podmanDialogs.quadlet.previewFailed", "Couldn't write the unit")}>
                {preview.error.message}
              </Banner>
            ) : preview.data ? (
              <section className="podman-plan" aria-label={t("podmanDialogs.quadlet.unit.label", "The unit")} data-stale={!current || undefined}>
                <Problems title={t("podmanDialogs.quadlet.problems", "Quayside won't write this unit")} list={preview.data.problems} />
                <p className="podman-summary">
                  <UnitSummary preview={preview.data} host={status.data.host} />
                </p>
                <div className="podman-code" role="region" aria-label={t("podmanDialogs.quadlet.unit.code", "{{file}} as Quayside writes it", { file: preview.data.file })} tabIndex={0}>
                  <CodeView text={preview.data.text} lang="ini" />
                </div>
                {preview.data.leftOut.length > 0 && (
                  <ul className="podman-steps" aria-label={t("podmanDialogs.quadlet.leftOut", "Left out")}>
                    {preview.data.leftOut.map((l) => (
                      <Step key={l} icon={Ban}>
                        {l}
                      </Step>
                    ))}
                  </ul>
                )}
              </section>
            ) : (
              <SkeletonRows rows={4} label={t("podmanDialogs.quadlet.writing", "Writing the unit")} />
            ))}
          <div className="podman-checks">
            <CheckRow label={t("podmanDialogs.quadlet.atLogin.label", { machine: "Start it when the machine starts", boot: "Start it at boot", other: "Start it at login" }, { select: when })} isSelected={atLogin} onChange={setAtLogin} />
            <CheckRow
              label={t("podmanDialogs.quadlet.replace.label", "Run it as a service now")}
              hint={
                container
                  ? t("podmanDialogs.quadlet.replace.hintFor", "Stops {{name}} and keeps it as {{kept}}", { name: container.name, kept: `${container.name}-before-quadlet` })
                  : t("podmanDialogs.quadlet.replace.hint", "Stops the container and keeps it")
              }
              isSelected={replace}
              onChange={setReplace}
            />
          </div>
        </>
      )}
    </WideDialog>
  );
}

/** Where the unit goes and the service systemd makes of it, in one sentence. */
function UnitSummary({ preview, host }: { preview: UnitPreview; host: QuadletHost | null }) {
  const path = <span className="mono">{`${preview.dir}/${preview.file}`}</span>;
  const service = <span className="mono">{preview.service}</span>;
  if (host?.kind === "machine") {
    const machine = <span className="mono">{host.name}</span>;
    return preview.exists ? (
      <T
        id="podmanDialogs.quadlet.summary.machineReplace"
        message="Writes {{path}} in the Podman machine {{machine}}, replacing the file there, which systemd runs as {{service}}."
        values={{ path, machine, service }}
      />
    ) : (
      <T id="podmanDialogs.quadlet.summary.machine" message="Writes {{path}} in the Podman machine {{machine}}, which systemd runs as {{service}}." values={{ path, machine, service }} />
    );
  }
  return preview.exists ? (
    <T id="podmanDialogs.quadlet.summary.replace" message="Writes {{path}}, replacing the file there, which systemd runs as {{service}}." values={{ path, service }} />
  ) : (
    <T id="podmanDialogs.quadlet.summary.local" message="Writes {{path}}, which systemd runs as {{service}}." values={{ path, service }} />
  );
}

// ───────────── Checkpoint and restore ─────────────

function useCheckpointSupport() {
  const { activeInfo } = useEngine();
  return podmanSupport(activeInfo, "checkpoint");
}

function CheckpointDialog({ engine, container, onClose }: Props & { container: Container }) {
  const t = useT();
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();
  const support = useCheckpointSupport();
  const [leaveRunning, setLeaveRunning] = useState(false);
  const [exportIt, setExportIt] = useState(false);
  return (
    <FormDialog
      isOpen
      onOpenChange={(open) => !open && onClose()}
      title={t("podmanDialogs.checkpoint.title", "Checkpoint {{name}}", { name: container.name })}
      submitLabel={t("podmanDialogs.checkpoint.submit", "Checkpoint")}
      onSubmit={async () => {
        if (!support.ok) return false;
        let path: string | null = null;
        if (exportIt) {
          const { save } = await import("@tauri-apps/plugin-dialog");
          const chosen = await save({
            title: t("podmanDialogs.checkpoint.saveTitle", "Save {{name}}'s Checkpoint", { name: container.name }),
            defaultPath: `${safeFileName(container.name)}-checkpoint.tar.gz`,
            filters: [{ name: t("podmanDialogs.common.checkpointFilter", "Checkpoint"), extensions: ["gz"] }],
          });
          if (!chosen) return false;
          path = /\.tar\.gz$/i.test(chosen) ? chosen : `${chosen}.tar.gz`;
        }
        const request = { leaveRunning, export: path };
        runTask(engine, t("podmanDialogs.checkpoint.title", "Checkpoint {{name}}", { name: container.name }), (jobId, onOutput) => podmanApi.checkpoint(engine, container.id, request, jobId, onOutput), {
          title: t("podmanDialogs.checkpoint.done", "Checkpointed {{name}}", { name: container.name }),
          action: path ? { label: t("podmanDialogs.common.showInFolder", "Show in Folder"), run: () => void revealItemInDir(path) } : undefined,
          invalidate: ["containers", "timeline"],
        });
        setActivityOpen(true);
        return true;
      }}
    >
      {!support.ok ? (
        <Banner tone="info" icon={Info} title={t("podmanDialogs.common.notOnPodman", "Not on this Podman")}>
          {support.reason}
        </Banner>
      ) : (
        <p className="muted podman-hint">
          {leaveRunning
            ? t("podmanDialogs.checkpoint.body.running", "CRIU writes the container's memory and processes to disk. Restore picks up where it left off, open connections aside.")
            : t("podmanDialogs.checkpoint.body.stops", "CRIU writes the container's memory and processes to disk, then stops it. Restore picks up where it left off, open connections aside.")}
        </p>
      )}
      <CheckRow label={t("podmanDialogs.checkpoint.leaveRunning.label", "Leave it running")} isSelected={leaveRunning} isDisabled={!support.ok} onChange={setLeaveRunning} />
      <CheckRow
        label={t("podmanDialogs.checkpoint.export.label", "Also save it to a file")}
        hint={t("podmanDialogs.checkpoint.export.hint", "To restore on another computer")}
        isSelected={exportIt}
        isDisabled={!support.ok}
        onChange={setExportIt}
      />
    </FormDialog>
  );
}

function RestoreDialog({ engine, container, onClose }: Props & { container: Container }) {
  const t = useT();
  const { runTask } = useActivity();
  const { setActivityOpen } = useUi();
  const support = useCheckpointSupport();
  const names = (useContainers().data ?? []).map((c) => c.name);
  const [from, setFrom] = useState<"own" | "file">("own");
  const [archive, setArchive] = useState<string | null>(null);
  const [name, setName] = useState(`${container.name}-restored`);
  const [error, setError] = useState<string | null>(null);
  const choose = async () => {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const path = await open({ title: t("podmanDialogs.restore.openTitle", "Open a Checkpoint"), filters: [{ name: t("podmanDialogs.common.checkpointFilter", "Checkpoint"), extensions: ["gz", "tar"] }] });
    if (typeof path === "string") {
      setArchive(path);
      setError(null);
    }
  };
  return (
    <FormDialog
      isOpen
      onOpenChange={(open) => !open && onClose()}
      title={t("podmanDialogs.restore.title", "Restore {{name}}", { name: container.name })}
      submitLabel={t("podmanDialogs.restore.submit", "Restore")}
      onSubmit={() => {
        if (!support.ok) return false;
        const fromFile = from === "file";
        const problem = fromFile ? (!archive ? t("podmanDialogs.restore.fileRequired", "Choose a checkpoint file.") : nameProblem(name, "container", names)) : null;
        setError(problem);
        if (problem) return false;
        const request = { import: fromFile ? archive : null, name: fromFile ? name.trim() : null };
        const shown = fromFile ? name.trim() : container.name;
        runTask(engine, t("podmanDialogs.restore.title", "Restore {{name}}", { name: shown }), (jobId, onOutput) => podmanApi.restore(engine, container.id, request, jobId, onOutput), {
          title: t("podmanDialogs.restore.done", "Restored {{name}}", { name: shown }),
          action: { label: t("podmanDialogs.restore.viewContainer", "View Container"), href: `/containers/${encodeURIComponent(shown)}` },
          invalidate: ["containers", "timeline"],
        });
        setActivityOpen(true);
        return true;
      }}
    >
      {!support.ok && (
        <Banner tone="info" icon={Info} title={t("podmanDialogs.common.notOnPodman", "Not on this Podman")}>
          {support.reason}
        </Banner>
      )}
      <RadioGroup className="field" value={from} onChange={(v) => setFrom(v as "own" | "file")} isDisabled={!support.ok}>
        <Label className="field-label">{t("podmanDialogs.restore.from.label", "Restore from")}</Label>
        <Radio value="own" className="podman-radio">
          <span className="podman-radio-mark" aria-hidden="true" />
          <span>{t("podmanDialogs.restore.from.own", "Its last checkpoint")}</span>
        </Radio>
        <Radio value="file" className="podman-radio">
          <span className="podman-radio-mark" aria-hidden="true" />
          <span>{t("podmanDialogs.restore.from.file", "A checkpoint file, as a new container")}</span>
        </Radio>
      </RadioGroup>
      {from === "file" && (
        <>
          <div className="podman-bar">
            <Button size="sm" icon={FolderOpen} onPress={() => void choose()}>
              {t("podmanDialogs.restore.chooseFile", "Choose File…")}
            </Button>
            {archive && (
              <span className="subtle mono truncate podman-file" title={archive} translate="no">
                {fileName(archive)}
              </span>
            )}
          </div>
          <TextField className="field" value={name} onChange={setName} name="restore-name">
            <Label className="field-label">{t("podmanDialogs.restore.name.label", "New container's name")}</Label>
            <Input className="input mono" spellCheck={false} autoComplete="off" />
          </TextField>
        </>
      )}
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
    </FormDialog>
  );
}
