/**
 * Linux machines (docs/specs/w3-linux-machines.md): WSL distros, Podman machines, Lima instances and
 * Apple's container machines on one page, and snapshots of WSL distros and Lima instances. Behind the
 * `linux-machines` flag; off, the page says what turning it on does. The list is read when the page
 * opens, every 15 seconds while it shows and after each change, never while it's closed or hidden.
 */
import { useQueryClient } from "@tanstack/react-query";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  Ban,
  Calendar,
  Camera,
  Copy,
  Cpu,
  Download,
  Ellipsis,
  FlaskConical,
  FolderOpen,
  HardDrive,
  History,
  Info,
  MemoryStick,
  Moon,
  Package,
  Plug,
  Plus,
  Server,
  SquareTerminal,
  Star,
  Trash,
  TriangleExclamationPoint,
  User,
} from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Cell, Link, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { MachineDialogHost, RunView, type MachineDialog } from "../components/machines/MachineDialogs";
import { NoResults } from "../components/NoResults";
import { PageHeading } from "../components/PageHeading";
import { Lamp } from "../components/status";
import { ContainerTerminal } from "../components/Terminal";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, SearchFilter, Segmented, SkeletonRows, StopIcon, type MenuAction } from "../components/ui";
import { useActivity } from "../lib/activity";
import { engineNames, toEngineError } from "../lib/api";
import { useFeatures, type Feature } from "../lib/features";
import { formatBytes, formatDateTime, formatRelative } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { matches, SortableColumn } from "../lib/list";
import {
  dismissRun,
  factsLine,
  KEEP_CHOICES,
  keepLabel,
  machineHref,
  machineLamp,
  MACHINES_KEY,
  machinesApi,
  ownerText,
  providerNoun,
  reasonText,
  runOn,
  slotsLeft,
  snapshotsKey,
  snapshotsText,
  snapshotTime,
  useMachineRuns,
  useMachines,
  useMachineSnapshots,
  type Ability,
  type Machine,
  type MachineAction,
  type MachineRun,
  type MachinesOverview,
  type MachineSnapshot,
  type Provider,
  type ProviderView,
  type SnapshotList,
} from "../lib/machines";
import { DocsButton } from "../components/DocsButton";

/** WSL on Windows and Lima elsewhere lead; Podman's machines, which Quayside only starts and stops, come last. */
const ORDER: Provider[] = ["wsl", "lima", "apple", "podman"];

/** A provider's group of machines, as its heading names it. */
function groupTitle(provider: Provider, t: Translate): string {
  switch (provider) {
    case "wsl":
      return t("machines.page.list.group.wsl", "WSL distros");
    case "podman":
      return t("machines.page.list.group.podman", "Podman machines");
    case "lima":
      return t("machines.page.list.group.lima", "Lima instances");
    case "apple":
      return t("machines.page.list.group.apple", "Apple's container machines");
  }
}

/** What a run is doing, on its lamp. */
function runWord(kind: MachineRun["kind"], t: Translate): string {
  switch (kind) {
    case "create":
      return t("machines.page.run.create", "Creating");
    case "duplicate":
      return t("machines.page.run.duplicate", "Copying");
    case "snapshot":
      return t("machines.page.run.snapshot", "Taking a snapshot");
    case "restore":
      return t("machines.page.run.restore", "Restoring");
  }
}

/** How far a run that moves bytes has got, when it knows the total. */
function runPercent(run: MachineRun): number | null {
  const t = run.report?.transfer;
  return t?.total ? Math.min(99, Math.round((t.bytes / t.total) * 100)) : null;
}

/** "Taking a snapshot, 45%". */
function runText(run: MachineRun, t: Translate): string {
  const percent = runPercent(run);
  return percent != null ? t("machines.page.run.percent", "{{run}}, {{percent}}%", { run: runWord(run.kind, t), percent }) : runWord(run.kind, t);
}

function useAct() {
  const t = useT();
  const { notify } = useActivity();
  const client = useQueryClient();
  const [busy, setBusy] = useState<string | null>(null);
  const act = async (m: Machine, action: MachineAction) => {
    setBusy(`${m.id}:${action}`);
    try {
      const next = await machinesApi.action(m.provider, m.name, action);
      client.setQueryData<MachinesOverview>(MACHINES_KEY, (o) => (o ? { ...o, machines: o.machines.map((x) => (x.id === next.id ? next : x)) } : o));
      if (action === "setDefault") notify({ tone: "ok", title: t("machines.page.act.isDefault", "{{name}} is the default distro", { name: m.name }) }, "info");
    } catch (e) {
      const err = toEngineError(e);
      notify(
        {
          tone: "danger",
          title: t("machines.page.act.failed", { start: "Couldn't start {{name}}", stop: "Couldn't stop {{name}}", other: "Couldn't make {{name}} the default" }, { select: action, name: m.name }),
          description: err.detail ?? err.message,
        },
        "failure",
      );
    } finally {
      setBusy(null);
      void client.invalidateQueries({ queryKey: MACHINES_KEY });
    }
  };
  return { act, busy, pending: (m: Machine, action: MachineAction) => busy === `${m.id}:${action}` };
}

function menuFor(m: Machine, t: Translate): MenuAction[] {
  const list: MenuAction[] = [
    { id: "terminal", label: t("machines.page.actions.openTerminal", "Open Terminal"), icon: SquareTerminal, disabled: !m.can.terminal.available },
    { id: "files", label: t("machines.page.actions.openFiles", "Open Files"), icon: FolderOpen, disabled: !m.can.files.available },
    { id: "snapshot", label: t("machines.page.actions.takeSnapshot", "Take Snapshot…"), icon: Camera, disabled: !m.can.snapshot.available, separatorBefore: true },
    { id: "duplicate", label: t("machines.page.actions.duplicate", "Duplicate…"), icon: Copy, disabled: !m.can.duplicate.available },
  ];
  if (m.provider === "wsl" || m.provider === "apple") list.push({ id: "setDefault", label: t("machines.page.actions.setDefault", "Make Default"), icon: Star, disabled: !m.can.setDefault.available });
  list.push({ id: "delete", label: t("machines.page.actions.delete", "Delete…"), icon: Trash, danger: true, disabled: !m.can.delete.available, separatorBefore: true });
  return list;
}

