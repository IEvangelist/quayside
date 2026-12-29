import { useQueryClient } from "@tanstack/react-query";
import { FolderInput, Trash } from "lucide-react";
import { Fragment, useState } from "react";
import { CopyButton } from "../../components/DetailLayout";
import { Lamp } from "../../components/status";
import { Button } from "../../components/ui";
import { useActivity } from "../../lib/activity";
import { CLI_PATH_KEY, cliPathHint, cliPathLamp, cliPathSet, completionLine, useCliPath } from "../../lib/cli";
import { platform } from "../../lib/platform";
import { useUi } from "../../lib/ui";
import type { SettingsSection } from "../types";

export const id = "command-line";
export const order = 72;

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
          {data.manual} status
        </code>
      )}
    </span>
  );
}

/** Add to PATH, or take it off again; a Flatpak gets its command to copy instead. */
function CliPathActions() {
  const { data } = useCliPath();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [busy, setBusy] = useState(false);
  if (!data) return null;
  const set = async (add: boolean) => {
    if (add && data.add?.admin) {
      const ok = await confirm({
        title: "Add quayside to /usr/local/bin?",
        body: `Quayside adds a link at ${data.add.target} to this app, so any terminal can run quayside. macOS asks for your password to change /usr/local/bin.`,
        confirmLabel: "Add Link",
        tone: "primary",
      });
      if (!ok) return;
    }
    setBusy(true);
    try {
      client.setQueryData(CLI_PATH_KEY, await cliPathSet(add));
      notify(
        add ? { tone: "ok", title: "Added quayside to your PATH", description: "Open a new terminal and type quayside status." } : { tone: "ok", title: "Took quayside off your PATH" },
        "success",
      );
    } catch (e) {
      const error = e as { code?: string; message: string };
      // Cancelled at macOS's password dialog: nothing changed, and nothing to say.
      if (error.code !== "cancelled") notify({ tone: "danger", title: "Couldn't change your PATH", description: error.message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return (
    <span className="cli-path-actions">
      {data.add && (
        <Button size="sm" icon={FolderInput} aria-label="Add to PATH for quayside" isDisabled={busy} onPress={() => void set(true)}>
          Add to PATH
        </Button>
      )}
      {data.canRemove && (
        <Button size="sm" variant="quiet" icon={Trash} aria-label="Remove quayside from PATH" isDisabled={busy} onPress={() => void set(false)}>
          Remove
        </Button>
      )}
      {data.manual && <CopyButton value={`${data.manual} status`} label="Copy the Flatpak command" />}
    </span>
  );
}

export function useSection(): SettingsSection {
  const { data } = useCliPath();
  const completion = completionLine(platform);
  return {
    id,
    title: "Command line",
    rows: [
      {
        id: "cli-path",
        label: "quayside command",
        hint: cliPathHint(data),
        keywords: "cli command line terminal shell path quayside status ps logs script json automation",
        preview: () => <CliPathState />,
        render: () => <CliPathActions />,
      },
      {
        id: "cli-completion",
        label: "Tab completion",
        hint: `Tab completes quayside's commands and options, and the names of your containers, apps, sandboxes and builders while Quayside runs. Add this line to ${completion.profile} for ${completion.shell}; quayside completions also covers bash, zsh, fish and PowerShell.`,
        keywords: "tab completion complete autocomplete shell bash zsh fish powershell profile",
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
        render: () => <CopyButton value={completion.line} label={`Copy the line for ${completion.shell}`} />,
      },
    ],
  };
}
