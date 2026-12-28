/**
 * Energy on a container's Stats tab (docs/specs/w3-energy.md): what this container's CPU time
 * costs, and what its engine's processes draw in all, both estimates. Loaded only while the `energy`
 * flag is on; it asks for a sample every 10 seconds while the tab shows.
 */
import { Ban, TriangleExclamationPoint } from "lucide-react";
import { engineNames, supportOf, toEngineError, type EngineKind } from "../lib/api";
import { useEngine } from "../lib/engine";
import {
  batteryShare,
  containerWatts,
  ENERGY_SAMPLE_INTERVAL,
  engineEnergy,
  formatCpus,
  formatWatts,
  possessive,
  sharedNote,
  sourceSentence,
  useEnergySample,
  wattsPerCpuFor,
} from "../lib/energy";
import type { StatsSample } from "../lib/queries";
import { Chart } from "./Inspect";

function Note({ icon: Icon, children }: { icon: typeof Ban; children: string }) {
  return (
    <section className="energy-stats" aria-label="Energy (estimated)">
      <p className="energy-stats-note">
        <Icon size={14} aria-hidden="true" />
        <span>{children}</span>
      </p>
    </section>
  );
}

export default function EnergyStats({ engine, history, cpuPercent }: { engine: EngineKind; history: StatsSample[]; cpuPercent: number | null }) {
  const { activeInfo } = useEngine();
  const support = supportOf(activeInfo, "stats.energy");
  const unsupported = support?.support === "unsupported" ? support.reason : null;
  const sample = useEnergySample(!unsupported);
  if (unsupported) return <Note icon={Ban}>{unsupported}</Note>;
  if (sample.isError && !sample.data) return <Note icon={TriangleExclamationPoint}>{toEngineError(sample.error).message}</Note>;

  const view = sample.data;
  const perCpu = wattsPerCpuFor(view, engine);
  const samples = perCpu == null ? [] : history.map((s) => (s.cpu / 100) * perCpu);
  const now = containerWatts(cpuPercent, perCpu);
  const peak = Math.max(0, now ?? 0, ...samples);
  const itsEngine = engineEnergy(view, engine);
  const share = batteryShare(now, view?.power);
  const ofEngine = itsEngine && now != null && itsEngine.watts > 0 ? Math.round((now / itsEngine.watts) * 100) : null;
  const engineFacts = itsEngine
    ? [formatCpus(itsEngine.cpu), itsEngine.measured ? "measured" : null, sharedNote(itsEngine), ofEngine != null ? `this container is ${ofEngine < 1 ? "under 1" : ofEngine}% of it` : null]
        .filter(Boolean)
        .join(" · ")
    : undefined;
  const missing = view?.sampledAt && !itsEngine ? ` Quayside didn't find ${possessive(engineNames[engine])} processes on this computer, so only the container is estimated.` : "";
  // Why a measured source isn't in use yet, such as no battery to measure with.
  const unmeasured = (view?.measured ?? [])
    .filter((m) => m.state !== "used")
    .map((m) => ` ${m.note}`)
    .join("");
  return (
    <section className="energy-stats" aria-label="Energy (estimated)">
      <div className="charts">
        <Chart
          label="Energy (estimated)"
          value={formatWatts(now)}
          samples={samples}
          note={[`Peak ${formatWatts(peak)}`, share && `at this rate, ${share}`].filter(Boolean).join(" · ")}
          formatScale={formatWatts}
        />
        {itsEngine && (
          <Chart
            label={itsEngine.measured ? itsEngine.label : `${itsEngine.label} (estimated)`}
            value={formatWatts(itsEngine.watts)}
            samples={itsEngine.history.map((h) => h.watts)}
            note={engineFacts}
            formatScale={formatWatts}
          />
        )}
      </div>
      <p className="subtle energy-stats-caption">
        {view ? sourceSentence(view) : "Reading this computer's counters."}
        {unmeasured}
        {missing} Energy is sampled every {ENERGY_SAMPLE_INTERVAL / 1000} seconds while this tab is open.
      </p>
    </section>
  );
}
