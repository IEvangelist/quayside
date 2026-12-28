import { useQueryClient } from "@tanstack/react-query";
import { CalendarClock, KeyRound, Trash } from "lucide-react";
import { Link } from "react-aria-components";
import { Lamp } from "../../components/status";
import { IconButton, SwitchControl } from "../../components/ui";
import { engineNames, type EngineErrorPayload } from "../../lib/api";
import { useActivity } from "../../lib/activity";
import { useEngine } from "../../lib/engine";
import { formatBytes, formatRelative, pluralize } from "../../lib/format";
import { credentialStore } from "../../lib/platform";
import { everyText, runLamp, savePoints, useBackupKeys, useSavePointSettings, useSavePoints, useSchedules, type SavePointSettings } from "../../lib/savepoints";
import { useUi } from "../../lib/ui";
import { Choice } from "../controls";
import type { SettingsSection } from "../types";

export const id = "save-points";
export const order = 65;

const GB = 1_000_000_000;

function useSaveSettings() {
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return async (next: SavePointSettings) => {
    queryClient.setQueryData(["savepoint-settings"], next);
    try {
      queryClient.setQueryData(["savepoint-settings"], await savePoints.saveSettings(next));
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't save the save point settings", description: (e as EngineErrorPayload).message }, "failure");
    }
    void queryClient.invalidateQueries({ queryKey: ["savepoint-settings"] });
    void queryClient.invalidateQueries({ predicate: (q) => q.queryKey[1] === "savepoints" });
  };
}

function Schedules() {
  const schedules = useSchedules();
  const list = schedules.data ?? [];
  if (schedules.isPending) return <span className="subtle">Loading…</span>;
  if (list.length === 0) return <span className="subtle">None yet. Set one up from a volume's Backups tab.</span>;
  return (
    <ul className="sp-settings-list">
      {list.map((s) => (
        <li key={s.id}>
          <CalendarClock size={14} aria-hidden="true" />
          <Link className="link mono" href={`/volumes/${encodeURIComponent(s.volume)}?tab=backups`}>
            {s.volume}
          </Link>
          <span className="subtle">
            {s.enabled ? everyText[s.every] : "Off"} · {engineNames[s.engine]}
          </span>
          {s.enabled && s.last && <Lamp spec={{ ...runLamp(s), label: s.last.status === "done" ? `Backed up ${formatRelative(Math.round(s.last.atMs / 1000))}` : `${runLamp(s).label} last time` }} />}
        </li>
      ))}
    </ul>
  );
}

function Passphrases() {
  const keys = useBackupKeys();
  const queryClient = useQueryClient();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const list = keys.data ?? [];
  if (keys.isPending) return <span className="subtle">Loading…</span>;
  if (list.length === 0) return <span className="subtle">None kept.</span>;
  return (
    <ul className="sp-settings-list">
      {list.map((k) => (
        <li key={k.id}>
          <KeyRound size={14} aria-hidden="true" />
          <span>
            For <span className="mono">{k.volume}</span>
          </span>
          <span className="subtle">kept {formatRelative(Math.round(k.createdMs / 1000))}</span>
          <IconButton
            size="sm"
            icon={Trash}
            label={`Forget the passphrase for ${k.volume}`}
            tooltip="Forget"
            onPress={async () => {
              const ok = await confirm({
                title: `Forget the passphrase for ${k.volume}?`,
                body: `It's removed from ${credentialStore}. Backups encrypted with it can still be restored, but only by typing it.`,
                confirmLabel: "Forget Passphrase",
              });
              if (!ok) return;
              try {
                await savePoints.forgetKey(k.id);
              } catch (e) {
                notify({ tone: "danger", title: "Couldn't forget the passphrase", description: (e as EngineErrorPayload).message }, "failure");
              }
              void queryClient.invalidateQueries({ queryKey: ["backup-keys"] });
            }}
          />
        </li>
      ))}
    </ul>
  );
}

