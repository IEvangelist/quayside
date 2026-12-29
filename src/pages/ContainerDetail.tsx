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
import { ActionMenu, Banner, Button, ButtonGroup, EmptyState, IconButton, PlayIcon, Segmented, SkeletonRows, StopIcon } from "../components/ui";
import type { Container } from "../lib/api";
import { formatBytes, formatDateTime, formatPercent, formatRelative } from "../lib/format";
import { STATS_INTERVAL, useContainerAction, useContainers, useInspect, useRemove, useStats, useStatsHistory, type StatsSample } from "../lib/queries";
import { useUi } from "../lib/ui";
import { useEngine } from "../lib/engine";
import { containerTrouble, TROUBLE_LABEL } from "../lib/ai";
import { checkForContainer, hasUpdate, useImageUpdates } from "../lib/imageUpdateResults";
import { useAssist } from "../components/ai/Assist";
import { useFeature } from "../lib/features";
import { useExtensionTabs } from "../lib/quaysideExtensions";
import { ExtensionTabLabel, ExtensionTabPanel, extensionTabName } from "../components/extensions/Tabs";
import { useT } from "../lib/i18n";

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
  const running = container.state === "running";
  const stats = useStats(running);
  const history = useStatsHistory(container.id);
  const engine = useEngine().active?.kind;
  const energy = useFeature("energy");
  const slow = useAssist({
    label: "Why Is It Slow?",
    subject: container.name,
    enabled: running && !!engine,
    input: () => ({ assist: "performance", engine: engine!, id: container.id }),
  });
  if (!running) {
    return (
      <EmptyState title="Not running" actions={null}>
        Start the container to see live CPU, memory and network usage.
      </EmptyState>
    );
  }
  const current = stats.find(container.id);
  if (!current) {
    return stats.isError ? (
      <Banner tone="warn" icon={TriangleExclamationPoint} title="Live usage is unavailable">
        {stats.error?.message}
      </Banner>
    ) : (
      <SkeletonRows rows={2} label="Loading usage" />
    );
  }
  const rx = rates(history, "rx");
  const tx = rates(history, "tx");
  const memoryPeak = Math.max(...history.map((s) => s.memory), current.memoryUsedBytes);
  const memoryNote =
    current.memoryLimitBytes > 0
      ? `Peak ${formatBytes(memoryPeak)} of ${formatBytes(current.memoryLimitBytes)} available`
      : `Peak ${formatBytes(memoryPeak)}`;
  const cpuPeak = Math.max(...history.map((s) => s.cpu), current.cpuPercent ?? 0);
  return (
    <div style={{ display: "grid", gap: "var(--s3)" }}>
      <div className="charts">
        <Chart label="CPU" value={formatPercent(current.cpuPercent)} samples={history.map((s) => s.cpu)} max={1} note={`Peak ${formatPercent(cpuPeak)}`} formatScale={formatPercent} />
        <Chart label="Memory" value={formatBytes(current.memoryUsedBytes)} samples={history.map((s) => s.memory)} note={memoryNote} formatScale={formatBytes} />
        <Chart label="Network in" value={`${formatBytes(rx.at(-1) ?? 0)}/s`} samples={rx} note={`${formatBytes(current.netRxBytes)} total`} formatScale={(v) => `${formatBytes(v)}/s`} />
        <Chart label="Network out" value={`${formatBytes(tx.at(-1) ?? 0)}/s`} samples={tx} note={`${formatBytes(current.netTxBytes)} total`} formatScale={(v) => `${formatBytes(v)}/s`} />
      </div>
      <GpuStats container={container} />
      {energy && engine && (
        <Suspense fallback={null}>
          <EnergyStats engine={engine} history={history} cpuPercent={current.cpuPercent} />
        </Suspense>
      )}
      <p className="subtle" style={{ fontSize: "var(--text-xs)" }}>
        Sampled every {STATS_INTERVAL / 1000} seconds while Quayside is visible. {current.pids} {current.pids === 1 ? "process" : "processes"} running.
      </p>
      {slow.button && <div className="stats-assist">{slow.button}</div>}
      {slow.panel}
    </div>
  );
}

