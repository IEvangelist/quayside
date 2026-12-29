import { useQueryClient } from "@tanstack/react-query";
import { Bot, Box, Camera, CircleCheck, CircleDashed, CircleDot, Cpu, FolderOpen, Gauge, Globe, HardDrive, KeyRound, MoreHorizontal, Plug, Plus, RotateCcw, ServerCog, ShieldCheck, SquareTerminal, Trash2, TriangleExclamationPoint, Unplug, X } from "lucide-react";
import { useState } from "react";
import { Breadcrumb, Breadcrumbs, Input, Label, Link, Tab, TabList, TabPanel, Tabs, Text, TextField, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { DetailHeader, Endpoints, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { FlightRecorder } from "../components/SandboxFlight";
import { EgressCards, KeyRow } from "../components/SandboxParts";
import { ReviewDialog, useAgentName, useStartSandbox, useStopSandbox } from "../components/SandboxStart";
import { Section } from "../components/Section";
import { Lamp, type LampSpec } from "../components/status";
import { ContainerTerminal } from "../components/Terminal";
import { ActionMenu, Banner, Button, EmptyState, FormDialog, IconButton, PlayIcon, Segmented, SkeletonRows, StopIcon } from "../components/ui";
import { api, engineNames, type EngineErrorPayload, type Sandbox, type SandboxLimits } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatDateTime, formatRelative } from "../lib/format";
import { useT } from "../lib/i18n";
import { isMicrovm, machineSummary, MICROVM_DEFAULTS } from "../lib/microvm";
import { applyStep, limitsProblem, limitsSummary, MICROVM_CPUS, microvmProblem, networkSummary, portProblem, runtimeLabel, sandboxApi, sandboxesKey, useEgressRequests, useSandboxes, type RunStep } from "../lib/sandboxes";
import { useUi } from "../lib/ui";

function statusLamp(s: Sandbox): LampSpec {
  if (s.status === "otherEngine") return { tone: "idle", label: `On ${engineNames[s.engine]}`, icon: Unplug };
  if (s.needsReview) return { tone: "warn", label: "Needs review", icon: CircleDashed };
  if (s.status === "running") return { tone: "ok", label: "Running", icon: CircleCheck };
  if (s.status === "stopped") return { tone: "idle", label: "Stopped", icon: CircleDashed };
  return { tone: "idle", label: "Not started", icon: CircleDashed };
}

/** Its ports on 127.0.0.1: open, close and add one. */
function PortsSection({ sandbox }: { sandbox: Sandbox }) {
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [port, setPort] = useState("");
  const [hostPort, setHostPort] = useState("");
  const [pending, setPending] = useState(false);
  const running = sandbox.status === "running";
  const n = Number(port);
  const h = hostPort.trim() ? Number(hostPort) : n;
  const problem = port.trim() ? portProblem(n, h, sandbox.ports) : null;
  const update = (s: Sandbox) => client.setQueryData<Sandbox[]>(sandboxesKey(engine), (list) => list?.map((x) => (x.id === s.id ? s : x)));
  const open = async () => {
    setPending(true);
    try {
      update(await sandboxApi.expose(engine, sandbox.id, n, hostPort.trim() ? h : null));
      notify({ tone: "ok", title: `Port ${n} of ${sandbox.name} answers at 127.0.0.1:${h}` }, "success");
      setPort("");
      setHostPort("");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't open port ${n}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setPending(false);
    }
  };
  const close = async (p: number) => {
    try {
      update(await sandboxApi.unexpose(engine, sandbox.id, p));
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't close port ${p}`, description: (e as EngineErrorPayload).message }, "failure");
    }
  };
  if (sandbox.unsupported.ports) {
    return (
      <Section title="Ports">
        <Banner tone="info" icon={Plug} title="Ports aren't opened here">
          {sandbox.unsupported.ports}
        </Banner>
      </Section>
    );
  }
  return (
    <Section title="Ports" count={sandbox.ports.length}>
      {sandbox.ports.length > 0 && (
        <ul className="storage-rows" aria-label={`Ports of ${sandbox.name}`}>
          {sandbox.ports.map((p) => (
            <li key={p.port} className="storage-row sandbox-port">
              <Endpoints ports={[{ hostIp: "127.0.0.1", hostPort: p.hostPort, containerPort: p.port, protocol: "tcp" }]} running={running && p.open} />
              <Lamp spec={p.open ? { tone: "ok", label: "Open", icon: CircleCheck } : { tone: "idle", label: running ? "Closed" : "Opens when it starts", icon: CircleDashed }} />
              <IconButton size="sm" icon={X} label={`Close port ${p.port}`} tooltip="Close port" onPress={() => void close(p.port)} />
            </li>
          ))}
        </ul>
      )}
      <form
        className="sandbox-port-form"
        aria-label="Open a port"
        onSubmit={(event) => {
          event.preventDefault();
          if (port.trim() && !problem) void open();
        }}
      >
        <TextField className="field" value={port} onChange={setPort} name="sandbox-port">
          <Label className="field-label-sm">Port in the sandbox</Label>
          <Input className="input mono" inputMode="numeric" placeholder="5173" />
        </TextField>
        <TextField className="field" value={hostPort} onChange={setHostPort} name="sandbox-host-port">
          <Label className="field-label-sm">At 127.0.0.1 on this computer</Label>
          <Input className="input mono" inputMode="numeric" placeholder={port || "The same"} />
        </TextField>
        <Button type="submit" icon={Plus} isPending={pending} isDisabled={!port.trim() || !!problem}>
          Open Port
        </Button>
      </form>
      {problem && <p className="field-error">{problem}</p>}
      <p className="setting-hint">Only this computer reaches it, at 127.0.0.1. A server in the sandbox has to listen on 0.0.0.0, not 127.0.0.1, to be reached.</p>
    </Section>
  );
}

const field = (v: string) => (v.trim() === "" ? undefined : Number(v));

/** A microVM's CPUs and memory, which its VM takes when it next starts. */
function MachineSection({ sandbox }: { sandbox: Sandbox }) {
  const t = useT();
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [cpus, setCpus] = useState(String(sandbox.limits.cpus ?? MICROVM_DEFAULTS.processors));
  const [memory, setMemory] = useState(sandbox.limits.memoryMb == null ? "" : String(sandbox.limits.memoryMb));
  const [pending, setPending] = useState(false);
  const limits: SandboxLimits = { cpus: Number(cpus), memoryMb: field(memory) };
  const problem = microvmProblem(limits, null);
  const apply = async () => {
    setPending(true);
    try {
      const s = await sandboxApi.limits(engine, sandbox.id, limits);
      client.setQueryData<Sandbox[]>(sandboxesKey(engine), (list) => list?.map((x) => (x.id === s.id ? s : x)));
      notify({ tone: "ok", title: t("sandboxDetail.machine.changed", "Changed {{name}}'s machine", { name: sandbox.name }) }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxDetail.machine.unchanged", "Its machine didn't change"), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setPending(false);
    }
  };
  const cpusLabel = t("sandboxDetail.machine.cpus", "CPUs");
  return (
    <Section title={t("sandboxDetail.machine.title", "Its Machine")}>
      <form
        className="sandbox-limits"
        aria-label={t("sandboxDetail.machine.form", "Its machine")}
        onSubmit={(event) => {
          event.preventDefault();
          if (!problem) void apply();
        }}
      >
        <div className="field">
          <span className="field-label-sm">{cpusLabel}</span>
          <Segmented<string> label={cpusLabel} value={cpus} onChange={setCpus} options={MICROVM_CPUS.map((n) => ({ id: String(n), label: String(n) }))} />
        </div>
        <TextField className="field" value={memory} onChange={setMemory} name="sandbox-memory">
          <Label className="field-label-sm">{t("sandboxDetail.machine.memory", "Memory (MB)")}</Label>
          <Input className="input mono" inputMode="numeric" placeholder={String(MICROVM_DEFAULTS.memoryMb)} />
          <Text slot="description" className="field-description">
            {t("sandboxDetail.machine.memoryRange", "From 256 to 65536")}
          </Text>
        </TextField>
        <Button type="submit" icon={Gauge} isPending={pending} isDisabled={!!problem}>
          {t("sandboxDetail.machine.apply", "Apply")}
        </Button>
      </form>
      {problem && <p className="field-error">{problem}</p>}
      {sandbox.limitsPending && (
        <Banner tone="info" icon={Gauge} title={t("sandboxDetail.machine.pendingTitle", "It takes these when it next starts")} quiet>
          {t("sandboxDetail.machine.pending", "A running VM keeps the CPUs and memory it started with. Stop and start {{name}} to apply them.", { name: sandbox.name })}
        </Banner>
      )}
      <p className="setting-hint">
        {sandbox.vm == null
          ? ""
          : sandbox.vm.diskBytes != null
            ? t("sandboxDetail.machine.disk", "Its disk holds {{size}} GB and takes {{used}} on this computer, only what's written to it.", { size: String(sandbox.vm.diskGb), used: formatBytes(sandbox.vm.diskBytes) })
            : t("sandboxDetail.machine.diskNew", "Its disk holds {{size}} GB and takes nothing on this computer until it's written to.", { size: String(sandbox.vm.diskGb) })}
      </p>
    </Section>
  );
}

/** CPU, memory, swap and processes. */
function LimitsSection({ sandbox }: { sandbox: Sandbox }) {
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  const text = (v: number | undefined) => (v == null ? "" : String(v));
  const [cpus, setCpus] = useState(text(sandbox.limits.cpus));
  const [memory, setMemory] = useState(text(sandbox.limits.memoryMb));
  const [swap, setSwap] = useState(text(sandbox.limits.swapMb));
  const [pids, setPids] = useState(text(sandbox.limits.pids));
  const [pending, setPending] = useState(false);
  const limits: SandboxLimits = { cpus: field(cpus), memoryMb: field(memory), swapMb: field(swap), pids: field(pids) };
  const problem = limitsProblem(limits);
  const apply = async () => {
    setPending(true);
    try {
      const s = await sandboxApi.limits(engine, sandbox.id, limits);
      client.setQueryData<Sandbox[]>(sandboxesKey(engine), (list) => list?.map((x) => (x.id === s.id ? s : x)));
      notify({ tone: "ok", title: `Changed ${sandbox.name}'s limits` }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "The limits didn't change", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setPending(false);
    }
  };
  const box = (label: string, value: string, set: (v: string) => void, hint: string, name: string) => (
    <TextField className="field" value={value} onChange={set} name={name}>
      <Label className="field-label-sm">{label}</Label>
      <Input className="input mono" inputMode="decimal" placeholder="No limit" />
      <Text slot="description" className="field-description">
        {hint}
      </Text>
    </TextField>
  );
  return (
    <Section title="Limits">
      <form
        className="sandbox-limits"
        aria-label="Limits"
        onSubmit={(event) => {
          event.preventDefault();
          if (!problem) void apply();
        }}
      >
        {box("CPUs", cpus, setCpus, "Like 2 or 0.5", "sandbox-cpus")}
        {box("Memory (MB)", memory, setMemory, "Like 4096", "sandbox-memory")}
        {box("Swap (MB)", swap, setSwap, "On top of memory; 0 for none", "sandbox-swap")}
        {box("Processes", pids, setPids, "The most at once", "sandbox-pids")}
        <Button type="submit" icon={Gauge} isPending={pending} isDisabled={!!problem}>
          Apply Limits
        </Button>
      </form>
      {problem && <p className="field-error">{problem}</p>}
      {sandbox.limitsPending && (
        <Banner tone="info" icon={Gauge} title="It takes these limits when it next starts" quiet>
          {`${sandbox.name}'s runtime couldn't change them while it runs. Stop and start it to apply them.`}
        </Banner>
      )}
      <p className="setting-hint">New values apply at once, or at its next start when its runtime can't change them while it runs. A box you empty keeps its old limit until the sandbox gets a new container, from a snapshot.</p>
    </Section>
  );
}

function KeysSection({ sandbox }: { sandbox: Sandbox }) {
  if (!sandbox.keys.length) return null;
  return (
    <Section title="Keys" count={sandbox.keys.length}>
      {sandbox.unsupported.keys && (
        <Banner tone="info" icon={KeyRound} title="Keys aren't passed here">
          {sandbox.unsupported.keys}
        </Banner>
      )}
      <ul className="storage-rows key-rows" aria-label={`Keys ${sandbox.name} gets`}>
        {sandbox.keys.map((k) => (
          <KeyRow key={k.name} name={k.name} saved={k.saved} />
        ))}
      </ul>
      <p className="setting-hint">The sandbox gets each saved key in its environment when its container is made, and its terminal gets the keys saved now each time it opens, so a key you replace reaches the agent there. Quayside never writes them to a file, an image or a log.</p>
    </Section>
  );
}

/** Snapshots of its disk, newest first: take one, restore one, delete one. */
function SnapshotsTab({ sandbox }: { sandbox: Sandbox }) {
  const t = useT();
  const engine = useActiveKind();
  const client = useQueryClient();
  const { runTask, notify } = useActivity();
  const { confirm, setActivityOpen } = useUi();
  const [taking, setTaking] = useState(false);
  const [note, setNote] = useState("");
  const [restoring, setRestoring] = useState<{ id: string; steps: RunStep[] } | null>(null);
  const refresh = () => void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
  const running = sandbox.status === "running";
  const vm = isMicrovm(sandbox);
  /** An engine's snapshot is read from inside the running container; a microVM's is a copy of its disk, taken while it's off. */
  const canTake = vm ? sandbox.status === "stopped" : running;
  const take = () => {
    const text = note.trim();
    setTaking(false);
    setNote("");
    runTask(engine, `Take a snapshot of ${sandbox.name}`, (id, _out, onTransfer) => sandboxApi.snapshotTake(engine, sandbox.id, text, id, (bytes) => onTransfer({ bytes, total: null })), {
      title: `Took a snapshot of ${sandbox.name}`,
      invalidate: ["sandboxes"],
    });
    setActivityOpen(true);
  };
  const restore = async (id: string) => {
    const ok = await confirm({
      title: `Restore ${sandbox.name} to snapshot ${id}?`,
      body: vm
        ? t("sandboxDetail.snapshots.restoreVm", "Quayside puts its disk back as the snapshot has it, then starts it. Everything written to its disk since then is lost. Shared folders on this computer stay as they are.")
        : t("sandboxDetail.snapshots.restoreContainer", "Quayside makes its container again from the snapshot. Everything on its disk since then is lost. Shared folders on this computer stay as they are."),
      confirmLabel: "Restore",
    });
    if (!ok) return;
    setRestoring({ id, steps: [] });
    try {
      await sandboxApi.snapshotRestore(engine, sandbox.id, id, crypto.randomUUID(), (step) => setRestoring((r) => (r ? { ...r, steps: applyStep(r.steps, step, Date.now()) } : r)));
      notify({ tone: "ok", title: `Restored ${sandbox.name} to snapshot ${id}` }, "success");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't restore snapshot ${id}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setRestoring(null);
      refresh();
    }
  };
  const remove = async (id: string) => {
    const ok = await confirm({
      title: t("sandboxDetail.snapshots.deleteTitle", "Delete snapshot {{id}}?", { id }),
      body: vm ? t("sandboxDetail.snapshots.deleteVm", "Its copy of the disk is deleted. The sandbox as it is now stays.") : t("sandboxDetail.snapshots.deleteContainer", "Its image is deleted. The sandbox as it is now stays."),
      confirmLabel: t("sandboxDetail.snapshots.delete", "Delete Snapshot"),
    });
    if (!ok) return;
    try {
      await sandboxApi.snapshotDelete(engine, sandbox.id, id);
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't delete snapshot ${id}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      refresh();
    }
  };
  if (sandbox.unsupported.snapshots) {
    return (
      <Banner tone="info" icon={Camera} title="No snapshots here">
        {sandbox.unsupported.snapshots}
      </Banner>
    );
  }
  const list = [...sandbox.snapshots].reverse();
  return (
    <div className="sandbox-snapshots">
      <div className="toolbar">
        <p className="muted toolbar-text">A snapshot keeps everything on the sandbox's own disk. Shared folders stay on this computer and aren't in it.</p>
        <span className="toolbar-spacer" />
        <Button variant="primary" icon={Camera} isDisabled={!canTake || !!restoring} onPress={() => setTaking(true)}>
          {t("sandboxDetail.snapshots.take", "Take Snapshot…")}
        </Button>
      </div>
      {!canTake &&
        (vm ? (
          <p className="setting-hint">
            {running
              ? t("sandboxDetail.snapshots.stopFirst", "Stop {{name}} to take a snapshot: a microVM's is a copy of its disk, taken while it's off.", { name: sandbox.name })
              : t("sandboxDetail.snapshots.startOnce", "Start {{name}} once first, to make its disk.", { name: sandbox.name })}
          </p>
        ) : (
          <p className="setting-hint">{t("sandboxDetail.snapshots.startFirst", "Start {{name}} to take a snapshot: it's read from inside.", { name: sandbox.name })}</p>
        ))}
      {restoring && (
        <Banner tone="info" icon={RotateCcw} title={`Restoring snapshot ${restoring.id}…`} quiet>
          {restoring.steps.at(-1)?.lines.at(-1) ?? "Making its container again."}
        </Banner>
      )}
      {list.length === 0 ? (
        <EmptyState title="No snapshots yet">Take one before you let an agent loose, and you can put its disk back the way it was.</EmptyState>
      ) : (
        <ul className="storage-rows" aria-label={`Snapshots of ${sandbox.name}`}>
          {list.map((snap) => (
            <li key={snap.id} className="storage-row">
              <span className="fact-icon" aria-hidden="true">
                <Camera size={16} />
              </span>
              <span className="storage-row-text">
                <span className="storage-row-title">
                  Snapshot {snap.id}
                  {sandbox.restored === snap.id && <span className="tag">Current</span>}
                </span>
                <span className="subtle" title={formatDateTime(snap.createdMs / 1000)}>
                  {formatRelative(snap.createdMs / 1000)}
                  {snap.note ? <em> · {snap.note}</em> : null}
                </span>
              </span>
              <span className="storage-row-size">{snap.sizeBytes != null ? formatBytes(snap.sizeBytes) : "Size unknown"}</span>
              <Button size="sm" icon={RotateCcw} isDisabled={!!restoring} onPress={() => void restore(snap.id)}>
                Restore…
              </Button>
              <IconButton size="sm" icon={Trash2} label={`Delete snapshot ${snap.id}`} tooltip="Delete snapshot" onPress={() => void remove(snap.id)} />
            </li>
          ))}
        </ul>
      )}
      <FormDialog
        isOpen={taking}
        onOpenChange={(open) => !open && setTaking(false)}
        title={`Take a Snapshot of ${sandbox.name}`}
        submitLabel="Take Snapshot"
        onSubmit={take}
      >
        <p className="muted" style={{ margin: 0 }}>
          {vm
            ? t("sandboxDetail.snapshots.takeVm", "Copies its disk, only what's written to it. Its progress shows in Activity.")
            : t("sandboxDetail.snapshots.takeContainer", "Copies its disk into an image on {{engine}}. It keeps running while it's copied; its progress shows in Activity.", { engine: engineNames[sandbox.engine] })}
        </p>
        <TextField className="field" value={note} onChange={setNote} name="snapshot-note" autoFocus>
          <Label className="field-label">Note</Label>
          <Input className="input" placeholder="Before the refactor…" maxLength={120} />
          <Text slot="description" className="field-description">
            Optional. One line, to tell it apart later.
          </Text>
        </TextField>
      </FormDialog>
    </div>
  );
}

/** A terminal in the sandbox: its shell, or its agent first. */
function TerminalTab({ sandbox, visible, agentName, mode, onModeChange }: { sandbox: Sandbox; visible: boolean; agentName: string | null; mode: "shell" | "agent"; onModeChange: (mode: "shell" | "agent") => void }) {
  const engine = useActiveKind();
  const start = useStartSandbox();
  const agent = mode === "agent" && !!sandbox.command;
  return (
    <div className="sandbox-terminal">
      {sandbox.command && agentName && (
        <div className="toolbar">
          <Segmented<"shell" | "agent">
            label="Open"
            value={mode}
            onChange={onModeChange}
            options={[
              { id: "shell", label: "Shell" },
              { id: "agent", label: agentName },
            ]}
          />
          <p className="muted toolbar-text">{agent ? `Runs ${sandbox.command} in ${sandbox.workdir ?? "its folder"}, then a shell.` : `A shell in ${sandbox.workdir ?? "the sandbox"}.`}</p>
        </div>
      )}
      <ContainerTerminal
        key={mode}
        containerId={sandbox.container}
        containerName={sandbox.name}
        state={sandbox.status === "running" ? "running" : "exited"}
        isVisible={visible}
        onStart={sandbox.needsReview ? undefined : () => void start(sandbox)}
        open={(session, cols, rows, onEvent) => sandboxApi.terminalOpen(engine, sandbox.id, session, cols, rows, agent, onEvent)}
      />
    </div>
  );
}

export function SandboxDetailPage() {
  const t = useT();
  const { id: raw = "" } = useParams();
  const id = decodeURIComponent(raw);
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const engine = useActiveKind();
  const client = useQueryClient();
  const sandboxes = useSandboxes();
  const egress = useEgressRequests();
  const focus = useDetailFocus();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const start = useStartSandbox();
  const stop = useStopSandbox();
  const [reviewing, setReviewing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [termMode, setTermMode] = useState<"shell" | "agent">(params.get("run") === "agent" ? "agent" : "shell");
  const sandbox = sandboxes.data?.find((s) => s.id === id || s.name === id);
  const agentName = useAgentName(sandbox?.preset ?? null);
  const tab = params.get("tab") ?? "flight";

  if (sandboxes.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label="Loading sandbox" />
      </div>
    );
  }
  if (!sandbox) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="This sandbox no longer exists"
          actions={
            <Button variant="primary" onPress={() => navigate("/sandboxes")}>
              Back to Sandboxes
            </Button>
          }
        >
          It may have been deleted from another window or the command line.
        </EmptyState>
      </div>
    );
  }

  const here = sandbox.status !== "otherEngine";
  const running = sandbox.status === "running";
  const requests = (egress.data ?? []).filter((r) => r.sandbox === sandbox.id);
  const act = async (work: () => Promise<void>) => {
    setBusy(true);
    try {
      await work();
    } finally {
      setBusy(false);
    }
  };
  const remove = async () => {
    const ok = await confirm({
      title: `Delete ${sandbox.name}?`,
      body: isMicrovm(sandbox)
        ? t("sandboxes.delete.vm", "Its VM, its disk, its snapshots and its flight record are deleted, and any agent's key stops working. Shared folders on this computer are left as they are.")
        : t("sandboxes.delete.container", "Its container, its disk, its snapshots and its flight record are deleted, and any agent's key stops working. Shared folders on this computer are left as they are."),
      confirmLabel: "Delete Sandbox",
    });
    if (!ok) return;
    try {
      await api.sandboxRemove(engine, sandbox.id);
      void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
      navigate("/sandboxes");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't delete ${sandbox.name}`, description: (e as EngineErrorPayload).message }, "failure");
    }
  };
  const runInstall = () =>
    act(async () => {
      try {
        await sandboxApi.install(engine, sandbox.id, crypto.randomUUID(), () => undefined);
        notify({ tone: "ok", title: agentName ? `Installed ${agentName} in ${sandbox.name}` : `Ran ${sandbox.name}'s install command` }, "success");
      } catch (e) {
        notify({ tone: "danger", title: "The install command didn't finish", description: (e as EngineErrorPayload).message }, "failure");
      } finally {
        void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
      }
    });
  const setTab = (k: string) => setParams((p) => (p.set("tab", k), p), { replace: true });

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/sandboxes">Sandboxes</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{sandbox.name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          title={sandbox.name}
          status={
            <>
              <Lamp spec={statusLamp(sandbox)} />
              {agentName && <span className="agent-chip">{agentName}</span>}
              {sandbox.recording && <Lamp spec={{ tone: "ok", label: "Recording", icon: CircleDot }} />}
              <MetaItem>{runtimeLabel(sandbox.isolation, sandbox.runtime)}</MetaItem>
              {running && sandbox.vm?.bootMs != null && (
                <MetaItem title={t("sandboxDetail.meta.bootedTitle", "From starting its VM to its guest agent answering")}>
                  {t("sandboxDetail.meta.booted", "Booted in {{seconds}} s", { seconds: (sandbox.vm.bootMs / 1000).toFixed(1) })}
                </MetaItem>
              )}
              <MetaItem title={formatDateTime(sandbox.createdMs / 1000)}>Made {formatRelative(sandbox.createdMs / 1000)}</MetaItem>
            </>
          }
          actions={
            here &&
            (sandbox.server ? (
              <Link className="btn btn-primary" href={`/ai/mcp/${encodeURIComponent(sandbox.server)}`}>
                <ServerCog size={16} aria-hidden="true" />
                <span className="btn-label">{t("sandboxes.detail.openServer", "Open MCP Server")}</span>
              </Link>
            ) : (
              <>
                <ActionMenu
                  label={`${sandbox.name} actions`}
                  actions={[
                    { id: "review", label: "What It Can Reach", icon: ShieldCheck },
                    { id: "snapshot", label: "Snapshots", icon: Camera },
                    { id: "delete", label: "Delete Sandbox", icon: Trash2, danger: true, separatorBefore: true },
                  ]}
                  onAction={(a) => {
                    if (a === "review") setReviewing(true);
                    else if (a === "snapshot") setTab("snapshots");
                    else if (a === "delete") void remove();
                  }}
                  trigger={<IconButton icon={MoreHorizontal} label={`More actions for ${sandbox.name}`} />}
                />
                {sandbox.needsReview ? (
                  <Button variant="primary" icon={ShieldCheck} onPress={() => setReviewing(true)}>
                    Review and Start
                  </Button>
                ) : running ? (
                  <>
                    <Button icon={StopIcon} isPending={busy} onPress={() => void act(() => stop(sandbox))}>
                      Stop
                    </Button>
                    {agentName && (
                      <Button
                        variant="primary"
                        icon={SquareTerminal}
                        onPress={() => {
                          setTermMode("agent");
                          setTab("terminal");
                        }}
                      >
                        {`Run ${agentName}`}
                      </Button>
                    )}
                  </>
                ) : (
                  <Button variant="primary" icon={PlayIcon} isPending={busy} onPress={() => void act(() => start(sandbox))}>
                    Start
                  </Button>
                )}
              </>
            ))
          }
        />
        {sandbox.server && (
          <Banner tone="info" icon={ServerCog} title={t("sandboxes.detail.server.title", "It runs an MCP server for Quayside's gateway")} quiet>
            {t(
              "sandboxes.detail.server.body",
              "The gateway starts it when an agent first calls one of the server's tools, and stops it when it sits idle. Start, stop and remove it on its MCP server's page.",
            )}
          </Banner>
        )}
        <EgressCards requests={requests} />
        <Facts label={`About ${sandbox.name}`}>
          <Fact icon={Box} label="Image">
            <span className="mono truncate fact-line" title={sandbox.image}>
              {sandbox.image}
            </span>
          </Fact>
          <Fact icon={Cpu} label="Kernel">
            {sandbox.vm ? t("sandboxDetail.facts.kernelVm", "{{kernel}}, in its own microVM", { kernel: sandbox.vm.kernel }) : runtimeLabel(sandbox.isolation, sandbox.runtime)}
          </Fact>
          <Fact icon={Globe} label="Network">
            {networkSummary(sandbox.network)}
          </Fact>
          <Fact icon={FolderOpen} label="Folders">
            {sandbox.shares.length ? sandbox.shares.map((s) => `${s.target}${s.writable ? "" : " (read-only)"}`).join(", ") : <span className="subtle">None</span>}
          </Fact>
          <Fact icon={Plug} label="Ports" wide={sandbox.ports.length > 0}>
            {sandbox.ports.length ? (
              <Endpoints ports={sandbox.ports.map((p) => ({ hostIp: "127.0.0.1", hostPort: p.hostPort, containerPort: p.port, protocol: "tcp" }))} running={running} />
            ) : (
              <span className="subtle">None open</span>
            )}
          </Fact>
          <Fact icon={Gauge} label={sandbox.vm ? t("sandboxDetail.facts.machine", "Machine") : t("sandboxDetail.facts.limits", "Limits")}>
            {sandbox.vm ? machineSummary(sandbox.vm) : (limitsSummary(sandbox.limits) ?? <span className="subtle">{t("sandboxDetail.facts.limitsEngine", "The engine's")}</span>)}
          </Fact>
          {sandbox.vm && (
            <Fact icon={HardDrive} label={t("sandboxDetail.facts.disk", "Disk")}>
              {sandbox.vm.diskBytes != null ? (
                t("sandboxDetail.facts.diskUsed", "{{used}} written of {{size}} GB", { used: formatBytes(sandbox.vm.diskBytes), size: String(sandbox.vm.diskGb) })
              ) : (
                <span className="subtle">{t("sandboxDetail.facts.diskNew", "Made when it first starts")}</span>
              )}
            </Fact>
          )}
          {sandbox.keys.length > 0 && (
            <Fact icon={KeyRound} label="Keys">
              {sandbox.keys.map((k) => `${k.name}${k.saved ? "" : " (not saved)"}`).join(", ")}
            </Fact>
          )}
          <Fact icon={Bot} label="Agent">
            {sandbox.agent ? `Handed over ${formatRelative(sandbox.agent.sinceMs / 1000)}` : <span className="subtle">Not handed over</span>}
          </Fact>
        </Facts>
      </Collapsible>

      {focus.expanded && <EgressCards requests={requests} />}
      {here && running && sandbox.install && !sandbox.installed && (
        <Banner
          tone="warn"
          icon={TriangleExclamationPoint}
          title={agentName ? `${agentName} isn't installed yet` : "Its install command hasn't finished"}
          actions={
            <Button size="sm" isPending={busy} onPress={() => void runInstall()}>
              Run Install
            </Button>
          }
        >
          <span className="mono">{sandbox.install}</span>
        </Banner>
      )}

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setTab(String(k))}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="Sandbox views">
            <Tab id="flight" className="tab">
              Flight Recorder
            </Tab>
            <Tab id="terminal" className="tab">
              Terminal
            </Tab>
            {!sandbox.server && (
              <Tab id="settings" className="tab">
                Ports and Limits
              </Tab>
            )}
            {!sandbox.server && (
              <Tab id="snapshots" className="tab">
                Snapshots{sandbox.snapshots.length ? ` (${sandbox.snapshots.length})` : ""}
              </Tab>
            )}
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="flight" className="tab-panel">
          <FlightRecorder sandbox={sandbox} />
        </TabPanel>
        <TabPanel id="terminal" className="tab-panel" shouldForceMount>
          {here ? <TerminalTab sandbox={sandbox} visible={tab === "terminal"} agentName={agentName} mode={termMode} onModeChange={setTermMode} /> : <p className="setting-hint">Switch to {engineNames[sandbox.engine]} to open its terminal.</p>}
        </TabPanel>
        <TabPanel id="settings" className="tab-panel">
          {!sandbox.server && (
            <div className="sandbox-settings">
              <PortsSection sandbox={sandbox} />
              {isMicrovm(sandbox) ? <MachineSection key={JSON.stringify(sandbox.limits)} sandbox={sandbox} /> : <LimitsSection key={JSON.stringify(sandbox.limits)} sandbox={sandbox} />}
              <KeysSection sandbox={sandbox} />
              {sandbox.devcontainer && (
                <p className="setting-hint">
                  Made from <span className="mono">{sandbox.devcontainer.file}</span>
                  {sandbox.devcontainer.dockerfile ? `, built from ${sandbox.devcontainer.dockerfile}` : ""}.
                </p>
              )}
            </div>
          )}
        </TabPanel>
        <TabPanel id="snapshots" className="tab-panel">
          {!sandbox.server && <SnapshotsTab sandbox={sandbox} />}
        </TabPanel>
      </Tabs>
      {reviewing && <ReviewDialog sandbox={sandbox} onClose={() => setReviewing(false)} />}
    </div>
  );
}
