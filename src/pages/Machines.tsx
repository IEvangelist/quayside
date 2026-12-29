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
import { formatBytes, formatDateTime, formatRelative, pluralize } from "../lib/format";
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

/** WSL on Windows and Lima elsewhere lead; Podman's machines, which Quayside only starts and stops, come last. */
const ORDER: Provider[] = ["wsl", "lima", "apple", "podman"];
const GROUP_TITLE: Record<Provider, string> = { wsl: "WSL distros", podman: "Podman machines", lima: "Lima instances", apple: "Apple's container machines" };
const RUN_WORD: Record<MachineRun["kind"], string> = { create: "Creating", duplicate: "Copying", snapshot: "Taking a snapshot", restore: "Restoring" };

/** How far a run that moves bytes has got, when it knows the total. */
function runPercent(run: MachineRun): number | null {
  const t = run.report?.transfer;
  return t?.total ? Math.min(99, Math.round((t.bytes / t.total) * 100)) : null;
}

/** "Taking a snapshot, 45%". */
function runText(run: MachineRun): string {
  const percent = runPercent(run);
  return percent != null ? `${RUN_WORD[run.kind]}, ${percent}%` : RUN_WORD[run.kind];
}

function useAct() {
  const { notify } = useActivity();
  const client = useQueryClient();
  const [busy, setBusy] = useState<string | null>(null);
  const act = async (m: Machine, action: MachineAction) => {
    setBusy(`${m.id}:${action}`);
    try {
      const next = await machinesApi.action(m.provider, m.name, action);
      client.setQueryData<MachinesOverview>(MACHINES_KEY, (o) => (o ? { ...o, machines: o.machines.map((x) => (x.id === next.id ? next : x)) } : o));
      if (action === "setDefault") notify({ tone: "ok", title: `${m.name} is the default distro` }, "info");
    } catch (e) {
      const err = toEngineError(e);
      notify({ tone: "danger", title: `Couldn't ${action === "setDefault" ? "make" : action} ${m.name}${action === "setDefault" ? " the default" : ""}`, description: err.detail ?? err.message }, "failure");
    } finally {
      setBusy(null);
      void client.invalidateQueries({ queryKey: MACHINES_KEY });
    }
  };
  return { act, busy, pending: (m: Machine, action: MachineAction) => busy === `${m.id}:${action}` };
}

function menuFor(m: Machine): MenuAction[] {
  const list: MenuAction[] = [
    { id: "terminal", label: "Open Terminal", icon: SquareTerminal, disabled: !m.can.terminal.available },
    { id: "files", label: "Open Files", icon: FolderOpen, disabled: !m.can.files.available },
    { id: "snapshot", label: "Take Snapshot…", icon: Camera, disabled: !m.can.snapshot.available, separatorBefore: true },
    { id: "duplicate", label: "Duplicate…", icon: Copy, disabled: !m.can.duplicate.available },
  ];
  if (m.provider === "wsl" || m.provider === "apple") list.push({ id: "setDefault", label: "Make Default", icon: Star, disabled: !m.can.setDefault.available });
  list.push({ id: "delete", label: "Delete…", icon: Trash, danger: true, disabled: !m.can.delete.available, separatorBefore: true });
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
  const resting = m.state === "resting";
  if (m.state === "running" || m.state === "stopping") {
    return quiet ? (
      <RowOff can={m.can.stop}>
        <IconButton size="sm" icon={StopIcon} label={`Stop ${m.name}`} tooltip="Stop" isDisabled={!m.can.stop.available || pending(m, "stop")} onPress={() => onAct("stop")} />
      </RowOff>
    ) : (
      <Button size={size} icon={StopIcon} isDisabled={!m.can.stop.available} isPending={pending(m, "stop")} onPress={() => onAct("stop")}>
        Stop
      </Button>
    );
  }
  const label = resting ? "Wake" : "Start";
  return quiet ? (
    <RowOff can={m.can.start}>
      <IconButton size="sm" icon={PlayIcon} label={`${label} ${m.name}`} tooltip={label} isDisabled={!m.can.start.available || pending(m, "start")} onPress={() => onAct("start")} />
    </RowOff>
  ) : (
    <Button size={size} variant="primary" icon={PlayIcon} isDisabled={!m.can.start.available} isPending={pending(m, "start")} onPress={() => onAct("start")}>
      {label}
    </Button>
  );
}