function InspectPanel({ id, name }: { id: string; name: string }) {
  const inspect = useInspect("container", id);
  const [params, setParams] = useSearchParams();
  const view = params.get("view") === "json" ? "json" : "summary";
  if (inspect.isPending) return <SkeletonRows rows={8} label="Loading details" />;
  if (inspect.error)
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't load details" actions={<Button size="sm" onPress={() => void inspect.refetch()}>Try Again</Button>}>
        {inspect.error.message}
      </Banner>
    );
  return (
    <div className="inspect">
      <div className="inspect-bar">
        <Segmented
          label="Show details as"
          value={view}
          onChange={(v) => setParams((p) => (p.set("view", v), p), { replace: true })}
          options={[
            { id: "summary", label: "Summary" },
            { id: "json", label: "JSON" },
          ]}
        />
      </div>
      {view === "summary" ? <ContainerSummary inspect={inspect.data} /> : <JsonView value={inspect.data} label={`Details for ${name} as JSON`} />}
    </div>
  );
}

export function ContainerDetailPage() {
  const { id = "" } = useParams();
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const t = useT();
  const { data, isPending } = useContainers();
  const action = useContainerAction();
  const remove = useRemove("container");
  const { confirm } = useUi();
  const container = data?.find((c) => c.id === id || c.id.startsWith(id) || c.name === id);
  const tab = params.get("tab") ?? "logs";
  const focus = useDetailFocus();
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
        <SkeletonRows rows={3} label="Loading container" />
      </div>
    );
  }

  if (!container) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="This container no longer exists"
          actions={
            <Button variant="primary" onPress={() => navigate("/containers")}>
              Back to Containers
            </Button>
          }
        >
          It may have been removed from another window or the terminal.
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
          <Link href="/containers">Containers</Link>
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
              label={active ? `Stop ${container.name}` : `Start ${container.name}`}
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
            <MetaItem title={formatDateTime(container.createdAt)}>Created {formatRelative(container.createdAt)}</MetaItem>
            {explain.button}
          </>
        }
        actions={
          <>
            <IconButton
              icon={Trash}
              label={`Remove ${container.name}`}
              tooltip="Remove container"
              onPress={async () => {
                const ok = await confirm({
                  title: `Remove ${container.name}?`,
                  body: active
                    ? "It's running. Quayside stops it, then deletes the container and its writable layer. Named volumes and the image are kept."
                    : "The container and its writable layer are deleted. Named volumes and the image are kept.",
                  confirmLabel: active ? "Stop and Remove" : "Remove Container",
                });
                if (ok) {
                  remove.mutate({ id: container.id, name: container.name, force: active }, { onSuccess: () => navigate("/containers") });
                }
              }}
            />
            <ButtonGroup label="Container actions">
              <Button icon={Pencil} isDisabled={!canEdit} onPress={() => openEditor()}>
                Edit…
              </Button>
              <ActionMenu
                label={`More actions for ${container.name}`}
                actions={[...containerOpsMenu(activeInfo, false), ...podmanMenu(activeInfo, container, quadlet)]}
                onAction={(id) => runContainerOp(container, id) || runPodmanAction(container, id)}
                trigger={
                  <AriaButton className="btn" aria-label={`More actions for ${container.name}`}>
                    <Ellipsis size={16} aria-hidden="true" />
                    <span className="btn-label">More</span>
                  </AriaButton>
                }
              />
            </ButtonGroup>
            {active ? (
              <ButtonGroup label="Lifecycle">
                <Button
                  icon={StopIcon}
                  isPending={pending && action.variables?.action === "stop"}
                  onPress={() => action.mutate({ id: container.id, name: container.name, action: "stop" })}
                >
                  Stop
                </Button>
                <Button
                  icon={RotateCw}
                  isPending={pending && action.variables?.action === "restart"}
                  onPress={() => action.mutate({ id: container.id, name: container.name, action: "restart" })}
                >
                  Restart
                </Button>
              </ButtonGroup>
            ) : (
              <Button
                variant="primary"
                icon={PlayIcon}
                isPending={pending && action.variables?.action === "start"}
                onPress={() => action.mutate({ id: container.id, name: container.name, action: "start" })}
              >
                Start
              </Button>
            )}
            {active && container.state === "running" && <OpenInBrowser name={container.name} ports={container.ports} />}
          </>
        }
      />
      {explain.panel}

      <Facts label={`About ${container.name}`}>
        <Fact icon={Layers} label="Image">
          <span className="image-cell">
            <Link className="link mono truncate" href={`/images/${encodeURIComponent(container.image)}`}>
              {container.image}
            </Link>
            {imageUpdate && (
              <Link className="update-chip stencil" href={`/images/${encodeURIComponent(imageUpdate.reference)}?tab=updates`} aria-label={`Update available for ${imageUpdate.reference}, review it`}>
                Update
              </Link>
            )}
          </span>
        </Fact>
        <Fact icon={Plug} label="Endpoints" wide action={editButton("Edit ports", "ports")}>
          {activeEngine?.remote ? <RemoteEndpoints container={container} /> : <Endpoints ports={container.ports} running={container.state === "running"} />}
        </Fact>
        <Fact icon={SquareTerminal} label="Command" wide={(container.command?.length ?? 0) > 48}>
          {container.command ? (
            <code className="mono clamp-2" translate="no" title={container.command}>
              {container.command}
            </code>
          ) : (
            <span className="subtle">Image default</span>
          )}
        </Fact>
        <Fact icon={Hash} label="Container ID" action={<CopyButton value={container.id} label="Copy container ID" />}>
          <IdCode id={container.id} />
        </Fact>
        <Fact icon={RefreshCcw} label="Restart policy" action={editButton("Edit restart policy", "restart")}>
          {summary ? (restartPolicyLabel[summary.restartPolicy] ?? summary.restartPolicy) : <span className="skeleton" style={{ width: "8rem" }} />}
        </Fact>
        <Fact icon={Gauge} label="Limits" action={editButton("Edit limits", "limits")}>
          {summary ? (
            summary.cpus || summary.memoryBytes ? (
              [summary.cpus ? `${Number(summary.cpus.toFixed(2))} ${summary.cpus === 1 ? "CPU" : "CPUs"}` : null, summary.memoryBytes ? formatBytes(summary.memoryBytes) : null]
                .filter(Boolean)
                .join(" · ")
            ) : (
              <span className="subtle">No limits</span>
            )
          ) : (
            <span className="skeleton" style={{ width: "6rem" }} />
          )}
        </Fact>
        {gpus?.gpus != null && (
          <Fact icon={GpuIcon} label="GPUs" action={editButton("Edit GPUs", "gpus")}>
            <GpuFact gpus={gpus} engine={activeKind} />
          </Fact>
        )}
        {container.composeProject && (
          <Fact icon={Boxes} label="Compose">
            <span translate="no">
              {container.composeProject}
              {container.composeService ? <span className="subtle"> / {container.composeService}</span> : null}
            </span>
          </Fact>
        )}
        {pod && (
          <Fact icon={Group} label="Pod">
            <Link className="link mono" href={`/pods/${encodeURIComponent(pod.name)}`}>
              {pod.name}
            </Link>
            <span className="subtle">{pod.members.some((m) => m.infra) ? " · shares its network" : ""}</span>
          </Fact>
        )}
      </Facts>
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(key: Key) => setParams((p) => (p.set("tab", String(key)), p), { replace: true })}>
        <div className="tabs-bar">
        <TabList className="tab-list" aria-label="Container views">
          <Tab id="logs" className="tab">
            Logs
          </Tab>
          {timeline && (
            <Tab id="timeline" className="tab">
              Timeline
            </Tab>
          )}
          <Tab id="terminal" className="tab">
            Terminal
          </Tab>
          <Tab id="files" className="tab">
            Files
          </Tab>
          <Tab id="network" className="tab">
            Network
          </Tab>
          <Tab id="storage" className="tab">
            Storage
          </Tab>
          <Tab id="stats" className="tab">
            Stats
          </Tab>
          <Tab id="portability" className="tab">
            {t("container.tabs.portability", "Portability")}
          </Tab>
          <Tab id="inspect" className="tab">
            Inspect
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
            <Suspense fallback={<SkeletonRows rows={4} label="Loading the timeline" />}>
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
