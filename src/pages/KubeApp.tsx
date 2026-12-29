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
import { T, useT, type Translate } from "../lib/i18n";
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

/** What grouped an app's objects into it, by the key the backend sends. */
function groupedBy(key: string, t: Translate): string {
  switch (key) {
    case "app.kubernetes.io/part-of":
    case "app.kubernetes.io/instance":
      return t("kubeApp.groupedBy.label", "{{key}} label", { key });
    case "meta.helm.sh/release-name":
      return t("kubeApp.groupedBy.helm", "Helm release");
    case "namespace":
      return t("kubeApp.groupedBy.namespace", "Namespace (no app label)");
    default:
      return key;
  }
}

function workloadLamp(w: AppWorkload, t: Translate): LampSpec {
  const lamps = w.containers.map(serviceLamp);
  const order = ["danger", "warn", "info", "idle", "ok"];
  return lamps.sort((a, b) => order.indexOf(a.tone) - order.indexOf(b.tone))[0] ?? { tone: "idle", label: t("kubeApp.workloads.noContainers", "No containers"), icon: LoaderCircle };
}

/** Each long-running container's pods, then each pod's init containers. */
function podContainers(w: AppWorkload, c: AppContainer): PodContainer[] {
  if (!c.containerName) return [];
  return (w.pods ?? []).map((p) => ({ pod: p.name, container: c.containerName!, name: c.name }));
}

