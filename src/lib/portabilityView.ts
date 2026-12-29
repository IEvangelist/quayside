import { Ban, Circle, CircleCheck, CircleHelp, Info, TriangleExclamationPoint } from "lucide-react";
import type { LampSpec } from "../components/status";
import { engineNames, type EngineKind } from "./api";
import { t } from "./i18n";
import type { EnginePortability, PortabilityCounts, Verdict } from "./portability";

// How the Portability tab, its chips and Move show a report. Kept apart from `portability.ts`,
// which the engine switcher loads at startup, so these load with the pages that use them.

/** The order of a row's verdicts: the engines that run Linux images, which portability compares. */
export const ENGINES: EngineKind[] = ["wslc", "docker", "podman", "apple"];

/** Engines' names in chips, where four have to fit beside each other. */
// i18n-ignore: engine names
export const shortNames: Record<EngineKind, string> = { wslc: "WSL Containers", docker: "Docker", podman: "Podman", apple: "Apple", windows: "Windows" };

export const verdictLamp: Record<Verdict, LampSpec> = {
  blocker: { tone: "danger", get label() { return t("portabilityView.verdictLamp.blocker", "Blocker"); }, icon: Ban },
  issue: { tone: "warn", get label() { return t("portabilityView.verdictLamp.issue", "Issue"); }, icon: TriangleExclamationPoint },
  unchecked: { tone: "idle", get label() { return t("portabilityView.verdictLamp.unchecked", "Not checked"); }, icon: CircleHelp },
  note: { tone: "info", get label() { return t("portabilityView.verdictLamp.note", "Note"); }, icon: Info },
  works: { tone: "ok", get label() { return t("portabilityView.verdictLamp.works", "Works"); }, icon: CircleCheck },
};

/** The worst it found, as a chip says it: "2 issues", "ready". */
export function statusWord(e: Pick<EnginePortability, "status" | "counts">): string {
  switch (e.status) {
    case "blockers":
      return t("portabilityView.counts.blockers", { one: "{{count}} blocker", other: "{{count}} blockers" }, { count: e.counts.blockers });
    case "issues":
      return t("portabilityView.counts.issues", { one: "{{count}} issue", other: "{{count}} issues" }, { count: e.counts.issues });
    case "unchecked":
      return t("portabilityView.counts.unchecked", { one: "{{count}} not checked", other: "{{count}} not checked" }, { count: e.counts.unchecked });
    case "ready":
      return t("portabilityView.statusWord.ready", "ready");
  }
}

/** Every count, for a chip's tooltip and the tab's engine list: "1 blocker, 2 issues and 1 note". */
export function countsText(c: PortabilityCounts): string {
  const parts = [
    c.blockers && t("portabilityView.counts.blockers", { one: "{{count}} blocker", other: "{{count}} blockers" }, { count: c.blockers }),
    c.issues && t("portabilityView.counts.issues", { one: "{{count}} issue", other: "{{count}} issues" }, { count: c.issues }),
    c.unchecked && t("portabilityView.counts.unchecked", { one: "{{count}} not checked", other: "{{count}} not checked" }, { count: c.unchecked }),
    c.notes && t("portabilityView.counts.notes", { one: "{{count}} note", other: "{{count}} notes" }, { count: c.notes }),
  ].filter((p): p is string => !!p);
  if (!parts.length) return t("portabilityView.countsText.nothing", "Nothing to change");
  return parts.length === 1 ? parts[0] : t("portabilityView.countsText.and", "{{items}} and {{last}}", { items: parts.slice(0, -1).join(", "), last: parts[parts.length - 1] });
}

export function statusLamp(e: Pick<EnginePortability, "status" | "counts">): LampSpec {
  switch (e.status) {
    case "blockers":
      return { ...verdictLamp.blocker, label: statusWord(e) };
    case "issues":
      return { ...verdictLamp.issue, label: statusWord(e) };
    case "unchecked":
      return { ...verdictLamp.unchecked, label: statusWord(e) };
    case "ready":
      return { tone: "ok", label: t("portabilityView.statusLamp.ready", "Ready"), icon: Circle, filled: true };
  }
}

/** "WSL Containers: 2 issues", as a chip reads, with the engine's full name for screen readers. */
export function chipLabel(e: EnginePortability): string {
  return `${engineNames[e.engine]}: ${statusWord(e)}`;
}

/** Every finding's fix ids on one engine, for fixing them all at once. */
export function fixesOn(e: EnginePortability | undefined): string[] {
  return [...new Set((e?.findings ?? []).flatMap((f) => f.fixes ?? []))];
}
