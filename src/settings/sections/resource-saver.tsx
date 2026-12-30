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
import { t, T, useT, type Translate } from "../../lib/i18n";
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
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "resource-saver";
export const order = 62;
export const group: SettingsGroupId = "engines";

/** One sentence on where the engine in use is. */
export function nowText(active: SaverActive, engine: SaverEngine | undefined, view: SaverView): string {
  const name = engineNames[active.engine];
  if (engine && !engine.rests) return t("settings.resourceSaver.saverNow.noRest", "{{how}}, so it doesn't rest.", { how: engine.how });
  switch (active.phase) {
    case "stopping":
      return t("settings.resourceSaver.saverNow.stopping", "{{engine}} is going to rest.", { engine: name });
    case "waking":
      return active.waker
        ? t("settings.resourceSaver.saverNow.wakingFor", "{{engine}} is waking for {{waker}}.", { engine: name, waker: active.waker })
        : t("settings.resourceSaver.saverNow.waking", "{{engine}} is waking.", { engine: name });
    case "resting":
      return active.error
        ? t("settings.resourceSaver.saverNow.didntWake", "{{engine}} didn't wake: {{error}}", { engine: name, error: active.error })
        : t("settings.resourceSaver.saverNow.resting", "{{engine}} is resting. {{rest}}", { engine: name, rest: restText(view.lastRest) });
    case "awake":
      if (active.inUse) return t("settings.resourceSaver.saverNow.inUse", "{{inUse}}, so {{engine}} stays awake.", { inUse: active.inUse, engine: name });
      if (active.skipped) return active.skipped;
      return active.restsAtMs
        ? t("settings.resourceSaver.saverNow.restsAt", "{{engine}} rests at {{time}} if nothing uses it before then.", { engine: name, time: timeText(active.restsAtMs) })
        : t("settings.resourceSaver.saverNow.awake", "{{engine}} is awake.", { engine: name });
  }
}

function Now({ view, active }: { view: SaverView; active: SaverActive }) {
  const t = useT();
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
      notify(
        {
          tone: what === "rest" ? "info" : "danger",
          title: what === "rest" ? t("settings.resourceSaver.saverNow.restFailed", "{{engine}} stays awake", { engine: name }) : t("settings.resourceSaver.saverNow.wakeFailed", "{{engine}} didn't wake", { engine: name }),
          description: error.detail ?? error.message,
        },
        "failure",
      );
    } finally {
      setBusy(false);
    }
  };
  return (
    <span className="saver-now">
      <Lamp spec={phaseLamp(active)} />
      {active.phase === "awake" && engine?.rests && (
        <Button size="sm" isPending={busy} isDisabled={!!active.inUse} onPress={() => void run("rest")}>
          {t("settings.resourceSaver.saverNow.rest", "Rest Now")}
        </Button>
      )}
      {active.phase === "resting" && (
        <Button size="sm" variant="primary" isPending={busy} onPress={() => void run("wake")}>
          {active.error ? t("settings.resourceSaver.saverNow.tryAgain", "Try Again") : t("settings.resourceSaver.saverNow.wake", "Wake Now")}
        </Button>
      )}
    </span>
  );
}

const minuteLabel = (t: Translate, m: number) =>
  m >= 60 && m % 60 === 0 ? t("settings.resourceSaver.saverMinutes.hours", "{{count}} h", { count: m / 60 }) : t("settings.resourceSaver.saverMinutes.minutes", "{{count}} min", { count: m });

/** Each engine here: how it rests, and how long it sits idle first; or why it doesn't. */
function IdleTimes({ view, onChange }: { view: SaverView; onChange: (engine: EngineKind, minutes: number) => void }) {
  const t = useT();
  return (
    <ul className="saver-engines">
      {view.engines.map((e) => (
        <li key={e.engine}>
          <span className="saver-engine-name">
            <strong>{engineNames[e.engine]}</strong>
            <span className="subtle">
              {t("settings.resourceSaver.saverMinutes.how", "{{how}}.", { how: e.how })}
              {e.ownIdleSeconds != null && (
                <>
                  {" "}
                  <T
                    id="settings.resourceSaver.saverMinutes.ownTimeout"
                    message="Its own timeout is in {{#link}}Engine resources{{/link}}."
                    values={{
                      link: (text) => (
                        <Link className="link" href="/settings?section=resources">
                          {text}
                        </Link>
                      ),
                    }}
                  />
                </>
              )}
            </span>
          </span>
          {e.rests ? (
            <Choice
              label={t("settings.resourceSaver.saverMinutes.choice", "Rest {{engine}} after", { engine: engineNames[e.engine] })}
              value={String(e.minutes)}
              options={[...new Set<number>([...MINUTE_CHOICES, e.minutes])].sort((a, b) => a - b).map((m) => ({ id: String(m), label: minuteLabel(t, m) }))}
              onChange={(v) => onChange(e.engine, Number(v))}
            />
          ) : (
            <Lamp spec={{ tone: "idle", label: t("settings.resourceSaver.saverMinutes.noRest", "Doesn't rest"), icon: Ban }} />
          )}
        </li>
      ))}
    </ul>
  );
}

