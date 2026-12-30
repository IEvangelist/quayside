import { openUrl } from "@tauri-apps/plugin-opener";
import type { EngineInfo, EngineKind, EngineVersions } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { t, useT } from "../lib/i18n";
import { updateStep, useEngineVersions, versionsOf } from "./EngineUpdates";
import { Button } from "./ui";

// An engine's versions in words, and the button that installs or updates it. Only Settings > Engines
// and the Engines page show them, so they load with those pages rather than at startup with the
// engine switcher, which needs only EngineUpdates.

/** "CLI 5.8.10, machine 5.8.11. Version 6.2.1 is out." Facts only; the button says what to do. */
export function versionSentence(v: EngineVersions): string {
  const parts: string[] = [];
  // Podman's other half is its machine and Apple's its services; the rest call it the engine.
  if (v.client && v.server && v.client !== v.server)
    parts.push(
      t(
        "engineUpdates.versions.differ",
        { podman: "CLI {{client}}, machine {{server}}.", apple: "CLI {{client}}, services {{server}}.", other: "CLI {{client}}, engine {{server}}." },
        { select: v.kind, client: v.client, server: v.server },
      ),
    );
  const advice = (kind: string) => v.advice.find((a) => a.kind === kind);
  const update = advice("updateAvailable");
  const major = advice("majorAvailable");
  if (update) parts.push(t("engineUpdates.versions.update", "{{version}} is available.", { version: update.to }));
  if (major)
    parts.push(
      update
        ? t("engineUpdates.versions.majorToo", "Version {{version}} is out too.", { version: major.to })
        : t("engineUpdates.versions.major", "Version {{version}} is out.", { version: major.to }),
    );
  if (!update && !major && (v.client || v.server) && v.latest) parts.push(t("engineUpdates.versions.upToDate", "Up to date."));
  if (advice("clientServerSkew") && !update)
    parts.push(
      t(
        "engineUpdates.versions.skew",
        {
          podman: "Keep the CLI and the machine on the same version.",
          apple: "Keep the CLI and the services on the same version.",
          other: "Keep the CLI and the engine on the same version.",
        },
        { select: v.kind },
      ),
    );
  if (v.checkError) parts.push(t("engineUpdates.versions.checkFailed", "Couldn't check for updates."));
  return parts.join(" ");
}

/** The version sentence for one engine, or nothing until versions are known. */
export function versionHint(all: EngineVersions[] | undefined, kind: EngineKind): string {
  const v = versionsOf(all, kind);
  return v ? versionSentence(v) : "";
}

/** Install or update an engine, with its release notes one click away. `primary` overrides how loud it is. */
export function EngineUpdateButton({ info, primary }: { info: EngineInfo; primary?: boolean }) {
  const t = useT();
  const versions = useEngineVersions();
  const { installEngine } = useActivity();
  const { refresh } = useEngine();
  const v = versionsOf(versions.data, info.kind);
  // A missing or outdated engine gets its install or update from its next-step button instead.
  const step = info.state.kind === "missing" || info.state.kind === "outdated" ? null : updateStep(v, info);
  if (!step || !v) return null;
  const title =
    step.action === "install"
      ? t("engineUpdates.job.install", "Install {{engine}}", { engine: info.displayName })
      : step.version
        ? t("engineUpdates.job.updateTo", "Update {{engine}} to {{version}}", { engine: info.displayName, version: step.version })
        : t("engineUpdates.job.update", "Update {{engine}}", { engine: info.displayName });
  return (
    <>
      {step.action === "update" && (
        <Button size="sm" variant="quiet" onPress={() => void openUrl(v.notesUrl)}>
          {t("engineUpdates.releaseNotes", "Release Notes")}
        </Button>
      )}
      <Button
        size="sm"
        variant={(primary ?? step.primary) ? "primary" : "default"}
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
