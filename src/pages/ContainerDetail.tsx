import { Boxes, Ellipsis, Gauge, Gpu as GpuIcon, Group, Hash, Layers, Pencil, Plug, RefreshCcw, RotateCw, SquareTerminal, Trash, TriangleExclamationPoint } from "lucide-react";
import { useMemo, useState, lazy, Suspense } from "react";
import { Breadcrumb, Breadcrumbs, Button as AriaButton, Link, Tab, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { Chart, JsonView } from "../components/Inspect";
import { LogViewer } from "../components/LogViewer";
import { ContainerTerminal } from "../components/Terminal";
import { ContainerFiles } from "../components/Files";
import { ContainerNetworkPanel } from "../components/NetDiag";
import { MountsPanel } from "../components/Mounts";
import { ContainerSummary } from "../components/ContainerSummary";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { containerLamp, IdCode, Lamp, statusText } from "../components/status";
import { OpenInBrowser } from "../components/OpenInBrowser";
import { CopyButton, DetailHeader, Endpoints, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { RemoteEndpoints } from "../components/RemotePorts";
import { restartPolicyLabel, specFromContainer, summarizeContainer } from "../lib/inspect";
import { RunDialog, type EditTarget } from "../components/RunDialog";
import { GpuFact, GpuStats } from "../components/GpuStats";
import { useContainersGpus } from "../lib/gpus";
import { useActiveKind } from "../lib/engine";
import { containerOpsMenu, runContainerOp } from "../components/ContainerOps";
import { podmanMenu, runPodmanAction } from "../components/podman/menu";
import { podOf, usePods, useQuadletStatus } from "../lib/podman";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, Segmented, SkeletonRows, StopIcon } from "../components/ui";
import { ButtonGroup } from "../components/pageControls";
import type { Container } from "../lib/api";
import { formatBytes, formatDateTime, formatPercent, formatRelative } from "../lib/format";
import { STATS_INTERVAL, useContainerAction, useContainers, useRemove, type StatsSample } from "../lib/queries";
import { useInspect } from "../lib/detailQueries";
import { useStats, useStatsHistory } from "../lib/containerStats";
import { useUi } from "../lib/ui";
import { useEngine } from "../lib/engine";
import { containerTrouble, TROUBLE_LABEL } from "../lib/ai";
import { checkForContainer, hasUpdate, useImageUpdates } from "../lib/imageUpdateResults";
import { useAssist } from "../components/ai/useAssist";
import { useFeature } from "../lib/features";
import { useExtensionTabs } from "../lib/quaysideExtensionsHost";
import { ExtensionTabLabel, ExtensionTabPanel, extensionTabName } from "../components/extensions/Tabs";
import { useT } from "../lib/i18n";
import { useLiveUpdatesPausedAt } from "../lib/liveUpdates";
import { LiveUpdatesButton, pausedTime } from "../components/LiveUpdatesControls";

// Loaded on first open, so the startup bundle pays nothing for the change timeline.
const TimelinePanel = lazy(() => import("../components/Timeline").then((m) => ({ default: m.TimelinePanel })));
// Loaded only while energy estimates are on in Labs.
const EnergyStats = lazy(() => import("../components/EnergyStats"));
// Loaded, and the container checked, only when its Portability tab opens.
const ContainerPortability = lazy(() => import("../components/ContainerPortability"));

const isActive = (c: Container) => c.state === "running" || c.state === "restarting" || c.state === "paused";

function rates(samples: StatsSample[], key: "rx" | "tx") {
  const out: number[] = [];
  for (let i = 1; i < samples.length; i++) {
    const seconds = (samples[i].t - samples[i - 1].t) / 1000;
    out.push(seconds > 0 ? Math.max(0, (samples[i][key] - samples[i - 1][key]) / seconds) : 0);
  }
  return out;
}

function StatsPanel({ container }: { container: Container }) {
  const t = useT();
  const running = container.state === "running";
  const stats = useStats(running);
  const history = useStatsHistory(container.id);
  const pausedAt = useLiveUpdatesPausedAt();
  const engine = useEngine().active?.kind;
  const energy = useFeature("energy");
  const slow = useAssist({
    label: t("containerDetail.statsPanel.whySlow", "Why Is It Slow?"),
    subject: container.name,
    enabled: running && !!engine,
    input: () => ({ assist: "performance", engine: engine!, id: container.id }),
  });
  if (!running) {
    return (
      <EmptyState title={t("containerDetail.statsPanel.notRunning", "Not running")} actions={null}>
        {t("containerDetail.statsPanel.startContainerSeeLive", "Start the container to see live CPU, memory and network usage.")}
      </EmptyState>
    );
  }
  const current = stats.find(container.id);
  if (!current) {
    // Opened while live updates are paused: nothing was sampled, and nothing will be until Resume.
    if (pausedAt !== null)
      return (
        <EmptyState title={t("liveUpdates.statsPausedTitle", "Live updates are paused")} actions={<LiveUpdatesButton />}>
          {t("liveUpdates.statsPausedBody", "Resume them to see live CPU, memory and network usage.")}
        </EmptyState>
      );
    return stats.isError ? (
      <Banner tone="warn" icon={TriangleExclamationPoint} title={t("containerDetail.statsPanel.liveUsageUnavailable", "Live usage is unavailable")}>
        {stats.error?.message}
      </Banner>
    ) : (
      <SkeletonRows rows={2} label={t("containerDetail.statsPanel.loadingUsage", "Loading usage")} />
    );
  }
  const rx = rates(history, "rx");
  const tx = rates(history, "tx");
  const memoryPeak = Math.max(...history.map((s) => s.memory), current.memoryUsedBytes);
  const memoryNote =
    current.memoryLimitBytes > 0
      ? t("containerDetail.statsPanel.memoryPeakOfLimit", "Peak {{peak}} of {{limit}} available", { peak: formatBytes(memoryPeak), limit: formatBytes(current.memoryLimitBytes) })
      : t("containerDetail.statsPanel.memoryPeak", "Peak {{peak}}", { peak: formatBytes(memoryPeak) });
  const cpuPeak = Math.max(...history.map((s) => s.cpu), current.cpuPercent ?? 0);
  return (
    <div style={{ display: "grid", gap: "var(--s3)" }}>
      <div className="charts">
        <Chart label={t("containerDetail.statsPanel.cpu", "CPU")} value={formatPercent(current.cpuPercent)} samples={history.map((s) => s.cpu)} max={1} note={t("containerDetail.statsPanel.cpuPeak", "Peak {{peak}}", { peak: formatPercent(cpuPeak) })} formatScale={formatPercent} />
        <Chart label={t("containerDetail.statsPanel.memory", "Memory")} value={formatBytes(current.memoryUsedBytes)} samples={history.map((s) => s.memory)} note={memoryNote} formatScale={formatBytes} />
        <Chart label={t("containerDetail.statsPanel.networkIn", "Network in")} value={`${formatBytes(rx.at(-1) ?? 0)}/s`} samples={rx} note={t("containerDetail.statsPanel.networkTotal", "{{size}} total", { size: formatBytes(current.netRxBytes) })} formatScale={(v) => `${formatBytes(v)}/s`} />
        <Chart label={t("containerDetail.statsPanel.networkOut", "Network out")} value={`${formatBytes(tx.at(-1) ?? 0)}/s`} samples={tx} note={t("containerDetail.statsPanel.networkTotal", "{{size}} total", { size: formatBytes(current.netTxBytes) })} formatScale={(v) => `${formatBytes(v)}/s`} />
      </div>
      <GpuStats container={container} />
      {energy && engine && (
        <Suspense fallback={null}>
          <EnergyStats engine={engine} history={history} cpuPercent={current.cpuPercent} />
        </Suspense>
      )}
      <div className="stats-live">
        <p className="subtle" style={{ fontSize: "var(--text-xs)" }}>
          {pausedAt !== null ? (
            t("liveUpdates.statsPaused", "Paused at {{time}}. The charts show what was sampled until then.", { time: pausedTime(pausedAt) })
          ) : (
            <>
              {t("containerDetail.statsPanel.sampled", "Sampled every {{seconds}} seconds while Quayside is visible.", { seconds: STATS_INTERVAL / 1000 })}{" "}
              {t("containerDetail.statsPanel.processes", { one: "{{count}} process running.", other: "{{count}} processes running." }, { count: current.pids })}
            </>
          )}
        </p>
        <LiveUpdatesButton />
      </div>
      {slow.button && <div className="stats-assist">{slow.button}</div>}
      {slow.panel}
    </div>
  );
}

function InspectPanel({ id, name }: { id: string; name: string }) {
  const t = useT();
  const inspect = useInspect("container", id);
  const [params, setParams] = useSearchParams();
  const view = params.get("view") === "json" ? "json" : "summary";
  if (inspect.isPending) return <SkeletonRows rows={8} label={t("containerDetail.inspectPanel.loadingDetails", "Loading details")} />;
  if (inspect.error)
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("containerDetail.inspectPanel.couldntLoadDetails", "Couldn't load details")} actions={<Button size="sm" onPress={() => void inspect.refetch()}>{t("containerDetail.inspectPanel.tryAgain", "Try Again")}</Button>}>
        {inspect.error.message}
      </Banner>
    );
  return (
    <div className="inspect">
      <div className="inspect-bar">
        <Segmented
          label={t("containerDetail.inspectPanel.showDetails", "Show details as")}
          value={view}
          onChange={(v) => setParams((p) => (p.set("view", v), p), { replace: true })}
          options={[
            { id: "summary", label: t("containerDetail.inspectPanel.summary", "Summary") },
            { id: "json", label: "JSON" },
          ]}
        />
      </div>
      {view === "summary" ? <ContainerSummary inspect={inspect.data} /> : <JsonView value={inspect.data} label={t("containerDetail.inspectPanel.detailsJson", "Details for {{name}} as JSON", { name })} />}
    </div>
  );
}

