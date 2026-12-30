import { Ban, Circle } from "lucide-react";
import { CheckRemotesButton, RemoteEngineActions, terminalCommand } from "../../components/RemoteEngineSettings";
import { AddRemoteButton, remoteStateLamp, useRemoteCheck } from "../../components/RemoteEngines";
import { Lamp } from "../../components/status";
import { useEngine } from "../../lib/engine";
import { useT, type Translate } from "../../lib/i18n";
import { platform } from "../../lib/platform";
import { remoteSentence, useRemoteOverview } from "../../lib/remoteEngines";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "remote-engines";
// Between Engines (50) and WSL distros (55): engines on other computers sit with the local ones.
export const order = 53;
export const group: SettingsGroupId = "engines";
export const heading = (t: Translate) => t("settings.remoteEngines.title", "Remote engines");

/** Settings > Remote engines: Docker Engine or Podman on other computers, reached over SSH. */
export function useSection(): SettingsSection {
  const t = useT();
  const { remote, connected } = useEngine();
  const overview = useRemoteOverview().data;
  const engines = overview?.engines ?? [];
  // Read each engine's state as the section shows, as the switcher does: once a minute at most.
  useRemoteCheck(engines.length > 0);
  const keywords = t("settings.remoteEngines.keywords", "remote engine ssh host server another computer docker context podman connection build box latency known_hosts key agent");
  const sshLabel = t("settings.remoteEngines.remoteEnginesSsh.label", "SSH client");
  const rows: SettingRow[] = [
    {
      id: "remote-engines-add",
      label: t("settings.remoteEngines.remoteEnginesAdd.label", "Engines on other computers"),
      hint: t(
        "settings.remoteEngines.remoteEnginesAdd.hint",
        "Docker Engine or Podman on another computer, reached over SSH. Quayside signs in with your SSH agent or a key file, never with a password, and trusts a host key only after you compare its fingerprint.",
      ),
      keywords: `${keywords} ${t("settings.remoteEngines.remoteEnginesAdd.keywords", "add new")}`,
      render: () => (
        <span className="remote-row-actions">
          {engines.length > 0 && <CheckRemotesButton />}
          <AddRemoteButton variant="default" />
        </span>
      ),
    },
  ];
  if (overview && !overview.ssh.path) {
    rows.push({
      id: "remote-engines-ssh",
      label: sshLabel,
      hint: t(
        "settings.remoteEngines.remoteEnginesSsh.missing.hint",
        {
          windows: "Remote engines need Windows' OpenSSH Client. Turn it on in Settings > System > Optional features.",
          other: "Remote engines need the OpenSSH client. Install it with your package manager.",
        },
        { select: platform },
      ),
      keywords: `${keywords} ${t("settings.remoteEngines.remoteEnginesSsh.missing.keywords", "openssh client missing install")}`,
      render: () => <Lamp spec={{ tone: "danger", label: t("settings.remoteEngines.remoteEnginesSsh.missing.lamp", "Not installed"), icon: Ban }} />,
    });
  } else if (overview?.ssh.path) {
    rows.push({
      id: "remote-engines-ssh",
      label: sshLabel,
      hint: t("settings.remoteEngines.remoteEnginesSsh.found.hint", "{{version}}, at {{path}}.", { version: overview.ssh.version ?? "OpenSSH", path: overview.ssh.path }),
      keywords: `${keywords} ${t("settings.remoteEngines.remoteEnginesSsh.found.keywords", "openssh client version path")}`,
      render: () => <Lamp spec={{ tone: "ok", label: t("settings.remoteEngines.remoteEnginesSsh.found.lamp", "Found"), icon: Circle, filled: true }} />,
    });
  }
  for (const view of engines) {
    const inUse = remote?.id === view.id;
    const command = terminalCommand(view);
    rows.push({
      id: `remote-engine-${view.id}`,
      label: view.name,
      tag: inUse ? t("settings.remoteEngines.remoteEngine.tag", "In use") : undefined,
      hint: inUse ? t("settings.remoteEngines.remoteEngine.inUseHint", "{{engine}}. Switch to another engine to change or remove it.", { engine: remoteSentence(view) }) : remoteSentence(view),
      keywords: `${keywords} ${view.host} ${view.user ?? ""} ${view.kind}`,
      preview: () => (
        <span className="remote-row-preview">
          <Lamp spec={remoteStateLamp(view, inUse, connected)} size={12} />
          {command && (
            <code className="mono remote-row-command" translate="no">
              {command}
            </code>
          )}
        </span>
      ),
      render: () => <RemoteEngineActions view={view} />,
    });
  }
  return { id, title: heading(t), rows };
}