/**
 * A row button that can't run for this machine. A disabled button can't show its tooltip, so the reason
 * shows on hover here instead, and a click falls through to the row, which opens the machine's page.
 */
function RowOff({ can, children }: { can: Ability; children: ReactNode }) {
  if (can.available) return children;
  return (
    <span className="machine-action-off" title={can.reason ?? undefined}>
      {children}
    </span>
  );
}

/** Start or Stop, whichever applies, as one button; Start wakes a machine Resource saver rested. */
function Lifecycle({ m, pending, onAct, size = "sm", quiet = false }: { m: Machine; pending: (m: Machine, a: MachineAction) => boolean; onAct: (a: MachineAction) => void; size?: "sm" | "md"; quiet?: boolean }) {
  const t = useT();
  const resting = m.state === "resting";
  if (m.state === "running" || m.state === "stopping") {
    return quiet ? (
      <RowOff can={m.can.stop}>
        <IconButton size="sm" icon={StopIcon} label={t("machines.page.actions.stopMachine", "Stop {{name}}", { name: m.name })} tooltip={t("machines.page.actions.stop", "Stop")} isDisabled={!m.can.stop.available || pending(m, "stop")} onPress={() => onAct("stop")} />
      </RowOff>
    ) : (
      <Button size={size} icon={StopIcon} isDisabled={!m.can.stop.available} isPending={pending(m, "stop")} onPress={() => onAct("stop")}>
        {t("machines.page.actions.stop", "Stop")}
      </Button>
    );
  }
  const label = resting ? t("machines.page.actions.wake", "Wake") : t("machines.page.actions.start", "Start");
  const named = resting ? t("machines.page.actions.wakeMachine", "Wake {{name}}", { name: m.name }) : t("machines.page.actions.startMachine", "Start {{name}}", { name: m.name });
  return quiet ? (
    <RowOff can={m.can.start}>
      <IconButton size="sm" icon={PlayIcon} label={named} tooltip={label} isDisabled={!m.can.start.available || pending(m, "start")} onPress={() => onAct("start")} />
    </RowOff>
  ) : (
    <Button size={size} variant="primary" icon={PlayIcon} isDisabled={!m.can.start.available} isPending={pending(m, "start")} onPress={() => onAct("start")}>
      {label}
    </Button>
  );
}

/** Chips after a machine's name: Default, whose it is when it isn't yours, and what runs in it. */
function Chips({ m }: { m: Machine }) {
  const t = useT();
  return (
    <>
      {m.default && <span className="labs-chip stencil">{t("machines.page.chips.default", "Default")}</span>}
      {/* i18n-ignore-start: product names, alone on their chips */}
      {m.owner === "kubernetes" && <span className="labs-chip stencil">Kubernetes</span>}
      {m.owner === "dockerDesktop" && <span className="labs-chip stencil">Docker Desktop</span>}
      {/* i18n-ignore-end */}
      {m.engine && m.owner === "you" && (
        <span className="labs-chip stencil" title={t("machines.page.chips.engineTitle", "{{engine}} runs here", { engine: engineNames[m.engine] })}>
          {t("machines.page.chips.engine", "Engine")}
        </span>
      )}
      {m.docker && (
        <span className="labs-chip stencil" title={t("machines.page.chips.dockerTitle", "Docker in it reaches Quayside's engine")}>
          {/* i18n-ignore: a product name */}
          Docker
        </span>
      )}
    </>
  );
}

// ───────────── Off, and nothing here ─────────────

function MachinesOff({ feature }: { feature: Feature | undefined }) {
  const t = useT();
  const navigate = useNavigate();
  const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
  const unavailable = feature && !feature.available ? feature.reason : null;
  const title = locked
    ? t("machines.page.off.lockedTitle", "Your organization turned off Linux machines")
    : unavailable
      ? t("machines.page.off.unavailableTitle", "Linux machines can't run here")
      : t("machines.page.off.title", "Linux machines is off");
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="machines">{t("machines.page.title", "Machines")}</PageHeading>
        </div>
        <div className="header-actions">
          <DocsButton />
        </div>
      </header>
      <EmptyState
        art={<Server size={22} aria-hidden="true" />}
        title={title}
        actions={
          !locked &&
          !unavailable && (
            <Button variant="primary" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=linux-machines")}>
              {t("machines.page.off.turnOn", "Turn On in Labs")}
            </Button>
          )
        }
      >
        {locked
          ? t("machines.page.off.lockedBody", "Your organization's policy manages it, so it can't be turned on here.")
          : unavailable
            ? `${unavailable}.`
            : t(
                "machines.page.off.body",
                "Turned on, this page lists the WSL distros, Podman machines, Lima instances and Apple's container machines on this computer. It makes new ones from pinned Ubuntu, Debian, Fedora and Alpine images, copies them, and keeps snapshots you can restore in place or as a new machine.",
              )}
      </EmptyState>
    </div>
  );
}

