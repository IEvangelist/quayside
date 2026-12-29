/**
 * Energy estimates (`energy` in Labs, docs/specs/w3-energy.md): what engines and containers cost in
 * watts, from CPU time and a power model of this computer, with what the OS measures where it lets
 * anyone read it (src-tauri/src/energy). Every figure is an estimate and says so.
 *
 * The backend samples every 10 seconds on battery and tells the window when the status bar's note
 * could change (`energy-changed`). A container's Stats tab asks for a sample every 10 seconds while
 * it shows. Nothing else polls, and with the flag off nothing runs.
 */
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { call, type EngineKind } from "./api";
import { t } from "./i18n";
import { bindListener } from "./listen";
import { formatLocale } from "./locale";
import { usePageVisible } from "./queries";

/** What the engines' figures come from: the model alone, the model with its processor's power measured from the battery or its energy counter (RAPL), or macOS's own count of each process's energy. */
export type EnergySource = "model" | "battery" | "rapl" | "process";

export type PowerSource =
  | { kind: "mains" }
  | { kind: "battery"; drawW: number | null; percent: number | null; capacityWh: number | null }
  | { kind: "unknown" };

export interface EnergyDevice {
  class: "laptop" | "desktop";
  cpus: number;
  /** The processor's power at full load the model uses: 28 W for a laptop, 65 W for a desktop, or what a measurement found. */
  ratedW: number;
  calibrated: "battery" | "rapl" | null;
}

export interface EnergyMeasured {
  id: EnergySource;
  state: "used" | "waiting" | "unavailable";
  note: string;
}

export interface EnergySample {
  t: number;
  /** CPUs' worth of work. */
  cpu: number;
  watts: number;
  /** No container was running; null when Quayside didn't know. */
  idle: boolean | null;
}

/** An engine with no container running whose processes kept a CPU busy anyway. */
export interface IdleBusy {
  since: number;
  until: number;
  cpu: number;
  watts: number;
  samples: number;
}

export interface EngineEnergy {
  engine: EngineKind;
  /** Whose processes: "WSL Containers' VM", "WSL's VM", "Docker Engine's processes". */
  label: string;
  /** They run other work too, as WSL's VM runs your other distros. */
  shared: boolean;
  /** macOS counted their energy. */
  measured: boolean;
  cpu: number;
  watts: number;
  wattsPerCpu: number;
  idle: boolean | null;
  idleBusy: IdleBusy | null;
  /** The last five minutes, oldest first. */
  history: EnergySample[];
}

export interface EnergyView {
  on: boolean;
  power: PowerSource;
  device: EnergyDevice;
  source: EnergySource;
  measured: EnergyMeasured[];
  hostBusy: number | null;
  /** What a busy CPU of a container's work costs at the computer's load now. */
  wattsPerCpu: number;
  engines: EngineEnergy[];
  sampledAt: number | null;
  every: number;
}

export const ENERGY_EVENT = "energy-changed";
export const ENERGY_STATUS_KEY = ["energy", "status"];
export const ENERGY_SAMPLE_KEY = ["energy", "sample"];
/** How often a Stats tab asks for a sample, as often as the backend takes them on battery. */
export const ENERGY_SAMPLE_INTERVAL = 10_000;

export const energyApi = {
  status: () => call<EnergyView>("energy_status"),
  sample: () => call<EnergyView>("energy_sample"),
};

/** The backend's view while the flag is on: read once, then kept fresh by its event. */
export function useEnergyStatus(enabled: boolean) {
  const client = useQueryClient();
  useEffect(() => {
    if (!enabled) return;
    return bindListener(listen<EnergyView>(ENERGY_EVENT, (e) => client.setQueryData(ENERGY_STATUS_KEY, e.payload)), ENERGY_EVENT);
  }, [client, enabled]);
  return useQuery({ queryKey: ENERGY_STATUS_KEY, queryFn: energyApi.status, enabled, staleTime: Infinity, refetchOnWindowFocus: false });
}

/** A sample every 10 seconds while `enabled` (a Stats tab shows) and Quayside is visible. */
export function useEnergySample(enabled: boolean) {
  const client = useQueryClient();
  const visible = usePageVisible();
  return useQuery({
    queryKey: ENERGY_SAMPLE_KEY,
    queryFn: async () => {
      const view = await energyApi.sample();
      client.setQueryData(ENERGY_STATUS_KEY, view);
      return view;
    },
    enabled: enabled && visible,
    refetchInterval: ENERGY_SAMPLE_INTERVAL,
    refetchIntervalInBackground: false,
    staleTime: ENERGY_SAMPLE_INTERVAL - 500,
    refetchOnWindowFocus: false,
    retry: false,
  });
}

// ───────────── Figures ─────────────

const formats = new Map<string, Intl.NumberFormat>();
function number(value: number, digits: number): string {
  const locale = formatLocale();
  const key = `${locale}|${digits}`;
  let format = formats.get(key);
  if (!format) {
    format = new Intl.NumberFormat(locale, { minimumFractionDigits: digits, maximumFractionDigits: digits });
    formats.set(key, format);
  }
  return format.format(value);
}

