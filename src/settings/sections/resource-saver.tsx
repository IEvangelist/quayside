import { useQueryClient } from "@tanstack/react-query";
import { Ban, FlaskConical } from "lucide-react";
import { useState } from "react";
import { Link } from "react-aria-components";
import { Lamp } from "../../components/status";
import { Button, SwitchControl } from "../../components/ui";
import { useActivity } from "../../lib/activity";
import { engineNames, type EngineErrorPayload, type EngineKind } from "../../lib/api";
import { useEngine } from "../../lib/engine";
import { useFeature } from "../../lib/features";
import {
  MINUTE_CHOICES,
  SAVER_KEY,
  phaseLamp,
  restText,
  saverApi,
  timeText,
  useResourceSaver,
  wakeNow,
  wakeText,
  type SaverActive,
  type SaverEngine,
  type SaverSettings,
  type SaverView,
} from "../../lib/resourceSaver";
import { Choice } from "../controls";
import type { SettingRow, SettingsSection } from "../types";

export const id = "resource-saver";
export const order = 62;

const KEYWORDS = "resource saver rest resting sleep idle wake memory ram stop engine distro machine battery";

/** One sentence on where the engine in use is. */
export function nowText(active: SaverActive, engine: SaverEngine | undefined, view: SaverView): string {
  const name = engineNames[active.engine];
  if (engine && !engine.rests) return `${engine.how}, so it doesn't rest.`;
  switch (active.phase) {
    case "stopping":
      return `${name} is going to rest.`;
    case "waking":
      return `${name} is waking${active.waker ? ` for ${active.waker}` : ""}.`;
    case "resting":
      return active.error ? `${name} didn't wake: ${active.error}` : `${name} is resting. ${restText(view.lastRest)}`;
    case "awake":
      if (active.inUse) return `${active.inUse}, so ${name} stays awake.`;
      if (active.skipped) return active.skipped;
      return active.restsAtMs ? `${name} rests at ${timeText(active.restsAtMs)} if nothing uses it before then.` : `${name} is awake.`;
  }
}

