import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CalendarClock,
  ChevronRight,
  CircleStop,
  Container,
  Database,
  HardDrive,
  Info,
  MemoryStick,
  Play,
  Power,
  RefreshCcw,
  Scissors,
  ShieldCheck,
  Shrink,
  TriangleExclamationPoint,
  Unplug,
  WandSparkles,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useSearchParams } from "react-router";
import { engineNames, toEngineError, type EngineKind } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { formatBytes } from "../lib/format";
import {
  BREAKDOWN_KEY,
  diskFacts,
  diskName,
  listText,
  memoryText,
  planSentence,
  reclaimedText,
  roleText,
  scheduleCompact,
  unschedule,
  useSchedule,
  useWslBreakdown,
  worthCompacting,
  wsl,
  type DiskAction,
  type DiskPlan,
  type PlanItem,
  type WslDisk,
  type WslVm,
} from "../lib/wsldoctor";
import { Section } from "./Section";
import { Snippet } from "./Snippet";
import { Lamp } from "./status";
import { Banner, Button, SkeletonRows } from "./ui";
import { WslConfigRows } from "./WslConfig";

const GB = 1_000_000_000;

const roleIcon: Record<WslDisk["role"], LucideIcon> = { session: Container, system: HardDrive, data: Database };

const itemLook: Record<PlanItem["kind"], LucideIcon> = {
  approve: ShieldCheck,
  stop: CircleStop,
  trim: Scissors,
  detach: Unplug,
  shutdown: Power,
  compact: Shrink,
  sparse: WandSparkles,
  start: Play,
};

/** The engine a disk's job belongs to in Activity: its own, or the one in use. */
function jobEngine(disk: WslDisk, fallback: EngineKind | undefined): EngineKind {
  return disk.owner === "wslc" ? "wslc" : disk.owner === "docker" ? "docker" : disk.owner === "podman" ? "podman" : (fallback ?? "docker");
}

// ───────────── Disks ─────────────

/** What a disk takes on the drive against what it holds: used, then what compacting frees. */
function DiskBar({ disk }: { disk: WslDisk }) {
  if (disk.usedBytes == null || disk.onDiskBytes <= 0) return null;
  const used = Math.min(100, (disk.usedBytes / disk.onDiskBytes) * 100);
  const free = Math.min(100 - used, ((disk.reclaimableBytes ?? 0) / disk.onDiskBytes) * 100);
  return (
    <span className="wsl-bar" aria-hidden="true">
      <span className="wsl-bar-used" style={{ inlineSize: `${Math.max(used, 1)}%` }} />
      {free > 0 && <span className="wsl-bar-free" style={{ inlineSize: `${free}%` }} />}
    </span>
  );
}

/** The steps that shrink a disk Quayside leaves alone, for you to run. */
function ManualSteps({ disk }: { disk: WslDisk }) {
  const [open, setOpen] = useState(false);
  const id = `wsl-manual-${disk.id.replace(/[^a-z0-9]+/gi, "-")}`;
  return (
    <span className="wsl-manual">
      <Button size="sm" variant="quiet" icon={ChevronRight} className="wsl-disclosure" aria-expanded={open} aria-controls={id} onPress={() => setOpen(!open)}>
        Shrink It Yourself
      </Button>
      {open && (
        <span id={id} className="wsl-manual-body">
          <ol className="ports-steps">
            {disk.manual.map((s) => (
              <li key={s.title} className="ports-step">
                <span className="wsl-step-title">{s.title}</span>
                <span className="ports-step-detail">{s.detail}</span>
                {s.command && <Snippet text={s.command} label={`Copy: ${s.title}`} lang={s.command.startsWith("Optimize-VHD") ? "powershell" : undefined} />}
              </li>
            ))}
          </ol>
          <span className="ports-note subtle">
            <Info className="ports-inline-icon" size={14} aria-hidden="true" /> Quayside never runs these: {disk.owner === "dockerDesktop" ? "Docker Desktop keeps this disk." : "it's yours."}
          </span>
        </span>
      )}
    </span>
  );
}