/** "0.11 W", "3.5 W", "12 W", "<0.01 W". */
export function formatWatts(watts: number | null | undefined): string {
  if (watts == null || !Number.isFinite(watts)) return "—";
  if (watts <= 0) return t("energy.formatWatts.watts", "{{watts}}\u00a0W", { watts: "0" });
  if (watts < 0.01) return t("energy.formatWatts.underHundredth", "<0.01\u00a0W");
  return t("energy.formatWatts.watts", "{{watts}}\u00a0W", { watts: number(watts, watts < 1 ? 2 : watts < 10 ? 1 : 0) });
}

/** "6% of a CPU", "1.2 CPUs". */
export function formatCpus(cpus: number): string {
  if (!Number.isFinite(cpus) || cpus <= 0) return t("energy.formatCpus.none", "no CPU");
  return cpus < 1
    ? t("energy.formatCpus.share", "{{percent}}% of a CPU", { percent: number(Math.max(1, Math.round(cpus * 100)), 0) })
    : t("energy.formatCpus.cpus", "{{cpus}} CPUs", { cpus: number(cpus, 1) });
}

/** A container's watts: its CPU (in percent of one CPU, as stats give it) at what a busy CPU costs now. */
export function containerWatts(cpuPercent: number | null | undefined, wattsPerCpu: number | null | undefined): number | null {
  if (cpuPercent == null || wattsPerCpu == null || !Number.isFinite(cpuPercent) || !Number.isFinite(wattsPerCpu)) return null;
  return (Math.max(0, cpuPercent) / 100) * wattsPerCpu;
}

/** The engine's own figures, when Quayside found its processes on this computer. */
export function engineEnergy(view: EnergyView | undefined, engine: EngineKind): EngineEnergy | null {
  return view?.engines.find((e) => e.engine === engine) ?? null;
}

/** What a busy CPU of a container's work costs on `engine`: its processes' figure when Quayside sampled them, the computer's otherwise. */
export function wattsPerCpuFor(view: EnergyView | undefined, engine: EngineKind): number | null {
  if (!view?.sampledAt) return null;
  return engineEnergy(view, engine)?.wattsPerCpu ?? view.wattsPerCpu;
}

/** "0.4% of the battery an hour", on battery, when the battery says what it holds. What it's said beside already says it's an estimate. */
export function batteryShare(watts: number | null, power: PowerSource | undefined): string | null {
  if (watts == null || power?.kind !== "battery" || !power.capacityWh) return null;
  const percent = (watts / power.capacityWh) * 100;
  if (percent < 0.1) return t("energy.batteryShare.underTenth", "under 0.1% of the battery an hour");
  return t("energy.batteryShare.percent", "{{percent}}% of the battery an hour", { percent: number(percent, percent < 10 ? 1 : 0) });
}

/** Minutes an engine has been busy with nothing running, as far as Quayside watched. */
export function idleMinutes(busy: IdleBusy): number {
  return Math.max(1, Math.ceil((busy.until - busy.since) / 60_000));
}

/** Engines busy with no container running, while on battery: what the status bar notes. */
export function busyOnBattery(view: EnergyView | undefined): EngineEnergy[] {
  if (!view?.on || view.power.kind !== "battery") return [];
  return view.engines.filter((e) => e.idleBusy);
}

/** What else runs in an engine's processes, when something does. */
export function sharedNote(e: EngineEnergy): string | null {
  if (!e.shared) return null;
  return e.label === "WSL's VM" ? t("energy.sharedNote.wslDistros", "shared with your other WSL distros") : t("energy.sharedNote.engine", "shared with another engine");
}

/** "WSL Containers'", "Docker Engine's": English only. Text people read is a whole message with the name as a value, such as `processesMissing`. */
export function possessive(name: string): string {
  return name.endsWith("s") ? `${name}'` : `${name}'s`;
}

/** When an engine's own processes weren't found on this computer, so only the container is estimated. */
export function processesMissing(engine: string): string {
  return t(
    "energy.processesMissing.sentence",
    {
      s: "Quayside didn't find {{engine}}' processes on this computer, so only the container is estimated.",
      other: "Quayside didn't find {{engine}}'s processes on this computer, so only the container is estimated.",
    },
    { select: engine.endsWith("s") ? "s" : "other", engine },
  );
}

/** Where the figures come from, in one sentence. */
export function sourceSentence(view: EnergyView): string {
  const rated = t("energy.formatWatts.watts", "{{watts}}\u00a0W", { watts: number(view.device.ratedW, 0) });
  switch (view.source) {
    case "process":
      return t("energy.sourceSentence.process", "Engines' figures are macOS's own energy counts. Containers' are estimated from their CPU time.");
    case "rapl":
      return t("energy.sourceSentence.rapl", "Estimated from CPU time, with the processor's power ({{rated}}) measured by its energy counter.", { rated });
    case "battery":
      return t("energy.sourceSentence.battery", "Estimated from CPU time, with the processor's power ({{rated}}) measured from the battery's discharge.", { rated });
    default:
      return t(
        "energy.sourceSentence.model",
        { laptop: "Estimated from CPU time and a model of a {{rated}} laptop processor.", other: "Estimated from CPU time and a model of a {{rated}} desktop processor." },
        { select: view.device.class, rated },
      );
  }
}