export function useSection(): SettingsSection | null {
  const t = useT();
  const on = useFeature("resource-saver");
  const saver = useResourceSaver();
  const { active } = useEngine();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const view = saver.data;
  if (on && !view) return null;
  const title = t("settings.resourceSaver.title", "Resource saver");
  const keywords = t("settings.resourceSaver.keywords", "resource saver rest resting sleep idle wake memory ram stop engine distro machine battery");
  if (!on || !view?.on) {
    return {
      id,
      title,
      rows: [
        {
          id: "saver-off",
          label: t("settings.resourceSaver.saverOff.label", "Resource saver is off"),
          hint: t(
            "settings.resourceSaver.saverOff.hint",
            "Turned on, it stops the engine in use after it sits idle and starts it again when Quayside, a Docker client or an agent needs it. It's in Labs.",
          ),
          keywords,
          render: () => (
            <Link className="btn btn-sm" href="/settings?section=labs&confirm=resource-saver">
              <FlaskConical size={14} aria-hidden="true" />
              <span className="btn-label">{t("settings.resourceSaver.saverOff.turnOn", "Turn On in Labs")}</span>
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
      notify({ tone: "danger", title: t("settings.resourceSaver.saveFailed", "Couldn't save Resource saver's settings"), description: (e as EngineErrorPayload).message }, "failure");
      void queryClient.invalidateQueries({ queryKey: SAVER_KEY });
    }
  };

  const rows: SettingRow[] = [];
  const now = view.active && view.active.engine === active?.kind ? view.active : null;
  if (now) {
    rows.push({
      id: "saver-now",
      label: engineNames[now.engine],
      tag: t("settings.resourceSaver.saverNow.tag", "In use"),
      hint: nowText(now, view.engines.find((e) => e.engine === now.engine), view),
      keywords: `${keywords} ${t("settings.resourceSaver.saverNow.keywords", "now status rest now wake now")}`,
      render: () => <Now view={view} active={now} />,
    });
  }
  rows.push({
    id: "saver-minutes",
    label: t("settings.resourceSaver.saverMinutes.label", "Rest after"),
    hint: t(
      "settings.resourceSaver.saverMinutes.hint",
      "How long each engine sits with no running containers, no Docker API requests and nothing from Quayside, agents or the command line before it rests.",
    ),
    keywords: `${keywords} ${t("settings.resourceSaver.saverMinutes.keywords", "minutes idle time")}`,
    wide: true,
    render: () => <IdleTimes view={view} onChange={(engine, minutes) => void save({ ...view.settings, minutes: { ...view.settings.minutes, [engine]: minutes } })} />,
  });
  if (view.engines.some((e) => e.engine === "wslc")) {
    const clusterLabel = t("settings.resourceSaver.saverCluster.label", "Stay awake while Quayside's Kubernetes cluster runs");
    rows.push({
      id: "saver-cluster",
      label: clusterLabel,
      hint: t(
        "settings.resourceSaver.saverCluster.hint",
        "The cluster runs in its own WSL distro and loads the images you build from the engine. Clusters that run as containers, such as kind and k3d, keep the engine awake anyway.",
      ),
      keywords: `${keywords} ${t("settings.resourceSaver.saverCluster.keywords", "kubernetes cluster k3s")}`,
      render: () => <SwitchControl label={clusterLabel} isSelected={view.settings.awakeForCluster} onChange={(awakeForCluster) => void save({ ...view.settings, awakeForCluster })} />,
    });
  }
  const watchLabel = t("settings.resourceSaver.saverWatch.label", "Stay awake while Watch follows an app");
  rows.push({
    id: "saver-watch",
    label: watchLabel,
    hint: t("settings.resourceSaver.saverWatch.hint", "Watch rebuilds an app as its files change, so the engine stays up while it follows one."),
    keywords: `${keywords} ${t("settings.resourceSaver.saverWatch.keywords", "watch rebuild")}`,
    render: () => <SwitchControl label={watchLabel} isSelected={view.settings.awakeForWatch} onChange={(awakeForWatch) => void save({ ...view.settings, awakeForWatch })} />,
  });
  const woke = view.lastWake;
  rows.push({
    id: "saver-wakes",
    label: t("settings.resourceSaver.saverWakes.label", "Waking"),
    hint: woke
      ? woke.budgetMs
        ? t("settings.resourceSaver.saverWakes.lastBudget", "{{engine}} last woke at {{time}}. {{wake}} It should take under {{seconds}} s. Diagnostics lists the last ten.", {
            engine: engineNames[woke.engine],
            time: timeText(woke.atMs),
            wake: wakeText(woke),
            seconds: woke.budgetMs / 1000,
          })
        : t("settings.resourceSaver.saverWakes.last", "{{engine}} last woke at {{time}}. {{wake}} Diagnostics lists the last ten.", {
            engine: engineNames[woke.engine],
            time: timeText(woke.atMs),
            wake: wakeText(woke),
          })
      : t(
          "settings.resourceSaver.saverWakes.hint",
          "A Docker client waits up to 30 seconds while the engine wakes, and an action in Quayside wakes it first. A WSL distro should wake in under 5 s and a Podman machine in under 15 s.",
        ),
    keywords: `${keywords} ${t("settings.resourceSaver.saverWakes.keywords", "wake time diagnostics")}`,
    note: true,
    render: () => null,
  });
  return { id, title, rows };
}
