import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect } from "react";
import { api, type EngineInfo, type EngineKind, type EngineVersions, type InstallAction } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { Button } from "./ui";

const HOUR = 60 * 60 * 1000;
const SEEN_KEY = "quayside.engineUpdateSeen.";

/** Installed and released versions of every engine. Releases are cached for a day by the backend. */
export function useEngineVersions() {
  return useQuery({ queryKey: ["engines", "versions"], queryFn: () => api.engineVersions(false), staleTime: HOUR });
}

export function versionsOf(all: EngineVersions[] | undefined, kind: EngineKind) {
  return all?.find((v) => v.kind === kind);
}

const serverName: Record<EngineKind, string> = { wslc: "", docker: "engine", podman: "machine", apple: "services", windows: "engine" };

/** "CLI 5.8.10, machine 5.8.11. Version 6.2.1 is out." Facts only; the button says what to do. */
export function versionSentence(v: EngineVersions): string {
  const parts: string[] = [];
  if (v.client && v.server && v.client !== v.server) parts.push(`CLI ${v.client}, ${serverName[v.kind]} ${v.server}.`);
  const advice = (kind: string) => v.advice.find((a) => a.kind === kind);
  const update = advice("updateAvailable");
  const major = advice("majorAvailable");
  if (update) parts.push(`${update.to} is available.`);
  if (major) parts.push(`Version ${major.to} is out${update ? " too" : ""}.`);
  if (!update && !major && (v.client || v.server) && v.latest) parts.push("Up to date.");
  if (advice("clientServerSkew") && !update) parts.push(`Keep the CLI and the ${serverName[v.kind]} on the same version.`);
  if (v.checkError) parts.push("Couldn't check for updates.");
  return parts.join(" ");
}

/** The version sentence for one engine, or nothing until versions are known. */
export function versionHint(all: EngineVersions[] | undefined, kind: EngineKind): string {
  const v = versionsOf(all, kind);
  return v ? versionSentence(v) : "";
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
  if (info.state.kind === "missing") return v.actions.includes("install") ? { label: `Install ${info.displayName}`, action: "install", version: null, primary: false } : null;
  if (!v.actions.includes("update")) return null;
  const inMajor = v.advice.find((a) => a.kind === "updateAvailable");
  if (inMajor) return { label: `Update to ${inMajor.to}`, action: "update", version: inMajor.to, primary: true };
  const major = v.advice.find((a) => a.kind === "majorAvailable");
  if (major) return { label: `Get ${major.to}`, action: "update", version: major.to, primary: false };
  if (v.advice.some((a) => a.kind === "belowMinimum")) return { label: "Update", action: "update", version: null, primary: true };
  return null;
}

/** Install or update an engine, with its release notes one click away. */
export function EngineUpdateButton({ info }: { info: EngineInfo }) {
  const versions = useEngineVersions();
  const { installEngine } = useActivity();
  const { refresh } = useEngine();
  const v = versionsOf(versions.data, info.kind);
  // A missing or outdated engine gets its install or update from its next-step button instead.
  const step = info.state.kind === "missing" || info.state.kind === "outdated" ? null : updateStep(v, info);
  if (!step || !v) return null;
  const title = step.action === "install" ? `Install ${info.displayName}` : `Update ${info.displayName}${step.version ? ` to ${step.version}` : ""}`;
  return (
    <>
      {step.action === "update" && (
        <Button size="sm" variant="quiet" onPress={() => void openUrl(v.notesUrl)}>
          Release Notes
        </Button>
      )}
      <Button
        size="sm"
        variant={step.primary ? "primary" : "default"}
        onPress={async () => {
          await installEngine(info.kind, step.action, step.version, title);
          await refresh();
        }}
      >
        {step.label}
      </Button>
    </>
  );
}

/** Says once per release that an engine you have can be updated. */
export function useEngineUpdateNotices(engines: EngineInfo[]) {
  const versions = useEngineVersions();
  const { notify } = useActivity();
  useEffect(() => {
    for (const v of versions.data ?? []) {
      const update = v.advice.find((a) => a.kind === "updateAvailable");
      const info = engines.find((e) => e.kind === v.kind);
      if (!update || !info || !v.actions.includes("update")) continue;
      const key = SEEN_KEY + v.kind;
      if (localStorage.getItem(key) === update.to) continue;
      localStorage.setItem(key, update.to);
      notify({ tone: "info", title: `${info.displayName} ${update.to} is available`, description: "Update it from Settings, under Engines." }, "info");
    }
  }, [versions.data, engines, notify]);
}
