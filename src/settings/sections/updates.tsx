import { Download, RefreshCw } from "lucide-react";
import { lazy, Suspense } from "react";
import { Button } from "../../components/ui";
import { formatRelative } from "../../lib/format";
import { useT, type Translate } from "../../lib/i18n";
import { usePreferences } from "../../lib/preferences";
import { managedUpdate, useUpdates } from "../../lib/updates";
import { Choice } from "../controls";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

// Only Flatpak and Scoop copies show the command, so it loads when one does.
const UpdateCommand = lazy(() => import("../../components/UpdateCommand"));

export const id = "updates";
export const order = 30;
export const group: SettingsGroupId = "general";
export const heading = (t: Translate) => t("settings.updates.title", "Updates");

/** Check Now, or the next step when an update is already in hand. */
function UpdateCheck() {
  const t = useT();
  const u = useUpdates();
  if (u.status === "available" || u.status === "ready" || u.status === "downloading") {
    return (
      <Button variant="primary" icon={Download} onPress={() => u.setDialogOpen(true)}>
        {u.status === "ready"
          ? t("settings.updates.updateCheck.restart", "Restart to Update")
          : u.status === "downloading"
            ? t("settings.updates.updateCheck.downloading", "Downloading…")
            : t("settings.updates.updateCheck.get", "Get {{version}}", { version: String(u.info?.version) })}
      </Button>
    );
  }
  return (
    <Button icon={RefreshCw} isPending={u.status === "checking"} isDisabled={u.status === "checking" || u.status === "installing"} onPress={() => void u.check(true)}>
      {t("settings.updates.updateCheck.now", "Check Now")}
    </Button>
  );
}

/** Where updates stand, in one line under the label. */
function UpdateStatusLine() {
  const t = useT();
  const u = useUpdates();
  const when = u.lastChecked ? formatRelative(Math.floor(u.lastChecked / 1000)) : null;
  const line =
    u.status === "checking"
      ? t("settings.updates.updateCheck.status.checking", "Checking…")
      : u.status === "current"
        ? when
          ? t("settings.updates.updateCheck.status.latest", "You're on the latest version, {{version}}. Last checked {{when}}.", { version: u.currentVersion ?? "", when })
          : t("settings.updates.updateCheck.status.latestNotChecked", "You're on the latest version, {{version}}. Not checked yet.", { version: u.currentVersion ?? "" })
        : u.status === "available"
          ? t("settings.updates.updateCheck.status.available", "Quayside {{version}} is available; you have {{current}}.", { version: String(u.info?.version), current: String(u.info?.currentVersion) })
          : u.status === "downloading"
            ? t("settings.updates.updateCheck.status.downloading", "Downloading {{version}}…", { version: String(u.info?.version) })
            : u.status === "ready"
              ? t("settings.updates.updateCheck.status.ready", "{{version}} is downloaded and ready. Restart to finish.", { version: String(u.info?.version) })
              : u.status === "error" && u.error
                ? u.error.message
                : when
                  ? t("settings.updates.updateCheck.status.current", "You have {{version}}. Last checked {{when}}.", { version: u.currentVersion ?? "…", when })
                  : t("settings.updates.updateCheck.status.currentNotChecked", "You have {{version}}. Not checked yet.", { version: u.currentVersion ?? "…" });
  return (
    <span className="setting-hint update-status" data-tone={u.status === "error" ? "danger" : u.status === "available" || u.status === "ready" ? "info" : undefined} aria-live="polite">
      {line}
    </span>
  );
}

export function useSection(): SettingsSection {
  const t = useT();
  const { preferences, update } = usePreferences();
  const { source } = useUpdates();
  // Flatpak and Scoop install updates for their copies; Quayside only tells you about them.
  const managed = managedUpdate(source, null);
  const modeLabel = t("settings.updates.updateMode.label", "Install updates");
  const managedModeLabel = t("settings.updates.updateMode.managed.label", "New versions");
  const notifyMe = t("settings.updates.updateMode.notify", "Notify Me");
  const manual = t("settings.updates.updateMode.manual", "Manual");
  const channelLabel = t("settings.updates.updateChannel.label", "Channel");
  const channelKeywords = t("settings.updates.updateChannel.keywords", "channel preview beta stable insider prerelease");
  return {
    id,
    title: heading(t),
    resetKeys: ["updateMode", "updateChannel"],
    rows: [
      {
        id: "update-check",
        label: t("settings.updates.updateCheck.label", "Check for updates"),
        keywords: t("settings.updates.updateCheck.keywords", "update upgrade new version latest release check"),
        render: () => <UpdateCheck />,
        preview: () => <UpdateStatusLine />,
      },
      ...(managed
        ? [
            {
              id: "update-source",
              label: managed.installed,
              hint: managed.how,
              keywords: t("settings.updates.updateSource.keywords", "flatpak flathub bundle scoop package manager installed update command"),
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
              label: managedModeLabel,
              hint: t("settings.updates.updateMode.managed.hint", "Notify Me checks in the background and tells you. Manual waits for you to check."),
              keywords: t("settings.updates.updateMode.managed.keywords", "automatic auto background notify manual"),
              render: () => (
                <Choice
                  label={managedModeLabel}
                  value={preferences.updateMode === "manual" ? "manual" : "notify"}
                  onChange={(updateMode) => update({ updateMode })}
                  options={[
                    { id: "notify", label: notifyMe },
                    { id: "manual", label: manual },
                  ]}
                />
              ),
            } satisfies SettingRow,
          ]
        : [
            {
              id: "update-mode",
              keys: ["updateMode"],
              label: modeLabel,
              hint: t("settings.updates.updateMode.hint", "Automatic downloads in the background and asks before restarting. Notify only tells you. Manual waits for you to check."),
              keywords: t("settings.updates.updateMode.keywords", "automatic auto background download notify manual"),
              render: () => (
                <Choice
                  label={modeLabel}
                  value={preferences.updateMode}
                  onChange={(updateMode) => update({ updateMode })}
                  options={[
                    { id: "auto", label: t("settings.updates.updateMode.auto", "Automatic") },
                    { id: "notify", label: notifyMe },
                    { id: "manual", label: manual },
                  ]}
                />
              ),
            } satisfies SettingRow,
          ]),
      managed?.stableOnly
        ? ({ id: "update-channel", label: channelLabel, hint: managed.stableOnly, keywords: channelKeywords, note: true, render: () => null } satisfies SettingRow)
        : {
            id: "update-channel",
            keys: ["updateChannel"],
            label: channelLabel,
            hint: t("settings.updates.updateChannel.hint", "Preview gets new features first, as soon as they're built. Stable gets them once they've settled."),
            keywords: channelKeywords,
            render: () => (
              <Choice
                label={t("settings.updates.updateChannel.choice", "Update channel")}
                value={preferences.updateChannel}
                onChange={(updateChannel) => update({ updateChannel })}
                options={[
                  { id: "stable", label: t("settings.updates.updateChannel.stable", "Stable") },
                  { id: "preview", label: t("settings.updates.updateChannel.preview", "Preview") },
                ]}
              />
            ),
          },
    ],
  };
}