function Now({ view, active }: { view: SaverView; active: SaverActive }) {
  const { notify } = useActivity();
  const queryClient = useQueryClient();
  const [busy, setBusy] = useState(false);
  const engine = view.engines.find((e) => e.engine === active.engine);
  const name = engineNames[active.engine];
  const run = async (what: "rest" | "wake") => {
    setBusy(true);
    try {
      const next = what === "rest" ? await saverApi.rest(active.engine) : await wakeNow(active.engine);
      queryClient.setQueryData(SAVER_KEY, next);
    } catch (e) {
      const error = e as EngineErrorPayload;
      notify({ tone: what === "rest" ? "info" : "danger", title: what === "rest" ? `${name} stays awake` : `${name} didn't wake`, description: error.detail ?? error.message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return (
    <span className="saver-now">
      <Lamp spec={phaseLamp(active)} />
      {active.phase === "awake" && engine?.rests && (
        <Button size="sm" isPending={busy} isDisabled={!!active.inUse} onPress={() => void run("rest")}>
          Rest Now
        </Button>
      )}
      {active.phase === "resting" && (
        <Button size="sm" variant="primary" isPending={busy} onPress={() => void run("wake")}>
          {active.error ? "Try Again" : "Wake Now"}
        </Button>
      )}
    </span>
  );
}

const minuteLabel = (m: number) => (m >= 60 && m % 60 === 0 ? `${m / 60} h` : `${m} min`);

/** Each engine here: how it rests, and how long it sits idle first; or why it doesn't. */
function IdleTimes({ view, onChange }: { view: SaverView; onChange: (engine: EngineKind, minutes: number) => void }) {
  return (
    <ul className="saver-engines">
      {view.engines.map((e) => (
        <li key={e.engine}>
          <span className="saver-engine-name">
            <strong>{engineNames[e.engine]}</strong>
            <span className="subtle">
              {e.how}.
              {e.ownIdleSeconds != null && (
                <>
                  {" "}
                  Its own timeout is in{" "}
                  <Link className="link" href="/settings?section=resources">
                    Engine resources
                  </Link>
                  .
                </>
              )}
            </span>
          </span>
          {e.rests ? (
            <Choice
              label={`Rest ${engineNames[e.engine]} after`}
              value={String(e.minutes)}
              options={[...new Set<number>([...MINUTE_CHOICES, e.minutes])].sort((a, b) => a - b).map((m) => ({ id: String(m), label: minuteLabel(m) }))}
              onChange={(v) => onChange(e.engine, Number(v))}
            />
          ) : (
            <Lamp spec={{ tone: "idle", label: "Doesn't rest", icon: Ban }} />
          )}
        </li>
      ))}
    </ul>
  );
}

export function useSection(): SettingsSection | null {
  const on = useFeature("resource-saver");
  const saver = useResourceSaver();
  const { active } = useEngine();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const view = saver.data;
  if (on && !view) return null;
  if (!on || !view?.on) {
    return {
      id,
      title: "Resource saver",
      rows: [
        {
          id: "saver-off",
          label: "Resource saver is off",
          hint: "Turned on, it stops the engine in use after it sits idle and starts it again when Quayside, a Docker client or an agent needs it. It's in Labs.",
          keywords: KEYWORDS,
          render: () => (
            <Link className="btn btn-sm" href="/settings?section=labs&confirm=resource-saver">
              <FlaskConical size={14} aria-hidden="true" />
              <span className="btn-label">Turn On in Labs</span>
            </Link>
          ),
        },
      ],
    };
  }

  const save = async (next: SaverSettings) => {
    queryClient.setQueryData(SAVER_KEY, { ...view, settings: next });
    try {
      queryClient.setQueryData(SAVER_KEY, await saverApi.set(next));
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't save Resource saver's settings", description: (e as EngineErrorPayload).message }, "failure");
      void queryClient.invalidateQueries({ queryKey: SAVER_KEY });
    }
  };

  const rows: SettingRow[] = [];
  const now = view.active && view.active.engine === active?.kind ? view.active : null;
  if (now) {
    rows.push({
      id: "saver-now",
      label: engineNames[now.engine],
      tag: "In use",
      hint: nowText(now, view.engines.find((e) => e.engine === now.engine), view),
      keywords: `${KEYWORDS} now status rest now wake now`,
      render: () => <Now view={view} active={now} />,
    });
  }
  rows.push({
    id: "saver-minutes",
    label: "Rest after",
    hint: "How long each engine sits with no running containers, no Docker API requests and nothing from Quayside, agents or the command line before it rests.",
    keywords: `${KEYWORDS} minutes idle time`,
    wide: true,
    render: () => <IdleTimes view={view} onChange={(engine, minutes) => void save({ ...view.settings, minutes: { ...view.settings.minutes, [engine]: minutes } })} />,
  });
  if (view.engines.some((e) => e.engine === "wslc")) {
    rows.push({
      id: "saver-cluster",
      label: "Stay awake while Quayside's Kubernetes cluster runs",
      hint: "The cluster runs in its own WSL distro and loads the images you build from the engine. Clusters that run as containers, such as kind and k3d, keep the engine awake anyway.",
      keywords: `${KEYWORDS} kubernetes cluster k3s`,
      render: () => (
        <SwitchControl label="Stay awake while Quayside's Kubernetes cluster runs" isSelected={view.settings.awakeForCluster} onChange={(awakeForCluster) => void save({ ...view.settings, awakeForCluster })} />
      ),
    });
  }
  rows.push({
    id: "saver-watch",
    label: "Stay awake while Watch follows an app",
    hint: "Watch rebuilds an app as its files change, so the engine stays up while it follows one.",
    keywords: `${KEYWORDS} watch rebuild`,
    render: () => <SwitchControl label="Stay awake while Watch follows an app" isSelected={view.settings.awakeForWatch} onChange={(awakeForWatch) => void save({ ...view.settings, awakeForWatch })} />,
  });
  const woke = view.lastWake;
  rows.push({
    id: "saver-wakes",
    label: "Waking",
    hint: woke
      ? `${engineNames[woke.engine]} last woke at ${timeText(woke.atMs)}. ${wakeText(woke)}${woke.budgetMs ? ` It should take under ${woke.budgetMs / 1000} s.` : ""} Diagnostics lists the last ten.`
      : "A Docker client waits up to 30 seconds while the engine wakes, and an action in Quayside wakes it first. A WSL distro should wake in under 5 s and a Podman machine in under 15 s.",
    keywords: `${KEYWORDS} wake time diagnostics`,
    note: true,
    render: () => null,
  });
  return { id, title: "Resource saver", rows };
}