/** Chips after a machine's name: Default, whose it is when it isn't yours, and what runs in it. */
function Chips({ m }: { m: Machine }) {
  return (
    <>
      {m.default && <span className="labs-chip stencil">Default</span>}
      {m.owner === "kubernetes" && <span className="labs-chip stencil">Kubernetes</span>}
      {m.owner === "dockerDesktop" && <span className="labs-chip stencil">Docker Desktop</span>}
      {m.engine && m.owner === "you" && (
        <span className="labs-chip stencil" title={`${engineNames[m.engine]} runs here`}>
          Engine
        </span>
      )}
      {m.docker && (
        <span className="labs-chip stencil" title="Docker in it reaches Quayside's engine">
          Docker
        </span>
      )}
    </>
  );
}

// ───────────── Off, and nothing here ─────────────

function MachinesOff({ feature }: { feature: Feature | undefined }) {
  const navigate = useNavigate();
  const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
  const unavailable = feature && !feature.available ? feature.reason : null;
  const title = locked ? "Your organization turned off Linux machines" : unavailable ? "Linux machines can't run here" : "Linux machines is off";
  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Machines</PageHeading>
        </div>
      </header>
      <EmptyState
        art={<Server size={22} aria-hidden="true" />}
        title={title}
        actions={
          !locked &&
          !unavailable && (
            <Button variant="primary" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=linux-machines")}>
              Turn On in Labs
            </Button>
          )
        }
      >
        {locked
          ? "Your organization's policy manages it, so it can't be turned on here."
          : unavailable
            ? `${unavailable}.`
            : "Turned on, this page lists the WSL distros, Podman machines, Lima instances and Apple's container machines on this computer. It makes new ones from pinned Ubuntu, Debian, Fedora and Alpine images, copies them, and keeps snapshots you can restore in place or as a new machine."}
      </EmptyState>
    </div>
  );
}

