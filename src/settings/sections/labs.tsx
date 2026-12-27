import { LabsEmpty, LabsFlag } from "../../components/Labs";
import { hiddenCount, labsFeatures, useFeatures } from "../../lib/features";
import type { SettingRow, SettingsSection } from "../types";

export const id = "labs";
export const order = 150;

const KEYWORDS = "labs preview experimental feature flag opt in turn on beta early";

/** Flags that change the system, need administrator rights, open a listener or run in the background, each off until turned on. */
export function useSection(): SettingsSection {
  const { data } = useFeatures();
  const listed = labsFeatures(data);
  const hidden = hiddenCount(data);
  const environment = data?.environment;
  const turnedOn = environment ? data.features.filter((f) => f.lock?.by === "environment").map((f) => f.title) : [];

  const rows: SettingRow[] = [];
  if (environment) {
    rows.push({
      id: "labs-environment",
      label: "QUAYSIDE_FEATURES",
      hint:
        turnedOn.length > 0
          ? `QUAYSIDE_FEATURES turns on ${turnedOn.join(", ")} while Quayside runs, so those switches stay on. Start Quayside without it to change them.`
          : `QUAYSIDE_FEATURES is set to ${environment.value} but turns no feature here on.`,
      keywords: `${KEYWORDS} environment variable`,
      note: true,
      render: () => null,
    });
  }
  if (listed.length === 0) {
    rows.push({ id: "labs-empty", label: "Labs", hint: "No features in Labs right now", keywords: KEYWORDS, bare: true, render: () => <LabsEmpty hidden={hidden} /> });
  }
  for (const feature of listed) {
    rows.push({
      id: `labs-${feature.id}`,
      label: feature.title,
      hint: feature.summary,
      keywords: `${KEYWORDS} ${feature.effects.map((e) => e.text).join(" ")} ${feature.reason ?? ""}`,
      bare: true,
      render: () => <LabsFlag feature={feature} />,
    });
  }
  if (listed.length > 0 && hidden > 0) {
    rows.push({
      id: "labs-hidden",
      label: "Hidden by your organization",
      hint: `Your organization hides ${hidden === 1 ? "1 more feature" : `${hidden} more features`} here.`,
      keywords: `${KEYWORDS} organization policy managed hidden`,
      note: true,
      render: () => null,
    });
  }
  return { id, title: "Labs", rows };
}
