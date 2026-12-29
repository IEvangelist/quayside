import { useQueryClient } from "@tanstack/react-query";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { FlaskConical, FolderOpen, Server } from "lucide-react";
import { Link } from "react-aria-components";
import { useNavigate } from "react-router";
import { Button } from "../../components/ui";
import { useActivity } from "../../lib/activity";
import { toEngineError } from "../../lib/api";
import { useFeature } from "../../lib/features";
import { formatBytes, pluralize } from "../../lib/format";
import { KEEP_CHOICES, keepLabel, MACHINES_SETTINGS_KEY, machinesApi, useMachinesSettings } from "../../lib/machines";
import { Choice } from "../controls";
import type { SettingRow, SettingsSection } from "../types";

export const id = "machines";
// Beside Save points, the other snapshots Quayside keeps.
export const order = 63;

const KEYWORDS = "linux machines machine wsl distro lima apple container machine podman snapshot snapshots restore keep retention backup";

/** Linux machines' settings (docs/specs/w3-linux-machines.md): how many snapshots each machine keeps. */
export function useSection(): SettingsSection | null {
  const on = useFeature("linux-machines");
  const settings = useMachinesSettings(on);
  const client = useQueryClient();
  const { notify } = useActivity();
  const navigate = useNavigate();
  if (!on) {
    return {
      id,
      title: "Linux machines",
      rows: [
        {
          id: "machines-off",
          label: "Linux machines is off",
          hint: "Turned on, Quayside lists your WSL distros, Podman machines, Lima instances and Apple container machines, makes new ones and keeps snapshots of them. It's in Labs.",
          keywords: KEYWORDS,
          render: () => (
            <Link className="btn btn-sm" href="/settings?section=labs&confirm=linux-machines">
              <FlaskConical size={14} aria-hidden="true" />
              <span className="btn-label">Turn On in Labs</span>
            </Link>
          ),
        },
      ],
    };
  }
  const view = settings.data;
  if (!view) return null;
  const save = async (keep: number) => {
    client.setQueryData(MACHINES_SETTINGS_KEY, { ...view, keep });
    try {
      client.setQueryData(MACHINES_SETTINGS_KEY, await machinesApi.setSettings(keep));
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't save how many snapshots to keep", description: toEngineError(e).message }, "failure");
      void client.invalidateQueries({ queryKey: MACHINES_SETTINGS_KEY });
    }
  };
  const rows: SettingRow[] = [
    {
      id: "machines-keep",
      label: "Snapshots to keep",
      hint: "For each machine, newest first. Taking one more removes the oldest. A machine's Snapshots tab can set its own.",
      keywords: `${KEYWORDS} newest oldest`,
      render: () => (
        <Choice label="Snapshots to keep" value={String(view.keep)} options={KEEP_CHOICES.map((k) => ({ id: String(k), label: keepLabel(k) }))} onChange={(v) => void save(Number(v))} />
      ),
    },
    {
      id: "machines-folder",
      label: "Where snapshots go",
      hint:
        view.snapshots > 0
          ? `${pluralize(view.snapshots, "snapshot")}, ${formatBytes(view.snapshotsBytes)}, in ${view.snapshotsDir}. Lima keeps its own inside each instance.`
          : `In ${view.snapshotsDir}, compressed with zstd. Lima keeps its own inside each instance.`,
      keywords: `${KEYWORDS} folder data disk space zstd`,
      note: view.snapshots === 0,
      render: () =>
        view.snapshots > 0 ? (
          <Button size="sm" icon={FolderOpen} onPress={() => void revealItemInDir(view.snapshotsDir).catch(() => undefined)}>
            Show in Folder
          </Button>
        ) : null,
    },
    {
      id: "machines-page",
      label: "Machines",
      hint: "Start, stop, copy and delete machines, and take and restore snapshots, on the Machines page.",
      keywords: KEYWORDS,
      render: () => (
        <Button size="sm" icon={Server} onPress={() => navigate("/machines")}>
          Open Machines
        </Button>
      ),
    },
  ];
  return { id, title: "Linux machines", rows };
}
