import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  Ban,
  ChartLine,
  ChevronDown,
  Circle,
  CircleCheck,
  CircleDashed,
  CircleX,
  Container,
  Download,
  FileCog,
  FolderOpen,
  HardDrive,
  LoaderCircle,
  Lock,
  Plus,
  Power,
  Server,
  ShipWheel,
  TriangleExclamationPoint,
  X,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useId, useMemo, useState } from "react";
import { Button as AriaButton, Dialog, Heading, Input, Label, ListBox, ListBoxItem, Modal, ModalOverlay, Popover, Radio, RadioGroup, Select, SelectValue, Text, TextField } from "react-aria-components";
import { useNavigate } from "react-router";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, DialogBody, IconButton, Segmented, SwitchControl } from "./ui";
import { useActivity } from "../lib/activity";
import { api, engineNames, type EngineErrorPayload, type KubeClusterStatus, type KubeStatus } from "../lib/api";
import {
  clusterApi,
  clusterRuns,
  nodesText,
  runStepLine,
  shownStepStatus,
  SUPPORT_LABEL,
  supportLine,
  useClusterRun,
  useClusterVersions,
  useNewerReleases,
  type ClusterKind,
  type ClusterRun,
  type PlanIcon,
  type PortMap,
  type SetupEvent,
  type SetupRequest,
  type SupportStatus,
  type VersionInfo,
} from "../lib/clusterSetup";
import { useActiveKind } from "../lib/engine";
import { T, t, useT, type Translate } from "../lib/i18n";
import { formatProbeTime } from "../lib/netdiag";
import { KUBE_CLUSTER_KEY, KUBE_STATUS_KEY, kubeApi, useKubeCluster } from "../lib/kube";

/** Quayside's cluster, set up and upgraded with each step shown as it happens (docs/specs/w2-kube-everywhere.md). */

const SUPPORT_LAMP: Record<SupportStatus, Omit<LampSpec, "label">> = {
  supported: { tone: "ok", icon: CircleCheck },
  endsSoon: { tone: "warn", icon: TriangleExclamationPoint },
  endOfLife: { tone: "danger", icon: Ban },
};

export function supportLamp(status: SupportStatus, label?: string): LampSpec {
  return { ...SUPPORT_LAMP[status], label: label ?? SUPPORT_LABEL[status] };
}

type ShownStepStatus = ClusterRun["steps"][number]["status"] | "cancelled";

const stepLamps = (t: Translate): Record<ShownStepStatus, LampSpec> => ({
  waiting: { tone: "idle", label: t("kubeClusterSetup.step.waiting", "Waiting"), icon: Circle },
  running: { tone: "info", label: t("kubeClusterSetup.step.running", "Running"), icon: LoaderCircle, spin: true },
  done: { tone: "ok", label: t("kubeClusterSetup.step.done", "Done"), icon: CircleCheck },
  warn: { tone: "warn", label: t("kubeClusterSetup.step.warn", "Not quite"), icon: TriangleExclamationPoint },
  failed: { tone: "danger", label: t("kubeClusterSetup.step.failed", "Failed"), icon: CircleX },
  skipped: { tone: "idle", label: t("kubeClusterSetup.step.skipped", "Skipped"), icon: CircleDashed },
  cancelled: { tone: "idle", label: t("kubeClusterSetup.step.cancelled", "Cancelled"), icon: Ban },
});

const PLAN_ICONS: Record<PlanIcon, LucideIcon> = {
  download: Download,
  create: Container,
  volume: HardDrive,
  lock: Lock,
  kubeconfig: FileCog,
  metrics: ChartLine,
  keep: Power,
};

/** Shows Quayside's cluster on the Apps and Kubernetes pages once it's up, unless a context is already picked. */
export async function showCluster(client: QueryClient, s: KubeClusterStatus): Promise<KubeClusterStatus> {
  if (s.state === "running" && s.inKubeconfig && !client.getQueryData<KubeStatus>(KUBE_STATUS_KEY)?.context) {
    await kubeApi.select(s.context, "default").catch(() => undefined);
  }
  return s;
}

