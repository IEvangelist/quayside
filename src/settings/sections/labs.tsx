import { LabsEmpty, LabsFlag } from "../../components/Labs";
import { useFeatures } from "../../lib/features";
import { hiddenCount, labsFeatures } from "../../lib/labsFeatures";
import { useT, type Translate } from "../../lib/i18n";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "labs";
export const order = 150;
export const group: SettingsGroupId = "labs";
export const heading = (t: Translate) => t("settings.labs.title", "Labs");

/** Flags that change the system, need administrator rights, open a listener or run in the background, each off until turned on. */
export function useSection(): SettingsSection {
  const t = useT();
  const { data } = useFeatures();
  const listed = labsFeatures(data);
  const hidden = hiddenCount(data);
  const environment = data?.environment;
  const turnedOn = environment ? data.features.filter((f) => f.lock?.by === "environment").map((f) => f.title) : [];
  const title = heading(t);
  const keywords = t("settings.labs.keywords", "labs preview experimental feature flag opt in turn on beta early");

  const rows: SettingRow[] = [];
  if (environment) {
    rows.push({
      id: "labs-environment",
      label: "QUAYSIDE_FEATURES",
      hint:
        turnedOn.length > 0
          ? t("settings.labs.environment.hint", "QUAYSIDE_FEATURES turns on {{features}} while Quayside runs, so those switches stay on. Start Quayside without it to change them.", {
              features: turnedOn.join(", "),
            })
          : t("settings.labs.environment.hintNone", "QUAYSIDE_FEATURES is set to {{value}} but turns no feature here on.", { value: environment.value }),
      keywords: `${keywords} ${t("settings.labs.environment.keywords", "environment variable")}`,
      note: true,
      render: () => null,
    });
  }
  if (listed.length === 0) {
    rows.push({ id: "labs-empty", label: title, hint: t("settings.labs.empty.hint", "No features in Labs right now"), keywords, bare: true, render: () => <LabsEmpty hidden={hidden} /> });
  }
  for (const feature of listed) {
    rows.push({
      id: `labs-${feature.id}`,
      label: feature.title,
      hint: feature.summary,
      keywords: `${keywords} ${feature.effects.map((e) => e.text).join(" ")} ${feature.reason ?? ""}`,
      bare: true,
      render: () => <LabsFlag feature={feature} />,
    });
  }
  if (listed.length > 0 && hidden > 0) {
    rows.push({
      id: "labs-hidden",
      label: t("settings.labs.hidden.label", "Hidden by your organization"),
      hint: t("settings.labs.hidden.hint", { one: "Your organization hides {{count}} more feature here.", other: "Your organization hides {{count}} more features here." }, { count: hidden }),
      keywords: `${keywords} ${t("settings.labs.hidden.keywords", "organization policy managed hidden")}`,
      note: true,
      render: () => null,
    });
  }
  return { id, title, rows };
}
