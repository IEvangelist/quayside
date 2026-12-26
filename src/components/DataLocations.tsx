import { open } from "@tauri-apps/plugin-dialog";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { FolderInput, FolderOutput, HardDrive, Package } from "lucide-react";
import { api, type DataPlace } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { useUi } from "../lib/ui";
import { Button, SkeletonRows } from "./ui";

const KEY = ["storage-locations"];

/** Where Quayside and each installed engine keep their data on this PC, and moving it. */
export function DataLocations() {
  const overview = useQuery({ queryKey: KEY, queryFn: api.storageOverview, staleTime: 60_000 });
  const queryClient = useQueryClient();
  const { activeInfo, refresh } = useEngine();
  const { runTask } = useActivity();
  const { confirm } = useUi();

  const move = async (place: DataPlace, to: string | null) => {
    const stops = place.engine ? ` ${place.label} stops while it moves and starts again after.` : "";
    const body = to
      ? `Everything in ${place.path ?? "its folder"} is moved to ${to}.${stops}`
      : "Quayside's data goes back to .quayside in your user folder, and the image layer cache to its cache folder.";
    if (!(await confirm({ title: `Move ${place.label}'s data?`, body, confirmLabel: "Move" }))) return;
    runTask(
      place.engine ?? activeInfo?.kind ?? "docker",
      `Move ${place.label}'s data`,
      async (jobId, onOutput) => {
        try {
          await api.storageMove(place.engine, to, jobId, onOutput);
        } finally {
          void queryClient.invalidateQueries({ queryKey: KEY });
          if (place.engine) void refresh();
        }
      },
      { title: `${place.label}'s data moved`, invalidate: [] },
    );
  };

  const choose = async (place: DataPlace) => {
    const to = await open({ directory: true, multiple: false, title: `Choose where ${place.label} keeps its data` });
    if (typeof to === "string") await move(place, to);
  };

  return (
    <section className="data-locations" aria-labelledby="data-locations-title">
      <h2 id="data-locations-title">
        Where data lives
      </h2>
      {overview.isPending ? (
        <SkeletonRows rows={3} label="Finding where data lives" />
      ) : overview.error ? (
        <p className="subtle">Couldn't find where data lives: {overview.error.message}</p>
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
                      Use Default Folder
                    </Button>
                  )}
                  <Button size="sm" variant="quiet" icon={FolderInput} isDisabled={place.support !== "available"} onPress={() => void choose(place)}>
                    Move…
                  </Button>
                </span>
              </li>
            ))}
          </ul>
          {overview.data.drives.length > 0 && (
            <ul className="storage-legend" aria-label="Drive space">
              {overview.data.drives.map((d) => (
                <li key={d.root}>
                  <span className="mono">{d.root}</span> <span className="num">{formatBytes(d.freeBytes)}</span> free of <span className="num">{formatBytes(d.totalBytes)}</span>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </section>
  );
}