/** Runs a setup or upgrade as an Activity job, followed by its key in `clusterRuns`. */
export function useStartClusterRun() {
  const t = useT();
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const client = useQueryClient();
  return (key: ClusterRun["key"], title: string, done: string, start: (jobId: string, onEvent: (e: SetupEvent) => void) => Promise<KubeClusterStatus>) => {
    client.setQueryData<KubeClusterStatus>(KUBE_CLUSTER_KEY, (s) => (s ? { ...s, state: "starting", error: null } : s));
    runTask(
      engine ?? "wslc",
      title,
      async (jobId, onOutput) => {
        clusterRuns.start(key, title, jobId);
        try {
          const status = await start(jobId, (event) => {
            clusterRuns.event(jobId, event);
            if (event.kind === "step" && event.status !== "running") {
              const step = clusterRuns.list().find((r) => r.jobId === jobId)?.steps.find((s) => s.id === event.id);
              const line = step && runStepLine(step);
              if (line) onOutput(line);
            } else if (event.kind === "log") {
              onOutput(event.line);
            }
          });
          clusterRuns.finish(jobId, "succeeded");
          client.setQueryData(KUBE_CLUSTER_KEY, await showCluster(client, status));
          void client.invalidateQueries({ queryKey: KUBE_STATUS_KEY });
        } catch (e) {
          const error = e as EngineErrorPayload;
          clusterRuns.finish(jobId, error.code === "cancelled" ? "cancelled" : "failed", error);
          void client.invalidateQueries({ queryKey: KUBE_CLUSTER_KEY });
          throw e;
        }
      },
      { title: done, invalidate: [], action: { label: t("kubeClusterSetup.openBrowser", "Open Cluster Browser"), href: "/kubernetes" } },
    );
  };
}

/** The steps of a setup or upgrade as they happen: a lamp, the step, what came of it and how long it took. */
export function ClusterRunSteps({ run }: { run: ClusterRun }) {
  const t = useT();
  const running = run.status === "running";
  const current = run.steps.find((s) => s.status === "running");
  if (run.steps.length === 0) {
    return (
      <p className="kcs-wait" role="status">
        {running && <LoaderCircle className="lamp-spin" size={14} aria-hidden="true" />}
        <span>{running ? t("kubeClusterSetup.checking", "Checking what's here…") : t("kubeClusterSetup.steps.none", "It stopped before its first step.")}</span>
      </p>
    );
  }
  const lamps = stepLamps(t);
  return (
    <div className="kcs-steps">
      <p className="visually-hidden" role="status">
        {running && current ? t("kubeClusterSetup.steps.current", "{{step}}…", { step: current.title }) : ""}
      </p>
      <ol className="steps" aria-label={run.title} aria-busy={running || undefined}>
        {run.steps.map((s, i) => {
          const status = shownStepStatus(s, run);
          const detail = s.summary ?? (status === "running" ? s.last : null);
          return (
            <li key={s.id} className="step trace-step" data-status={status === "failed" ? "fail" : status === "waiting" ? "pending" : status}>
              <div className="step-row">
                <Lamp spec={lamps[status]} hideLabel />
                <span className="step-index num">{i + 1}</span>
                <span className="trace-step-text">
                  <span className="trace-step-title">{s.title}</span>
                  {detail && <span className="trace-step-summary">{detail}</span>}
                </span>
                <span className="step-time num">{formatProbeTime(s.elapsedMs)}</span>
              </div>
            </li>
          );
        })}
      </ol>
    </div>
  );
}

