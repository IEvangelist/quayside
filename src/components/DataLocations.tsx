import { open } from "@tauri-apps/plugin-dialog";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { FolderInput, FolderOutput, HardDrive, Package } from "lucide-react";
import { api, type DataPlace } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { T, useT } from "../lib/i18n";
import { useUi } from "../lib/ui";
import { Button, SkeletonRows } from "./ui";

const KEY = ["storage-locations"];

/** Where Quayside and each installed engine keep their data on this PC, and moving it. */
export function DataLocations() {
  const t = useT();
  const overview = useQuery({ queryKey: KEY, queryFn: api.storageOverview, staleTime: 60_000 });
  const queryClient = useQueryClient();
  const { activeInfo, refresh } = useEngine();
  const { runTask } = useActivity();
  const { confirm } = useUi();

  const move = async (place: DataPlace, to: string | null) => {
    const stops = place.engine ? ` ${t("dataLocations.move.stops", "{{name}} stops while it moves and starts again after.", { name: place.label })}` : "";
    const body = to
      ? `${place.path != null ? t("dataLocations.move.body", "Everything in {{path}} is moved to {{to}}.", { path: place.path, to }) : t("dataLocations.move.bodyNoPath", "Everything in its folder is moved to {{to}}.", { to })}${stops}`
      : t("dataLocations.move.reset", "Quayside's data goes back to .quayside in your user folder, and the image layer cache to its cache folder.");
    if (!(await confirm({ title: t("dataLocations.move.question", "Move {{name}}'s data?", { name: place.label }), body, confirmLabel: t("dataLocations.move.confirm", "Move") }))) return;
    runTask(
      place.engine ?? activeInfo?.kind ?? "docker",
      t("dataLocations.move.task", "Move {{name}}'s data", { name: place.label }),
      async (jobId, onOutput) => {
        try {
          await api.storageMove(place.engine, to, jobId, onOutput);
        } finally {
          void queryClient.invalidateQueries({ queryKey: KEY });
          if (place.engine) void refresh();
        }
      },
      { title: t("dataLocations.move.done", "{{name}}'s data moved", { name: place.label }), invalidate: [] },
    );
  };

  const choose = async (place: DataPlace) => {
    const to = await open({ directory: true, multiple: false, title: t("dataLocations.choose", "Choose where {{name}} keeps its data", { name: place.label }) });
    if (typeof to === "string") await move(place, to);
  };

  return (
    <section className="data-locations" aria-labelledby="data-locations-title">
      <h2 id="data-locations-title">
        {t("dataLocations.title", "Where data lives")}
      </h2>
      {overview.isPending ? (
        <SkeletonRows rows={3} label={t("dataLocations.finding", "Finding where data lives")} />
      ) : overview.error ? (
        <p className="subtle">{t("dataLocations.failed", "Couldn't find where data lives: {{message}}", { message: overview.error.message })}</p>
      ) : (
        <>
          <ul className="storage-rows">
            {overview.data.places.map((place) => (
              <li key={place.engine ?? "quayside"} className="storage-row">
                <span className="fact-icon" aria-hidden="true">
                  {place.engine ? <HardDrive size={16} /> : <Package size={16} />}
                </span>
                <span className="storage-row-text">
                  <span className="storage-row-title">{place.label}</span>
                  <span className="subtle">{place.detail}</span>
                  {place.path && <span className="mono subtle data-location-path">{place.path}</span>}
                  {place.support === "unsupported" && <span className="subtle">{place.reason}</span>}
                </span>
                <span className="storage-row-size num">{place.sizeBytes == null ? null : formatBytes(place.sizeBytes)}</span>
                <span className="data-location-actions">
                  {!place.engine && place.custom && (
                    <Button size="sm" variant="quiet" icon={FolderOutput} onPress={() => void move(place, null)}>
                      {t("dataLocations.useDefault", "Use Default Folder")}
                    </Button>
                  )}
                  <Button size="sm" variant="quiet" icon={FolderInput} isDisabled={place.support !== "available"} onPress={() => void choose(place)}>
                    {t("dataLocations.moveButton", "Move…")}
                  </Button>
                </span>
              </li>
            ))}
          </ul>
          {overview.data.drives.length > 0 && (
            <ul className="storage-legend" aria-label={t("dataLocations.drives.label", "Drive space")}>
              {overview.data.drives.map((d) => (
                <li key={d.root}>
                  <span className="mono">{d.root}</span> <T id="dataLocations.drives.free" message="{{free}} free of {{total}}" values={{ free: <span className="num">{formatBytes(d.freeBytes)}</span>, total: <span className="num">{formatBytes(d.totalBytes)}</span> }} />
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </section>
  );
}
