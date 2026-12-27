import { Download, RefreshCw } from "lucide-react";
import { lazy, Suspense } from "react";
import { Button } from "../../components/ui";
import { formatRelative } from "../../lib/format";
import { usePreferences } from "../../lib/preferences";
import { managedUpdate, useUpdates } from "../../lib/updates";
import { Choice } from "../controls";
import type { SettingRow, SettingsSection } from "../types";

// Only Flatpak and Scoop copies show the command, so it loads when one does.
const UpdateCommand = lazy(() => import("../../components/UpdateCommand"));

export const id = "updates";
export const order = 30;

/** Check Now, or the next step when an update is already in hand. */
function UpdateCheck() {
  const u = useUpdates();
  if (u.status === "available" || u.status === "ready" || u.status === "downloading") {
    return (
      <Button variant="primary" icon={Download} onPress={() => u.setDialogOpen(true)}>
        {u.status === "ready" ? "Restart to Update" : u.status === "downloading" ? "Downloading…" : `Get ${u.info?.version}`}
      </Button>
    );
  }
  return (
    <Button icon={RefreshCw} isPending={u.status === "checking"} isDisabled={u.status === "checking" || u.status === "installing"} onPress={() => void u.check(true)}>
      Check Now
    </Button>
  );
}

/** Where updates stand, in one line under the label. */
function UpdateStatusLine() {
  const u = useUpdates();
  const checked = u.lastChecked ? `Last checked ${formatRelative(Math.floor(u.lastChecked / 1000))}.` : "Not checked yet.";
  const line =
    u.status === "checking"
      ? "Checking…"
      : u.status === "current"
        ? `You're on the latest version, ${u.currentVersion ?? ""}. ${checked}`
        : u.status === "available"
          ? `Quayside ${u.info?.version} is available; you have ${u.info?.currentVersion}.`
          : u.status === "downloading"
            ? `Downloading ${u.info?.version}…`
            : u.status === "ready"
              ? `${u.info?.version} is downloaded and ready. Restart to finish.`
              : u.status === "error" && u.error
                ? u.error.message
                : `You have ${u.currentVersion ?? "…"}. ${checked}`;
  return (
    <span className="setting-hint update-status" data-tone={u.status === "error" ? "danger" : u.status === "available" || u.status === "ready" ? "info" : undefined} aria-live="polite">
      {line}
    </span>
  );
}

export function useSection(): SettingsSection {
  const { preferences, update } = usePreferences();
  const { source } = useUpdates();
  // Flatpak and Scoop install updates for their copies; Quayside only tells you about them.
  const managed = managedUpdate(source, null);
  return {
    id,
    title: "Updates",
    resetKeys: ["updateMode", "updateChannel"],
    rows: [
      {
        id: "update-check",
        label: "Check for updates",
        keywords: "update upgrade new version latest release check",
        render: () => <UpdateCheck />,
        preview: () => <UpdateStatusLine />,
      },
      ...(managed
        ? [
            {
              id: "update-source",
              label: managed.installed,
              hint: managed.how,
              keywords: "flatpak flathub bundle scoop package manager installed update command",
              note: !managed.command,
              wide: !!managed.command,
              render: () => (
                <Suspense fallback={null}>
                  <UpdateCommand managed={managed} />
                </Suspense>
              ),
            } satisfies SettingRow,
            {
              id: "update-mode",
              keys: ["updateMode"],
              label: "New versions",
              hint: "Notify Me checks in the background and tells you. Manual waits for you to check.",
              keywords: "automatic auto background notify manual",
              render: () => (
                <Choice
                  label="New versions"
                  value={preferences.updateMode === "manual" ? "manual" : "notify"}
                  onChange={(updateMode) => update({ updateMode })}
                  options={[
                    { id: "notify", label: "Notify Me" },
                    { id: "manual", label: "Manual" },
                  ]}
                />
              ),
            } satisfies SettingRow,
          ]
        : [
            {
              id: "update-mode",
              keys: ["updateMode"],
              label: "Install updates",
              hint: "Automatic downloads in the background and asks before restarting. Notify only tells you. Manual waits for you to check.",
              keywords: "automatic auto background download notify manual",
              render: () => (
                <Choice
                  label="Install updates"
                  value={preferences.updateMode}
                  onChange={(updateMode) => update({ updateMode })}
                  options={[
                    { id: "auto", label: "Automatic" },
                    { id: "notify", label: "Notify Me" },
                    { id: "manual", label: "Manual" },
                  ]}
                />
              ),
            } satisfies SettingRow,
          ]),
      managed?.stableOnly
        ? ({ id: "update-channel", label: "Channel", hint: managed.stableOnly, keywords: "channel preview beta stable insider prerelease", note: true, render: () => null } satisfies SettingRow)
        : {
            id: "update-channel",
            keys: ["updateChannel"],
            label: "Channel",
            hint: "Preview gets new features first, as soon as they're built. Stable gets them once they've settled.",
            keywords: "channel preview beta stable insider prerelease",
            render: () => (
              <Choice
                label="Update channel"
                value={preferences.updateChannel}
                onChange={(updateChannel) => update({ updateChannel })}
                options={[
                  { id: "stable", label: "Stable" },
                  { id: "preview", label: "Preview" },
                ]}
              />
            ),
          },
    ],
  };
}