/** What the run came to, with what to do next. */
function RunVerdict({ run, onRetry, onClose }: { run: ClusterRun; onRetry: () => void; onClose: () => void }) {
  const t = useT();
  const navigate = useNavigate();
  const cluster = useKubeCluster().data;
  if (run.status === "running") {
    return (
      <div className="dialog-actions">
        <Button variant="quiet" onPress={() => void api.cancelJob(run.jobId)}>
          {t("kubeClusterSetup.cancel", "Cancel")}
        </Button>
        <Button onPress={onClose}>{t("kubeClusterSetup.verdict.background", "Run in Background")}</Button>
      </div>
    );
  }
  const warned = run.steps.filter((s) => s.status === "warn");
  return (
    <>
      {run.status === "succeeded" ? (
        <Banner
          tone={warned.length ? "warn" : "ok"}
          icon={warned.length ? TriangleExclamationPoint : CircleCheck}
          title={
            run.key === "setup"
              ? t("kubeClusterSetup.done.setup", "Quayside's cluster is running")
              : t("kubeClusterSetup.done.upgrade", "Quayside's cluster runs k3s {{version}}", { version: cluster?.version ?? "" })
          }
        >
          {warned.length
            ? warned.map((s) => s.summary).join(" ")
            : cluster
              ? t("kubeClusterSetup.verdict.reach", "kubectl reaches it as {{context}} on {{url}}.", { context: cluster.context, url: `https://127.0.0.1:${cluster.port}` })
              : null}
        </Banner>
      ) : run.status === "cancelled" ? (
        <Banner tone="warn" icon={Ban} title={t("kubeClusterSetup.verdict.cancelled.title", "Cancelled")}>
          {t("kubeClusterSetup.verdict.cancelled.body", "Quayside stopped where it was and took back what it had made.")}
        </Banner>
      ) : (
        <Banner tone="danger" icon={CircleX} title={run.error?.message ?? t("kubeClusterSetup.verdict.failed", "It didn't finish")}>
          {run.error?.detail ?? run.log.slice(-3).join(" ")}
        </Banner>
      )}
      <div className="dialog-actions">
        {run.status === "succeeded" ? (
          <>
            <Button
              onPress={() => {
                onClose();
                navigate("/kubernetes");
              }}
            >
              {t("kubeClusterSetup.openBrowser", "Open Cluster Browser")}
            </Button>
            <Button variant="primary" onPress={onClose}>
              {t("kubeClusterSetup.verdict.done", "Done")}
            </Button>
          </>
        ) : (
          <>
            <Button onPress={onClose}>{t("kubeClusterSetup.verdict.close", "Close")}</Button>
            <Button variant="primary" onPress={onRetry}>
              {t("kubeClusterSetup.verdict.retry", "Try Again")}
            </Button>
          </>
        )}
      </div>
    </>
  );
}

// ───────────── Setting up ─────────────

interface Form {
  kind: ClusterKind;
  version: string;
  agents: number;
  metrics: boolean;
  addContext: boolean;
  location: string;
  ports: { host: string; cluster: string }[];
}

function initialForm(s: KubeClusterStatus, versions: VersionInfo[]): Form {
  const preferred = s.runtimes.find((r) => r.kind === "k3d" && r.support === "available") ?? s.runtimes.find((r) => r.support === "available") ?? s.runtimes[0];
  return {
    kind: preferred?.kind ?? "k3d",
    version: versions.find((v) => v.default)?.version ?? s.version,
    agents: 0,
    metrics: true,
    addContext: s.addContext,
    location: s.defaultLocation,
    ports: [],
  };
}

function portProblem(text: string): string | null {
  if (!text.trim()) return t("kubeClusterSetup.ports.empty", "Enter a port.");
  const n = Number(text);
  return Number.isInteger(n) && n >= 1 && n <= 65535 ? null : t("kubeClusterSetup.ports.range", "Ports run from 1 to 65535.");
}

function toRequest(form: Form): SetupRequest {
  return {
    kind: form.kind,
    version: form.version,
    metrics: form.metrics,
    addContext: form.addContext,
    location: form.kind === "wsl" ? form.location.trim() || null : null,
    agents: form.kind === "k3d" ? form.agents : 0,
    ports: form.kind === "k3d" ? form.ports.filter((p) => !portProblem(p.host) && !portProblem(p.cluster)).map((p): PortMap => ({ host: Number(p.host), cluster: Number(p.cluster) })) : [],
  };
}

