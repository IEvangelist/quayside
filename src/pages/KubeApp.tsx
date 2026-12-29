import { useQueryClient } from "@tanstack/react-query";
import {
  Blocks,
  ExternalLink,
  FileText,
  HardDrive,
  Layers,
  LoaderCircle,
  Network as NetworkIcon,
  Plug,
  RotateCw,
  ScrollText,
  ShipWheel,
  SquareTerminal,
  Trash,
  TriangleExclamationPoint,
  Unplug,
} from "lucide-react";
import { useId, useMemo, useState } from "react";
import { Breadcrumb, Breadcrumbs, Input, Label, Link, Tab, TabList, TabPanel, Tabs, TextField, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { useAssist } from "../components/ai/Assist";
import { AppNotesPanel, useAppNoteCount } from "../components/AppNotes";
import { ContainerArt } from "../components/art";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { ServiceGraph } from "../components/Graphs";
import { Logs, type LogSource } from "../components/LogViewer";
import { Lamp, openPort, portUrl, type LampSpec } from "../components/status";
import { ContainerTerminal } from "../components/Terminal";
import { Banner, Button, EmptyState, FormDialog, IconButton, SkeletonRows } from "../components/ui";
import { Usage } from "../components/Usage";
import type { AppContainer, AppModel, AppWorkload, KubeEvent } from "../lib/api";
import { useActivity } from "../lib/activity";
import { appContainers, appLamp, ROLE_LABEL, roleNote, serviceLamp } from "../lib/apps";
import { useActiveKind } from "../lib/engine";
import { pluralize } from "../lib/format";
import { canRestart, canScale, kubeApi, objectName, since, useKubeApps, useKubeJob, useKubePermissions, useKubeStatus, type Permission } from "../lib/kube";
import { formatCpu, formatMemory, sumSeries, usageKey, useKubeMetrics, useUsageVersion, workloadUsage, type KubeMetrics } from "../lib/kubeMetrics";
import type { AlertTarget } from "../lib/logalerts";
import type { FeedSpec } from "../lib/logquery";
import { useUi } from "../lib/ui";

/** A container in one pod, for logs and shells. */
interface PodContainer {
  pod: string;
  container: string;
  name: string;
}

const GROUPED_BY: Record<string, string> = {
  "app.kubernetes.io/part-of": "app.kubernetes.io/part-of label",
  "app.kubernetes.io/instance": "app.kubernetes.io/instance label",
  "meta.helm.sh/release-name": "Helm release",
  namespace: "Namespace (no app label)",
};

function workloadLamp(w: AppWorkload): LampSpec {
  const lamps = w.containers.map(serviceLamp);
  const order = ["danger", "warn", "info", "idle", "ok"];
  return lamps.sort((a, b) => order.indexOf(a.tone) - order.indexOf(b.tone))[0] ?? { tone: "idle", label: "No containers", icon: LoaderCircle };
}

/** Each long-running container's pods, then each pod's init containers. */
function podContainers(w: AppWorkload, c: AppContainer): PodContainer[] {
  if (!c.containerName) return [];
  return (w.pods ?? []).map((p) => ({ pod: p.name, container: c.containerName!, name: c.name }));
}

function EventList({ events }: { events: KubeEvent[] }) {
  if (events.length === 0) return <EmptyState title="No warnings">Kubernetes hasn't reported anything wrong with this app's objects lately.</EmptyState>;
  return (
    <ul className="kube-events" aria-label="Warning events, newest first">
      {events.map((e) => (
        <li key={`${e.objectKind}/${e.objectName}/${e.reason}/${e.message}`} className="kube-event">
          <TriangleExclamationPoint size={14} className="kube-event-icon" aria-hidden="true" />
          <span className="kube-event-head">
            <strong>{e.reason}</strong>
            <span className="mono subtle" translate="no">
              {e.objectKind}/{e.objectName}
            </span>
            {e.count > 1 && <span className="subtle">×{e.count}</span>}
            {e.lastSeen && <span className="subtle">{since(e.lastSeen)}</span>}
          </span>
          <span className="kube-event-message">{e.message}</span>
        </li>
      ))}
    </ul>
  );
}

function ScaleDialog({ workload, onClose, onScale }: { workload: AppWorkload | null; onClose: () => void; onScale: (replicas: number) => void }) {
  const [value, setValue] = useState(String(workload?.replicas ?? ""));
  const replicas = Number(value);
  const valid = value.trim() !== "" && Number.isInteger(replicas) && replicas >= 0 && replicas <= 1000;
  return (
    <FormDialog
      isOpen={!!workload}
      onOpenChange={(open) => !open && onClose()}
      title={workload ? `Scale ${workload.name}` : "Scale"}
      submitLabel="Scale"
      onSubmit={() => {
        if (!valid) return false;
        onScale(replicas);
      }}
    >
      <TextField className="field" value={value} onChange={setValue} autoFocus isInvalid={value !== "" && !valid}>
        <Label className="field-label">Replicas</Label>
        <Input className="input" inputMode="numeric" />
      </TextField>
      <p className="subtle">0 stops every pod; the {workload?.kind ?? "workload"} stays, ready to scale up again.</p>
    </FormDialog>
  );
}

/** Starts a port-forward to a Service or a pod and says how it went. */
function useForward(app: AppModel) {
  const kube = app.kube!;
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const [starting, setStarting] = useState<string | null>(null);
  const refresh = () => void queryClient.invalidateQueries({ queryKey: [engine, "kubeApps"] });
  const forward = async (target: string, port: number) => {
    const key = `${target}:${port}`;
    const shown = `${target.split("/")[1]}:${port}`;
    setStarting(key);
    try {
      const f = await kubeApi.forwardStart(kube.context, kube.namespace, target, port, null);
      notify({ tone: "ok", title: `Forwarding 127.0.0.1:${f.localPort} to ${shown}`, action: f.localPort ? { label: "Open in Browser", run: () => openPort(`http://127.0.0.1:${f.localPort}`) } : undefined }, "success");
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't forward to ${shown}`, description: (e as { message: string }).message }, "failure");
    } finally {
      setStarting(null);
    }
  };
  const [stopping, setStopping] = useState<string | null>(null);
  const stop = async (id: string) => {
    setStopping(id);
    try {
      await kubeApi.forwardStop(id);
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't stop the port-forward", description: (e as { message: string }).message }, "failure");
    } finally {
      setStopping(null);
      refresh();
    }
  };
  return { forward, stop, starting, stopping };
}

/** The TCP ports a workload's containers declare, which a pod can be forwarded on. */
function podPorts(w: AppWorkload): number[] {
  return [...new Set(w.containers.flatMap((c) => c.ports.filter((p) => p.hostPort == null && p.protocol === "tcp").map((p) => p.containerPort)))].sort((a, b) => a - b);
}

/** A workload's CPU and memory: its pods' summed, with how they moved while the page was open. */
function WorkloadUsage({ context, namespace, w, metrics }: { context: string; namespace: string; w: AppWorkload; metrics: KubeMetrics | undefined }) {
  const pods = (w.pods ?? []).map((p) => p.name);
  const u = metrics?.available ? workloadUsage(metrics.pods, namespace, pods) : null;
  if (!u) return null;
  const keys = pods.map((p) => usageKey(context, "pod", namespace, p));
  return (
    <span className="kube-workload-usage">
      <span className="kube-usage-label">CPU</span>
      <Usage value={u.cpuMillis} series={sumSeries(keys, "cpu")} label={`CPU of ${w.name}`} format={formatCpu} />
      <span className="kube-usage-label">Memory</span>
      <Usage value={u.memoryBytes} series={sumSeries(keys, "memory")} label={`Memory of ${w.name}`} format={formatMemory} />
    </span>
  );
}

function WorkloadsPanel({
  app,
  allowed,
  busy,
  onRestart,
  onScale,
  onDelete,
  onLogs,
  onShell,
}: {
  app: AppModel;
  allowed: Permission;
  busy: boolean;
  onRestart: (w: AppWorkload) => void;
  onScale: (w: AppWorkload) => void;
  onDelete: (w: AppWorkload) => void;
  onLogs: (c: AppContainer) => void;
  onShell: (target: PodContainer) => void;
}) {
  const headingId = useId();
  const { forward, starting } = useForward(app);
  const forwardWhy = allowed("forward");
  const metrics = useKubeMetrics(app.kube?.context, app.kube?.namespace ?? null, "pods");
  useUsageVersion();
  return (
    <div className="kube-workloads">
      {app.workloads.map((w, i) => {
        const lamp = workloadLamp(w);
        const ports = podPorts(w);
        const restartWhy = allowed("restart", w.kind);
        const scaleWhy = allowed("scale", w.kind);
        const deleteWhy = allowed("delete", w.kind);
        const execWhy = allowed("exec");
        return (
          <section key={w.name} className="kube-workload" aria-labelledby={`${headingId}-${i}`}>
            <header className="kube-workload-head">
              <Lamp spec={lamp} hideLabel />
              <h3 id={`${headingId}-${i}`} className="kube-workload-name mono" translate="no">
                {w.name}
              </h3>
              <span className="app-role">{w.kind}</span>
              <span className="subtle num">{w.kind === "Job" ? `${w.ready ?? 0} of ${w.replicas} completed` : `${w.ready ?? 0} of ${w.replicas} ready`}</span>
              {app.kube && <WorkloadUsage context={app.kube.context} namespace={app.kube.namespace} w={w} metrics={metrics.data} />}
              <span className="toolbar-spacer" />
              {canRestart(w) && (
                <IconButton size="sm" icon={RotateCw} label={`Restart ${w.name}`} tooltip={restartWhy ?? "Restart (rolls out new pods)"} isDisabled={busy || !!restartWhy} onPress={() => onRestart(w)} />
              )}
              {canScale(w) && <IconButton size="sm" icon={Layers} label={`Scale ${w.name}`} tooltip={scaleWhy ?? "Scale…"} isDisabled={busy || !!scaleWhy} onPress={() => onScale(w)} />}
              <IconButton size="sm" icon={Trash} label={`Delete ${w.name}`} tooltip={deleteWhy ?? "Delete…"} isDisabled={busy || !!deleteWhy} onPress={() => onDelete(w)} />
            </header>
            <ul className="kube-containers" aria-label={`Containers in ${w.name}`}>
              {appContainers({ workloads: [w] }).map((c) => {
                const cl = serviceLamp(c);
                const note = roleNote(c);
                const running = (w.pods ?? []).length > 0 && c.state === "running";
                const first = podContainers(w, c)[0];
                return (
                  <li key={c.name} className="kube-container" data-role={c.role}>
                    <Lamp spec={cl} hideLabel size={12} />
                    <span className="kube-container-name mono" translate="no">
                      {c.containerName ?? c.name}
                    </span>
                    {c.role !== "main" && <span className="app-role">{ROLE_LABEL[c.role]}</span>}
                    <span className="kube-container-state">{cl.label}</span>
                    {!!c.restarts && <span className="subtle">{pluralize(c.restarts, "restart")}</span>}
                    <span className="code truncate subtle" title={c.image ?? undefined} translate="no">
                      {c.image}
                    </span>
                    {note && <span className="subtle kube-container-note">{note}</span>}
                    <span className="toolbar-spacer" />
                    <IconButton size="sm" icon={ScrollText} label={`Logs of ${c.name}`} tooltip="Logs" isDisabled={!first} onPress={() => onLogs(c)} />
                    <IconButton
                      size="sm"
                      icon={SquareTerminal}
                      label={`Open a shell in ${c.name}`}
                      tooltip={execWhy ?? (running ? "Open Shell" : "Open Shell (it isn't running)")}
                      isDisabled={!running || !first || !!execWhy}
                      onPress={() => first && onShell(first)}
                    />
                  </li>
                );
              })}
            </ul>
            {(w.pods ?? []).length > 0 && (
              <ul className="kube-pods" aria-label={`Pods of ${w.name}`}>
                {(w.pods ?? []).map((p) => (
                  <li key={p.name} className="kube-pod">
                    <span className="mono" translate="no">
                      {p.name}
                    </span>
                    <span className="subtle">
                      {p.phase}
                      {p.reason ? ` · ${p.reason}` : ""} · {p.ready} of {p.containers} ready{p.restarts ? ` · ${pluralize(p.restarts, "restart")}` : ""}
                    </span>
                    {p.node && (
                      <span className="subtle mono truncate" translate="no">
                        {p.node}
                      </span>
                    )}
                    {p.phase === "Running" &&
                      ports.map((port) => {
                        const target = `pod/${p.name}`;
                        const active = app.kube!.forwards.find((f) => f.target === target && f.remotePort === port);
                        return active?.localPort ? (
                          <Button key={port} size="sm" variant="quiet" icon={ExternalLink} onPress={() => openPort(`http://127.0.0.1:${active.localPort}`)}>
                            127.0.0.1:{active.localPort}
                          </Button>
                        ) : (
                          <Button
                            key={port}
                            size="sm"
                            variant="quiet"
                            icon={Plug}
                            aria-label={`Forward ${port} of ${p.name} to this PC`}
                            isPending={starting === `${target}:${port}`}
                            isDisabled={!!forwardWhy}
                            onPress={() => void forward(target, port)}
                          >
                            Forward {port}
                          </Button>
                        );
                      })}
                  </li>
                ))}
              </ul>
            )}
          </section>
        );
      })}
    </div>
  );
}

function ServicesPanel({ app, allowed }: { app: AppModel; allowed: Permission }) {
  const kube = app.kube!;
  const { forward: start, stop, starting, stopping } = useForward(app);
  const forwardWhy = allowed("forward");
  const forward = (service: string, port: number) => start(`service/${service}`, port);
  if (kube.services.length === 0 && kube.forwards.length === 0) {
    return <EmptyState title="No Services">Nothing in {kube.namespace} selects this app's pods, so other pods reach them only by pod address.</EmptyState>;
  }
  return (
    <div className="kube-services">
      {kube.forwards.length > 0 && (
        <section className="kube-forwards" aria-label="Port-forwards">
          <h3 className="kube-section-title">Port-forwards</h3>
          <ul>
            {kube.forwards.map((f) => (
              <li key={f.id} className="kube-forward">
                <Plug size={14} aria-hidden="true" />
                <span className="mono" translate="no">
                  127.0.0.1:{f.localPort ?? "…"} → {f.target}:{f.remotePort}
                </span>
                <span className="toolbar-spacer" />
                {f.localPort && (
                  <Button size="sm" icon={ExternalLink} onPress={() => openPort(`http://127.0.0.1:${f.localPort}`)}>
                    Open
                  </Button>
                )}
                <Button size="sm" icon={Unplug} isPending={stopping === f.id} isDisabled={stopping !== null} onPress={() => void stop(f.id)}>
                  Stop
                </Button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {kube.services.map((s) => (
        <section key={s.name} className="kube-service" aria-label={`Service ${s.name}`}>
          <header className="kube-workload-head">
            <NetworkIcon size={14} aria-hidden="true" />
            <h3 className="kube-workload-name mono" translate="no">
              {s.name}
            </h3>
            <span className="app-role">{s.kind}</span>
            <span className="subtle mono" translate="no">
              {s.clusterIp ?? "headless"}
            </span>
            {s.workloads.length > 0 && <span className="subtle">→ {s.workloads.join(", ")}</span>}
          </header>
          <ul className="kube-containers">
            {s.ports.map((p) => {
              const key = `${s.name}:${p.port}`;
              const active = kube.forwards.find((f) => f.target === `service/${s.name}` && f.remotePort === p.port);
              return (
                <li key={key} className="kube-container">
                  <span className="mono" translate="no">
                    {p.name ? `${p.name} ` : ""}
                    {p.port} → {p.targetPort ?? p.port}/{p.protocol}
                    {p.nodePort ? ` · node port ${p.nodePort}` : ""}
                  </span>
                  {s.external.map((host) => (
                    <Button key={host} size="sm" variant="quiet" icon={ExternalLink} onPress={() => openPort(`http://${host}:${p.port}`)}>
                      {host}:{p.port}
                    </Button>
                  ))}
                  <span className="toolbar-spacer" />
                  {p.protocol === "tcp" && !active && (
                    <Button size="sm" icon={Plug} isPending={starting === key} isDisabled={!!forwardWhy || s.workloads.length === 0} onPress={() => void forward(s.name, p.port)}>
                      Forward to This PC
                    </Button>
                  )}
                  {forwardWhy && <span className="subtle">{forwardWhy}</span>}
                </li>
              );
            })}
          </ul>
        </section>
      ))}
    </div>
  );
}

function ClaimsPanel({ app }: { app: AppModel }) {
  const kube = app.kube!;
  if (kube.claims.length === 0) return <EmptyState title="No claims">This app keeps no data in PersistentVolumeClaims; anything it writes goes when its pods do.</EmptyState>;
  return (
    <ul className="kube-claims" aria-label="PersistentVolumeClaims">
      {kube.claims.map((c) => {
        const users = app.edges.filter((e) => e.kind === "volume" && e.to === c.name).map((e) => e.from);
        return (
          <li key={c.name} className="kube-container">
            <HardDrive size={14} aria-hidden="true" />
            <span className="mono" translate="no">
              {c.name}
            </span>
            <span className="app-role">{c.phase ?? "Unknown"}</span>
            <span className="subtle">{[c.capacity, c.storageClass, c.accessModes.join(", ")].filter(Boolean).join(" · ")}</span>
            <span className="toolbar-spacer" />
            {users.length > 0 && <span className="subtle">Mounted by {users.join(", ")}</span>}
          </li>
        );
      })}
    </ul>
  );
}

/** A Kubernetes app: the same graph, roles and logs as a Compose app, plus pods, Services, claims and events. */
export function KubeAppPage() {
  const { namespace = "", name = "" } = useParams();
  return <KubeApp key={`${namespace}/${name}`} />;
}

/** Keyed by the route so an open shell or log never stays attached to the previous app. */
function KubeApp() {
  const { namespace: rawNs = "", name: raw = "" } = useParams();
  const namespace = decodeURIComponent(rawNs);
  const name = decodeURIComponent(raw);
  const navigate = useNavigate();
  const engine = useActiveKind();
  const focus = useDetailFocus();
  const [params, setParams] = useSearchParams();
  const { confirm } = useUi();
  const { jobs } = useActivity();
  const status = useKubeStatus();
  const context = status.data?.context ?? null;
  // The page sits at the polling budget, so while Workloads reads CPU and memory every 15 seconds,
  // the app is read every 7.5 seconds instead of every 5 (docs/performance.md).
  const apps = useKubeApps(context, namespace, params.get("tab") === "workloads" ? 7_500 : 5_000);
  const app = apps.data?.apps.find((a) => a.name === name);
  const allowed = useKubePermissions(app);
  const kubeJob = useKubeJob();
  const [scaling, setScaling] = useState<AppWorkload | null>(null);
  const [logsOf, setLogsOf] = useState<string | null>(null);
  const [shell, setShell] = useState<PodContainer | null>(null);
  const tab = params.get("tab") ?? "graph";
  const setTab = (k: string) => setParams((x) => (x.set("tab", k), x), { replace: true });
  const troubled = !!app && ["unhealthy", "failed", "partial", "starting"].includes(app.status.phase);
  const id = app?.kube?.id ?? `k8s/${namespace}/${name}`;
  const diagnose = useAssist({ label: "Diagnose", subject: name, enabled: troubled, input: () => ({ assist: "kubeApp", engine, id }) });
  const noteCount = useAppNoteCount(id);

  const href = `/apps/k8s/${encodeURIComponent(namespace)}/${encodeURIComponent(name)}`;
  const busyJob = jobs.find((j) => j.kind === "task" && j.status === "running" && (j.title.endsWith(` ${name}`) || j.title.endsWith(` in ${name}`)));
  const logScope = useMemo(() => ({ kind: "app" as const, name: id }), [id]);
  const logRules = useMemo<AlertTarget>(() => ({ kind: "kube", id, name, context: app?.kube?.context ?? context }), [id, name, app?.kube?.context, context]);

  const logSources = useMemo<LogSource[]>(() => {
    if (!app?.kube) return [];
    const { context: ctx, namespace: ns } = app.kube;
    let color = 0;
    return app.workloads.flatMap((w) =>
      appContainers({ workloads: [w] })
        .filter((c) => !logsOf || c.name === logsOf)
        .flatMap((c) => {
          const tone = color++ % 8;
          const pods = podContainers(w, c).slice(0, 5);
          return pods.map((p) => ({
            id: `${p.pod}/${p.container}`,
            name: pods.length > 1 ? `${c.name} · ${p.pod.slice(-5)}` : c.name,
            state: c.state,
            color: tone,
            follow: (tail: number, jobId: string, on: Parameters<NonNullable<LogSource["follow"]>>[2], view?: FeedSpec) =>
              kubeApi.followLogs(ctx, ns, p.pod, p.container, tail, jobId, on, view),
          }));
        }),
    );
  }, [app, logsOf]);

  if (status.isPending || (!!context && apps.isPending)) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label="Loading app" />
      </div>
    );
  }
  if (!app || !app.kube) {
    const why = status.data?.problem ?? apps.error?.message ?? (context ? `Nothing in ${namespace} on ${context} belongs to it now.` : "Choose a Kubernetes context on the Apps page first.");
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="This app isn't here anymore"
          actions={
            <Button variant="primary" onPress={() => navigate("/apps")}>
              Back to Apps
            </Button>
          }
        >
          {why}
        </EmptyState>
      </div>
    );
  }

  const kube = app.kube;
  const lamp: LampSpec = busyJob ? { tone: "info", label: `${busyJob.title.split(" ")[0]}…`, icon: LoaderCircle, spin: true } : appLamp(app);
  const restartable = app.workloads.filter(canRestart);
  const restartWhy = allowed("restart");
  const web = app.endpoints.map((e) => portUrl({ hostIp: e.hostIp, hostPort: e.hostPort, containerPort: e.containerPort, protocol: e.protocol })).find((u) => !!u) ?? null;
  const target = (w: AppWorkload) => ({ kind: w.kind ?? "Pod", name: objectName(w.name) });
  const worst = troubled ? kube.events[0] : undefined;

  const restartAll = () =>
    kubeJob(kube.context, { action: "restart", namespace: kube.namespace, workloads: restartable.map(target) }, `Restart ${name}`, `Restarted ${name}`, href);
  const restartOne = (w: AppWorkload) =>
    kubeJob(kube.context, { action: "restart", namespace: kube.namespace, workloads: [target(w)] }, `Restart ${w.name} in ${name}`, `Restarted ${w.name} in ${name}`, href);
  const deleteOne = async (w: AppWorkload) => {
    const ok = await confirm({
      title: `Delete ${w.kind} ${w.name}?`,
      body: `Its pods stop and are deleted from ${kube.namespace} on ${kube.context}. Services and claims stay. Applying its manifest again brings it back.`,
      confirmLabel: `Delete ${w.kind}`,
    });
    if (ok) kubeJob(kube.context, { action: "delete", namespace: kube.namespace, objects: [target(w)] }, `Delete ${w.name} in ${name}`, `Deleted ${w.name} in ${name}`);
  };
  const deleteApp = async () => {
    const parts = [...app.workloads.map((w) => `${w.kind} ${w.name}`), ...kube.services.map((s) => `Service ${s.name}`)];
    const ok = await confirm({
      title: `Delete ${name}?`,
      body: (
        <>
          <p>
            Deletes {parts.join(", ")} from {kube.namespace} on {kube.context}.
          </p>
          {kube.claims.length > 0 && <p>Its claims ({kube.claims.map((c) => c.name).join(", ")}) and their data stay.</p>}
        </>
      ),
      confirmLabel: "Delete App",
    });
    if (ok) {
      kubeJob(
        kube.context,
        { action: "delete", namespace: kube.namespace, objects: [...app.workloads.map(target), ...kube.services.map((s) => ({ kind: "Service", name: s.name }))] },
        `Remove ${name}`,
        `Removed ${name}`,
      );
    }
  };
  const showLogs = (c: AppContainer) => {
    setLogsOf(c.name);
    setTab("logs");
  };
  const openShell = (t: PodContainer) => {
    setShell(t);
    setTab("shell");
  };

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/apps">Apps</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={name}
          status={
            <>
              <Lamp spec={lamp} />
              <span className="app-origin" title={`kubectl context ${kube.context}`}>
                <ShipWheel size={11} aria-hidden="true" /> Kubernetes
              </span>
              {app.status.detail ? <MetaItem>{app.status.detail}</MetaItem> : <MetaItem>{pluralize(app.workloads.length, "workload")}</MetaItem>}
              {app.status.inits > 0 && (
                <MetaItem title="Init containers and Jobs run once, before what waits on them.">
                  {app.status.initsDone} of {pluralize(app.status.inits, "init step")} done
                </MetaItem>
              )}
              {diagnose.button}
            </>
          }
          actions={
            <>
              <IconButton icon={Trash} label={`Delete ${name}`} tooltip={allowed("delete") ?? "Delete app…"} isDisabled={!!busyJob || !!allowed("delete")} onPress={() => void deleteApp()} />
              <Button icon={RotateCw} isDisabled={!!busyJob || restartable.length === 0 || !!restartWhy} onPress={restartAll}>
                Restart
              </Button>
              {web && (
                <Button variant="primary" icon={ExternalLink} onPress={() => openPort(web)}>
                  Open in Browser
                </Button>
              )}
            </>
          }
        />
        {diagnose.panel}
        <Facts label={`About ${name}`}>
          <Fact icon={ShipWheel} label="Context">
            <span className="mono truncate fact-line" title={kube.context} translate="no">
              {kube.context}
            </span>
          </Fact>
          <Fact icon={FileText} label="Namespace">
            <span className="mono" translate="no">
              {kube.namespace}
            </span>
          </Fact>
          <Fact icon={Blocks} label="Grouped by">
            {GROUPED_BY[kube.groupedBy] ?? kube.groupedBy}
          </Fact>
          <Fact icon={NetworkIcon} label="Services">
            <span className="mono truncate fact-line" translate="no">
              {kube.services.map((s) => s.name).join(", ") || <span className="subtle">None</span>}
            </span>
          </Fact>
        </Facts>
      </Collapsible>

      {worst && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={`${worst.reason} on ${worst.objectKind.toLowerCase()} ${worst.objectName}`}>
          {worst.message}
        </Banner>
      )}

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setTab(String(k))}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="App views">
            <Tab id="graph" className="tab">
              Graph
            </Tab>
            <Tab id="workloads" className="tab">
              Workloads ({app.workloads.length})
            </Tab>
            <Tab id="logs" className="tab">
              Logs
            </Tab>
            <Tab id="events" className="tab">
              Events ({kube.events.length})
            </Tab>
            <Tab id="services" className="tab">
              Services ({kube.services.length})
            </Tab>
            <Tab id="storage" className="tab">
              Storage ({kube.claims.length})
            </Tab>
            <Tab id="notes" className="tab">
              Notes{noteCount > 0 && ` (${noteCount})`}
            </Tab>
            {shell && (
              <Tab id="shell" className="tab">
                Shell: {shell.name}
              </Tab>
            )}
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="graph" className="tab-panel">
          <ServiceGraph app={app} nodeHref={() => null} menus={false} />
        </TabPanel>
        <TabPanel id="workloads" className="tab-panel">
          <WorkloadsPanel
            app={app}
            allowed={allowed}
            busy={!!busyJob}
            onRestart={restartOne}
            onScale={setScaling}
            onDelete={(w) => void deleteOne(w)}
            onLogs={showLogs}
            onShell={openShell}
          />
        </TabPanel>
        <TabPanel id="logs" className="tab-panel">
          {logsOf && (
            <div className="kube-logs-scope" role="status">
              <span>
                Showing <strong className="mono">{logsOf}</strong>
              </span>
              <Button size="sm" variant="quiet" onPress={() => setLogsOf(null)}>
                Show All Containers
              </Button>
            </div>
          )}
          {allowed("logs") ? (
            <EmptyState title="Logs aren't available">{allowed("logs")}</EmptyState>
          ) : logSources.length === 0 ? (
            <EmptyState title="Nothing to show yet">Once the app has pods, every container's output streams here together.</EmptyState>
          ) : (
            <Logs sources={logSources} label={name} initialTail={300} emptyText="Waiting for output…" saved={logScope} alerts={logRules} />
          )}
        </TabPanel>
        <TabPanel id="events" className="tab-panel">
          <EventList events={kube.events} />
        </TabPanel>
        <TabPanel id="services" className="tab-panel">
          <ServicesPanel app={app} allowed={allowed} />
        </TabPanel>
        <TabPanel id="storage" className="tab-panel">
          <ClaimsPanel app={app} />
        </TabPanel>
        <TabPanel id="notes" className="tab-panel">
          <AppNotesPanel app={id} />
        </TabPanel>
        {shell && (
          <TabPanel id="shell" className="tab-panel" shouldForceMount>
            <ContainerTerminal
              containerId={`${shell.pod}/${shell.container}`}
              containerName={`${shell.container} in ${shell.pod}`}
              state="running"
              isVisible={tab === "shell"}
              open={(session, cols, rows, onEvent) => kubeApi.terminalOpen(kube.context, kube.namespace, shell.pod, shell.container, session, cols, rows, onEvent)}
            />
          </TabPanel>
        )}
      </Tabs>

      <ScaleDialog
        key={scaling?.name ?? ""}
        workload={scaling}
        onClose={() => setScaling(null)}
        onScale={(replicas) => {
          const w = scaling!;
          kubeJob(kube.context, { action: "scale", namespace: kube.namespace, workload: target(w), replicas }, `Scale ${w.name} in ${name}`, `Scaled ${w.name} in ${name} to ${replicas}`);
          setScaling(null);
        }}
      />
    </div>
  );
}