function DiskRow({ disk, reading, settled, onPlan }: { disk: WslDisk; reading: boolean; settled: boolean; onPlan: (disk: WslDisk, action: DiskAction) => void }) {
  const Icon = roleIcon[disk.role];
  const schedule = useSchedule();
  const scheduled = schedule[disk.id];
  const worth = worthCompacting(disk);
  const facts = diskFacts(disk);
  // The quick look doesn't know which distros run yet, so any disk without a reading waits for the full one.
  const unknownInside = reading && disk.usedBytes == null && disk.owner !== "dockerDesktop" && (disk.running || !settled);
  return (
    <li className="storage-row wsl-disk">
      <span className="fact-icon" aria-hidden="true">
        <Icon size={16} />
      </span>
      <span className="storage-row-text">
        <span className="wsl-disk-head">
          <span className="storage-row-title">{disk.label}</span>
          <span className="subtle">{roleText(disk)}</span>
          {disk.distro && disk.owner !== "wslc" && disk.owner !== "distro" && (
            <span className="mono subtle wsl-disk-distro" translate="no">
              {disk.distro}
            </span>
          )}
          {disk.sparse && <span className="tag">Sparse</span>}
        </span>
        {unknownInside ? <span className="skeleton wsl-reading" aria-hidden="true" /> : <DiskBar disk={disk} />}
        <span className="subtle">{unknownInside ? "Reading what's used inside…" : facts.join(" · ")}</span>
        <span className="mono subtle data-location-path" translate="no">
          {disk.path}
        </span>
        {scheduled && (
          <span className="wsl-scheduled">
            <Lamp spec={{ tone: "info", label: `Compacts when ${engineNames[scheduled.engine]} is next idle`, icon: CalendarClock }} />
            <Button size="sm" variant="quiet" onPress={() => unschedule(disk.id)}>
              Don't Compact
            </Button>
          </span>
        )}
        {disk.managed && !disk.compact.available && disk.compact.reason && <span className="subtle">{disk.compact.reason}</span>}
        {disk.managed && disk.role === "system" && !disk.sparse && (
          <span className="wsl-row-action">
            <Button size="sm" variant="quiet" icon={WandSparkles} isDisabled={!disk.makeSparse.available} onPress={() => onPlan(disk, "sparse")}>
              Make Sparse…
            </Button>
          </span>
        )}
        {!disk.managed && disk.manual.length > 0 && <ManualSteps disk={disk} />}
      </span>
      <span className="storage-row-size num">
        {formatBytes(disk.onDiskBytes)}
        <span className="storage-row-reclaim">on the drive</span>
      </span>
      <span className="data-location-actions wsl-actions">
        {disk.managed && (
          <Button size="sm" variant={worth ? "default" : "quiet"} icon={Shrink} isDisabled={!disk.compact.available} onPress={() => onPlan(disk, "compact")}>
            Compact…
          </Button>
        )}
      </span>
    </li>
  );
}