/** The k3s versions to pick from, each with where its support stands. Opening it asks k3s whether there's anything newer. */
function VersionPicker({ versions, value, onChange }: { versions: VersionInfo[]; value: string; onChange: (v: string) => void }) {
  const t = useT();
  const [opened, setOpened] = useState(false);
  const newer = useNewerReleases(opened);
  const picked = versions.find((v) => v.version === value);
  return (
    <div className="kcs-version">
      <Select className="field" selectedKey={value} onSelectionChange={(key) => key && onChange(String(key))} onOpenChange={(o) => o && setOpened(true)} aria-describedby="kcs-version-support">
        <Label className="field-label">{t("kubeClusterSetup.version.label", "k3s version")}</Label>
        <AriaButton className="input select-trigger">
          <SelectValue className="mono">
            {({ selectedText }) => {
              const v = versions.find((x) => x.version === value);
              return (
                <span className="truncate">
                  {v ? v.version : selectedText}
                  {v && <span className="subtle"> · {t("kubeClusterSetup.version.kubernetes", "Kubernetes {{version}}", { version: v.kubernetes })}</span>}
                </span>
              );
            }}
          </SelectValue>
          <ChevronDown size={14} aria-hidden="true" className="subtle" />
        </AriaButton>
        <Popover className="popover" placement="bottom start">
          <ListBox className="menu kcs-version-menu" items={versions} dependencies={[t]}>
            {(v) => (
              <ListBoxItem
                id={v.version}
                className="menu-item"
                textValue={t("kubeClusterSetup.version.option", "{{version}}, Kubernetes {{kubernetes}}, {{support}}", { version: v.version, kubernetes: v.kubernetes, support: supportLine(v) })}
              >
                <span className="menu-item-label mono" translate="no">
                  {v.version}
                </span>
                <Lamp spec={supportLamp(v.status, supportLine(v))} />
              </ListBoxItem>
            )}
          </ListBox>
        </Popover>
      </Select>
      {picked && (
        <p id="kcs-version-support" className="field-description kcs-version-support">
          <Lamp spec={supportLamp(picked.status, supportLine(picked))} />
          {picked.status !== "supported" && (
            <span>
              {t("kubeClusterSetup.version.support", "Upstream stops fixing bugs and security problems in Kubernetes {{version}} then.", {
                version: picked.kubernetes.split(".").slice(0, 2).join("."),
              })}
            </span>
          )}
        </p>
      )}
      {newer.data && newer.data.length > 0 && (
        <p className="field-description" role="status">
          {t(
            "kubeClusterSetup.version.newer",
            {
              one: "k3s has {{versions}} out. Quayside's table goes up to {{latest}}; update Quayside to run it.",
              other: "k3s has {{versions}} out. Quayside's table goes up to {{latest}}; update Quayside to run them.",
            },
            {
              count: newer.data.length,
              versions: newer.data.reduce((all, next) => t("kubeClusterSetup.version.newerList", "{{all}} and {{next}}", { all, next })),
              latest: versions[0]?.version ?? "",
            },
          )}
        </p>
      )}
    </div>
  );
}

