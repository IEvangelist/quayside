import { Ban, Circle } from "lucide-react";
import { CheckRemotesButton, RemoteEngineActions, terminalCommand } from "../../components/RemoteEngineSettings";
import { AddRemoteButton, remoteStateLamp, useRemoteCheck } from "../../components/RemoteEngines";
import { Lamp } from "../../components/status";
import { useEngine } from "../../lib/engine";
import { platform } from "../../lib/platform";
import { remoteSentence, useRemoteOverview } from "../../lib/remoteEngines";
import type { SettingRow, SettingsSection } from "../types";

export const id = "remote-engines";
// Between Engines (50) and WSL distros (55): engines on other computers sit with the local ones.
export const order = 53;

const KEYWORDS = "remote engine ssh host server another computer docker context podman connection build box latency known_hosts key agent";

/** Settings > Remote engines: Docker Engine or Podman on other computers, reached over SSH. */
export function useSection(): SettingsSection {
  const { remote, connected } = useEngine();
  const overview = useRemoteOverview().data;
  const engines = overview?.engines ?? [];
  // Read each engine's state as the section shows, as the switcher does: once a minute at most.
  useRemoteCheck(engines.length > 0);
  const rows: SettingRow[] = [
    {
      id: "remote-engines-add",
      label: "Engines on other computers",
      hint: "Docker Engine or Podman on another computer, reached over SSH. Quayside signs in with your SSH agent or a key file, never with a password, and trusts a host key only after you compare its fingerprint.",
      keywords: `${KEYWORDS} add new`,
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
      label: "SSH client",
      hint:
        platform === "windows"
          ? "Remote engines need Windows' OpenSSH Client. Turn it on in Settings > System > Optional features."
          : "Remote engines need the OpenSSH client. Install it with your package manager.",
      keywords: `${KEYWORDS} openssh client missing install`,
      render: () => <Lamp spec={{ tone: "danger", label: "Not installed", icon: Ban }} />,
    });
  } else if (overview?.ssh.path) {
    rows.push({
      id: "remote-engines-ssh",
      label: "SSH client",
      hint: `${overview.ssh.version ?? "OpenSSH"}, at ${overview.ssh.path}.`,
      keywords: `${KEYWORDS} openssh client version path`,
      render: () => <Lamp spec={{ tone: "ok", label: "Found", icon: Circle, filled: true }} />,
    });
  }
  for (const view of engines) {
    const inUse = remote?.id === view.id;
    const command = terminalCommand(view);
    rows.push({
      id: `remote-engine-${view.id}`,
      label: view.name,
      tag: inUse ? "In use" : undefined,
      hint: inUse ? `${remoteSentence(view)}. Switch to another engine to change or remove it.` : remoteSentence(view),
      keywords: `${KEYWORDS} ${view.host} ${view.user ?? ""} ${view.kind}`,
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
  return { id, title: "Remote engines", rows };
}
