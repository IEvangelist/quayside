import { useQueryClient } from "@tanstack/react-query";
import { CalendarClock, KeyRound, Trash } from "lucide-react";
import { Link } from "react-aria-components";
import { Lamp } from "../../components/status";
import { IconButton } from "../../components/ui";
import { SwitchControl } from "../../components/pageControls";
import { engineNames, type EngineErrorPayload } from "../../lib/api";
import { useActivity } from "../../lib/activity";
import { useEngine } from "../../lib/engine";
import { formatBytes, formatRelative } from "../../lib/format";
import { T, useT, type Translate } from "../../lib/i18n";
import { credentialStore } from "../../lib/platform";
import { everyText, runLamp, savePoints, useBackupKeys, useSavePointSettings, useSavePoints, useSchedules, type SavePointSettings } from "../../lib/savepoints";
import { useUi } from "../../lib/ui";
import { Choice } from "../controls";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "save-points";
export const order = 65;
export const group: SettingsGroupId = "images";
export const heading = (t: Translate) => t("settings.savePoints.title", "Save points and volume backups");

const GB = 1_000_000_000;

function useSaveSettings() {
  const t = useT();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return async (next: SavePointSettings) => {
    queryClient.setQueryData(["savepoint-settings"], next);
    try {
      queryClient.setQueryData(["savepoint-settings"], await savePoints.saveSettings(next));
    } catch (e) {
      notify({ tone: "danger", title: t("settings.savePoints.saveFailed", "Couldn't save the save point settings"), description: (e as EngineErrorPayload).message }, "failure");
    }
    void queryClient.invalidateQueries({ queryKey: ["savepoint-settings"] });
    void queryClient.invalidateQueries({ predicate: (q) => q.queryKey[1] === "savepoints" });
  };
}

function Schedules() {
  const t = useT();
  const schedules = useSchedules();
  const list = schedules.data ?? [];
  if (schedules.isPending) return <span className="subtle">{t("settings.savePoints.loading", "Loading…")}</span>;
  if (list.length === 0) return <span className="subtle">{t("settings.savePoints.schedules.empty", "None yet. Set one up from a volume's Backups tab.")}</span>;
  return (
    <ul className="sp-settings-list">
      {list.map((s) => (
        <li key={s.id}>
          <CalendarClock size={14} aria-hidden="true" />
          <Link className="link mono" href={`/volumes/${encodeURIComponent(s.volume)}?tab=backups`}>
            {s.volume}
          </Link>
          <span className="subtle">
            {s.enabled ? everyText[s.every] : t("settings.savePoints.schedules.off", "Off")} · {engineNames[s.engine]}
          </span>
          {s.enabled && s.last && (
            <Lamp
              spec={{
                ...runLamp(s),
                label:
                  s.last.status === "done"
                    ? t("settings.savePoints.schedules.backedUp", "Backed up {{when}}", { when: formatRelative(Math.round(s.last.atMs / 1000)) })
                    : t("settings.savePoints.schedules.lastTime", "{{status}} last time", { status: runLamp(s).label }),
              }}
            />
          )}
        </li>
      ))}
    </ul>
  );
}