function PortsEditor({ ports, onChange }: { ports: Form["ports"]; onChange: (ports: Form["ports"]) => void }) {
  const t = useT();
  const set = (i: number, patch: Partial<Form["ports"][number]>) => onChange(ports.map((p, j) => (j === i ? { ...p, ...patch } : p)));
  return (
    <fieldset className="run-section kcs-ports">
      <legend className="field-label">{t("kubeClusterSetup.ports.label", "Ports")}</legend>
      <p className="field-description">{t("kubeClusterSetup.ports.hint", "Services of type LoadBalancer answer on these ports, reachable from this computer only.")}</p>
      {ports.map((p, i) => (
        <div key={i} className="kcs-port-row">
          <span className="mono subtle">127.0.0.1:</span>
          <TextField
            className="kcs-port-field"
            value={p.host}
            onChange={(host) => set(i, { host })}
            isInvalid={!!portProblem(p.host)}
            aria-label={t("kubeClusterSetup.ports.host", "Port {{number}} on this computer", { number: String(i + 1) })}
          >
            <Input className="input mono" inputMode="numeric" />
          </TextField>
          <span className="subtle">{t("kubeClusterSetup.ports.to", "to cluster port")}</span>
          <TextField
            className="kcs-port-field"
            value={p.cluster}
            onChange={(cluster) => set(i, { cluster })}
            isInvalid={!!portProblem(p.cluster)}
            aria-label={t("kubeClusterSetup.ports.cluster", "Port {{number}} in the cluster", { number: String(i + 1) })}
          >
            <Input className="input mono" inputMode="numeric" />
          </TextField>
          <IconButton label={t("kubeClusterSetup.ports.remove", "Remove port {{number}}", { number: String(i + 1) })} icon={X} size="sm" onPress={() => onChange(ports.filter((_, j) => j !== i))} />
        </div>
      ))}
      {ports.length < 8 && (
        <Button size="sm" variant="quiet" icon={Plus} onPress={() => onChange([...ports, { host: String(8080 + ports.length), cluster: "80" }])}>
          {t("kubeClusterSetup.ports.add", "Add Port")}
        </Button>
      )}
    </fieldset>
  );
}

