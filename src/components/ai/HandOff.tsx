import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink, Forward, Terminal } from "lucide-react";
import { Button as AriaButton } from "react-aria-components";
import { useActivity } from "../../lib/activity";
import { copilotCliCommand, vscodeHandoff, type Handoff } from "../../lib/handoff";
import { useMcpAgentSetups } from "../../lib/mcp";
import { platform } from "../../lib/platform";
import { ActionMenu, type MenuAction } from "../ui";

/** Hands a finished answer to the user's own agent: VS Code's chat, or a Copilot CLI command to paste. */
export function HandOff({ handoff }: { handoff: () => Handoff }) {
  const { notify } = useActivity();
  const { data: setups } = useMcpAgentSetups();
  const vscode = setups?.find((s) => s.agent === "vscode");
  const cli = setups?.find((s) => s.agent === "cli");
  const actions: MenuAction[] = [
    { id: "vscode", label: "Continue in VS Code", icon: ExternalLink },
    ...(vscode?.insiders ? [{ id: "insiders", label: "Continue in VS Code Insiders", icon: ExternalLink }] : []),
    { id: "cli", label: "Copy Copilot CLI Command", icon: Terminal },
  ];
  /** Without Quayside in its configuration, the agent gets the answer but can't look further. */
  const addFirst = (added: string | undefined, label: string) => (added === "yes" ? "" : ` Add Quayside to ${label} on the AI page so it can use Quayside's tools.`);

  const run = async (id: string) => {
    const h = handoff();
    if (id === "cli") {
      await navigator.clipboard.writeText(copilotCliCommand(h, platform === "windows"));
      notify(
        { tone: "ok", title: "Copied the Copilot CLI command", description: `Paste it in ${platform === "windows" ? "PowerShell" : "a terminal"}.${addFirst(cli?.added, "the Copilot CLI")}` },
        "info",
      );
      return;
    }
    const insiders = id === "insiders";
    const name = insiders ? "VS Code Insiders" : "VS Code";
    const { link, full } = vscodeHandoff(h, insiders);
    try {
      if (full) await navigator.clipboard.writeText(full);
      if (!link) {
        notify({ tone: "ok", title: "Copied the prompt", description: `It's too long for a link to ${name}. Paste it in its chat.${addFirst(vscode?.added, "VS Code")}` }, "info");
        return;
      }
      await openUrl(link);
      const note = full ? "The answer is shortened in the chat box; the whole prompt is on the clipboard." : "Check the prompt in its chat, then send it.";
      notify({ tone: "ok", title: `Opened ${name}`, description: `${note}${addFirst(vscode?.added, "VS Code")}` }, "info");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't open ${name}`, description: String((e as { message?: string })?.message ?? e) }, "failure");
    }
  };

  return (
    <ActionMenu
      label="Hand off to your agent"
      actions={actions}
      onAction={(id) => void run(id)}
      trigger={
        <AriaButton className="btn btn-sm btn-quiet">
          <Forward size={14} aria-hidden="true" />
          <span className="btn-label">Hand Off</span>
        </AriaButton>
      }
    />
  );
}