function Usage() {
  const { active } = useEngine();
  const view = useSavePoints(active?.kind);
  if (!active) return <span className="subtle">No engine in use.</span>;
  if (view.isPending) return <span className="subtle">Measuring…</span>;
  if (view.error) return <span className="subtle">Couldn't list them: {(view.error as unknown as EngineErrorPayload).message}</span>;
  const { count, usedBytes } = view.data;
  return <span className="num">{count ? `${pluralize(count, "save point")} · ${formatBytes(usedBytes)}` : "None yet"}</span>;
}

export function useSection(): SettingsSection | null {
  const settings = useSavePointSettings();
  const save = useSaveSettings();
  const { active } = useEngine();
  const s = settings.data;
  const set = (patch: Partial<SavePointSettings>) => s && void save({ ...s, ...patch });
  return {
    id,
    title: "Save points and volume backups",
    rows: [
      {
        id: "automatic",
        label: "Take save points on their own",
        hint: "Before Apply Changes, an image update or an agent recreates a container that uses a volume, Quayside copies the volume first. A toast says so, with Restore.",
        keywords: "save point snapshot automatic backup volume restore undo apply changes",
        render: () => <SwitchControl label="Take save points on their own" isSelected={s?.automatic ?? true} isDisabled={!s} onChange={(automatic) => set({ automatic })} />,
      },
      {
        id: "keep",
        label: "Automatic save points to keep for each volume",
        hint: "Older ones go. The ones you take yourself stay until you delete them.",
        keywords: "save point keep retention count",
        render: () => (
          <Choice
            label="Automatic save points to keep for each volume"
            value={String(s?.keep ?? 3)}
            options={["1", "3", "5", "10"].map((n) => ({ id: n, label: n }))}
            onChange={(v) => set({ keep: Number(v) })}
          />
        ),
      },
      {
        id: "max-volume",
        label: "Skip volumes larger than",
        hint: "A gigabyte copies in seconds on an SSD. A volume over the limit gets no automatic save point, and the toast says why.",
        keywords: "save point size limit large volume skip",
        render: () => (
          <Choice
            label="Skip volumes larger than"
            value={String(s?.maxVolumeBytes ?? GB)}
            options={[GB / 4, GB, 5 * GB, 20 * GB].map((n) => ({ id: String(n), label: formatBytes(n) }))}
            onChange={(v) => set({ maxVolumeBytes: Number(v) })}
          />
        ),
      },
      {
        id: "max-total",
        label: "Room for save points",
        hint: "Every save point on an engine together. When a new automatic one won't fit, the oldest automatic ones go first, and each volume keeps its newest.",
        keywords: "save point space disk cap total limit",
        render: () => (
          <Choice
            label="Room for save points"
            value={String(s?.maxTotalBytes ?? 10 * GB)}
            options={[5 * GB, 10 * GB, 25 * GB, 100 * GB].map((n) => ({ id: String(n), label: formatBytes(n) }))}
            onChange={(v) => set({ maxTotalBytes: Number(v) })}
          />
        ),
      },
      {
        id: "room",
        label: "Never fills the disk",
        hint: "Quayside doesn't take a save point, automatic or not, that would leave less than 5% of the engine's disk free (at least 2 GB, at most 10 GB), checking the engine's own disk and the drive it's kept on.",
        keywords: "save point disk full free space reserve",
        note: true,
        render: () => null,
      },
      {
        id: "usage",
        label: active ? `Save points on ${engineNames[active.kind]}` : "Save points",
        hint: "Each is a hidden volume on the engine's disk. Delete them from a volume's Save Points tab.",
        keywords: "save point usage space size hidden volume",
        render: () => <Usage />,
      },
      {
        id: "schedules",
        label: "Backup schedules",
        hint: "Each backs one volume up to a folder every hour, day or week. Nothing runs between backups.",
        keywords: "backup schedule hourly daily weekly folder",
        wide: true,
        render: () => <Schedules />,
      },
      {
        id: "passphrases",
        label: "Backup passphrases",
        hint: `Kept in ${credentialStore}, so encrypted backups restore on this PC without asking. Settings never hold them.`,
        keywords: "backup passphrase encryption age keyring credential",
        wide: true,
        render: () => <Passphrases />,
      },
    ],
  };
}
