import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { api, type EngineInfo, type EngineKind, type EngineVersions, type InstallAction } from "../lib/api";
import { useActivity } from "../lib/activity";
import { t } from "../lib/i18n";

const HOUR = 60 * 60 * 1000;
const SEEN_KEY = "quayside.engineUpdateSeen.";

/** Installed and released versions of every engine. Releases are cached for a day by the backend. */
export function useEngineVersions() {
  return useQuery({ queryKey: ["engines", "versions"], queryFn: () => api.engineVersions(false), staleTime: HOUR });
}

export function versionsOf(all: EngineVersions[] | undefined, kind: EngineKind) {
  return all?.find((v) => v.kind === kind);
}

export interface EngineUpdateStep {
  label: string;
  action: InstallAction;
  version: string | null;
  primary: boolean;
}

/** The one install or update Quayside suggests, if any. */
export function updateStep(v: EngineVersions | undefined, info: EngineInfo): EngineUpdateStep | null {
  if (!v) return null;
  if (info.state.kind === "missing") return v.actions.includes("install") ? { label: t("engineUpdates.step.install", "Install {{engine}}", { engine: info.displayName }), action: "install", version: null, primary: false } : null;
  if (!v.actions.includes("update")) return null;
  const inMajor = v.advice.find((a) => a.kind === "updateAvailable");
  if (inMajor) return { label: t("engineUpdates.step.update", "Update to {{version}}", { version: inMajor.to }), action: "update", version: inMajor.to, primary: true };
  const major = v.advice.find((a) => a.kind === "majorAvailable");
  if (major) return { label: t("engineUpdates.step.major", "Get {{version}}", { version: major.to }), action: "update", version: major.to, primary: false };
  if (v.advice.some((a) => a.kind === "belowMinimum")) return { label: t("engineUpdates.step.belowMinimum", "Update"), action: "update", version: null, primary: true };
  return null;
}

/**
 * Says once per release that the engine in use can be updated, with a way to Settings > Engines.
 * Other engines' updates wait there and on the Engines page, rather than in a toast about an engine
 * you aren't using; switching to one brings its toast then.
 */
export function useEngineUpdateNotices(engines: EngineInfo[], inUse: EngineKind | null) {
  const versions = useEngineVersions();
  const { notify } = useActivity();
  useEffect(() => {
    const v = inUse ? versionsOf(versions.data, inUse) : undefined;
    const update = v?.advice.find((a) => a.kind === "updateAvailable");
    const info = engines.find((e) => e.kind === inUse);
    if (!v || !update || !info || !v.actions.includes("update")) return;
    const key = SEEN_KEY + v.kind;
    if (localStorage.getItem(key) === update.to) return;
    localStorage.setItem(key, update.to);
    notify(
      {
        tone: "info",
        title: t("engineUpdates.notice.title", "{{engine}} {{version}} is available", { engine: info.displayName, version: update.to }),
        action: { label: t("engineUpdates.notice.open", "Open Settings"), href: "/settings?section=engines" },
      },
      "info",
    );
  }, [versions.data, engines, inUse, notify]);
}
