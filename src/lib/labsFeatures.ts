import { t } from "./i18n";
import type { Feature, FeatureId, FeatureLock, FeaturesView } from "./features";

/**
 * What Labs and the command palette show of the flags. Apart from features.ts, which reads the flags
 * at startup, so they load with those.
 */

/** The flags Labs lists: shipped, and not hidden by the organization. */
export function labsFeatures(view: FeaturesView | undefined): Feature[] {
  return view?.features.filter((f) => f.shipped && !f.hidden) ?? [];
}

/** How many shipped flags the organization hid. */
export function hiddenCount(view: FeaturesView | undefined): number {
  return view?.features.filter((f) => f.shipped && f.hidden).length ?? 0;
}

/** Whether Labs can change a flag here: nothing holds it, and it can run (or it's on, to turn off). */
export function changeable(f: Feature): boolean {
  return !f.lock && (f.available || f.on);
}

/** What holds a flag, in a few words. */
export function lockLabel(lock: FeatureLock): string {
  return t("features.lock.label", { environment: "Turned on by {{variable}}", other: "Set by your organization" }, { select: lock.by, variable: "QUAYSIDE_FEATURES" });
}

/** The palette's Turn On and Turn Off commands. The first Turn On of a flag still shows what it changes. */
export function featureCommands(view: FeaturesView | undefined): { id: FeatureId; title: string; label: string; on: boolean; asks: boolean }[] {
  return labsFeatures(view)
    .filter(changeable)
    .map((f) => ({
      id: f.id,
      title: f.title,
      label: t("features.command.label", { on: "Turn Off {{feature}}", other: "Turn On {{feature}}" }, { select: f.on ? "on" : "off", feature: f.title }),
      on: !f.on,
      asks: !f.on && !f.confirmed,
    }));
}

/** Flags that keep what they recorded after going off. Labs offers to delete it (`?kept=<id>`). */
export const KEEPS_AFTER_OFF: readonly FeatureId[] = ["change-timeline"];