export function ContainerDetailPage() {
  const t = useT();
  const { id = "" } = useParams();
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const { data, isPending } = useContainers();
  const action = useContainerAction();
  const remove = useRemove("container");
  const { confirm } = useUi();
  const container = data?.find((c) => c.id === id || c.id.startsWith(id) || c.name === id);
  const tab = params.get("tab") ?? "logs";
  const focus = useDetailFocus("logs");
  const inspect = useInspect("container", container?.id);
  const summary = useMemo(() => (inspect.data ? summarizeContainer(inspect.data) : null), [inspect.data]);
  const imageInspect = useInspect("image", container?.image);
  const imageUpdates = useImageUpdates();
  const found = container ? checkForContainer(imageUpdates.data, container.image) : null;
  const imageUpdate = hasUpdate(found) ? found : null;
  const [editing, setEditing] = useState<EditTarget | null>(null);
  const { active: activeEngine, activeInfo } = useEngine();
  const engine = activeEngine?.kind;
  const activeKind = useActiveKind();
  const ids = useMemo(() => (container ? [container.id] : []), [container?.id]);
  const gpus = useContainersGpus(ids)(container?.id ?? "");
  const trouble = container ? containerTrouble(container, inspect.data) : null;
  const explain = useAssist({
    label: TROUBLE_LABEL[trouble ?? "stopped"],
    subject: container?.name ?? "",
    enabled: !!trouble && !!engine,
    input: () => ({ assist: "container", engine: engine!, id: container!.id, trouble: trouble! }),
  });
  const canEdit = !!container && !!inspect.data && !!container.name;
  // The tab shows while the flag is on, and for a link straight to it, which explains how to turn it on.
  const timeline = useFeature("change-timeline") || tab === "timeline";
  // Tabs Quayside extensions add to every container's page, while they're on.
  const extensionTabs = useExtensionTabs("container");
  // On Podman: the pod it's in, and whether Quadlet can run it as a service.
  const onPodman = activeKind === "podman";
  const pod = podOf(usePods({ enabled: onPodman }).data, container ?? { id: "" });
  const quadlet = useQuadletStatus(onPodman).data;
  const openEditor = (focus?: EditTarget["focus"]) => {
    if (!container || !inspect.data) return;
    const spec = specFromContainer(inspect.data, imageInspect.data, container.ports);
    // WSL Containers' inspect doesn't say a container has GPUs; its list does.
    if (spec.gpus == null && gpus?.gpus != null) Object.assign(spec, { gpus: gpus.gpus, gpuDriver: gpus.driver });
    setEditing({
      containerId: container.id,
      spec,
      running: container.state === "running" || container.state === "restarting",
      focus,
    });
  };
  const editButton = (label: string, focus: EditTarget["focus"]) => (
    <IconButton size="sm" icon={Pencil} label={label} isDisabled={!canEdit} onPress={() => openEditor(focus)} />
  );

  if (isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label={t("containerDetail.loadingContainer", "Loading container")} />
      </div>
    );
  }

  if (!container) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("containerDetail.containerNoLongerExists", "This container no longer exists")}
          actions={
            <Button variant="primary" onPress={() => navigate("/containers")}>
              {t("containerDetail.backContainers", "Back to Containers")}
            </Button>
          }
        >
          {t("containerDetail.mayHaveBeenRemoved", "It may have been removed from another window or the terminal.")}
        </EmptyState>
      </div>
    );
  }

  const active = isActive(container);
  const pending = action.isPending && action.variables?.id === container.id;

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
      <Breadcrumbs className="breadcrumbs">
        <Breadcrumb>
          <Link href="/containers">{t("containerDetail.containers", "Containers")}</Link>
        </Breadcrumb>
        <Breadcrumb>
          <Link aria-current="page">{container.name}</Link>
        </Breadcrumb>
      </Breadcrumbs>
        {focus.expanded && (
          <span className="detail-crumbs-status">
            <Lamp spec={containerLamp(container)} size={12} />
            <IconButton
              size="sm"
              icon={active ? StopIcon : PlayIcon}
              label={active ? t("containerDetail.toggle.stop", "Stop {{name}}", { name: container.name }) : t("containerDetail.toggle.start", "Start {{name}}", { name: container.name })}
              isDisabled={pending}
              onPress={() => action.mutate({ id: container.id, name: container.name, action: active ? "stop" : "start" })}
            />
          </span>
        )}
      </div>

      <Collapsible collapsed={focus.expanded}>

      <DetailHeader
        title={container.name}
        status={
          <>
            <Lamp spec={containerLamp(container)} />
            {statusText(container.status) && <MetaItem>{statusText(container.status)}</MetaItem>}
            <MetaItem title={formatDateTime(container.createdAt)}>{t("containerDetail.created", "Created {{when}}", { when: formatRelative(container.createdAt) })}</MetaItem>
            {explain.button}
          </>
        }
        actions={
          <>
            <IconButton
              icon={Trash}
              label={t("containerDetail.remove", "Remove {{name}}", { name: container.name })}
              tooltip={t("containerDetail.removeContainerTooltip", "Remove container")}
              onPress={async () => {
                const ok = await confirm({
                  title: t("containerDetail.removeTitle", "Remove {{name}}?", { name: container.name }),
                  body: active
                    ? t("containerDetail.runningQuaysideStopsDeletes", "It's running. Quayside stops it, then deletes the container and its writable layer. Named volumes and the image are kept.")
                    : t("containerDetail.containerWritableLayerDeleted", "The container and its writable layer are deleted. Named volumes and the image are kept."),
                  confirmLabel: active ? t("containerDetail.stopRemove", "Stop and Remove") : t("containerDetail.removeContainer", "Remove Container"),
                });
                if (ok) {
                  remove.mutate({ id: container.id, name: container.name, force: active }, { onSuccess: () => navigate("/containers") });
                }
              }}
            />
            <ButtonGroup label={t("containerDetail.containerActions", "Container actions")}>
              <Button icon={Pencil} isDisabled={!canEdit} onPress={() => openEditor()}>
                {t("containerDetail.edit", "Edit…")}
              </Button>
              <ActionMenu
                label={t("containerDetail.moreActions", "More actions for {{name}}", { name: container.name })}
                actions={[...containerOpsMenu(activeInfo, false), ...podmanMenu(activeInfo, container, quadlet)]}
                onAction={(id) => runContainerOp(container, id) || runPodmanAction(container, id)}
                trigger={
                  <AriaButton className="btn" aria-label={t("containerDetail.moreActions", "More actions for {{name}}", { name: container.name })}>
                    <Ellipsis size={16} aria-hidden="true" />
                    <span className="btn-label">{t("containerDetail.more", "More")}</span>
                  </AriaButton>
                }
              />
            </ButtonGroup>
            {active ? (
              <ButtonGroup label={t("containerDetail.lifecycle", "Lifecycle")}>
                <Button
                  icon={StopIcon}
                  isPending={pending && action.variables?.action === "stop"}
                  onPress={() => action.mutate({ id: container.id, name: container.name, action: "stop" })}
                >
                  {t("containerDetail.stop", "Stop")}
                </Button>
                <Button
                  icon={RotateCw}
                  isPending={pending && action.variables?.action === "restart"}
                  onPress={() => action.mutate({ id: container.id, name: container.name, action: "restart" })}
                >
                  {t("containerDetail.restart", "Restart")}
                </Button>
              </ButtonGroup>
            ) : (
              <Button
                variant="primary"
                icon={PlayIcon}
                isPending={pending && action.variables?.action === "start"}
                onPress={() => action.mutate({ id: container.id, name: container.name, action: "start" })}
              >
                {t("containerDetail.start", "Start")}
              </Button>
            )}
            {active && container.state === "running" && <OpenInBrowser name={container.name} ports={container.ports} />}
          </>
        }
      />
      {explain.panel}

      <Facts fold label={t("containerDetail.about", "About {{name}}", { name: container.name })}>
        <Fact icon={Layers} label={t("containerDetail.image", "Image")}>
          <span className="image-cell">
            <Link className="link mono truncate" href={`/images/${encodeURIComponent(container.image)}`}>
              {container.image}
            </Link>
            {imageUpdate && (
              <Link className="update-chip stencil" href={`/images/${encodeURIComponent(imageUpdate.reference)}?tab=updates`} aria-label={t("containerDetail.updateAvailableReview", "Update available for {{reference}}, review it", { reference: imageUpdate.reference })}>
                {t("containerDetail.update", "Update")}
              </Link>
            )}
          </span>
        </Fact>
        <Fact icon={Plug} label={t("containerDetail.endpoints", "Endpoints")} wide action={editButton(t("containerDetail.editPorts", "Edit ports"), "ports")}>
          {activeEngine?.remote ? <RemoteEndpoints container={container} /> : <Endpoints ports={container.ports} running={container.state === "running"} />}
        </Fact>
        <Fact icon={SquareTerminal} label={t("containerDetail.command", "Command")} wide={(container.command?.length ?? 0) > 48}>
          {container.command ? (
            <code className="mono clamp-2" translate="no" title={container.command}>
              {container.command}
            </code>
          ) : (
            <span className="subtle">{t("containerDetail.imageDefault", "Image default")}</span>
          )}
        </Fact>
        <Fact icon={Hash} label={t("containerDetail.containerId", "Container ID")} action={<CopyButton value={container.id} label={t("containerDetail.copyContainerId", "Copy container ID")} />}>
          <IdCode id={container.id} />
        </Fact>
        <Fact icon={RefreshCcw} label={t("containerDetail.restartPolicy", "Restart policy")} action={editButton(t("containerDetail.editRestartPolicy", "Edit restart policy"), "restart")}>
          {summary ? (restartPolicyLabel[summary.restartPolicy] ?? summary.restartPolicy) : <span className="skeleton" style={{ width: "8rem" }} />}
        </Fact>
        <Fact icon={Gauge} label={t("containerDetail.limits", "Limits")} action={editButton(t("containerDetail.editLimits", "Edit limits"), "limits")}>
          {summary ? (
            summary.cpus || summary.memoryBytes ? (
              [
                summary.cpus ? t("containerDetail.limitsCpus", { one: "{{cpus}} CPU", other: "{{cpus}} CPUs" }, { count: summary.cpus, cpus: Number(summary.cpus.toFixed(2)) }) : null,
                summary.memoryBytes ? formatBytes(summary.memoryBytes) : null,
              ]
                .filter(Boolean)
                .join(" · ")
            ) : (
              <span className="subtle">{t("containerDetail.noLimits", "No limits")}</span>
            )
          ) : (
            <span className="skeleton" style={{ width: "6rem" }} />
          )}
        </Fact>
        {gpus?.gpus != null && (
          <Fact icon={GpuIcon} label={t("containerDetail.gpus", "GPUs")} action={editButton(t("containerDetail.editGpus", "Edit GPUs"), "gpus")}>
            <GpuFact gpus={gpus} engine={activeKind} />
          </Fact>
        )}
        {container.composeProject && (
          <Fact icon={Boxes} label={t("containerDetail.compose", "Compose")}>
            <span translate="no">
              {container.composeProject}
              {container.composeService ? <span className="subtle"> / {container.composeService}</span> : null}
            </span>
          </Fact>
        )}
        {pod && (
          <Fact icon={Group} label={t("containerDetail.pod", "Pod")}>
            <Link className="link mono" href={`/pods/${encodeURIComponent(pod.name)}`}>
              {pod.name}
            </Link>
            <span className="subtle">{pod.members.some((m) => m.infra) ? <> · {t("containerDetail.sharesNetwork", "shares its network")}</> : ""}</span>
          </Fact>
        )}
      </Facts>
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(key: Key) => setParams((p) => (p.set("tab", String(key)), p), { replace: true })}>
        <div className="tabs-bar">
        <TabList className="tab-list" aria-label={t("containerDetail.containerViews", "Container views")}>
          <Tab id="logs" className="tab">
            {t("containerDetail.logs", "Logs")}
          </Tab>
          {timeline && (
            <Tab id="timeline" className="tab">
              {t("containerDetail.timeline", "Timeline")}
            </Tab>
          )}
          <Tab id="terminal" className="tab">
            {t("containerDetail.terminal", "Terminal")}
          </Tab>
          <Tab id="files" className="tab">
            {t("containerDetail.files", "Files")}
          </Tab>
          <Tab id="network" className="tab">
            {t("containerDetail.network", "Network")}
          </Tab>
          <Tab id="storage" className="tab">
            {t("containerDetail.storage", "Storage")}
          </Tab>
          <Tab id="stats" className="tab">
            {t("containerDetail.stats", "Stats")}
          </Tab>
          <Tab id="portability" className="tab">
            {t("container.tabs.portability", "Portability")}
          </Tab>
          <Tab id="inspect" className="tab">
            {t("containerDetail.inspect", "Inspect")}
          </Tab>
          {extensionTabs.map((entry) => (
            <Tab key={entry.key} id={entry.key} className="tab" aria-label={extensionTabName(entry)}>
              <ExtensionTabLabel entry={entry} />
            </Tab>
          ))}
        </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="logs" className="tab-panel">
          <LogViewer containerId={container.id} containerName={container.name} state={container.state} app={container.composeProject} />
        </TabPanel>
        {timeline && (
          <TabPanel id="timeline" className="tab-panel">
            <Suspense fallback={<SkeletonRows rows={4} label={t("containerDetail.loadingTimeline", "Loading the timeline")} />}>
              <TimelinePanel
                subject={{ kind: "container", name: container.name }}
                live={[{ name: container.name, id: container.id }]}
                diagnose={(e) => (engine ? { assist: "container", engine, id: container.id, trouble: e.kind === "health" ? "unhealthy" : "stopped", at: e.at } : null)}
              />
            </Suspense>
          </TabPanel>
        )}
        <TabPanel id="terminal" className="tab-panel" shouldForceMount>
          <ContainerTerminal
            containerId={container.id}
            containerName={container.name}
            state={container.state}
            isVisible={tab === "terminal"}
            debug={params.get("debug") === "1"}
            onDebugSeen={() => setParams((p) => (p.delete("debug"), p), { replace: true })}
            onStart={() => action.mutate({ id: container.id, name: container.name, action: "start" })}
          />
        </TabPanel>
        <TabPanel id="files" className="tab-panel">
          <ContainerFiles
            containerId={container.id}
            containerName={container.name}
            state={container.state}
            onStart={() => action.mutate({ id: container.id, name: container.name, action: "start" })}
          />
        </TabPanel>
        <TabPanel id="network" className="tab-panel">
          <ContainerNetworkPanel id={container.id} name={container.name} running={container.state === "running"} />
        </TabPanel>
        <TabPanel id="storage" className="tab-panel">
          <MountsPanel scope={{ kind: "container", id: container.id }} label={container.name} />
        </TabPanel>
        <TabPanel id="stats" className="tab-panel">
          <StatsPanel container={container} />
        </TabPanel>
        <TabPanel id="portability" className="tab-panel">
          <Suspense fallback={<SkeletonRows rows={4} label={t("portability.container.loading", "Checking {{name}} against every engine", { name: container.name })} />}>
            <ContainerPortability container={container} />
          </Suspense>
        </TabPanel>
        <TabPanel id="inspect" className="tab-panel">
          <InspectPanel id={container.id} name={container.name} />
        </TabPanel>
        {extensionTabs.map((entry) => (
          <TabPanel key={entry.key} id={entry.key} className="tab-panel">
            <ExtensionTabPanel entry={entry} context={{ kind: "tab", tab: entry.tab.id, target: "container", id: container.id, name: container.name }} />
          </TabPanel>
        ))}
      </Tabs>
      <RunDialog
        image={null}
        edit={editing}
        onClose={() => setEditing(null)}
        onRecreated={(newId) => navigate({ pathname: `/containers/${encodeURIComponent(newId)}`, search: params.toString() }, { replace: true })}
      />
    </div>
  );
}