function EventList({ events }: { events: KubeEvent[] }) {
  const t = useT();
  if (events.length === 0)
    return (
      <EmptyState title={t("kubeApp.events.empty.title", "No warnings")}>
        {t("kubeApp.events.empty.body", "Kubernetes hasn't reported anything wrong with this app's objects lately.")}
      </EmptyState>
    );
  return (
    <ul className="kube-events" aria-label={t("kubeApp.events.label", "Warning events, newest first")}>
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
  const t = useT();
  const [value, setValue] = useState(String(workload?.replicas ?? ""));
  const replicas = Number(value);
  const valid = value.trim() !== "" && Number.isInteger(replicas) && replicas >= 0 && replicas <= 1000;
  const kind = workload?.kind;
  return (
    <FormDialog
      isOpen={!!workload}
      onOpenChange={(open) => !open && onClose()}
      title={workload ? t("kubeApp.scale.title", "Scale {{name}}", { name: workload.name }) : t("kubeApp.scale.titleNone", "Scale")}
      submitLabel={t("kubeApp.scale.submit", "Scale")}
      onSubmit={() => {
        if (!valid) return false;
        onScale(replicas);
      }}
    >
      <TextField className="field" value={value} onChange={setValue} autoFocus isInvalid={value !== "" && !valid}>
        <Label className="field-label">{t("kubeApp.scale.replicas", "Replicas")}</Label>
        <Input className="input" inputMode="numeric" />
      </TextField>
      <p className="subtle">
        {kind != null
          ? t("kubeApp.scale.hint", "0 stops every pod; the {{kind}} stays, ready to scale up again.", { kind })
          : t("kubeApp.scale.hintWorkload", "0 stops every pod; the workload stays, ready to scale up again.")}
      </p>
    </FormDialog>
  );
}

/** Starts a port-forward to a Service or a pod and says how it went. */
function useForward(app: AppModel) {
  const t = useT();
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
      notify(
        {
          tone: "ok",
          title: t("kubeApp.forward.started", "Forwarding {{address}} to {{target}}", { address: `127.0.0.1:${f.localPort}`, target: shown }),
          action: f.localPort ? { label: t("kubeApp.openInBrowser", "Open in Browser"), run: () => openPort(`http://127.0.0.1:${f.localPort}`) } : undefined,
        },
        "success",
      );
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: t("kubeApp.forward.failed", "Couldn't forward to {{target}}", { target: shown }), description: (e as { message: string }).message }, "failure");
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
      notify({ tone: "danger", title: t("kubeApp.forward.stopFailed", "Couldn't stop the port-forward"), description: (e as { message: string }).message }, "failure");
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
  const t = useT();
  const pods = (w.pods ?? []).map((p) => p.name);
  const u = metrics?.available ? workloadUsage(metrics.pods, namespace, pods) : null;
  if (!u) return null;
  const keys = pods.map((p) => usageKey(context, "pod", namespace, p));
  return (
    <span className="kube-workload-usage">
      <span className="kube-usage-label">{t("kubeApp.usage.cpu", "CPU")}</span>
      <Usage value={u.cpuMillis} series={sumSeries(keys, "cpu")} label={t("kubeApp.usage.cpuOf", "CPU of {{name}}", { name: w.name })} format={formatCpu} />
      <span className="kube-usage-label">{t("kubeApp.usage.memory", "Memory")}</span>
      <Usage value={u.memoryBytes} series={sumSeries(keys, "memory")} label={t("kubeApp.usage.memoryOf", "Memory of {{name}}", { name: w.name })} format={formatMemory} />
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
  const t = useT();
  const headingId = useId();
  const { forward, starting } = useForward(app);
  const forwardWhy = allowed("forward");
  const metrics = useKubeMetrics(app.kube?.context, app.kube?.namespace ?? null, "pods");
  useUsageVersion();
  return (
    <div className="kube-workloads">
      {app.workloads.map((w, i) => {
        const lamp = workloadLamp(w, t);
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
              <span className="subtle num">
                {w.kind === "Job"
                  ? t("kubeApp.workloads.completed", "{{done}} of {{total}} completed", { done: w.ready ?? 0, total: w.replicas })
                  : t("kubeApp.workloads.ready", "{{ready}} of {{total}} ready", { ready: w.ready ?? 0, total: w.replicas })}
              </span>
              {app.kube && <WorkloadUsage context={app.kube.context} namespace={app.kube.namespace} w={w} metrics={metrics.data} />}
              <span className="toolbar-spacer" />
              {canRestart(w) && (
                <IconButton
                  size="sm"
                  icon={RotateCw}
                  label={t("kubeApp.workloads.restart", "Restart {{name}}", { name: w.name })}
                  tooltip={restartWhy ?? t("kubeApp.workloads.restartTooltip", "Restart (rolls out new pods)")}
                  isDisabled={busy || !!restartWhy}
                  onPress={() => onRestart(w)}
                />
              )}
              {canScale(w) && (
                <IconButton
                  size="sm"
                  icon={Layers}
                  label={t("kubeApp.workloads.scale", "Scale {{name}}", { name: w.name })}
                  tooltip={scaleWhy ?? t("kubeApp.workloads.scaleTooltip", "Scale…")}
                  isDisabled={busy || !!scaleWhy}
                  onPress={() => onScale(w)}
                />
              )}
              <IconButton
                size="sm"
                icon={Trash}
                label={t("kubeApp.workloads.delete", "Delete {{name}}", { name: w.name })}
                tooltip={deleteWhy ?? t("kubeApp.workloads.deleteTooltip", "Delete…")}
                isDisabled={busy || !!deleteWhy}
                onPress={() => onDelete(w)}
              />
            </header>
            <ul className="kube-containers" aria-label={t("kubeApp.workloads.containers", "Containers in {{name}}", { name: w.name })}>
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
                    {!!c.restarts && <span className="subtle">{t("kubeApp.workloads.restarts", { one: "{{count}} restart", other: "{{count}} restarts" }, { count: c.restarts })}</span>}
                    <span className="code truncate subtle" title={c.image ?? undefined} translate="no">
                      {c.image}
                    </span>
                    {note && <span className="subtle kube-container-note">{note}</span>}
                    <span className="toolbar-spacer" />
                    <IconButton
                      size="sm"
                      icon={ScrollText}
                      label={t("kubeApp.workloads.logs", "Logs of {{name}}", { name: c.name })}
                      tooltip={t("kubeApp.workloads.logsTooltip", "Logs")}
                      isDisabled={!first}
                      onPress={() => onLogs(c)}
                    />
                    <IconButton
                      size="sm"
                      icon={SquareTerminal}
                      label={t("kubeApp.workloads.shell", "Open a shell in {{name}}", { name: c.name })}
                      tooltip={execWhy ?? (running ? t("kubeApp.workloads.shellTooltip", "Open Shell") : t("kubeApp.workloads.shellStopped", "Open Shell (it isn't running)"))}
                      isDisabled={!running || !first || !!execWhy}
                      onPress={() => first && onShell(first)}
                    />
                  </li>
                );
              })}
            </ul>
            {(w.pods ?? []).length > 0 && (
              <ul className="kube-pods" aria-label={t("kubeApp.workloads.pods", "Pods of {{name}}", { name: w.name })}>
                {(w.pods ?? []).map((p) => (
                  <li key={p.name} className="kube-pod">
                    <span className="mono" translate="no">
                      {p.name}
                    </span>
                    <span className="subtle">
                      {p.phase}
                      {p.reason ? ` · ${p.reason}` : ""} · {t("kubeApp.workloads.podReady", "{{ready}} of {{total}} ready", { ready: p.ready, total: p.containers })}
                      {p.restarts ? ` · ${t("kubeApp.workloads.restarts", { one: "{{count}} restart", other: "{{count}} restarts" }, { count: p.restarts })}` : ""}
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
                            aria-label={t("kubeApp.workloads.forwardLabel", "Forward {{port}} of {{pod}} to this PC", { port: String(port), pod: p.name })}
                            isPending={starting === `${target}:${port}`}
                            isDisabled={!!forwardWhy}
                            onPress={() => void forward(target, port)}
                          >
                            {t("kubeApp.workloads.forward", "Forward {{port}}", { port: String(port) })}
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
  const t = useT();
  const kube = app.kube!;
  const { forward: start, stop, starting, stopping } = useForward(app);
  const forwardWhy = allowed("forward");
  const forward = (service: string, port: number) => start(`service/${service}`, port);
  if (kube.services.length === 0 && kube.forwards.length === 0) {
    return (
      <EmptyState title={t("kubeApp.services.empty.title", "No Services")}>
        {t("kubeApp.services.empty.body", "Nothing in {{namespace}} selects this app's pods, so other pods reach them only by pod address.", { namespace: kube.namespace })}
      </EmptyState>
    );
  }
  return (
    <div className="kube-services">
      {kube.forwards.length > 0 && (
        <section className="kube-forwards" aria-label={t("kubeApp.services.forwards", "Port-forwards")}>
          <h3 className="kube-section-title">{t("kubeApp.services.forwards", "Port-forwards")}</h3>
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
                    {t("kubeApp.services.open", "Open")}
                  </Button>
                )}
                <Button size="sm" icon={Unplug} isPending={stopping === f.id} isDisabled={stopping !== null} onPress={() => void stop(f.id)}>
                  {t("kubeApp.services.stop", "Stop")}
                </Button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {kube.services.map((s) => (
        // i18n-ignore: a Kubernetes kind and the object's name
        <section key={s.name} className="kube-service" aria-label={`Service ${s.name}`}>
          <header className="kube-workload-head">
            <NetworkIcon size={14} aria-hidden="true" />
            <h3 className="kube-workload-name mono" translate="no">
              {s.name}
            </h3>
            <span className="app-role">{s.kind}</span>
            <span className="subtle mono" translate="no">
              {s.clusterIp ?? t("kubeApp.services.headless", "headless")}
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
                    {p.nodePort ? ` · ${t("kubeApp.services.nodePort", "node port {{port}}", { port: String(p.nodePort) })}` : ""}
                  </span>
                  {s.external.map((host) => (
                    <Button key={host} size="sm" variant="quiet" icon={ExternalLink} onPress={() => openPort(`http://${host}:${p.port}`)}>
                      {host}:{p.port}
                    </Button>
                  ))}
                  <span className="toolbar-spacer" />
                  {p.protocol === "tcp" && !active && (
                    <Button size="sm" icon={Plug} isPending={starting === key} isDisabled={!!forwardWhy || s.workloads.length === 0} onPress={() => void forward(s.name, p.port)}>
                      {t("kubeApp.services.forward", "Forward to This PC")}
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
  const t = useT();
  const kube = app.kube!;
  if (kube.claims.length === 0)
    return (
      <EmptyState title={t("kubeApp.claims.empty.title", "No claims")}>
        {t("kubeApp.claims.empty.body", "This app keeps no data in PersistentVolumeClaims; anything it writes goes when its pods do.")}
      </EmptyState>
    );
  return (
    // i18n-ignore: a Kubernetes kind
    <ul className="kube-claims" aria-label="PersistentVolumeClaims">
      {kube.claims.map((c) => {
        const users = app.edges.filter((e) => e.kind === "volume" && e.to === c.name).map((e) => e.from);
        return (
          <li key={c.name} className="kube-container">
            <HardDrive size={14} aria-hidden="true" />
            <span className="mono" translate="no">
              {c.name}
            </span>
            <span className="app-role">{c.phase ?? t("kubeApp.claims.unknown", "Unknown")}</span>
            <span className="subtle">{[c.capacity, c.storageClass, c.accessModes.join(", ")].filter(Boolean).join(" · ")}</span>
            <span className="toolbar-spacer" />
            {users.length > 0 && <span className="subtle">{t("kubeApp.claims.mountedBy", "Mounted by {{workloads}}", { workloads: users.join(", ") })}</span>}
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
  const t = useT();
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
  const diagnose = useAssist({ label: t("kubeApp.diagnose", "Diagnose"), subject: name, enabled: troubled, input: () => ({ assist: "kubeApp", engine, id }) });
  const noteCount = useAppNoteCount(id);

  const href = `/apps/k8s/${encodeURIComponent(namespace)}/${encodeURIComponent(name)}`;
  // This page's own jobs by their titles in the language shown, with the lamp each shows; a title
  // from elsewhere still in English counts when it ends with the app's name.
  const ownJobs = useMemo(() => {
    const restarting = t("kubeApp.busy.restart", "Restart…");
    const labels = new Map([
      [t("kubeApp.jobs.restart", "Restart {{name}}", { name }), restarting],
      [t("kubeApp.jobs.remove", "Remove {{name}}", { name }), t("kubeApp.busy.remove", "Remove…")],
    ]);
    for (const w of app?.workloads ?? []) {
      labels.set(t("kubeApp.jobs.restartWorkload", "Restart {{workload}} in {{app}}", { workload: w.name, app: name }), restarting);
      labels.set(t("kubeApp.jobs.deleteWorkload", "Delete {{workload}} in {{app}}", { workload: w.name, app: name }), t("kubeApp.busy.delete", "Delete…"));
      labels.set(t("kubeApp.jobs.scale", "Scale {{workload}} in {{app}}", { workload: w.name, app: name }), t("kubeApp.busy.scale", "Scale…"));
    }
    return labels;
  }, [app?.workloads, name, t]);
  const busyJob = jobs.find((j) => j.kind === "task" && j.status === "running" && (ownJobs.has(j.title) || j.title.endsWith(` ${name}`) || j.title.endsWith(` in ${name}`)));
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
        <SkeletonRows rows={3} label={t("kubeApp.loading", "Loading app")} />
      </div>
    );
  }
  if (!app || !app.kube) {
    const why =
      status.data?.problem ??
      apps.error?.message ??
      (context
        ? t("kubeApp.missing.body", "Nothing in {{namespace}} on {{context}} belongs to it now.", { namespace, context })
        : t("kubeApp.missing.noContext", "Choose a Kubernetes context on the Apps page first."));
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("kubeApp.missing.title", "This app isn't here anymore")}
          actions={
            <Button variant="primary" onPress={() => navigate("/apps")}>
              {t("kubeApp.missing.back", "Back to Apps")}
            </Button>
          }
        >
          {why}
        </EmptyState>
      </div>
    );
  }

  const kube = app.kube;
  const lamp: LampSpec = busyJob ? { tone: "info", label: ownJobs.get(busyJob.title) ?? `${busyJob.title.split(" ")[0]}…`, icon: LoaderCircle, spin: true } : appLamp(app);
  const restartable = app.workloads.filter(canRestart);
  const restartWhy = allowed("restart");
  const web = app.endpoints.map((e) => portUrl({ hostIp: e.hostIp, hostPort: e.hostPort, containerPort: e.containerPort, protocol: e.protocol })).find((u) => !!u) ?? null;
  // i18n-ignore: a Kubernetes kind, sent to the backend
  const target = (w: AppWorkload) => ({ kind: w.kind ?? "Pod", name: objectName(w.name) });
  const worst = troubled ? kube.events[0] : undefined;

  const restartAll = () =>
    kubeJob(
      kube.context,
      { action: "restart", namespace: kube.namespace, workloads: restartable.map(target) },
      t("kubeApp.jobs.restart", "Restart {{name}}", { name }),
      t("kubeApp.jobs.restarted", "Restarted {{name}}", { name }),
      href,
    );
  const restartOne = (w: AppWorkload) =>
    kubeJob(
      kube.context,
      { action: "restart", namespace: kube.namespace, workloads: [target(w)] },
      t("kubeApp.jobs.restartWorkload", "Restart {{workload}} in {{app}}", { workload: w.name, app: name }),
      t("kubeApp.jobs.restartedWorkload", "Restarted {{workload}} in {{app}}", { workload: w.name, app: name }),
      href,
    );
  const deleteOne = async (w: AppWorkload) => {
    const kind = w.kind ?? "";
    const ok = await confirm({
      title: t("kubeApp.deleteWorkload.title", "Delete {{kind}} {{name}}?", { kind, name: w.name }),
      body: t("kubeApp.deleteWorkload.body", "Its pods stop and are deleted from {{namespace}} on {{context}}. Services and claims stay. Applying its manifest again brings it back.", {
        namespace: kube.namespace,
        context: kube.context,
      }),
      confirmLabel: t("kubeApp.deleteWorkload.confirm", "Delete {{kind}}", { kind }),
    });
    if (ok)
      kubeJob(
        kube.context,
        { action: "delete", namespace: kube.namespace, objects: [target(w)] },
        t("kubeApp.jobs.deleteWorkload", "Delete {{workload}} in {{app}}", { workload: w.name, app: name }),
        t("kubeApp.jobs.deletedWorkload", "Deleted {{workload}} in {{app}}", { workload: w.name, app: name }),
      );
  };
  const deleteApp = async () => {
    // i18n-ignore: each object as its Kubernetes kind and name
    const parts = [...app.workloads.map((w) => `${w.kind} ${w.name}`), ...kube.services.map((s) => `Service ${s.name}`)];
    const ok = await confirm({
      title: t("kubeApp.deleteApp.title", "Delete {{name}}?", { name }),
      body: (
        <>
          <p>{t("kubeApp.deleteApp.body", "Deletes {{objects}} from {{namespace}} on {{context}}.", { objects: parts.join(", "), namespace: kube.namespace, context: kube.context })}</p>
          {kube.claims.length > 0 && <p>{t("kubeApp.deleteApp.claims", "Its claims ({{claims}}) and their data stay.", { claims: kube.claims.map((c) => c.name).join(", ") })}</p>}
        </>
      ),
      confirmLabel: t("kubeApp.deleteApp.confirm", "Delete App"),
    });
    if (ok) {
      kubeJob(
        kube.context,
        // i18n-ignore: a Kubernetes kind, sent to the backend
        { action: "delete", namespace: kube.namespace, objects: [...app.workloads.map(target), ...kube.services.map((s) => ({ kind: "Service", name: s.name }))] },
        t("kubeApp.jobs.remove", "Remove {{name}}", { name }),
        t("kubeApp.jobs.removed", "Removed {{name}}", { name }),
      );
    }
  };
  const showLogs = (c: AppContainer) => {
    setLogsOf(c.name);
    setTab("logs");
  };
  const openShell = (next: PodContainer) => {
    setShell(next);
    setTab("shell");
  };

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/apps">{t("kubeApp.crumbs.apps", "Apps")}</Link>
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
              <span className="app-origin" title={t("kubeApp.origin.context", "kubectl context {{context}}", { context: kube.context })}>
                {/* i18n-ignore: a product name */}
                <ShipWheel size={11} aria-hidden="true" /> Kubernetes
              </span>
              {app.status.detail ? (
                <MetaItem>{app.status.detail}</MetaItem>
              ) : (
                <MetaItem>{t("kubeApp.meta.workloads", { one: "{{count}} workload", other: "{{count}} workloads" }, { count: app.workloads.length })}</MetaItem>
              )}
              {app.status.inits > 0 && (
                <MetaItem title={t("kubeApp.meta.initsHint", "Init containers and Jobs run once, before what waits on them.")}>
                  {t("kubeApp.meta.inits", { one: "{{done}} of {{count}} init step done", other: "{{done}} of {{count}} init steps done" }, { done: app.status.initsDone, count: app.status.inits })}
                </MetaItem>
              )}
              {diagnose.button}
            </>
          }
          actions={
            <>
              <IconButton
                icon={Trash}
                label={t("kubeApp.header.delete", "Delete {{name}}", { name })}
                tooltip={allowed("delete") ?? t("kubeApp.header.deleteTooltip", "Delete app…")}
                isDisabled={!!busyJob || !!allowed("delete")}
                onPress={() => void deleteApp()}
              />
              <Button icon={RotateCw} isDisabled={!!busyJob || restartable.length === 0 || !!restartWhy} onPress={restartAll}>
                {t("kubeApp.header.restart", "Restart")}
              </Button>
              {web && (
                <Button variant="primary" icon={ExternalLink} onPress={() => openPort(web)}>
                  {t("kubeApp.openInBrowser", "Open in Browser")}
                </Button>
              )}
            </>
          }
        />
        {diagnose.panel}
        <Facts label={t("kubeApp.facts.label", "About {{name}}", { name })}>
          <Fact icon={ShipWheel} label={t("kubeApp.facts.context", "Context")}>
            <span className="mono truncate fact-line" title={kube.context} translate="no">
              {kube.context}
            </span>
          </Fact>
          <Fact icon={FileText} label={t("kubeApp.facts.namespace", "Namespace")}>
            <span className="mono" translate="no">
              {kube.namespace}
            </span>
          </Fact>
          <Fact icon={Blocks} label={t("kubeApp.facts.groupedBy", "Grouped by")}>
            {groupedBy(kube.groupedBy, t)}
          </Fact>
          <Fact icon={NetworkIcon} label={t("kubeApp.facts.services", "Services")}>
            <span className="mono truncate fact-line" translate="no">
              {kube.services.map((s) => s.name).join(", ") || <span className="subtle">{t("kubeApp.facts.none", "None")}</span>}
            </span>
          </Fact>
        </Facts>
      </Collapsible>

      {worst && (
        <Banner
          tone="warn"
          icon={TriangleExclamationPoint}
          title={t("kubeApp.warning.title", "{{reason}} on {{kind}} {{name}}", { reason: worst.reason, kind: worst.objectKind.toLowerCase(), name: worst.objectName })}
        >
          {worst.message}
        </Banner>
      )}

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setTab(String(k))}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("kubeApp.tabs.label", "App views")}>
            <Tab id="graph" className="tab">
              {t("kubeApp.tabs.graph", "Graph")}
            </Tab>
            <Tab id="workloads" className="tab">
              {t("kubeApp.tabs.workloads", "Workloads ({{count}})", { count: app.workloads.length })}
            </Tab>
            <Tab id="logs" className="tab">
              {t("kubeApp.tabs.logs", "Logs")}
            </Tab>
            <Tab id="events" className="tab">
              {t("kubeApp.tabs.events", "Events ({{count}})", { count: kube.events.length })}
            </Tab>
            <Tab id="services" className="tab">
              {t("kubeApp.tabs.services", "Services ({{count}})", { count: kube.services.length })}
            </Tab>
            <Tab id="storage" className="tab">
              {t("kubeApp.tabs.storage", "Storage ({{count}})", { count: kube.claims.length })}
            </Tab>
            <Tab id="notes" className="tab">
              {noteCount > 0 ? t("kubeApp.tabs.notesCount", "Notes ({{count}})", { count: noteCount }) : t("kubeApp.tabs.notes", "Notes")}
            </Tab>
            {shell && (
              <Tab id="shell" className="tab">
                {t("kubeApp.tabs.shell", "Shell: {{name}}", { name: shell.name })}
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
                <T id="kubeApp.logs.showing" message="Showing {{container}}" values={{ container: <strong className="mono">{logsOf}</strong> }} />
              </span>
              <Button size="sm" variant="quiet" onPress={() => setLogsOf(null)}>
                {t("kubeApp.logs.showAll", "Show All Containers")}
              </Button>
            </div>
          )}
          {allowed("logs") ? (
            <EmptyState title={t("kubeApp.logs.unavailable", "Logs aren't available")}>{allowed("logs")}</EmptyState>
          ) : logSources.length === 0 ? (
            <EmptyState title={t("kubeApp.logs.empty.title", "Nothing to show yet")}>
              {t("kubeApp.logs.empty.body", "Once the app has pods, every container's output streams here together.")}
            </EmptyState>
          ) : (
            <Logs sources={logSources} label={name} initialTail={300} emptyText={t("kubeApp.logs.waiting", "Waiting for output…")} saved={logScope} alerts={logRules} />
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
              containerName={t("kubeApp.shell.name", "{{container}} in {{pod}}", { container: shell.container, pod: shell.pod })}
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
          kubeJob(
            kube.context,
            { action: "scale", namespace: kube.namespace, workload: target(w), replicas },
            t("kubeApp.jobs.scale", "Scale {{workload}} in {{app}}", { workload: w.name, app: name }),
            t("kubeApp.jobs.scaled", "Scaled {{workload}} in {{app}} to {{replicas}}", { workload: w.name, app: name, replicas }),
          );
          setScaling(null);
        }}
      />
    </div>
  );
}
