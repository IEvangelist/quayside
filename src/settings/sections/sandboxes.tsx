import { useT, type Translate } from "../../lib/i18n";
import { FLIGHT_LIMITS, usePreferences } from "../../lib/preferences";
import { NumberChoice } from "../controls";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "sandboxes";
export const group: SettingsGroupId = "developer";
export const order = 84;
export const heading = (t: Translate) => t("settings.sandboxes.title", "Sandboxes");

export function useSection(): SettingsSection {
  const t = useT();
  const { preferences, update } = usePreferences();
  const { flightRecordMb: size, flightEventsShown: shown, flightStepSeconds: step } = FLIGHT_LIMITS;
  return {
    id,
    title: heading(t),
    resetKeys: ["flightRecordMb", "flightEventsShown", "flightStepSeconds"],
    rows: [
      {
        id: "flight-record-size",
        keys: ["flightRecordMb"],
        label: t("settings.sandboxes.recordSize.label", "Flight record size"),
        hint: t(
          "settings.sandboxes.recordSize.hint",
          "How large each sandbox's flight record may grow. When it's full, its oldest events go until half is left, so a larger record reaches further back. A smaller size trims records that are already larger.",
        ),
        keywords: t("settings.sandboxes.recordSize.keywords", "sandbox flight recorder record size disk history retention mb"),
        wide: true,
        render: () => (
          <NumberChoice
            label={t("settings.sandboxes.recordSize.kept", "Up to")}
            value={preferences.flightRecordMb}
            presets={size.presets.map((m) => ({ value: m, label: t("settings.sandboxes.recordSize.preset", "{{count}} MB", { count: m }) }))}
            min={size.min}
            max={size.max}
            unit={t("settings.sandboxes.recordSize.unit", "MB")}
            onChange={(v) => update({ flightRecordMb: v })}
          />
        ),
      },
      {
        id: "flight-events-shown",
        keys: ["flightEventsShown"],
        label: t("settings.sandboxes.eventsShown.label", "Events on the Flight Recorder tab"),
        hint: t(
          "settings.sandboxes.eventsShown.hint",
          "How many of a record's newest events the tab loads and its lanes show. The exports always have every event.",
        ),
        keywords: t("settings.sandboxes.eventsShown.keywords", "sandbox flight recorder events shown list lanes timeline scrub"),
        wide: true,
        render: () => (
          <NumberChoice
            label={t("settings.sandboxes.eventsShown.kept", "Newest")}
            value={preferences.flightEventsShown}
            presets={shown.presets.map((n) => ({ value: n, label: t("settings.sandboxes.eventsShown.preset", { one: "{{count}} event", other: "{{count}} events" }, { count: n }) }))}
            min={shown.min}
            max={shown.max}
            unit={t("settings.sandboxes.eventsShown.unit", "events")}
            onChange={(v) => update({ flightEventsShown: v })}
          />
        ),
      },
      {
        id: "flight-step",
        keys: ["flightStepSeconds"],
        label: t("settings.sandboxes.step.label", "Playhead step"),
        hint: t("settings.sandboxes.step.hint", "How far Shift+Left and Shift+Right move the playhead on a flight recorder's lanes. Left and Right alone move one event."),
        keywords: t("settings.sandboxes.step.keywords", "sandbox flight recorder playhead scrub keyboard step seconds shift arrow"),
        wide: true,
        render: () => (
          <NumberChoice
            label={t("settings.sandboxes.step.by", "Moves by")}
            value={preferences.flightStepSeconds}
            presets={step.presets.map((s) => ({
              value: s,
              label: s < 60 ? t("settings.sandboxes.step.seconds", { one: "{{count}} second", other: "{{count}} seconds" }, { count: s }) : t("settings.sandboxes.step.minutes", { one: "{{count}} minute", other: "{{count}} minutes" }, { count: s / 60 }),
            }))}
            min={step.min}
            max={step.max}
            unit={t("settings.sandboxes.step.unit", "seconds")}
            onChange={(v) => update({ flightStepSeconds: v })}
          />
        ),
      },
    ],
  };
}
