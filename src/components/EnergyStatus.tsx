/**
 * Energy estimates in the status bar (docs/specs/w3-energy.md): on battery, when an engine keeps a
 * CPU busy with no container running, a note names it, and its popover says what each engine's
 * processes cost, how that's estimated and where to act. Loaded only while the `energy` flag is on;
 * it draws nothing until there's something to say.
 */
import { BatteryExclamationPoint, Circle, CircleCheck, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Link, Popover } from "react-aria-components";
import { engineNames } from "../lib/api";
import { batteryShare, busyOnBattery, formatCpus, formatWatts, idleMinutes, sharedNote, sourceSentence, useEnergyStatus, type EngineEnergy, type EnergyView } from "../lib/energy";
import { pluralize } from "../lib/format";
import { insightHref, requestInsights, useInsights } from "../lib/insights";
import { Sparkline } from "./Sparkline";
import { Lamp, type LampSpec } from "./status";

function lampOf(e: EngineEnergy): LampSpec {
  if (e.idleBusy) return { tone: "warn", label: "Busy while idle", icon: TriangleExclamationPoint };
  if (e.idle === true) return { tone: "ok", label: "Idle", icon: CircleCheck };
  if (e.idle === false) return { tone: "ok", label: "Running containers", icon: Circle, filled: true };
  return { tone: "idle", label: "Not in use", icon: Circle };
}

function EngineRow({ engine: e, view }: { engine: EngineEnergy; view: EnergyView }) {
  const busy = e.idleBusy;
  const watts = busy?.watts ?? e.watts;
  const share = batteryShare(watts, view.power);
  const shared = sharedNote(e);
  const doing = busy ? `${formatCpus(busy.cpu)} with no container running, for ${pluralize(idleMinutes(busy), "minute")}` : `${formatCpus(e.cpu)} now`;
  return (
    <li className="energy-engine">
      <div className="energy-engine-head">
        <span className="energy-engine-name">{engineNames[e.engine]}</span>
        <Lamp spec={lampOf(e)} size={12} />
      </div>
      <span className="energy-engine-line">{`${e.label}${shared ? `, ${shared}` : ""}: ${doing}`}</span>
      <span className="energy-engine-figures num">
        {e.measured ? `${formatWatts(watts)}, measured` : `About ${formatWatts(watts)}`}
        {share ? ` · ${share}` : ""}
      </span>
      <Sparkline values={e.history.map((h) => h.watts)} label={`${e.label}, power`} format={formatWatts} />
    </li>
  );
}

function EnergyPanel({ view, busy, onClose }: { view: EnergyView; busy: EngineEnergy[]; onClose: () => void }) {
  const { all } = useInsights();
  const insight = busy.map((e) => all.find((i) => i.id === `engineIdleCpu:${e.engine}`)).find(Boolean);
  const power = view.power.kind === "battery" ? view.power : null;
  const left = power?.percent != null ? `${power.percent}% left` : null;
  const drawing = power?.drawW != null ? `Drawing ${formatWatts(power.drawW)}` : null;
  return (
    <Dialog className="energy-pop" aria-label="Energy on battery">
      <div className="energy-pop-head">
        <Heading slot="title" className="energy-pop-title">
          Energy on battery
        </Heading>
        {(drawing || left) && <span className="energy-pop-draw num">{[drawing, left].filter(Boolean).join(" · ")}</span>}
      </div>
      <ul className="energy-engines" aria-label="Engines on this computer">
        {view.engines.map((e) => (
          <EngineRow key={e.engine} engine={e} view={view} />
        ))}
      </ul>
      <p className="energy-pop-source">{sourceSentence(view)} Every figure here is an estimate unless it says measured.</p>
      {insight && (
        <div className="energy-pop-foot">
          <Link className="btn btn-sm" href={insightHref(insight)} onPress={onClose}>
            Open Insight
          </Link>
        </div>
      )}
    </Dialog>
  );
}

/** The note itself: a battery glyph and the busy engine's name, or how many there are. */
function EnergyNote({ view, busy }: { view: EnergyView; busy: EngineEnergy[] }) {
  const [open, setOpen] = useState(false);
  const text = busy.length === 1 ? `${engineNames[busy[0].engine]} busy while idle` : `${busy.length} engines busy while idle`;
  return (
    <DialogTrigger isOpen={open} onOpenChange={setOpen}>
      <AriaButton className="statusbar-button statusbar-energy" aria-label={`${text}, on battery`}>
        <BatteryExclamationPoint size={13} aria-hidden="true" />
        <span className="truncate">{text}</span>
      </AriaButton>
      <Popover className="popover popover-energy" placement="top start" offset={6}>
        <EnergyPanel view={view} busy={busy} onClose={() => setOpen(false)} />
      </Popover>
    </DialogTrigger>
  );
}

export default function EnergyStatus() {
  const view = useEnergyStatus(true).data;
  // The insight's detectors read what the backend sampled, which nothing they're sent carries, so
  // they run again when an engine starts or stops being busy while idle.
  const busyKey = (view?.engines ?? [])
    .filter((e) => e.idleBusy)
    .map((e) => e.engine)
    .join(",");
  const last = useRef(busyKey);
  useEffect(() => {
    if (last.current === busyKey) return;
    last.current = busyKey;
    requestInsights();
  }, [busyKey]);
  const busy = busyOnBattery(view);
  if (!view || !busy.length) return null;
  return <EnergyNote view={view} busy={busy} />;
}