/** "What will change": every step in order, with its command, before anything stops. */
function PlanDialog({ target, onClose }: { target: { disk: WslDisk; action: DiskAction } | null; onClose: () => void }) {
  const queryClient = useQueryClient();
  const { active } = useEngine();
  const { runTask, notify } = useActivity();
  const plan = useQuery({
    queryKey: ["wsl-plan", target?.disk.id, target?.action],
    queryFn: () => wsl.plan(target!.disk.id, target!.action),
    enabled: target !== null,
    staleTime: 0,
    gcTime: 0,
    retry: false,
  });
  const p = plan.data;
  const disk = target?.disk;
  const compacting = target?.action === "compact";
  const canSchedule = !!p && compacting && p.engine != null && p.engine === active?.kind;

  const run = (close: () => void) => {
    if (!p || !disk) return;
    const name = diskName(disk);
    const engine = jobEngine(disk, active?.kind);
    const title = compacting ? `Compact ${name}` : `Make ${name} sparse`;
    runTask(
      engine,
      title,
      async (jobId, onOutput) => {
        try {
          const done = await (compacting ? wsl.compact(disk.id, jobId, onOutput) : wsl.sparse(disk.id, jobId, onOutput));
          const freed = done.beforeBytes - done.afterBytes;
          notify(
            compacting
              ? {
                  tone: "ok",
                  title: freed >= 100_000_000 ? `Freed ${formatBytes(freed)}` : `Compacted ${name}`,
                  description: freed >= 100_000_000 ? `${name} takes ${formatBytes(done.afterBytes)} on the drive now.` : `It takes ${formatBytes(done.afterBytes)}; there was little to give back.`,
                }
              : { tone: "ok", title: `${name} is sparse`, description: "It gives space back on its own as files are deleted." },
            "success",
          );
          return done;
        } finally {
          void queryClient.invalidateQueries({ queryKey: BREAKDOWN_KEY });
        }
      },
      { title, invalidate: [], quiet: () => true },
    );
    close();
  };

  const schedule = (close: () => void) => {
    if (!p || !disk || !p.engine) return;
    scheduleCompact(disk, p.engine);
    notify({ tone: "info", title: "Compacts when idle", description: `${diskName(disk)} is compacted the next time ${engineNames[p.engine]} runs no container. Windows asks for administrator approval then.` }, "info");
    close();
  };

  const heading = !disk ? "" : compacting ? `Compact ${diskName(disk)}?` : `Make ${diskName(disk)} sparse?`;
  return (
    <ModalOverlay className="modal-overlay" isOpen={target !== null} onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog wsl-plan">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {heading}
              </Heading>
              <div className="dialog-body">
                {plan.isPending ? (
                  <SkeletonRows rows={4} label="Working out what will change" />
                ) : plan.error ? (
                  <p className="field-error" role="alert">
                    {toEngineError(plan.error).message}
                  </p>
                ) : p ? (
                  <PlanBody plan={p} />
                ) : null}
              </div>
              <div className="dialog-actions">
                <Button autoFocus onPress={close}>
                  Cancel
                </Button>
                {canSchedule && (
                  <Button icon={CalendarClock} onPress={() => schedule(close)}>
                    Compact When Idle
                  </Button>
                )}
                <Button variant="primary" icon={compacting ? Shrink : WandSparkles} isDisabled={!p} onPress={() => run(close)}>
                  {compacting ? "Compact Now" : "Make Sparse"}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function PlanBody({ plan }: { plan: DiskPlan }) {
  const stopping = plan.shutdown.filter((s) => !s.restarts).map((s) => s.name);
  const restarting = plan.shutdown.filter((s) => s.restarts).map((s) => s.name);
  return (
    <>
      <p className="wsl-plan-lede">{planSentence(plan)}</p>
      {plan.admin && (
        <div className="engine-restart wsl-admin" role="note">
          <ShieldCheck className="engine-restart-icon" size={16} aria-hidden="true" />
          <span className="engine-restart-text">
            <span className="engine-restart-title">Needs administrator rights</span>
            <span className="subtle">{plan.tool} compacts the disk as administrator, so Windows asks for approval first. Nothing stops until you approve.</span>
          </span>
        </div>
      )}
      {plan.shutsDown && plan.shutdown.length > 0 && (
        <div className="engine-restart wsl-shutdown" role="note">
          <Power className="engine-restart-icon" size={16} aria-hidden="true" />
          <span className="engine-restart-text">
            <span className="engine-restart-title">Every WSL distro stops</span>
            <span className="subtle">
              {restarting.length > 0 && `Quayside starts ${listText(restarting)} again after. `}
              {stopping.length > 0 && `${listText(stopping)} ${stopping.length === 1 ? "stays" : "stay"} stopped until you start ${stopping.length === 1 ? "it" : "them"}.`}
            </span>
          </span>
        </div>
      )}
      <ol className="engine-changes" aria-label="What will change">
        {plan.items.map((item, i) => {
          const Icon = itemLook[item.kind];
          return (
            <li key={`${i}-${item.title}`} className="engine-change" data-kind={item.kind}>
              <Icon className="engine-change-icon" size={16} aria-hidden="true" />
              <span className="engine-change-text">
                <span className="engine-change-what">{item.title}</span>
                {item.command && (
                  <span className="mono wsl-command" translate="no">
                    {item.command}
                  </span>
                )}
                <span className="subtle">{item.detail}</span>
              </span>
            </li>
          );
        })}
      </ol>
      {plan.note && (
        <p className="subtle wsl-plan-note">
          <Info className="ports-inline-icon" size={14} aria-hidden="true" /> {plan.note}
        </p>
      )}
    </>
  );
}

// ───────────── Memory ─────────────

/** What a VM holds against what it can have, with the part that's cache marked. */
function MemoryBar({ vm }: { vm: WslVm }) {
  if (vm.heldBytes == null || !vm.limitBytes) return null;
  const held = Math.min(100, (vm.heldBytes / vm.limitBytes) * 100);
  const cache = vm.inside ? Math.min(held, (Math.min(vm.inside.cacheBytes, vm.heldBytes) / vm.limitBytes) * 100) : 0;
  return (
    <span className="wsl-bar" aria-hidden="true">
      <span className="wsl-bar-used" style={{ inlineSize: `${Math.max(held - cache, 1)}%` }} />
      {cache > 0 && <span className="wsl-bar-free" style={{ inlineSize: `${cache}%` }} />}
    </span>
  );
}

function memoryFacts(vm: WslVm): string {
  const parts: string[] = [];
  if (vm.inside) parts.push(`${memoryText(vm.inside.cacheBytes)} of it file cache`);
  if (vm.limitBytes) parts.push(vm.limitSet ? `up to ${memoryText(vm.limitBytes)}` : `up to ${memoryText(vm.limitBytes)}, ${vm.kind === "wsl" ? "WSL's default" : "WSL Containers' default"}`);
  return parts.join(" · ");
}

function VmRow({ vm, reading, settled }: { vm: WslVm; reading: boolean; settled: boolean }) {
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const reclaim = useMutation({
    mutationFn: () => wsl.reclaim(vm.id),
    onSuccess: (r) => notify({ tone: "ok", title: `${vm.label} gave memory back`, description: reclaimedText(r) }, "success"),
    onError: (e) => notify({ tone: "danger", title: `${vm.label} didn't give memory back`, description: toEngineError(e).message }, "failure"),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: BREAKDOWN_KEY }),
  });
  const cache = vm.inside?.cacheBytes ?? 0;
  return (
    <li className="storage-row wsl-vm">
      <span className="fact-icon" aria-hidden="true">
        <MemoryStick size={16} />
      </span>
      <span className="storage-row-text">
        <span className="wsl-disk-head">
          <span className="storage-row-title">{vm.label}</span>
          {vm.process && (
            <span className="mono subtle" translate="no">
              {vm.process}
            </span>
          )}
        </span>
        {!vm.inside && reading ? <span className="skeleton wsl-reading" aria-hidden="true" /> : <MemoryBar vm={vm} />}
        <span className="subtle">{vm.heldBytes == null ? "Not running" : memoryFacts(vm) || "Windows doesn't say how much it holds"}</span>
        {vm.distros.length > 0 && (
          <ul className="wsl-vm-distros" aria-label={`Running in ${vm.label}`}>
            {vm.distros.map((d) => (
              <li key={d.name}>
                <span className="mono" translate="no">
                  {d.name}
                </span>{" "}
                <span className="subtle num">{d.usedBytes != null ? memoryText(d.usedBytes) : d.owner === "dockerDesktop" ? "Docker Desktop's" : reading ? "reading…" : "not read"}</span>
              </li>
            ))}
          </ul>
        )}
        {!vm.reclaim.available && vm.reclaim.reason && vm.heldBytes != null && (settled || !reading) && <span className="subtle">{vm.reclaim.reason}</span>}
      </span>
      <span className="storage-row-size num">
        {vm.heldBytes == null ? "—" : memoryText(vm.heldBytes)}
        <span className="storage-row-reclaim">of this PC's memory</span>
      </span>
      <span className="data-location-actions wsl-actions">
        <Button size="sm" variant={cache >= GB ? "default" : "quiet"} icon={RefreshCcw} isDisabled={!vm.reclaim.available || vm.heldBytes == null} isPending={reclaim.isPending} onPress={() => reclaim.mutate()}>
          Reclaim Now
        </Button>
      </span>
    </li>
  );
}

