/**
 * Energy estimates (docs/specs/w3-energy.md): the backend's view as src-tauri/src/energy builds it,
 * for this demo's computer. On Windows it's a laptop with 16 CPUs whose WSL Containers' VM runs the
 * shop app; on battery, Docker Engine's side of WSL's VM keeps 6% of a CPU busy with no container
 * running. The Mac counts each process's energy itself, and the Linux laptop keeps its processor's
 * energy counter for root.
 */
import type { EngineErrorPayload, EngineKind } from "../../../src/lib/api";
import type { EnergyMeasured, EnergySample, EnergyView, EngineEnergy, PowerSource } from "../../../src/lib/energy";
import type { Insight } from "../../../src/lib/insights";
import { flagOn } from "../params";
import type { Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";
import type { DemoFlag } from "./w0-flags-policy";

const id = "w3-energy";
export const scenarios = {
  [`${id}-battery`]: "On battery, Docker Engine keeps 6% of a CPU busy in WSL's VM with no container running",
  [`${id}-desktop`]: "A desktop without a battery, estimated with a 65 W processor",
  [`${id}-calibrated`]: "On battery, with the processor's power measured from how the battery's discharge followed the load",
  [`${id}-error`]: "Reading this computer's power and CPU counters fails",
};
const is = (name: string) => scenario === `${id}-${name}`;

export const flags: DemoFlag[] = [
  {
    id: "energy",
    title: "Energy estimates",
    summary: "Estimates the power engines and containers use from their CPU time and a power model of this computer.",
    effects: [{ kind: "background", text: "Samples power and CPU use every 10 seconds on battery" }],
    docs: "container-details#energy",
  },
];

const MIN = 60_000;
const battery = is("battery") || is("calibrated");
const CPUS = onMac ? 10 : onLinux ? 8 : is("desktop") ? 12 : 16;
const RATED = is("desktop") ? 65 : is("calibrated") ? 19.6 : 28;
/** The curve's first step: what a busy CPU adds on a computer that's mostly idle (src-tauri/src/energy/model.rs). */
const PER_CPU = (RATED * 2) / CPUS;
/** What macOS counted for its engines' processes, per busy CPU. */
const MAC_PER_CPU = 3.2;

const round = (n: number, places = 4) => Math.round(n * 10 ** places) / 10 ** places;

/** Thirty samples ten seconds apart, ending now, that move a little the way a VM's CPU does. */
function history(cpu: number, perCpu: number, idle: boolean | null): EnergySample[] {
  const now = Date.now();
  return Array.from({ length: 30 }, (_, i) => {
    const c = Math.max(0.005, cpu * (1 + 0.18 * Math.sin(i / 2.3) + 0.08 * Math.sin(i * 1.7)));
    return { t: now - (29 - i) * 10_000, cpu: round(c), watts: round(c * perCpu), idle };
  });
}

function engine(kind: EngineKind, label: string, cpu: number, idle: boolean | null, opts: { shared?: boolean; busyFor?: number } = {}): EngineEnergy {
  const measured = onMac;
  const perCpu = measured ? MAC_PER_CPU : PER_CPU;
  const samples = history(cpu, perCpu, idle);
  const now = Date.now();
  const idleBusy = opts.busyFor ? { since: now - opts.busyFor, until: now, cpu, watts: round(cpu * perCpu), samples: Math.round(opts.busyFor / 10_000) + 1 } : null;
  return { engine: kind, label, shared: opts.shared ?? false, measured, cpu, watts: round(cpu * perCpu), wattsPerCpu: perCpu, idle, idleBusy, history: samples };
}

function engines(): EngineEnergy[] {
  const idling = is("battery");
  if (onMac) {
    return [engine("apple", "Apple Containers' VMs", 0.28, false), ...(idling ? [engine("docker", "Docker Engine's VM", 0.07, true, { busyFor: 14 * MIN })] : [])];
  }
  if (onLinux) return [engine("docker", "Docker Engine's processes", 0.26, false)];
  return [engine("wslc", "WSL Containers' VM", 0.31, false), ...(idling ? [engine("docker", "WSL's VM", 0.06, true, { shared: true, busyFor: 14 * MIN })] : [])];
}

function measured(): EnergyMeasured[] {
  if (onMac) return [{ id: "process", state: "used", note: "macOS counts the energy each engine process uses." }];
  if (onLinux) return [{ id: "rapl", state: "unavailable", note: "Only root can read the processor's energy counter (RAPL) on this computer." }];
  if (is("desktop")) return [{ id: "battery", state: "unavailable", note: "This PC has no battery to measure the processor's power with." }];
  if (is("calibrated")) return [{ id: "battery", state: "used", note: "The processor's power is measured from how the battery's discharge moves with the load." }];
  return [
    {
      id: "battery",
      state: "waiting",
      note: battery
        ? "Quayside measures the processor's power from the battery once the load has moved enough to tell it from the screen and the rest."
        : "On battery, Quayside measures the processor's power from the battery's discharge.",
    },
  ];
}

function power(): PowerSource {
  if (!battery) return { kind: "mains" };
  return { kind: "battery", drawW: is("calibrated") ? 9.8 : 11.4, percent: 64, capacityWh: onMac ? 70 : 57 };
}

export function view(): EnergyView {
  const list = engines();
  return {
    on: true,
    power: power(),
    device: { class: is("desktop") ? "desktop" : "laptop", cpus: CPUS, ratedW: RATED, calibrated: is("calibrated") ? "battery" : null },
    source: onMac ? "process" : is("calibrated") ? "battery" : "model",
    measured: measured(),
    hostBusy: 1.4,
    wattsPerCpu: PER_CPU,
    engines: list,
    sampledAt: Date.now(),
    every: 10,
  };
}

const unreadable: EngineErrorPayload = { code: "io", message: "Quayside couldn't read this computer's counters: the process list didn't answer.", detail: null };

export const handlers: Record<string, Handler> = {
  energy_status: () => view(),
  energy_sample: () => (is("error") ? Promise.reject(unreadable) : view()),
};

/** What the backend's detector says about the engine busy while idle, on battery. */
export function energyInsights(): Insight[] {
  if (!flagOn("energy") || !is("battery") || onLinux) return [];
  const busy = engines().find((e) => e.idleBusy);
  if (!busy?.idleBusy) return [];
  const percent = Math.round(busy.idleBusy.cpu * 100);
  const watts = busy.idleBusy.watts.toFixed(2);
  const whose = busy.shared ? `${busy.label}, which Docker Engine shares with your other WSL distros,` : busy.label;
  return [
    {
      id: `engineIdleCpu:${busy.engine}`,
      kind: "engineIdleCpu",
      severity: "warning",
      subject: { kind: "engine", id: "", name: "Docker Engine" },
      title: "Docker Engine keeps a CPU busy with nothing running",
      detail: `${whose} used ${percent}% of a CPU for 14 minutes while no container ran: ${busy.measured ? `${watts} W, as macOS counts it` : `about ${watts} W by Quayside's estimate`}.`,
      recommendation: busy.shared
        ? "Stop the engine while you don't need it. Something in another distro may be what keeps WSL's VM busy, so check those too."
        : "Stop the engine while you don't need it.",
      evidence: [
        `${busy.label}: ${percent}% of a CPU on average, over ${busy.idleBusy.samples} samples`,
        busy.measured ? `${watts} W, from macOS's count of its processes' energy` : `About ${watts} W, estimated from CPU time and a ${RATED} W laptop processor`,
        "On battery, drawing 11 W",
      ],
      action: { kind: "open", href: "/settings?section=engines", label: "Open Engines" },
    },
  ];
}