function Passphrases() {
  const t = useT();
  const keys = useBackupKeys();
  const queryClient = useQueryClient();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const list = keys.data ?? [];
  if (keys.isPending) return <span className="subtle">{t("settings.savePoints.loading", "Loading…")}</span>;
  if (list.length === 0) return <span className="subtle">{t("settings.savePoints.passphrases.empty", "None kept.")}</span>;
  return (
    <ul className="sp-settings-list">
      {list.map((k) => (
        <li key={k.id}>
          <KeyRound size={14} aria-hidden="true" />
          <span>
            <T id="settings.savePoints.passphrases.volume" message="For {{volume}}" values={{ volume: <span className="mono">{k.volume}</span> }} />
          </span>
          <span className="subtle">{t("settings.savePoints.passphrases.kept", "kept {{when}}", { when: formatRelative(Math.round(k.createdMs / 1000)) })}</span>
          <IconButton
            size="sm"
            icon={Trash}
            label={t("settings.savePoints.passphrases.forget", "Forget the passphrase for {{volume}}", { volume: k.volume })}
            tooltip={t("settings.savePoints.passphrases.forgetTooltip", "Forget")}
            onPress={async () => {
              const ok = await confirm({
                title: t("settings.savePoints.passphrases.confirm.title", "Forget the passphrase for {{volume}}?", { volume: k.volume }),
                body: t("settings.savePoints.passphrases.confirm.body", "It's removed from {{store}}. Backups encrypted with it can still be restored, but only by typing it.", { store: credentialStore }),
                confirmLabel: t("settings.savePoints.passphrases.confirm.action", "Forget Passphrase"),
              });
              if (!ok) return;
              try {
                await savePoints.forgetKey(k.id);
              } catch (e) {
                notify({ tone: "danger", title: t("settings.savePoints.passphrases.forgetFailed", "Couldn't forget the passphrase"), description: (e as EngineErrorPayload).message }, "failure");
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
  const t = useT();
  const { active } = useEngine();
  const view = useSavePoints(active?.kind);
  if (!active) return <span className="subtle">{t("settings.savePoints.usage.noEngine", "No engine in use.")}</span>;
  if (view.isPending) return <span className="subtle">{t("settings.savePoints.usage.measuring", "Measuring…")}</span>;
  if (view.error) return <span className="subtle">{t("settings.savePoints.usage.error", "Couldn't list them: {{error}}", { error: (view.error as unknown as EngineErrorPayload).message })}</span>;
  const { count, usedBytes } = view.data;
  return (
    <span className="num">
      {count
        ? t("settings.savePoints.usage.count", { one: "{{count}} save point · {{size}}", other: "{{count}} save points · {{size}}" }, { count, size: formatBytes(usedBytes) })
        : t("settings.savePoints.usage.none", "None yet")}
    </span>
  );
}

export function useSection(): SettingsSection | null {
  const t = useT();
  const settings = useSavePointSettings();
  const save = useSaveSettings();
  const { active } = useEngine();
  const s = settings.data;
  const set = (patch: Partial<SavePointSettings>) => s && void save({ ...s, ...patch });
  const automaticLabel = t("settings.savePoints.automatic.label", "Take save points on their own");
  const keepLabel = t("settings.savePoints.keep.label", "Automatic save points to keep for each volume");
  const maxVolumeLabel = t("settings.savePoints.maxVolume.label", "Skip volumes larger than");
  const maxTotalLabel = t("settings.savePoints.maxTotal.label", "Room for save points");
  return {
    id,
    title: heading(t),
    rows: [
      {
        id: "automatic",
        label: automaticLabel,
        hint: t(
          "settings.savePoints.automatic.hint",
          "Before Apply Changes, an image update or an agent recreates a container that uses a volume, Quayside copies the volume first. A toast says so, with Restore.",
        ),
        keywords: t("settings.savePoints.automatic.keywords", "save point snapshot automatic backup volume restore undo apply changes"),
        render: () => <SwitchControl label={automaticLabel} isSelected={s?.automatic ?? true} isDisabled={!s} onChange={(automatic) => set({ automatic })} />,
      },
      {
        id: "keep",
        label: keepLabel,
        hint: t("settings.savePoints.keep.hint", "Older ones go. The ones you take yourself stay until you delete them."),
        keywords: t("settings.savePoints.keep.keywords", "save point keep retention count"),
        render: () => <Choice label={keepLabel} value={String(s?.keep ?? 3)} options={["1", "3", "5", "10"].map((n) => ({ id: n, label: n }))} onChange={(v) => set({ keep: Number(v) })} />,
      },
      {
        id: "max-volume",
        label: maxVolumeLabel,
        hint: t("settings.savePoints.maxVolume.hint", "A gigabyte copies in seconds on an SSD. A volume over the limit gets no automatic save point, and the toast says why."),
        keywords: t("settings.savePoints.maxVolume.keywords", "save point size limit large volume skip"),
        render: () => (
          <Choice
            label={maxVolumeLabel}
            value={String(s?.maxVolumeBytes ?? GB)}
            options={[GB / 4, GB, 5 * GB, 20 * GB].map((n) => ({ id: String(n), label: formatBytes(n) }))}
            onChange={(v) => set({ maxVolumeBytes: Number(v) })}
          />
        ),
      },
      {
        id: "max-total",
        label: maxTotalLabel,
        hint: t(
          "settings.savePoints.maxTotal.hint",
          "Every save point on an engine together. When a new automatic one won't fit, the oldest automatic ones go first, and each volume keeps its newest.",
        ),
        keywords: t("settings.savePoints.maxTotal.keywords", "save point space disk cap total limit"),
        render: () => (
          <Choice
            label={maxTotalLabel}
            value={String(s?.maxTotalBytes ?? 10 * GB)}
            options={[5 * GB, 10 * GB, 25 * GB, 100 * GB].map((n) => ({ id: String(n), label: formatBytes(n) }))}
            onChange={(v) => set({ maxTotalBytes: Number(v) })}
          />
        ),
      },
      {
        id: "room",
        label: t("settings.savePoints.room.label", "Never fills the disk"),
        hint: t(
          "settings.savePoints.room.hint",
          "Quayside doesn't take a save point, automatic or not, that would leave less than 5% of the engine's disk free (at least 2 GB, at most 10 GB), checking the engine's own disk and the drive it's kept on.",
        ),
        keywords: t("settings.savePoints.room.keywords", "save point disk full free space reserve"),
        note: true,
        render: () => null,
      },
      {
        id: "usage",
        label: active ? t("settings.savePoints.usage.labelEngine", "Save points on {{engine}}", { engine: engineNames[active.kind] }) : t("settings.savePoints.usage.label", "Save points"),
        hint: t("settings.savePoints.usage.hint", "Each is a hidden volume on the engine's disk. Delete them from a volume's Save Points tab."),
        keywords: t("settings.savePoints.usage.keywords", "save point usage space size hidden volume"),
        render: () => <Usage />,
      },
      {
        id: "schedules",
        label: t("settings.savePoints.schedules.label", "Backup schedules"),
        hint: t("settings.savePoints.schedules.hint", "Each backs one volume up to a folder every hour, day or week. Nothing runs between backups."),
        keywords: t("settings.savePoints.schedules.keywords", "backup schedule hourly daily weekly folder"),
        wide: true,
        render: () => <Schedules />,
      },
      {
        id: "passphrases",
        label: t("settings.savePoints.passphrases.label", "Backup passphrases"),
        hint: t("settings.savePoints.passphrases.hint", "Kept in {{store}}, so encrypted backups restore on this PC without asking. Settings never hold them.", { store: credentialStore }),
        keywords: t("settings.savePoints.passphrases.keywords", "backup passphrase encryption age keyring credential"),
        wide: true,
        render: () => <Passphrases />,
      },
    ],
  };
}