function SetupForm({ status, form, setForm, onStarted, onClose }: { status: KubeClusterStatus; form: Form; setForm: (f: Form) => void; onStarted: () => void; onClose: () => void }) {
  const t = useT();
  const versions = useClusterVersions().data ?? [];
  const start = useStartClusterRun();
  const request = useMemo(() => toRequest(form), [form]);
  const plan = useQuery({ queryKey: ["kube", "clusterPlan", request], queryFn: () => clusterApi.plan(request), staleTime: 0, gcTime: 0, placeholderData: (previous) => previous });
  const set = (patch: Partial<Form>) => setForm({ ...form, ...patch });
  const runtimeId = useId();
  const badPorts = form.kind === "k3d" && form.ports.some((p) => portProblem(p.host) || portProblem(p.cluster));
  const problems = plan.data?.problems ?? [];
  const blocked = problems.length > 0 || badPorts || !plan.data;
  const submit = () => {
    if (blocked) return;
    start("setup", t("kubeClusterSetup.setup.title", "Set up Quayside's cluster"), t("kubeClusterSetup.done.setup", "Quayside's cluster is running"), (jobId, onEvent) =>
      clusterApi.setup(request, jobId, onEvent),
    );
    onStarted();
  };
  return (
    <form
      className="run-form kcs-form"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      <div className="dialog-header kcs-head">
        <span className="fact-icon" aria-hidden="true">
          <ShipWheel size={16} />
        </span>
        <div>
          <Heading slot="title" className="dialog-title">
            {t("kubeClusterSetup.setup.title", "Set up Quayside's cluster")}
          </Heading>
          <p className="muted">{t("kubeClusterSetup.setup.intro", "A local Kubernetes cluster for trying manifests and Helm charts, with k3s.")}</p>
        </div>
      </div>

      <DialogBody>
      <RadioGroup className="choice-list" value={form.kind} onChange={(kind) => set({ kind: kind as ClusterKind })} aria-labelledby={runtimeId}>
        <span id={runtimeId} className="field-label">
          {t("kubeClusterSetup.runtime.label", "Where it runs")}
        </span>
        {status.runtimes.map((r) => {
          const on = r.engine ? engineNames[r.engine] : null;
          const title =
            r.kind === "wsl"
              ? t("kubeClusterSetup.runtime.wsl.title", "In a WSL distro of its own")
              : on
                ? t("kubeClusterSetup.runtime.k3d.titleOn", "In containers on {{engine}}", { engine: on })
                : t("kubeClusterSetup.runtime.k3d.title", "In containers");
          const body =
            r.kind === "wsl"
              ? t("kubeClusterSetup.runtime.wsl.body", "k3s in a distro named quayside-k3s. Works with every engine, WSL Containers included. It stops when Quayside quits.")
              : t("kubeClusterSetup.runtime.k3d.body", "A server and up to two agents as containers, made by k3d. Its containers keep running after Quayside quits.");
          return (
            <Radio key={r.kind} value={r.kind} className="choice" isDisabled={r.support !== "available"}>
              <span className="choice-mark" aria-hidden="true" />
              <span className="choice-text">
                <span className="choice-title">{title}</span>
                <span className="subtle">{body}</span>
                {r.support === "unsupported" && (
                  <span className="choice-why">
                    <Ban size={14} aria-hidden="true" />
                    {r.reason}
                  </span>
                )}
              </span>
            </Radio>
          );
        })}
      </RadioGroup>

      {versions.length > 0 && <VersionPicker versions={versions} value={form.version} onChange={(version) => set({ version })} />}

      {form.kind === "k3d" ? (
        <>
          <div className="field kcs-agents">
            <span className="field-label" id="kcs-agents-label">
              {t("kubeClusterSetup.agents.label", "Agents")}
            </span>
            <Segmented
              label={t("kubeClusterSetup.agents.label", "Agents")}
              value={String(form.agents)}
              options={[
                { id: "0", label: t("kubeClusterSetup.agents.none", "None") },
                { id: "1", label: "1" },
                { id: "2", label: "2" },
              ]}
              onChange={(v) => set({ agents: Number(v) })}
            />
            <p className="field-description">{t("kubeClusterSetup.agents.hint", "{{nodes}}. Each agent is another node, for trying scheduling across nodes.", { nodes: nodesText(form.agents) })}</p>
          </div>
          <PortsEditor ports={form.ports} onChange={(ports) => set({ ports })} />
        </>
      ) : (
        <TextField className="field" value={form.location} onChange={(location) => set({ location })}>
          <Label className="field-label">{t("kubeClusterSetup.disk.label", "Disk folder")}</Label>
          <div className="kcs-folder">
            <Input className="input mono" spellCheck={false} />
            <Button
              size="sm"
              icon={FolderOpen}
              onPress={() =>
                void openDialog({ directory: true, title: t("kubeClusterSetup.disk.dialogTitle", "Choose a folder for the cluster's disk") }).then((f) => {
                  if (typeof f === "string") set({ location: f });
                })
              }
            >
              {t("kubeClusterSetup.disk.choose", "Choose Folder…")}
            </Button>
          </div>
          <Text slot="description" className="field-description">
            {t("kubeClusterSetup.disk.hint", "Its disk grows with the images and data you put in the cluster.")}
          </Text>
        </TextField>
      )}

      <div className="kcs-switches">
        <div className="kcs-switch">
          <span className="kcs-switch-text">
            <span>{t("kubeClusterSetup.metrics.label", "Run metrics-server")}</span>
            <span className="subtle">{t("kubeClusterSetup.metrics.hint", "CPU and memory for nodes, pods and apps in the cluster browser.")}</span>
          </span>
          <SwitchControl label={t("kubeClusterSetup.metrics.label", "Run metrics-server")} isSelected={form.metrics} onChange={(metrics) => set({ metrics })} />
        </div>
        <div className="kcs-switch">
          <span className="kcs-switch-text">
            <span>{t("kubeClusterSetup.context.label", "Add the quayside context to your kubeconfig")}</span>
            <span className="subtle">{t("kubeClusterSetup.context.hint", "So kubectl, Helm and your editor reach the cluster.")}</span>
          </span>
          <SwitchControl label={t("kubeClusterSetup.context.label", "Add the quayside context to your kubeconfig")} isSelected={form.addContext} onChange={(addContext) => set({ addContext })} />
        </div>
      </div>

      <section className="kcs-plan" aria-labelledby="kcs-plan-title" aria-busy={plan.isFetching || undefined}>
        <h3 id="kcs-plan-title" className="kcs-plan-title">
          {t("kubeClusterSetup.plan.title", "What will change")}
        </h3>
        {plan.data ? (
          <ul className="kcs-plan-list">
            {plan.data.lines.map((l) => {
              const Icon = PLAN_ICONS[l.icon] ?? Server;
              return (
                <li key={l.text} className="kcs-plan-line">
                  <Icon size={14} aria-hidden="true" className="kcs-plan-icon" />
                  <span>{l.text}</span>
                </li>
              );
            })}
          </ul>
        ) : plan.error ? (
          <p className="field-error">{(plan.error as unknown as EngineErrorPayload).message}</p>
        ) : (
          <p className="subtle">{t("kubeClusterSetup.plan.checking", "Checking this computer's ports and engine…")}</p>
        )}
      </section>
      {problems.length > 0 && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={problems[0]}>
          {problems.length > 1 ? problems.slice(1).join(" ") : null}
        </Banner>
      )}
      </DialogBody>

      <div className="dialog-actions">
        <Button onPress={onClose}>{t("kubeClusterSetup.cancel", "Cancel")}</Button>
        <Button type="submit" variant="primary" icon={Server} isDisabled={blocked}>
          {t("kubeClusterSetup.setup.submit", "Set Up")}
        </Button>
      </div>
    </form>
  );
}