// ───────────── The page's sections ─────────────

/** WSL disks and WSL memory, on the Storage page. Windows only. */
export default function WslDoctor() {
  const breakdown = useWslBreakdown();
  const { active } = useEngine();
  const [params, setParams] = useSearchParams();
  const [target, setTarget] = useState<{ disk: WslDisk; action: DiskAction } | null>(null);
  const disksRef = useRef<HTMLDivElement>(null);
  const memoryRef = useRef<HTMLDivElement>(null);
  const data = breakdown.data;
  const disks = data?.disks ?? [];
  const reading = breakdown.reading;
  const settled = data?.inside ?? false;

  // Insights and `quayside storage` link here: ?wsl=compact&disk=<id> opens that disk's preview,
  // ?wsl=disks and ?wsl=memory go to their section.
  const wanted = params.get("wsl");
  const wantedDisk = params.get("disk");
  useEffect(() => {
    if (!wanted || !data) return;
    // Reclaim Now waits for the look inside to say which distros run, so memory waits for it too.
    if (wanted === "memory" && !settled && reading) return;
    if (wanted === "compact") {
      const disk = data.disks.find((d) => d.id === wantedDisk);
      if (disk?.managed) setTarget({ disk, action: "compact" });
    } else if (wanted === "memory" || wanted === "disks") {
      const section = (wanted === "memory" ? memoryRef : disksRef).current;
      section?.scrollIntoView({ block: "start" });
      section?.querySelector<HTMLElement>(".storage-rows button:not([disabled])")?.focus({ preventScroll: true });
    }
    setParams(
      (p) => {
        p.delete("wsl");
        p.delete("disk");
        return p;
      },
      { replace: true },
    );
  }, [wanted, wantedDisk, data, settled, reading, setParams]);

  const totals = useMemo(() => {
    const onDisk = disks.reduce((s, d) => s + d.onDiskBytes, 0);
    const free = disks.reduce((s, d) => s + (d.managed ? (d.reclaimableBytes ?? 0) : 0), 0);
    return { onDisk, free };
  }, [disks]);

  return (
    <>
      <div ref={disksRef} className="wsl-anchor">
      <Section
        id="wsl-disks"
        elementId="wsl-disks"
        title="WSL disks"
        className="summary-section wsl-section"
        count={data ? `${formatBytes(totals.onDisk)} on the drive${totals.free >= GB ? ` · about ${formatBytes(totals.free)} to free` : ""}` : undefined}
      >
        {breakdown.pending ? (
          <SkeletonRows rows={3} label="Measuring WSL's disks" />
        ) : breakdown.error ? (
          <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't measure WSL's disks" actions={<Button size="sm" onPress={() => void breakdown.refetch()}>Try Again</Button>}>
            {toEngineError(breakdown.error).message}
          </Banner>
        ) : disks.length === 0 ? (
          <p className="subtle">WSL keeps no disks on this PC yet. They appear here once an engine or distro has one.</p>
        ) : (
          <>
            <p className="wsl-lede subtle">
              A WSL disk grows as files are written and never shrinks on its own, even after they're deleted. Compact gives the difference back to the drive.
            </p>
            <ul className="storage-rows wsl-disks" aria-label="WSL disks">
              {disks.map((d) => (
                <DiskRow key={d.id} disk={d} reading={reading} settled={settled} onPlan={(disk, action) => setTarget({ disk, action })} />
              ))}
            </ul>
          </>
        )}
        {reading && data && (
          <p className="subtle wsl-status" role="status">
            Reading what's used inside the running distros…
          </p>
        )}
      </Section>
      </div>
      <div ref={memoryRef} className="wsl-anchor">
        <Section id="wsl-memory" elementId="wsl-memory" title="WSL memory" className="summary-section wsl-section">
          {data && data.vms.length > 0 ? (
            <ul className="storage-rows wsl-vms" aria-label="WSL's memory">
              {data.vms.map((vm) => (
                <VmRow key={vm.id} vm={vm} reading={reading} settled={settled} />
              ))}
            </ul>
          ) : data ? (
            <p className="subtle">WSL isn't running, so it holds none of this PC's memory.</p>
          ) : null}
          <WslConfigRows />
        </Section>
      </div>
      <PlanDialog key={target ? `${target.disk.id}:${target.action}:${active?.kind}` : "none"} target={target} onClose={() => setTarget(null)} />
    </>
  );
}