/** Providers this computer doesn't have, each with why, under the lists. */
function Elsewhere({ providers }: { providers: ProviderView[] }) {
  const t = useT();
  if (providers.length === 0) return null;
  return (
    <section className="machines-elsewhere" aria-labelledby="machines-elsewhere-title">
      <h2 id="machines-elsewhere-title" className="field-label">
        {t("machines.page.list.elsewhere.title", "Not on this computer")}
      </h2>
      <ul>
        {providers.map((p) => (
          <li key={p.provider}>
            <Lamp spec={{ tone: "idle", label: t("machines.page.notAvailable", "Not available"), icon: Ban }} hideLabel />
            <span className="subtle">{p.reason ?? groupTitle(p.provider, t)}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

// ───────────── The list ─────────────

function MachineTable({ provider, machines, runs, onDialog }: { provider: ProviderView; machines: Machine[]; runs: MachineRun[]; onDialog: (d: MachineDialog) => void }) {
  const t = useT();
  const navigate = useNavigate();
  const { notify } = useActivity();
  const { act, pending } = useAct();
  const run = (m: Machine, id: string) => {
    switch (id) {
      case "terminal":
        navigate(machineHref(m, "terminal"));
        break;
      case "files":
        void machinesApi.files(m.provider, m.name).catch((e) => notify({ tone: "danger", title: t("machines.page.filesFailed", "Couldn't open {{name}}'s files", { name: m.name }), description: toEngineError(e).message }, "failure"));
        break;
      case "snapshot":
        onDialog({ kind: "snapshot", machine: m });
        break;
      case "duplicate":
        onDialog({ kind: "duplicate", machine: m });
        break;
      case "setDefault":
        void act(m, "setDefault");
        break;
      case "delete":
        onDialog({ kind: "delete", machine: m });
        break;
    }
  };
  const headingId = `machines-${provider.provider}`;
  return (
    <section className="machines-group" aria-labelledby={headingId}>
      <h2 id={headingId} className="machines-group-title">
        {groupTitle(provider.provider, t)}
        <span className="page-meta">{machines.length}</span>
        {provider.version && <span className="subtle machines-group-version">{provider.version}</span>}
      </h2>
      {machines.length === 0 ? (
        <p className="subtle machines-group-empty">
          {t("machines.page.list.group.none", "None yet.")}
          {provider.create.available && (
            <>
              {" "}
              <T
                id="machines.page.list.group.create"
                message="{{#create}}Create one{{/create}}."
                values={{
                  create: (text) => (
                    <Link className="link" onPress={() => onDialog({ kind: "create", provider: provider.provider })}>
                      {text}
                    </Link>
                  ),
                }}
              />
            </>
          )}
        </p>
      ) : (
        <div className="table-frame">
          <Table aria-labelledby={headingId} className="table machines-table" onRowAction={(key) => navigate(machineHref(machines.find((m) => m.id === key)!))}>
            <TableHeader>
              <SortableColumn id="name" isRowHeader className="col-name">
                {t("machines.page.list.columns.name", "Name")}
              </SortableColumn>
              <SortableColumn id="status" className="col-status">
                {t("machines.page.list.columns.status", "Status")}
              </SortableColumn>
              <SortableColumn id="about" className="col-about">
                {t("machines.page.list.columns.about", "About")}
              </SortableColumn>
              <SortableColumn id="snapshots" className="col-snapshots">
                {t("machines.page.list.columns.snapshots", "Snapshots")}
              </SortableColumn>
              <SortableColumn id="actions" className="col-actions machines-actions-col">
                <span className="visually-hidden">{t("machines.page.list.columns.actions", "Actions")}</span>
              </SortableColumn>
            </TableHeader>
            <TableBody items={machines} dependencies={[t]}>
              {(m) => {
                const working = runOn(runs, m);
                const owner = ownerText(m);
                return (
                  <Row id={m.id} className="react-aria-Row row-enter">
                    <Cell textValue={m.name} className="react-aria-Cell col-name">
                      <span className="cell-title-line machine-name-line">
                        <Link className="cell-title cell-link mono" href={machineHref(m)} translate="no" aria-label={t("machines.page.list.row.open", "View details for {{name}}", { name: m.name })}>
                          <span title={m.name}>{m.name}</span>
                        </Link>
                        <Chips m={m} />
                      </span>
                    </Cell>
                    <Cell textValue={working ? runText(working, t) : machineLamp(m.state).label} className="react-aria-Cell col-status">
                      {working ? (
                        <span className="cell-primary">
                          <Lamp spec={{ tone: "info", label: runWord(working.kind, t), icon: machineLamp("starting").icon, spin: true }} />
                          {runPercent(working) != null && <span className="cell-sub num">{runPercent(working)}%</span>}
                        </span>
                      ) : (
                        <span className="cell-primary">
                          <Lamp spec={machineLamp(m.state)} />
                          {owner && <span className="cell-sub">{owner}</span>}
                        </span>
                      )}
                    </Cell>
                    <Cell textValue={factsLine(m)} className="react-aria-Cell col-about">
                      <span className="muted machine-about" title={factsLine(m)}>
                        {factsLine(m) || "—"}
                      </span>
                    </Cell>
                    <Cell textValue={snapshotsText(m.snapshots)} className="react-aria-Cell col-snapshots">
                      {m.snapshots.count > 0 ? (
                        <span className="cell-primary">
                          <span className="num">{t("machines.page.list.row.snapshots", { one: "{{count}} snapshot", other: "{{count}} snapshots" }, { count: m.snapshots.count })}</span>
                          {m.snapshots.lastMs && <span className="cell-sub">{t("machines.page.list.row.lastSnapshot", "Last {{when}}", { when: formatRelative(Math.round(m.snapshots.lastMs / 1000)) })}</span>}
                        </span>
                      ) : (
                        <span className="subtle">{t("machines.page.list.row.noSnapshots", "None")}</span>
                      )}
                    </Cell>
                    <Cell className="react-aria-Cell col-actions">
                      <span className="cell-actions">
                        <Lifecycle m={m} pending={pending} onAct={(a) => void act(m, a)} quiet />
                        <RowOff can={m.can.terminal}>
                          <IconButton size="sm" icon={SquareTerminal} label={t("machines.page.list.row.terminal", "Open a terminal in {{name}}", { name: m.name })} tooltip={t("machines.page.actions.terminal", "Terminal")} isDisabled={!m.can.terminal.available} onPress={() => navigate(machineHref(m, "terminal"))} />
                        </RowOff>
                        <ActionMenu
                          label={t("machines.page.actions.menu", "Actions for {{name}}", { name: m.name })}
                          actions={menuFor(m, t)}
                          onAction={(id) => run(m, id)}
                          trigger={
                            <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("machines.page.actions.more", "More actions for {{name}}", { name: m.name })}>
                              <Ellipsis size={16} aria-hidden="true" />
                            </AriaButton>
                          }
                        />
                      </span>
                    </Cell>
                  </Row>
                );
              }}
            </TableBody>
          </Table>
        </div>
      )}
    </section>
  );
}

/** Finished runs started from the list, with their verdicts, until dismissed. */
function FinishedRuns({ runs, overview }: { runs: MachineRun[]; overview: MachinesOverview }) {
  const t = useT();
  const navigate = useNavigate();
  const done = runs.filter((r) => !r.running && !r.watched && r.kind === "create");
  if (done.length === 0) return null;
  return (
    <div className="machines-finished">
      {done.map((r) => {
        const there = overview.machines.find((m) => m.provider === r.provider && m.name === r.name);
        return (
          <RunView
            key={r.key}
            run={r}
            onClose={() => dismissRun(r.key)}
            actions={
              there && (
                <Button size="sm" variant="primary" onPress={() => (dismissRun(r.key), navigate(machineHref(there)))}>
                  {t("machines.page.list.finished.open", "Open {{name}}", { name: there.name })}
                </Button>
              )
            }
          />
        );
      })}
    </div>
  );
}

function MachinesOn() {
  const t = useT();
  const machines = useMachines(true);
  const runs = useMachineRuns();
  const [params, setParams] = useSearchParams();
  const [query, setQuery] = useState("");
  const [dialog, setDialog] = useState<MachineDialog | null>(null);
  const data = machines.data;

  // The palette's New Linux Machine opens here with ?create=1.
  useEffect(() => {
    if (params.get("create") === "1" && data) {
      setDialog({ kind: "create" });
      setParams((p) => (p.delete("create"), p), { replace: true });
    }
  }, [params, data, setParams]);

  const all = useMemo(() => data?.machines ?? [], [data]);
  // t: the filter matches each machine's kind in the window's language.
  const shown = useMemo(() => all.filter((m) => matches(query, m.name, m.os, providerNoun[m.provider], m.user, m.image)), [all, query, t]);
  const creators = data?.providers.filter((p) => p.available && p.create.available) ?? [];
  const cannot = data?.providers.find((p) => p.available && !p.create.available)?.create.reason ?? data?.providers.find((p) => !p.available)?.reason ?? null;
  const here = data ? ORDER.map((id) => data.providers.find((p) => p.provider === id)).filter((p): p is ProviderView => !!p && (p.available || all.some((m) => m.provider === p.provider))) : [];
  const elsewhere = data?.providers.filter((p) => !p.available && !all.some((m) => m.provider === p.provider)) ?? [];

  const newButton = (
    <Button variant="primary" icon={Plus} isDisabled={creators.length === 0} onPress={() => setDialog({ kind: "create" })}>
      {t("machines.page.list.new", "New Machine…")}
    </Button>
  );

  let body;
  if (machines.isPending) body = <SkeletonRows label={t("machines.page.loading", "Loading Linux machines")} header />;
  else if (machines.error || !data) {
    body = (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("machines.page.list.error.title", "Couldn't list Linux machines")}
        actions={
          <Button size="sm" isPending={machines.isRefetching} onPress={() => void machines.refetch()}>
            {t("machines.page.actions.retry", "Try Again")}
          </Button>
        }
      >
        {machines.error?.message}
      </Banner>
    );
  } else if (here.length === 0) {
    body = (
      <EmptyState art={<Server size={22} aria-hidden="true" />} title={t("machines.page.list.unsupported.title", "Nothing here runs Linux machines")}>
        {data.providers.map((p) => p.reason).find(Boolean) ?? t("machines.page.list.unsupported.body", "Install WSL on Windows, or Lima on macOS or Linux.")}
      </EmptyState>
    );
  } else if (all.length === 0) {
    body = (
      <EmptyState art={<Server size={22} aria-hidden="true" />} title={t("machines.page.list.empty.title", "No Linux machines yet")} actions={creators.length > 0 && newButton}>
        {creators.length > 0
          ? t(
              "machines.page.list.empty.body",
              "A machine is a whole Linux system of its own, with its own disk and user, apart from your containers. Start one from Ubuntu, Debian, Fedora or Alpine, each checked against the SHA-256 Quayside pins for it.",
            )
          : (cannot ?? t("machines.page.list.empty.cannot", "Nothing here can make one."))}
      </EmptyState>
    );
  } else if (shown.length === 0) {
    body = (
      <NoResults
        what="machines"
        fact={query.trim() ? <T id="machines.page.list.noResults.query" message="No machines match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("machines.page.list.noResults.filters", "No machines match these filters.")}
        query={query}
        onClear={() => setQuery("")}
        clearLabel={t("machines.page.list.filter.clear", "Clear Filter")}
      />
    );
  } else {
    body = (
      <>
        {here.map((p) => {
          const list = shown.filter((m) => m.provider === p.provider);
          if (query && list.length === 0) return null;
          return <MachineTable key={p.provider} provider={p} machines={list} runs={runs} onDialog={setDialog} />;
        })}
      </>
    );
  }

  const count = all.length;
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="machines">{t("machines.page.title", "Machines")}</PageHeading>
          {data && (
            <span className="page-meta">
              {t("machines.page.list.count", { one: "{{count}} machine", other: "{{count}} machines" }, { count })}
              {data.snapshotsBytes > 0 && ` · ${t("machines.page.list.snapshotsSize", "{{size}} of snapshots", { size: formatBytes(data.snapshotsBytes) })}`}
            </span>
          )}
        </div>
        <div className="header-actions">
          <DocsButton />
          {data && newButton}
        </div>
      </header>
      {data && <FinishedRuns runs={runs} overview={data} />}
      {count > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label={t("machines.page.list.filter.label", "Filter machines")} value={query} onChange={setQuery} placeholder={t("machines.page.list.filter.placeholder", "Filter by name, Linux or user…")} />
        </div>
      )}
      {body}
      {data && <Elsewhere providers={elsewhere} />}
      <MachineDialogHost dialog={dialog} overview={data} onClose={() => setDialog(null)} />
    </div>
  );
}

export function MachinesPage() {
  const t = useT();
  const features = useFeatures();
  const feature = features.data?.features.find((f) => f.id === "linux-machines");
  if (!features.data) {
    return (
      <div className="page">
        <SkeletonRows label={t("machines.page.loading", "Loading Linux machines")} header />
      </div>
    );
  }
  if (!feature?.active) return <MachinesOff feature={feature} />;
  return <MachinesOn />;
}

// ───────────── One machine ─────────────

/** Actions a machine's page offers, by the ability that allows each. Snapshots have their own tab. */
function limited(t: Translate): [keyof Machine["can"], string][] {
  return [
    ["start", t("machines.page.detail.limits.start", "Start")],
    ["stop", t("machines.page.detail.limits.stop", "Stop")],
    ["terminal", t("machines.page.detail.limits.terminal", "Terminal")],
    ["files", t("machines.page.detail.limits.files", "Open Files")],
    ["setDefault", t("machines.page.detail.limits.setDefault", "Make Default")],
    ["duplicate", t("machines.page.detail.limits.duplicate", "Duplicate")],
    ["delete", t("machines.page.detail.limits.delete", "Delete")],
  ];
}
/** Reasons the machine's state already shows, which the list leaves out. */
const FROM_STATE = /^(It's running|It isn't running|Start it first|It's the default)/;

/** What this machine can't do and why, one line per reason, as honest capability asks. */
function Limits({ machine }: { machine: Machine }) {
  const t = useT();
  const byReason = new Map<string, string[]>();
  for (const [key, label] of limited(t)) {
    const ability = machine.can[key];
    if (ability.available || !ability.reason || FROM_STATE.test(ability.reason)) continue;
    byReason.set(ability.reason, [...(byReason.get(ability.reason) ?? []), label]);
  }
  if (byReason.size === 0) return null;
  return (
    <section className="machine-limits" aria-labelledby="machine-limits-title">
      <h2 id="machine-limits-title" className="field-label">
        {t("machines.page.detail.limits.title", "Not available here")}
      </h2>
      <ul>
        {[...byReason].map(([reason, labels]) => (
          <li key={reason}>
            <Lamp spec={{ tone: "idle", label: t("machines.page.notAvailable", "Not available"), icon: Ban }} hideLabel />
            <span>
              <strong>{labels.join(", ")}</strong> <span className="subtle">{reason}</span>
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function snapshotWhen(s: MachineSnapshot): { relative: string; absolute: string } {
  const at = snapshotTime(s);
  const seconds = at ? Math.round(at.getTime() / 1000) : null;
  return { relative: formatRelative(seconds), absolute: formatDateTime(seconds) };
}

/** Each slot the keep setting allows, filled by a snapshot, so the next one's fate shows. */
function KeepSlots({ list }: { list: SnapshotList }) {
  if (list.keep === 0 || list.keep > 10) return null;
  const used = Math.min(list.keep, list.snapshots.length);
  return (
    <span className="machine-slots" aria-hidden="true">
      {Array.from({ length: list.keep }, (_, i) => (
        <span key={i} className="machine-slot" data-used={i < used || undefined} />
      ))}
    </span>
  );
}

function SnapshotsPanel({ machine, list, pending, error, onDialog }: { machine: Machine; list: SnapshotList | undefined; pending: boolean; error: string | null; onDialog: (d: MachineDialog) => void }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [saving, setSaving] = useState(false);
  if (!machine.can.snapshot.available && machine.snapshots.count === 0 && !list?.snapshots.length) {
    return (
      <Banner tone="info" icon={Info} title={t("machines.page.detail.snapshots.cannot", "Quayside can't take snapshots of {{name}}", { name: machine.name })}>
        {machine.can.snapshot.reason}
      </Banner>
    );
  }
  if (pending) return <SkeletonRows rows={3} label={t("machines.page.detail.snapshots.loading", "Loading snapshots")} />;
  if (error || !list) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("machines.page.detail.snapshots.error", "Couldn't list {{name}}'s snapshots", { name: machine.name })}>
        {error}
      </Banner>
    );
  }
  const setKeep = async (keep: number) => {
    setSaving(true);
    try {
      client.setQueryData(snapshotsKey(machine.provider, machine.name), await machinesApi.keep(machine.provider, machine.name, keep));
    } catch (e) {
      notify({ tone: "danger", title: t("machines.page.detail.snapshots.keepFailed", "Couldn't change how many snapshots to keep"), description: toEngineError(e).message }, "failure");
    } finally {
      setSaving(false);
    }
  };
  const remove = async (s: MachineSnapshot) => {
    try {
      client.setQueryData(snapshotsKey(machine.provider, machine.name), await machinesApi.removeSnapshot(machine.provider, machine.name, s.id));
      notify({ tone: "ok", title: t("machines.page.detail.snapshots.removed", "Removed the snapshot from {{when}}", { when: snapshotWhen(s).absolute }) }, "info");
    } catch (e) {
      notify({ tone: "danger", title: t("machines.page.detail.snapshots.removeFailed", "Couldn't remove the snapshot"), description: toEngineError(e).message }, "failure");
    }
  };
  const left = slotsLeft(list);
  const lima = machine.provider === "lima";
  return (
    <div className="machine-snapshots">
      <div className="machine-snapshots-head">
        <div className="machine-keep">
          <span className="field-label" aria-hidden="true">
            {t("machines.page.detail.snapshots.keep.label", "Snapshots to keep")}
          </span>
          <Segmented
            label={t("machines.page.detail.snapshots.keep.label", "Snapshots to keep")}
            value={String(list.keep)}
            isDisabled={saving}
            options={KEEP_CHOICES.map((k) => ({ id: String(k), label: keepLabel(k) }))}
            onChange={(v) => void setKeep(Number(v))}
          />
          <KeepSlots list={list} />
          <span className="subtle machine-keep-text">
            {left == null
              ? t("machines.page.detail.snapshots.keep.all", "Quayside keeps every snapshot.")
              : left === 0
                ? t("machines.page.detail.snapshots.keep.full", "The next snapshot replaces the oldest.")
                : t("machines.page.detail.snapshots.keep.left", { one: "{{count}} more fits before the oldest goes.", other: "{{count}} more fit before the oldest goes." }, { count: left })}
            {lima && ` ${t("machines.page.detail.snapshots.keep.lima", "Lima keeps them inside the instance; Quayside removes only the ones it took.")}`}
            {list.keepDefault && ` ${t("machines.page.detail.snapshots.keep.settings", "It follows Settings until you change it here.")}`}
          </span>
        </div>
      </div>
      {!list.canTake.available && list.canTake.reason && <p className="subtle">{list.canTake.reason}</p>}
      {list.snapshots.length === 0 ? (
        <EmptyState
          art={<History size={22} aria-hidden="true" />}
          title={t("machines.page.detail.snapshots.empty.title", "No snapshots of {{name}} yet", { name: machine.name })}
          actions={
            list.canTake.available && (
              <Button variant="primary" icon={Camera} onPress={() => onDialog({ kind: "snapshot", machine })}>
                {t("machines.page.actions.takeSnapshot", "Take Snapshot…")}
              </Button>
            )
          }
        >
          {lima
            ? t("machines.page.detail.snapshots.empty.lima", "A snapshot saves {{name}}'s disk inside Lima, so you can put it back later.", { name: machine.name })
            : t("machines.page.detail.snapshots.empty.body", "A snapshot copies {{name}}'s files into Quayside's data folder, so you can put them back later or start a new distro from them.", { name: machine.name })}
        </EmptyState>
      ) : (
        <>
          <ol className="machine-rail" aria-label={t("machines.page.detail.snapshots.rail", "Snapshots of {{name}}, newest first", { name: machine.name })}>
            {list.snapshots.map((s, i) => {
              const when = snapshotWhen(s);
              const why = reasonText(s.reason);
              const goes = left === 0 && list.keep > 0 && i === list.snapshots.length - 1;
              return (
                <li key={s.id} className="machine-rail-item" data-newest={i === 0 || undefined}>
                  <span className="machine-rail-dot" aria-hidden="true" />
                  <div className="machine-rail-body">
                    <p className="machine-rail-head">
                      <strong title={when.absolute}>{when.relative}</strong>
                      <span className="subtle">{when.absolute}</span>
                      {why && <span className="labs-chip stencil">{why}</span>}
                      {/* i18n-ignore: a product name */}
                      {s.docker && <span className="labs-chip stencil">Docker</span>}
                      {goes && <span className="labs-chip stencil machine-chip-goes">{t("machines.page.detail.snapshots.goesNext", "Goes next")}</span>}
                    </p>
                    {s.note ? <p className="machine-rail-note">{s.note}</p> : <p className="subtle machine-rail-note">{t("machines.page.detail.snapshots.noNote", "No note")}</p>}
                    <p className="subtle num machine-rail-meta">
                      {[
                        s.bytes > 0 ? formatBytes(s.bytes) : null,
                        s.tarBytes ? t("machines.page.detail.snapshots.files", "{{size}} of files", { size: formatBytes(s.tarBytes) }) : null,
                        s.tookMs ? t("machines.page.detail.snapshots.took", "took {{seconds}} s", { seconds: String(Math.max(1, Math.round(s.tookMs / 1000))) }) : null,
                        s.os,
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </p>
                  </div>
                  <span className="machine-rail-actions">
                    <Button
                      size="sm"
                      icon={History}
                      aria-label={t("machines.page.detail.snapshots.restoreLabel", "Restore the snapshot from {{when}}", { when: when.absolute })}
                      isDisabled={!list.canRestore.available && !list.canRestoreNew.available}
                      onPress={() => onDialog({ kind: "restore", machine, snapshot: s })}
                    >
                      {t("machines.page.detail.snapshots.restore", "Restore…")}
                    </Button>
                    <ActionMenu
                      label={t("machines.page.detail.snapshots.menu", "Actions for the snapshot from {{when}}", { when: when.absolute })}
                      actions={[
                        ...(lima
                          ? []
                          : [
                              { id: "new", label: t("machines.page.detail.snapshots.restoreNew", "Restore as a New Distro…"), icon: Plus, disabled: !list.canRestoreNew.available },
                              { id: "inPlace", label: t("machines.page.detail.snapshots.restoreInPlace", "Restore in Place of {{name}}…", { name: machine.name }), icon: History, disabled: !list.canRestore.available },
                            ]),
                        ...(s.file ? [{ id: "show", label: t("machines.page.detail.snapshots.showInFolder", "Show in Folder"), icon: FolderOpen }] : []),
                        { id: "remove", label: t("machines.page.detail.snapshots.remove", "Remove Snapshot"), icon: Trash, danger: true, separatorBefore: !lima || !!s.file },
                      ]}
                      onAction={(id) => {
                        if (id === "new" || id === "inPlace") onDialog({ kind: "restore", machine, snapshot: s, mode: id });
                        else if (id === "show" && list.folder && s.file) void revealItemInDir(`${list.folder}\\${s.file.split("/").pop()}`).catch(() => undefined);
                        else if (id === "remove") void remove(s);
                      }}
                      trigger={
                        <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("machines.page.detail.snapshots.more", "More actions for the snapshot from {{when}}", { when: when.absolute })}>
                          <Ellipsis size={16} aria-hidden="true" />
                        </AriaButton>
                      }
                    />
                  </span>
                </li>
              );
            })}
          </ol>
          {list.bytes > 0 && (
            <p className="subtle machine-snapshots-total">
              {list.folder ? (
                <T
                  id="machines.page.detail.snapshots.totalIn"
                  message={{ one: "{{count}} snapshot, {{size}} in {{folder}}", other: "{{count}} snapshots, {{size}} in {{folder}}" }}
                  values={{ count: list.snapshots.length, size: formatBytes(list.bytes), folder: <span className="mono">{list.folder}</span> }}
                />
              ) : (
                t("machines.page.detail.snapshots.total", { one: "{{count}} snapshot, {{size}}", other: "{{count}} snapshots, {{size}}" }, { count: list.snapshots.length, size: formatBytes(list.bytes) })
              )}
            </p>
          )}
        </>
      )}
    </div>
  );
}

function MachineDetail({ overview, machine, onGone }: { overview: MachinesOverview; machine: Machine; onGone: () => void }) {
  const t = useT();
  const navigate = useNavigate();
  const { notify } = useActivity();
  const [params, setParams] = useSearchParams();
  const focus = useDetailFocus("snapshots");
  const runs = useMachineRuns();
  const { act, pending } = useAct();
  const [dialog, setDialog] = useState<MachineDialog | null>(null);
  const raw = params.get("tab");
  const tab = raw === "terminal" ? "terminal" : "snapshots";
  const snapshots = useMachineSnapshots(machine, tab === "snapshots");
  const working = runOn(runs, machine) ?? runs.find((r) => !r.watched && r.provider === machine.provider && r.name === machine.name);
  const owner = ownerText(machine);
  const lamp = machineLamp(machine.state);
  const disk = machine.diskBytes != null ? formatBytes(machine.diskBytes) : <span className="subtle">{t("machines.page.detail.facts.unknown", "Unknown")}</span>;
  const facts = snapshots.data
    ? { keep: snapshots.data.keep, count: snapshots.data.snapshots.length, canNew: snapshots.data.canRestoreNew, canInPlace: snapshots.data.canRestore }
    : undefined;

  const onMenu = (id: string) => {
    if (id === "terminal") setParams((p) => (p.set("tab", "terminal"), p), { replace: true });
    else if (id === "files") void machinesApi.files(machine.provider, machine.name).catch((e) => notify({ tone: "danger", title: t("machines.page.filesFailed", "Couldn't open {{name}}'s files", { name: machine.name }), description: toEngineError(e).message }, "failure"));
    else if (id === "snapshot") setDialog({ kind: "snapshot", machine });
    else if (id === "duplicate") setDialog({ kind: "duplicate", machine });
    else if (id === "setDefault") void act(machine, "setDefault");
    else if (id === "delete") setDialog({ kind: "delete", machine });
  };

  const terminalState = machine.provider === "wsl" ? (machine.can.terminal.available ? "running" : "exited") : machine.state === "running" ? "running" : "exited";
  // The catalog's scanner reads an `action` prop as code and doesn't extract a t() inside one, so these are translated here.
  const dockerLinkLabel = machine.docker ? t("machines.page.detail.facts.dockerSettings", "Settings") : t("machines.page.detail.facts.dockerTurnOn", "Turn On");
  const copyPathLabel = t("machines.page.detail.facts.copyPath", "Copy path");
  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/machines">{t("machines.page.title", "Machines")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{machine.name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={machine.name}
          status={
            <>
              <Lamp spec={lamp} />
              <MetaItem>{providerNoun[machine.provider]}</MetaItem>
              {machine.os && <MetaItem>{machine.os}</MetaItem>}
              {machine.default && <span className="labs-chip stencil">{t("machines.page.chips.default", "Default")}</span>}
            </>
          }
          actions={
            <>
              <ActionMenu
                label={t("machines.page.actions.menu", "Actions for {{name}}", { name: machine.name })}
                actions={menuFor(machine, t).filter((a) => a.id !== "terminal")}
                onAction={onMenu}
                trigger={
                  <AriaButton className="btn btn-icon btn-quiet" aria-label={t("machines.page.actions.more", "More actions for {{name}}", { name: machine.name })}>
                    <Ellipsis size={16} aria-hidden="true" />
                  </AriaButton>
                }
              />
              <Button icon={Camera} isDisabled={!machine.can.snapshot.available || !!runOn(runs, machine)} onPress={() => setDialog({ kind: "snapshot", machine })}>
                {t("machines.page.actions.takeSnapshot", "Take Snapshot…")}
              </Button>
              <Lifecycle m={machine} pending={pending} onAct={(a) => void act(machine, a)} size="md" />
            </>
          }
        />
        {machine.state === "resting" && (
          <Banner
            tone="info"
            icon={Moon}
            title={t("machines.page.detail.resting.title", "Resource saver rested {{name}}", { name: machine.name })}
            actions={
              <Button size="sm" variant="primary" icon={PlayIcon} isPending={pending(machine, "start")} onPress={() => void act(machine, "start")}>
                {t("machines.page.actions.wake", "Wake")}
              </Button>
            }
          >
            {machine.note ?? t("machines.page.detail.resting.body", "Start wakes it, as Quayside wakes any engine.")}
          </Banner>
        )}
        {owner && machine.owner !== "you" && <Banner tone="info" icon={Info} title={t("machines.page.detail.owner", "{{owner}} runs {{name}}", { owner, name: machine.name })} quiet />}
        <Facts label={t("machines.page.detail.facts.label", "About {{name}}", { name: machine.name })}>
          <Fact icon={Server} label={t("machines.page.detail.facts.kind", "Kind")}>
            {providerNoun[machine.provider]}
            {machine.version ? ` · WSL ${machine.version}` : ""}
          </Fact>
          {machine.os && (
            <Fact icon={Package} label={t("machines.page.detail.facts.linux", "Linux")}>
              {machine.os}
            </Fact>
          )}
          <Fact icon={HardDrive} label={t("machines.page.detail.facts.disk", "On the drive")}>
            {machine.diskLimitBytes ? (
              <T
                id="machines.page.detail.facts.diskOf"
                message="{{size}}{{#limit}} of {{max}}{{/limit}}"
                values={{ size: disk, max: formatBytes(machine.diskLimitBytes), limit: (text) => <span className="subtle">{text}</span> }}
              />
            ) : (
              disk
            )}
          </Fact>
          {machine.user && (
            <Fact icon={User} label={t("machines.page.detail.facts.user", "Starts as")}>
              <span className="mono" translate="no">
                {machine.user}
              </span>
            </Fact>
          )}
          {machine.cpus != null && (
            <Fact icon={Cpu} label={t("machines.page.detail.facts.cpus", "CPUs")}>
              <span className="num">{machine.cpus}</span>
            </Fact>
          )}
          {machine.memoryBytes != null && (
            <Fact icon={MemoryStick} label={t("machines.page.detail.facts.memory", "Memory")}>
              {formatBytes(machine.memoryBytes)}
            </Fact>
          )}
          {machine.provider === "wsl" && machine.owner === "you" && !machine.engine && (
            <Fact
              icon={Plug}
              label={t("machines.page.detail.facts.docker", "Docker inside")}
              action={
                <Link className="link" href="/settings?section=wsl-distros">
                  {dockerLinkLabel}
                </Link>
              }
            >
              {machine.docker ? t("machines.page.detail.facts.dockerOn", "Reaches Quayside's engine") : t("machines.page.detail.facts.dockerOff", "Off")}
            </Fact>
          )}
          {machine.image && (
            <Fact icon={Download} label={t("machines.page.detail.facts.image", "Made from")}>
              <span className="mono" translate="no">
                {machine.image}
              </span>
            </Fact>
          )}
          {machine.createdMs && (
            <Fact icon={Calendar} label={t("machines.page.detail.facts.created", "Created")}>
              <span title={formatDateTime(Math.round(machine.createdMs / 1000))}>{formatRelative(Math.round(machine.createdMs / 1000))}</span>
            </Fact>
          )}
          {machine.path && (
            <Fact icon={FolderOpen} label={t("machines.page.detail.facts.path", "Its disk is in")} wide action={<CopyButton value={machine.path} label={copyPathLabel} />}>
              <span className="mono truncate fact-line" translate="no" title={machine.path}>
                {machine.path}
              </span>
            </Fact>
          )}
        </Facts>
        <Limits machine={machine} />
        {working && (
          <RunView
            run={working}
            onClose={() => dismissRun(working.key)}
            actions={
              working.kind === "snapshot" && (
                <Button size="sm" variant="primary" onPress={() => (dismissRun(working.key), setParams((p) => (p.delete("tab"), p), { replace: true }))}>
                  {t("machines.page.detail.run.viewSnapshots", "View Snapshots")}
                </Button>
              )
            }
          />
        )}
      </Collapsible>
      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (k === "snapshots" ? p.delete("tab") : p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("machines.page.detail.tabs.label", "{{name}} views", { name: machine.name })}>
            <Tab id="snapshots" className="tab">
              {machine.snapshots.count > 0 ? t("machines.page.detail.tabs.snapshotsCount", "Snapshots ({{count}})", { count: machine.snapshots.count }) : t("machines.page.detail.tabs.snapshots", "Snapshots")}
            </Tab>
            <Tab id="terminal" className="tab">
              {t("machines.page.detail.tabs.terminal", "Terminal")}
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="snapshots" className="tab-panel">
          <SnapshotsPanel machine={machine} list={snapshots.data} pending={snapshots.isPending && snapshots.fetchStatus !== "idle"} error={snapshots.error?.message ?? null} onDialog={setDialog} />
        </TabPanel>
        <TabPanel id="terminal" className="tab-panel">
          {machine.can.terminal.available ? (
            <ContainerTerminal
              containerId={machine.id}
              containerName={machine.name}
              state={terminalState}
              isVisible={tab === "terminal"}
              noun="machine"
              onStart={machine.can.start.available ? () => void act(machine, "start") : undefined}
              open={(session, cols, rows, onEvent) => machinesApi.terminal(machine.provider, machine.name, session, cols, rows, onEvent)}
            />
          ) : (
            <Banner tone="info" icon={Info} title={t("machines.page.detail.terminal.cannot", "Quayside can't open a terminal in {{name}}", { name: machine.name })}>
              {machine.can.terminal.reason}
            </Banner>
          )}
        </TabPanel>
      </Tabs>
      <MachineDialogHost
        dialog={dialog}
        overview={overview}
        facts={facts}
        onClose={() => setDialog(null)}
        onDeleted={() => {
          onGone();
          navigate("/machines");
        }}
      />
    </div>
  );
}

export function MachineDetailPage() {
  const t = useT();
  const { provider = "", name: raw = "" } = useParams();
  const name = decodeURIComponent(raw);
  const navigate = useNavigate();
  const features = useFeatures();
  const feature = features.data?.features.find((f) => f.id === "linux-machines");
  const on = !!feature?.active;
  const machines = useMachines(on);
  const client = useQueryClient();
  if (!features.data) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label={t("machines.page.detail.loading", "Loading the machine")} />
      </div>
    );
  }
  if (!on) return <MachinesOff feature={feature} />;
  if (machines.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label={t("machines.page.detail.loading", "Loading the machine")} />
      </div>
    );
  }
  const overview = machines.data;
  const machine = overview?.machines.find((m) => m.provider === provider && m.name.toLowerCase() === name.toLowerCase());
  if (!overview || !machine) {
    return (
      <div className="page">
        {machines.error ? (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={t("machines.page.detail.error.title", "Couldn't read {{name}}", { name })}
            actions={
              <Button size="sm" onPress={() => void machines.refetch()}>
                {t("machines.page.actions.retry", "Try Again")}
              </Button>
            }
          >
            {machines.error.message}
          </Banner>
        ) : (
          <EmptyState
            art={<Server size={22} aria-hidden="true" />}
            title={t("machines.page.detail.missing.title", "There's no machine called {{name}}", { name })}
            actions={
              <Button variant="primary" onPress={() => navigate("/machines")}>
                {t("machines.page.detail.missing.back", "Back to Machines")}
              </Button>
            }
          >
            {t("machines.page.detail.missing.body", "It may have been deleted from another window or the terminal.")}
          </EmptyState>
        )}
      </div>
    );
  }
  return <MachineDetail overview={overview} machine={machine} onGone={() => void client.invalidateQueries({ queryKey: MACHINES_KEY })} />;
}