/** Says what setting up does, asks how, and starts it; then shows each step as it happens. */
export function ClusterSetupDialog({ onClose }: { onClose: () => void }) {
  const t = useT();
  const status = useKubeCluster().data;
  const versions = useClusterVersions().data;
  const run = useClusterRun("setup");
  const [form, setForm] = useState<Form | null>(null);
  const [showRun, setShowRun] = useState(run?.status === "running");
  useEffect(() => {
    if (status && versions && !form) setForm(initialForm(status, versions));
  }, [status, versions, form]);
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog kcs-dialog" aria-label={t("kubeClusterSetup.setup.title", "Set up Quayside's cluster")}>
          {showRun && run ? (
            <div className="run-form">
              <Heading slot="title" className="dialog-title">
                {run.status === "running" ? t("kubeClusterSetup.setup.running", "Setting up Quayside's cluster") : t("kubeClusterSetup.setup.finished", "Quayside's cluster")}
              </Heading>
              <DialogBody>
              <ClusterRunSteps run={run} />
              </DialogBody>
              <RunVerdict
                run={run}
                onClose={onClose}
                onRetry={() => {
                  clusterRuns.dismiss("setup");
                  setShowRun(false);
                }}
              />
            </div>
          ) : status && form ? (
            <SetupForm status={status} form={form} setForm={setForm} onStarted={() => setShowRun(true)} onClose={onClose} />
          ) : (
            <DialogBody>
            <p className="muted" role="status">
              {t("kubeClusterSetup.checking", "Checking what's here…")}
            </p>
            </DialogBody>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

// ───────────── Upgrading ─────────────

/** Lists the versions the cluster can move to, says what upgrading does, and does it. */
export function ClusterUpgradeDialog({ onClose }: { onClose: () => void }) {
  const t = useT();
  const status = useKubeCluster().data;
  const versions = useClusterVersions().data ?? [];
  const run = useClusterRun("upgrade");
  const start = useStartClusterRun();
  const [target, setTarget] = useState<string | null>(null);
  const [showRun, setShowRun] = useState(run?.status === "running");
  const choices = versions.filter((v) => status?.upgrades.includes(v.version));
  const chosen = target ?? choices[0]?.version ?? null;
  const current = versions.find((v) => v.version === status?.version);
  const engine = status?.engine ? engineNames[status.engine] : null;
  const how =
    status?.kind === "k3d"
      ? engine
        ? t(
            "kubeClusterSetup.upgrade.howK3d",
            "Quayside makes the cluster's containers again on the new k3s, on the same volumes, so its workloads and data stay. Its pods restart, and {{engine}} pulls the new image (about 70 MB).",
            { engine },
          )
        : t(
            "kubeClusterSetup.upgrade.howK3dNoEngine",
            "Quayside makes the cluster's containers again on the new k3s, on the same volumes, so its workloads and data stay. Its pods restart, and the engine pulls the new image (about 70 MB).",
          )
      : t(
          "kubeClusterSetup.upgrade.howWsl",
          "Quayside downloads the new k3s, checked against its pinned checksum, stops the cluster, puts it in place and starts it again. Workloads and data stay; pods restart.",
        );
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog kcs-dialog" aria-label={t("kubeClusterSetup.upgrade.title", "Upgrade Quayside's cluster")}>
          {showRun && run ? (
            <div className="run-form">
              <Heading slot="title" className="dialog-title">
                {run.status === "running"
                  ? t("kubeClusterSetup.upgrade.running", "Upgrading to k3s {{version}}", { version: chosen ?? "" })
                  : t("kubeClusterSetup.upgrade.finished", "Upgrading Quayside's cluster")}
              </Heading>
              <DialogBody>
              <ClusterRunSteps run={run} />
              </DialogBody>
              <RunVerdict
                run={run}
                onClose={onClose}
                onRetry={() => {
                  clusterRuns.dismiss("upgrade");
                  setShowRun(false);
                }}
              />
            </div>
          ) : (
            <form
              className="run-form"
              onSubmit={(e) => {
                e.preventDefault();
                if (!chosen) return;
                start(
                  "upgrade",
                  t("kubeClusterSetup.upgrade.task", "Upgrade Quayside's cluster to k3s {{version}}", { version: chosen }),
                  t("kubeClusterSetup.done.upgrade", "Quayside's cluster runs k3s {{version}}", { version: chosen }),
                  (jobId, onEvent) => clusterApi.upgrade(chosen, jobId, onEvent),
                );
                setShowRun(true);
              }}
            >
              <Heading slot="title" className="dialog-title">
                {t("kubeClusterSetup.upgrade.title", "Upgrade Quayside's cluster")}
              </Heading>
              <DialogBody>
              {current && (
                <p className="kcs-current">
                  <span>
                    <T id="kubeClusterSetup.upgrade.current" message="It runs {{version}}." values={{ version: <span className="mono">{current.version}</span> }} />
                  </span>
                  <Lamp spec={supportLamp(current.status, supportLine(current))} />
                </p>
              )}
              {choices.length === 0 ? (
                <p className="muted">{t("kubeClusterSetup.upgrade.newest", "It runs the newest version Quayside has. A newer Quayside brings newer ones.")}</p>
              ) : (
                <RadioGroup className="choice-list" value={chosen ?? undefined} onChange={setTarget} aria-label={t("kubeClusterSetup.upgrade.choose", "Version to upgrade to")}>
                  {choices.map((v) => (
                    <Radio key={v.version} value={v.version} className="choice">
                      <span className="choice-mark" aria-hidden="true" />
                      <span className="choice-text">
                        <span className="choice-title mono">{v.version}</span>
                        <span className="subtle">{t("kubeClusterSetup.version.kubernetes", "Kubernetes {{version}}", { version: v.kubernetes })}</span>
                        <Lamp spec={supportLamp(v.status, supportLine(v))} />
                      </span>
                    </Radio>
                  ))}
                </RadioGroup>
              )}
              <p className="muted">{how}</p>
              <p className="subtle">
                {t("kubeClusterSetup.upgrade.oneMinor", "Kubernetes moves one minor version at a time and can't go back, so only newer versions of this one or the next are offered.")}
              </p>
              </DialogBody>
              <div className="dialog-actions">
                <Button onPress={onClose}>{t("kubeClusterSetup.cancel", "Cancel")}</Button>
                <Button type="submit" variant="primary" isDisabled={!chosen}>
                  {chosen ? t("kubeClusterSetup.upgrade.submitTo", "Upgrade to {{version}}", { version: chosen }) : t("kubeClusterSetup.upgrade.submit", "Upgrade")}
                </Button>
              </div>
            </form>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