/** Providers this computer doesn't have, each with why, under the lists. */
function Elsewhere({ providers }: { providers: ProviderView[] }) {
  if (providers.length === 0) return null;
  return (
    <section className="machines-elsewhere" aria-labelledby="machines-elsewhere-title">
      <h2 id="machines-elsewhere-title" className="field-label">
        Not on this computer
      </h2>
      <ul>
        {providers.map((p) => (
          <li key={p.provider}>
            <Lamp spec={{ tone: "idle", label: "Not available", icon: Ban }} hideLabel />
            <span className="subtle">{p.reason ?? GROUP_TITLE[p.provider]}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

// ───────────── The list ─────────────

function MachineTable({ provider, machines, runs, onDialog }: { provider: ProviderView; machines: Machine[]; runs: MachineRun[]; onDialog: (d: MachineDialog) => void }) {
  const navigate = useNavigate();
  const { notify } = useActivity();
  const { act, pending } = useAct();
  const run = (m: Machine, id: string) => {
    switch (id) {
      case "terminal":
        navigate(machineHref(m, "terminal"));
        break;
      case "files":
        void machinesApi.files(m.provider, m.name).catch((e) => notify({ tone: "danger", title: `Couldn't open ${m.name}'s files`, description: toEngineError(e).message }, "failure"));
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
        {GROUP_TITLE[provider.provider]}
        <span className="page-meta">{machines.length}</span>
        {provider.version && <span className="subtle machines-group-version">{provider.version}</span>}
      </h2>
      {machines.length === 0 ? (
        <p className="subtle machines-group-empty">
          None yet.
          {provider.create.available && (
            <>
              {" "}
              <Link className="link" onPress={() => onDialog({ kind: "create", provider: provider.provider })}>
                Create one
              </Link>
              .
            </>
          )}
        </p>
      ) : (
        <div className="table-frame">
          <Table aria-labelledby={headingId} className="table machines-table" onRowAction={(key) => navigate(machineHref(machines.find((m) => m.id === key)!))}>
            <TableHeader>
              <SortableColumn id="name" isRowHeader className="col-name">
                Name
              </SortableColumn>
              <SortableColumn id="status" className="col-status">
                Status
              </SortableColumn>
              <SortableColumn id="about" className="col-about">
                About
              </SortableColumn>
              <SortableColumn id="snapshots" className="col-snapshots">
                Snapshots
              </SortableColumn>
              <SortableColumn id="actions" className="col-actions machines-actions-col">
                <span className="visually-hidden">Actions</span>
              </SortableColumn>
            </TableHeader>
            <TableBody items={machines}>
              {(m) => {
                const working = runOn(runs, m);
                const owner = ownerText(m);
                return (
                  <Row id={m.id} className="react-aria-Row row-enter">
                    <Cell textValue={m.name} className="react-aria-Cell col-name">
                      <span className="cell-title-line machine-name-line">
                        <Link className="cell-title cell-link mono" href={machineHref(m)} translate="no" aria-label={`View details for ${m.name}`}>
                          <span title={m.name}>{m.name}</span>
                        </Link>
                        <Chips m={m} />
                      </span>
                    </Cell>
                    <Cell textValue={working ? runText(working) : machineLamp(m.state).label} className="react-aria-Cell col-status">
                      {working ? (
                        <span className="cell-primary">
                          <Lamp spec={{ tone: "info", label: RUN_WORD[working.kind], icon: machineLamp("starting").icon, spin: true }} />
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
                          <span className="num">{pluralize(m.snapshots.count, "snapshot")}</span>
                          {m.snapshots.lastMs && <span className="cell-sub">Last {formatRelative(Math.round(m.snapshots.lastMs / 1000))}</span>}
                        </span>
                      ) : (
                        <span className="subtle">None</span>
                      )}
                    </Cell>
                    <Cell className="react-aria-Cell col-actions">
                      <span className="cell-actions">
                        <Lifecycle m={m} pending={pending} onAct={(a) => void act(m, a)} quiet />
                        <RowOff can={m.can.terminal}>
                          <IconButton size="sm" icon={SquareTerminal} label={`Open a terminal in ${m.name}`} tooltip="Terminal" isDisabled={!m.can.terminal.available} onPress={() => navigate(machineHref(m, "terminal"))} />
                        </RowOff>
                        <ActionMenu
                          label={`Actions for ${m.name}`}
                          actions={menuFor(m)}
                          onAction={(id) => run(m, id)}
                          trigger={
                            <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${m.name}`}>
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
                  Open {there.name}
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
  const shown = useMemo(() => all.filter((m) => matches(query, m.name, m.os, providerNoun[m.provider], m.user, m.image)), [all, query]);
  const creators = data?.providers.filter((p) => p.available && p.create.available) ?? [];
  const cannot = data?.providers.find((p) => p.available && !p.create.available)?.create.reason ?? data?.providers.find((p) => !p.available)?.reason ?? null;
  const here = data ? ORDER.map((id) => data.providers.find((p) => p.provider === id)).filter((p): p is ProviderView => !!p && (p.available || all.some((m) => m.provider === p.provider))) : [];
  const elsewhere = data?.providers.filter((p) => !p.available && !all.some((m) => m.provider === p.provider)) ?? [];

  const newButton = (
    <Button variant="primary" icon={Plus} isDisabled={creators.length === 0} onPress={() => setDialog({ kind: "create" })}>
      New Machine…
    </Button>
  );

  let body;
  if (machines.isPending) body = <SkeletonRows label="Loading Linux machines" header />;
  else if (machines.error || !data) {
    body = (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title="Couldn't list Linux machines"
        actions={
          <Button size="sm" isPending={machines.isRefetching} onPress={() => void machines.refetch()}>
            Try Again
          </Button>
        }
      >
        {machines.error?.message}
      </Banner>
    );
  } else if (here.length === 0) {
    body = (
      <EmptyState art={<Server size={22} aria-hidden="true" />} title="Nothing here runs Linux machines">
        {data.providers.map((p) => p.reason).find(Boolean) ?? "Install WSL on Windows, or Lima on macOS or Linux."}
      </EmptyState>
    );
  } else if (all.length === 0) {
    body = (
      <EmptyState art={<Server size={22} aria-hidden="true" />} title="No Linux machines yet" actions={creators.length > 0 && newButton}>
        {creators.length > 0
          ? `A machine is a whole Linux system of its own, with its own disk and user, apart from your containers. Start one from Ubuntu, Debian, Fedora or Alpine, each checked against the SHA-256 Quayside pins for it.`
          : (cannot ?? "Nothing here can make one.")}
      </EmptyState>
    );
  } else if (shown.length === 0) {
    body = <NoResults what="machines" query={query} onClear={() => setQuery("")} clearLabel="Clear Filter" />;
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
          <PageHeading>Machines</PageHeading>
          {data && (
            <span className="page-meta">
              {pluralize(count, "machine")}
              {data.snapshotsBytes > 0 && ` · ${formatBytes(data.snapshotsBytes)} of snapshots`}
            </span>
          )}
        </div>
        <div className="header-actions">{data && newButton}</div>
      </header>
      {data && <FinishedRuns runs={runs} overview={data} />}
      {count > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter machines" value={query} onChange={setQuery} placeholder="Filter by name, Linux or user…" />
        </div>
      )}
      {body}
      {data && <Elsewhere providers={elsewhere} />}
      <MachineDialogHost dialog={dialog} overview={data} onClose={() => setDialog(null)} />
    </div>
  );
}

export function MachinesPage() {
  const features = useFeatures();
  const feature = features.data?.features.find((f) => f.id === "linux-machines");
  if (!features.data) {
    return (
      <div className="page">
        <SkeletonRows label="Loading Linux machines" header />
      </div>
    );
  }
  if (!feature?.active) return <MachinesOff feature={feature} />;
  return <MachinesOn />;
}

// ───────────── One machine ─────────────

/** Actions a machine's page offers, by the ability that allows each. Snapshots have their own tab. */
const LIMITED: [keyof Machine["can"], string][] = [
  ["start", "Start"],
  ["stop", "Stop"],
  ["terminal", "Terminal"],
  ["files", "Open Files"],
  ["setDefault", "Make Default"],
  ["duplicate", "Duplicate"],
  ["delete", "Delete"],
];
/** Reasons the machine's state already shows, which the list leaves out. */
const FROM_STATE = /^(It's running|It isn't running|Start it first|It's the default)/;

/** What this machine can't do and why, one line per reason, as honest capability asks. */
function Limits({ machine }: { machine: Machine }) {
  const byReason = new Map<string, string[]>();
  for (const [key, label] of LIMITED) {
    const ability = machine.can[key];
    if (ability.available || !ability.reason || FROM_STATE.test(ability.reason)) continue;
    byReason.set(ability.reason, [...(byReason.get(ability.reason) ?? []), label]);
  }
  if (byReason.size === 0) return null;
  return (
    <section className="machine-limits" aria-labelledby="machine-limits-title">
      <h2 id="machine-limits-title" className="field-label">
        Not available here
      </h2>
      <ul>
        {[...byReason].map(([reason, labels]) => (
          <li key={reason}>
            <Lamp spec={{ tone: "idle", label: "Not available", icon: Ban }} hideLabel />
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
  const client = useQueryClient();
  const { notify } = useActivity();
  const [saving, setSaving] = useState(false);
  if (!machine.can.snapshot.available && machine.snapshots.count === 0 && !list?.snapshots.length) {
    return (
      <Banner tone="info" icon={Info} title={`Quayside can't take snapshots of ${machine.name}`}>
        {machine.can.snapshot.reason}
      </Banner>
    );
  }
  if (pending) return <SkeletonRows rows={3} label="Loading snapshots" />;
  if (error || !list) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={`Couldn't list ${machine.name}'s snapshots`}>
        {error}
      </Banner>
    );
  }
  const setKeep = async (keep: number) => {
    setSaving(true);
    try {
      client.setQueryData(snapshotsKey(machine.provider, machine.name), await machinesApi.keep(machine.provider, machine.name, keep));
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't change how many snapshots to keep", description: toEngineError(e).message }, "failure");
    } finally {
      setSaving(false);
    }
  };
  const remove = async (s: MachineSnapshot) => {
    try {
      client.setQueryData(snapshotsKey(machine.provider, machine.name), await machinesApi.removeSnapshot(machine.provider, machine.name, s.id));
      notify({ tone: "ok", title: `Removed the snapshot from ${snapshotWhen(s).absolute}` }, "info");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't remove the snapshot", description: toEngineError(e).message }, "failure");
    }
  };
  const left = slotsLeft(list);
  const lima = machine.provider === "lima";
  return (
    <div className="machine-snapshots">
      <div className="machine-snapshots-head">
        <div className="machine-keep">
          <span className="field-label" aria-hidden="true">
            Snapshots to keep
          </span>
          <Segmented
            label="Snapshots to keep"
            value={String(list.keep)}
            isDisabled={saving}
            options={KEEP_CHOICES.map((k) => ({ id: String(k), label: keepLabel(k) }))}
            onChange={(v) => void setKeep(Number(v))}
          />
          <KeepSlots list={list} />
          <span className="subtle machine-keep-text">
            {left == null ? "Quayside keeps every snapshot." : left === 0 ? "The next snapshot replaces the oldest." : `${pluralize(left, "more fits", "more fit")} before the oldest goes.`}
            {lima && " Lima keeps them inside the instance; Quayside removes only the ones it took."}
            {list.keepDefault && " It follows Settings until you change it here."}
          </span>
        </div>
      </div>
      {!list.canTake.available && list.canTake.reason && <p className="subtle">{list.canTake.reason}</p>}
      {list.snapshots.length === 0 ? (
        <EmptyState
          art={<History size={22} aria-hidden="true" />}
          title={`No snapshots of ${machine.name} yet`}
          actions={
            list.canTake.available && (
              <Button variant="primary" icon={Camera} onPress={() => onDialog({ kind: "snapshot", machine })}>
                Take Snapshot…
              </Button>
            )
          }
        >
          {lima
            ? `A snapshot saves ${machine.name}'s disk inside Lima, so you can put it back later.`
            : `A snapshot copies ${machine.name}'s files into Quayside's data folder, so you can put them back later or start a new distro from them.`}
        </EmptyState>
      ) : (
        <>
          <ol className="machine-rail" aria-label={`Snapshots of ${machine.name}, newest first`}>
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
                      {s.docker && <span className="labs-chip stencil">Docker</span>}
                      {goes && <span className="labs-chip stencil machine-chip-goes">Goes next</span>}
                    </p>
                    {s.note ? <p className="machine-rail-note">{s.note}</p> : <p className="subtle machine-rail-note">No note</p>}
                    <p className="subtle num machine-rail-meta">
                      {[s.bytes > 0 ? formatBytes(s.bytes) : null, s.tarBytes ? `${formatBytes(s.tarBytes)} of files` : null, s.tookMs ? `took ${Math.max(1, Math.round(s.tookMs / 1000))} s` : null, s.os]
                        .filter(Boolean)
                        .join(" · ")}
                    </p>
                  </div>
                  <span className="machine-rail-actions">
                    <Button
                      size="sm"
                      icon={History}
                      aria-label={`Restore the snapshot from ${when.absolute}`}
                      isDisabled={!list.canRestore.available && !list.canRestoreNew.available}
                      onPress={() => onDialog({ kind: "restore", machine, snapshot: s })}
                    >
                      Restore…
                    </Button>
                    <ActionMenu
                      label={`Actions for the snapshot from ${when.absolute}`}
                      actions={[
                        ...(lima
                          ? []
                          : [
                              { id: "new", label: "Restore as a New Distro…", icon: Plus, disabled: !list.canRestoreNew.available },
                              { id: "inPlace", label: `Restore in Place of ${machine.name}…`, icon: History, disabled: !list.canRestore.available },
                            ]),
                        ...(s.file ? [{ id: "show", label: "Show in Folder", icon: FolderOpen }] : []),
                        { id: "remove", label: "Remove Snapshot", icon: Trash, danger: true, separatorBefore: !lima || !!s.file },
                      ]}
                      onAction={(id) => {
                        if (id === "new" || id === "inPlace") onDialog({ kind: "restore", machine, snapshot: s, mode: id });
                        else if (id === "show" && list.folder && s.file) void revealItemInDir(`${list.folder}\\${s.file.split("/").pop()}`).catch(() => undefined);
                        else if (id === "remove") void remove(s);
                      }}
                      trigger={
                        <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for the snapshot from ${when.absolute}`}>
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
              {pluralize(list.snapshots.length, "snapshot")}, {formatBytes(list.bytes)}
              {list.folder && (
                <>
                  {" "}
                  in <span className="mono">{list.folder}</span>
                </>
              )}
            </p>
          )}
        </>
      )}
    </div>
  );
}

function MachineDetail({ overview, machine, onGone }: { overview: MachinesOverview; machine: Machine; onGone: () => void }) {
  const navigate = useNavigate();
  const { notify } = useActivity();
  const [params, setParams] = useSearchParams();
  const focus = useDetailFocus();
  const runs = useMachineRuns();
  const { act, pending } = useAct();
  const [dialog, setDialog] = useState<MachineDialog | null>(null);
  const raw = params.get("tab");
  const tab = raw === "terminal" ? "terminal" : "snapshots";
  const snapshots = useMachineSnapshots(machine, tab === "snapshots");
  const working = runOn(runs, machine) ?? runs.find((r) => !r.watched && r.provider === machine.provider && r.name === machine.name);
  const owner = ownerText(machine);
  const lamp = machineLamp(machine.state);
  const facts = snapshots.data
    ? { keep: snapshots.data.keep, count: snapshots.data.snapshots.length, canNew: snapshots.data.canRestoreNew, canInPlace: snapshots.data.canRestore }
    : undefined;

  const onMenu = (id: string) => {
    if (id === "terminal") setParams((p) => (p.set("tab", "terminal"), p), { replace: true });
    else if (id === "files") void machinesApi.files(machine.provider, machine.name).catch((e) => notify({ tone: "danger", title: `Couldn't open ${machine.name}'s files`, description: toEngineError(e).message }, "failure"));
    else if (id === "snapshot") setDialog({ kind: "snapshot", machine });
    else if (id === "duplicate") setDialog({ kind: "duplicate", machine });
    else if (id === "setDefault") void act(machine, "setDefault");
    else if (id === "delete") setDialog({ kind: "delete", machine });
  };

  const terminalState = machine.provider === "wsl" ? (machine.can.terminal.available ? "running" : "exited") : machine.state === "running" ? "running" : "exited";
  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/machines">Machines</Link>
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
              {machine.default && <span className="labs-chip stencil">Default</span>}
            </>
          }
          actions={
            <>
              <ActionMenu
                label={`Actions for ${machine.name}`}
                actions={menuFor(machine).filter((a) => a.id !== "terminal")}
                onAction={onMenu}
                trigger={
                  <AriaButton className="btn btn-icon btn-quiet" aria-label={`More actions for ${machine.name}`}>
                    <Ellipsis size={16} aria-hidden="true" />
                  </AriaButton>
                }
              />
              <Button icon={Camera} isDisabled={!machine.can.snapshot.available || !!runOn(runs, machine)} onPress={() => setDialog({ kind: "snapshot", machine })}>
                Take Snapshot…
              </Button>
              <Lifecycle m={machine} pending={pending} onAct={(a) => void act(machine, a)} size="md" />
            </>
          }
        />
        {machine.state === "resting" && (
          <Banner
            tone="info"
            icon={Moon}
            title={`Resource saver rested ${machine.name}`}
            actions={
              <Button size="sm" variant="primary" icon={PlayIcon} isPending={pending(machine, "start")} onPress={() => void act(machine, "start")}>
                Wake
              </Button>
            }
          >
            {machine.note ?? "Start wakes it, as Quayside wakes any engine."}
          </Banner>
        )}
        {owner && machine.owner !== "you" && <Banner tone="info" icon={Info} title={`${owner} runs ${machine.name}`} quiet />}
        <Facts label={`About ${machine.name}`}>
          <Fact icon={Server} label="Kind">
            {providerNoun[machine.provider]}
            {machine.version ? ` · WSL ${machine.version}` : ""}
          </Fact>
          {machine.os && (
            <Fact icon={Package} label="Linux">
              {machine.os}
            </Fact>
          )}
          <Fact icon={HardDrive} label="On the drive">
            {machine.diskBytes != null ? formatBytes(machine.diskBytes) : <span className="subtle">Unknown</span>}
            {machine.diskLimitBytes ? <span className="subtle"> of {formatBytes(machine.diskLimitBytes)}</span> : null}
          </Fact>
          {machine.user && (
            <Fact icon={User} label="Starts as">
              <span className="mono" translate="no">
                {machine.user}
              </span>
            </Fact>
          )}
          {machine.cpus != null && (
            <Fact icon={Cpu} label="CPUs">
              <span className="num">{machine.cpus}</span>
            </Fact>
          )}
          {machine.memoryBytes != null && (
            <Fact icon={MemoryStick} label="Memory">
              {formatBytes(machine.memoryBytes)}
            </Fact>
          )}
          {machine.provider === "wsl" && machine.owner === "you" && !machine.engine && (
            <Fact
              icon={Plug}
              label="Docker inside"
              action={
                <Link className="link" href="/settings?section=wsl-distros">
                  {machine.docker ? "Settings" : "Turn On"}
                </Link>
              }
            >
              {machine.docker ? "Reaches Quayside's engine" : "Off"}
            </Fact>
          )}
          {machine.image && (
            <Fact icon={Download} label="Made from">
              <span className="mono" translate="no">
                {machine.image}
              </span>
            </Fact>
          )}
          {machine.createdMs && (
            <Fact icon={Calendar} label="Created">
              <span title={formatDateTime(Math.round(machine.createdMs / 1000))}>{formatRelative(Math.round(machine.createdMs / 1000))}</span>
            </Fact>
          )}
          {machine.path && (
            <Fact icon={FolderOpen} label="Its disk is in" wide action={<CopyButton value={machine.path} label="Copy path" />}>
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
                  View Snapshots
                </Button>
              )
            }
          />
        )}
      </Collapsible>
      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (k === "snapshots" ? p.delete("tab") : p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={`${machine.name} views`}>
            <Tab id="snapshots" className="tab">
              Snapshots{machine.snapshots.count > 0 ? ` (${machine.snapshots.count})` : ""}
            </Tab>
            <Tab id="terminal" className="tab">
              Terminal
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
            <Banner tone="info" icon={Info} title={`Quayside can't open a terminal in ${machine.name}`}>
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
        <SkeletonRows rows={3} label="Loading the machine" />
      </div>
    );
  }
  if (!on) return <MachinesOff feature={feature} />;
  if (machines.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label="Loading the machine" />
      </div>
    );
  }
  const overview = machines.data;
  const machine = overview?.machines.find((m) => m.provider === provider && m.name.toLowerCase() === name.toLowerCase());
  if (!overview || !machine) {
    return (
      <div className="page">
        {machines.error ? (
          <Banner tone="danger" icon={TriangleExclamationPoint} title={`Couldn't read ${name}`} actions={<Button size="sm" onPress={() => void machines.refetch()}>Try Again</Button>}>
            {machines.error.message}
          </Banner>
        ) : (
          <EmptyState
            art={<Server size={22} aria-hidden="true" />}
            title={`There's no machine called ${name}`}
            actions={
              <Button variant="primary" onPress={() => navigate("/machines")}>
                Back to Machines
              </Button>
            }
          >
            It may have been deleted from another window or the terminal.
          </EmptyState>
        )}
      </div>
    );
  }
  return <MachineDetail overview={overview} machine={machine} onGone={() => void client.invalidateQueries({ queryKey: MACHINES_KEY })} />;
}
