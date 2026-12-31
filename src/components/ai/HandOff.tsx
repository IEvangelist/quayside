import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink, Forward, Terminal } from "lucide-react";
import { Button as AriaButton } from "react-aria-components";
import { useActivity } from "../../lib/activity";
import { copilotCliCommand, vscodeHandoff, type Handoff } from "../../lib/handoff";
import { useT } from "../../lib/i18n";
import { useMcpAgentSetups } from "../../lib/mcpSetup";
import { platform } from "../../lib/platform";
import { ActionMenu, type MenuAction } from "../ui";

/** Sentences with a space between, leaving out empty ones. */
const sentences = (...parts: string[]) => parts.filter(Boolean).join(" ");

/** Hands a finished answer to the user's own agent: VS Code's chat, or a Copilot CLI command to paste. */
export function HandOff({ handoff }: { handoff: () => Handoff }) {
  const t = useT();
  const { notify } = useActivity();
  const { data: setups } = useMcpAgentSetups();
  const vscode = setups?.find((s) => s.agent === "vscode");
  const cli = setups?.find((s) => s.agent === "cli");
  const actions: MenuAction[] = [
    { id: "vscode", label: t("handOff.vscode", "Continue in VS Code"), icon: ExternalLink },
    ...(vscode?.insiders ? [{ id: "insiders", label: t("handOff.insiders", "Continue in VS Code Insiders"), icon: ExternalLink }] : []),
    { id: "cli", label: t("handOff.cli.label", "Copy Copilot CLI Command"), icon: Terminal },
  ];
  /** Without Quayside in its configuration, the agent gets the answer but can't look further. */
  const addFirst = (added: string | undefined, agent: "cli" | "vscode") =>
    added === "yes"
      ? ""
      : agent === "cli"
        ? t("handOff.addFirst.cli", "Add Quayside to the Copilot CLI on the AI page so it can use Quayside's tools.")
        : t("handOff.addFirst.vscode", "Add Quayside to VS Code on the AI page so it can use Quayside's tools.");

  const run = async (id: string) => {
    const h = handoff();
    if (id === "cli") {
      await navigator.clipboard.writeText(copilotCliCommand(h, platform === "windows"));
      notify(
        {
          tone: "ok",
          title: t("handOff.cli.copied", "Copied the Copilot CLI command"),
          description: sentences(t("handOff.cli.paste", { windows: "Paste it in PowerShell.", other: "Paste it in a terminal." }, { select: platform }), addFirst(cli?.added, "cli")),
        },
        "info",
      );
      return;
    }
    const insiders = id === "insiders";
    // i18n-ignore: product names
    const name = insiders ? "VS Code Insiders" : "VS Code";
    const { link, full } = vscodeHandoff(h, insiders);
    try {
      if (full) await navigator.clipboard.writeText(full);
      if (!link) {
        notify(
          {
            tone: "ok",
            title: t("handOff.prompt.copied", "Copied the prompt"),
            description: sentences(t("handOff.prompt.tooLong", "It's too long for a link to {{app}}. Paste it in its chat.", { app: name }), addFirst(vscode?.added, "vscode")),
          },
          "info",
        );
        return;
      }
      await openUrl(link);
      const note = full
        ? t("handOff.opened.shortened", "The answer is shortened in the chat box; the whole prompt is on the clipboard.")
        : t("handOff.opened.check", "Check the prompt in its chat, then send it.");
      notify({ tone: "ok", title: t("handOff.opened.title", "Opened {{app}}", { app: name }), description: sentences(note, addFirst(vscode?.added, "vscode")) }, "info");
    } catch (e) {
      notify({ tone: "danger", title: t("handOff.failed", "Couldn't open {{app}}", { app: name }), description: String((e as { message?: string })?.message ?? e) }, "failure");
    }
  };

  return (
    <ActionMenu
      label={t("handOff.menu.label", "Hand off to your agent")}
      actions={actions}
      onAction={(id) => void run(id)}
      trigger={
        <AriaButton className="btn btn-sm btn-quiet">
          <Forward size={14} aria-hidden="true" />
          <span className="btn-label">{t("handOff.menu.button", "Hand Off")}</span>
        </AriaButton>
      }
    />
  );
}
