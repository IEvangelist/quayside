import { useQueryClient } from "@tanstack/react-query";
import { FolderInput, Trash } from "lucide-react";
import { Fragment, useState } from "react";
import { CopyButton } from "../../components/DetailLayout";
import { Lamp } from "../../components/status";
import { Button } from "../../components/ui";
import { useActivity } from "../../lib/activity";
import { CLI_PATH_KEY, cliPathHint, cliPathLamp, cliPathSet, completionLine, useCliPath } from "../../lib/cli";
import { useT, type Translate } from "../../lib/i18n";
import { platform } from "../../lib/platform";
import { useUi } from "../../lib/ui";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "command-line";
export const order = 72;
export const group: SettingsGroupId = "developer";
export const heading = (t: Translate) => t("settings.commandLine.title", "Command line");

/** Where `quayside` stands: a lamp, and what a new terminal runs. */
function CliPathState() {
  const { data } = useCliPath();
  if (!data) return null;
  return (
    <span className="cli-path-state">
      <Lamp spec={cliPathLamp(data)} />
      {data.found !== "missing" && data.command && (
        <code className="mono cli-path-command" translate="no">
          {data.command}
        </code>
      )}
      {data.manual && (
        <code className="mono cli-path-command" translate="no">
          {/* i18n-ignore: a command */}
          {data.manual} status
        </code>
      )}
    </span>
  );
}

/** Add to PATH, or take it off again; a Flatpak gets its command to copy instead. */
function CliPathActions() {
  const t = useT();
  const { data } = useCliPath();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [busy, setBusy] = useState(false);
  if (!data) return null;
  const set = async (add: boolean) => {
    if (add && data.add?.admin) {
      const ok = await confirm({
        title: t("settings.commandLine.path.addConfirm.title", "Add quayside to /usr/local/bin?"),
        body: t(
          "settings.commandLine.path.addConfirm.body",
          "Quayside adds a link at {{target}} to this app, so any terminal can run quayside. macOS asks for your password to change /usr/local/bin.",
          { target: data.add.target },
        ),
        confirmLabel: t("settings.commandLine.path.addConfirm.confirm", "Add Link"),
        tone: "primary",
      });
      if (!ok) return;
    }
    setBusy(true);
    try {
      client.setQueryData(CLI_PATH_KEY, await cliPathSet(add));
      notify(
        add
          ? {
              tone: "ok",
              title: t("settings.commandLine.path.added.title", "Added quayside to your PATH"),
              // i18n-ignore: a command
              description: t("settings.commandLine.path.added.description", "Open a new terminal and type {{command}}.", { command: "quayside status" }),
            }
          : { tone: "ok", title: t("settings.commandLine.path.removed", "Took quayside off your PATH") },
        "success",
      );
    } catch (e) {
      const error = e as { code?: string; message: string };
      // Cancelled at macOS's password dialog: nothing changed, and nothing to say.
      if (error.code !== "cancelled") notify({ tone: "danger", title: t("settings.commandLine.path.failed", "Couldn't change your PATH"), description: error.message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return (
    <span className="cli-path-actions">
      {data.add && (
        <Button size="sm" icon={FolderInput} aria-label={t("settings.commandLine.path.addLabel", "Add to PATH for quayside")} isDisabled={busy} onPress={() => void set(true)}>
          {t("settings.commandLine.path.add", "Add to PATH")}
        </Button>
      )}
      {data.canRemove && (
        <Button size="sm" variant="quiet" icon={Trash} aria-label={t("settings.commandLine.path.removeLabel", "Remove quayside from PATH")} isDisabled={busy} onPress={() => void set(false)}>
          {t("settings.commandLine.path.remove", "Remove")}
        </Button>
      )}
      {data.manual && <CopyButton value={`${data.manual} status`} label={t("settings.commandLine.path.copyFlatpak", "Copy the Flatpak command")} />}
    </span>
  );
}

export function useSection(): SettingsSection {
  const t = useT();
  const { data } = useCliPath();
  const completion = completionLine(platform);
  return {
    id,
    title: heading(t),
    rows: [
      {
        id: "cli-path",
        label: t("settings.commandLine.path.label", "quayside command"),
        hint: cliPathHint(data),
        keywords: t("settings.commandLine.path.keywords", "cli command line terminal shell path quayside status ps logs script json automation"),
        preview: () => <CliPathState />,
        render: () => <CliPathActions />,
      },
      {
        id: "cli-completion",
        label: t("settings.commandLine.completion.label", "Tab completion"),
        hint: t(
          "settings.commandLine.completion.hint",
          "Tab completes quayside's commands and options, and the names of your containers, apps, sandboxes and builders while Quayside runs. Add this line to {{profile}} for {{shell}}; {{command}} also covers bash, zsh, fish and PowerShell.",
          // i18n-ignore: a command
          { profile: completion.profile, shell: completion.shell, command: "quayside completions" },
        ),
        keywords: t("settings.commandLine.completion.keywords", "tab completion complete autocomplete shell bash zsh fish powershell profile"),
        preview: () => (
          <code className="mono cli-completion-line" translate="no">
            {/* A narrow row breaks the line between the pipeline's stages, not inside a command's name. */}
            {completion.line.split(/ (?=\| )/).map((part, i) => (
              <Fragment key={part}>
                {i > 0 && " "}
                <span className="cli-completion-part">{part}</span>
              </Fragment>
            ))}
          </code>
        ),
        render: () => <CopyButton value={completion.line} label={t("settings.commandLine.completion.copy", "Copy the line for {{shell}}", { shell: completion.shell })} />,
      },
    ],
  };
}
