import { Ban, Circle, CircleCheck, CircleHelp, Info, TriangleExclamationPoint } from "lucide-react";
import type { LampSpec } from "../components/status";
import { engineNames, type EngineKind } from "./api";
import { pluralize } from "./format";
import type { EnginePortability, PortabilityCounts, Verdict } from "./portability";

// How the Portability tab, its chips and Move show a report. Kept apart from `portability.ts`,
// which the engine switcher loads at startup, so these load with the pages that use them.

/** The order of a row's verdicts: the engines that run Linux images, which portability compares. */
export const ENGINES: EngineKind[] = ["wslc", "docker", "podman", "apple"];

/** Engines' names in chips, where four have to fit beside each other. */
export const shortNames: Record<EngineKind, string> = { wslc: "WSL Containers", docker: "Docker", podman: "Podman", apple: "Apple", windows: "Windows" };

export const verdictLamp: Record<Verdict, LampSpec> = {
  blocker: { tone: "danger", label: "Blocker", icon: Ban },
  issue: { tone: "warn", label: "Issue", icon: TriangleExclamationPoint },
  unchecked: { tone: "idle", label: "Not checked", icon: CircleHelp },
  note: { tone: "info", label: "Note", icon: Info },
  works: { tone: "ok", label: "Works", icon: CircleCheck },
};

/** The worst it found, as a chip says it: "2 issues", "ready". */
export function statusWord(e: Pick<EnginePortability, "status" | "counts">): string {
  switch (e.status) {
    case "blockers":
      return pluralize(e.counts.blockers, "blocker");
    case "issues":
      return pluralize(e.counts.issues, "issue");
    case "unchecked":
      return `${e.counts.unchecked} not checked`;
    case "ready":
      return "ready";
  }
}

/** Every count, for a chip's tooltip and the tab's engine list: "1 blocker, 2 issues and 1 note". */
export function countsText(c: PortabilityCounts): string {
  const parts = [c.blockers && pluralize(c.blockers, "blocker"), c.issues && pluralize(c.issues, "issue"), c.unchecked && `${c.unchecked} not checked`, c.notes && pluralize(c.notes, "note")].filter(
    (p): p is string => !!p,
  );
  if (!parts.length) return "Nothing to change";
  return parts.length === 1 ? parts[0] : `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}`;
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
      return { tone: "ok", label: "Ready", icon: Circle, filled: true };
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
