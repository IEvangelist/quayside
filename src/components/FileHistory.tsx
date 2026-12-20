import { useQuery } from "@tanstack/react-query";
import { CloudDownload, History, LoaderCircle } from "lucide-react";
import type { RefObject } from "react";
import { Button as AriaButton, Dialog, Popover } from "react-aria-components";
import { api, type FileSighting, type ImageLayers, type LayerInfo } from "../lib/api";
import { formatBytes, pluralize } from "../lib/format";
import { describeSighting, KIND, SIGHTING_LABEL } from "../lib/layers";
import { ChangeMark, Instruction } from "./LayerBrowser";
import { Button } from "./ui";

/** Every layer that added, changed or removed one path, opened from its row in the Layers tab. */
export default function FileHistory({
  triggerRef,
  path,
  info,
  isReady,
  reading,
  onClose,
  onShow,
  onFetch,
}: {
  triggerRef: RefObject<HTMLElement | null>;
  /** The path as the tree shows it: `/usr/bin/node`. */
  path: string;
  info: ImageLayers;
  isReady: (l: LayerInfo) => boolean;
  /** Whether the missing layers are being read or downloaded now. */
  reading: boolean;
  onClose: () => void;
  onShow: (layer: number) => void;
  /** Downloads the layers that aren't here yet (remote images). */
  onFetch: ((layers: LayerInfo[]) => void) | null;
}) {
  const chain = info.layers.map((l) => l.diffId);
  const missing = info.layers.filter((l) => !isReady(l));
  const history = useQuery({
    queryKey: ["layers", "history", chain.join(","), path],
    queryFn: () => api.layerFileHistory(chain, path),
    enabled: missing.length === 0,
    staleTime: Infinity,
    retry: false,
  });
  const instruction = (layer: number) => info.steps.find((s) => s.layer === layer)?.instruction ?? "";
  const name = path.split("/").pop() || path;

  const body = () => {
    if (missing.length > 0) {
      const bytes = missing.reduce((sum, l) => sum + l.size, 0);
      return (
        <div className="file-history-note" role="status">
          {reading ? (
            <p>
              <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> Reading the image's layers…
            </p>
          ) : (
            <p>{`Its history needs every layer, and ${pluralize(missing.length, "layer")} ${missing.length === 1 ? "isn't" : "aren't"} here yet.`}</p>
          )}
          {!reading && onFetch && (
            <Button size="sm" icon={CloudDownload} onPress={() => onFetch(missing)}>
              {`Download ${pluralize(missing.length, "Layer")} (${formatBytes(bytes)})`}
            </Button>
          )}
        </div>
      );
    }
    if (history.error) return <p className="file-history-note" role="alert">{history.error.message}</p>;
    if (!history.data) {
      return (
        <p className="file-history-note" role="status">
          <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> Following {name} through the layers…
        </p>
      );
    }
    const { sightings, present } = history.data;
    if (sightings.length === 0) {
      return <p className="file-history-note">No layer writes this path itself. It's a folder that exists only because of what's inside it.</p>;
    }
    return (
      <>
        <ol className="file-history-list" aria-label={`Layers that touched ${path}`}>
          {sightings.map((s, i) => (
            // Named by what it shows, with a little hidden punctuation so it reads as sentences.
            <li key={`${s.layer}-${i}`}>
              <AriaButton className="file-history-row" onPress={() => onShow(s.layer)}>
                <span className="layer-step-index num">
                  <span className="visually-hidden">Layer </span>
                  {s.layer + 1}
                  <span className="visually-hidden">: </span>
                </span>
                <span className="file-history-body">
                  <span className="file-history-what">
                    <Mark sighting={s} />
                    <span className="file-history-detail">
                      <span className="visually-hidden">. </span>
                      {describeSighting(s, sightings[i - 1])}
                    </span>
                  </span>
                  <span className="visually-hidden">. </span>
                  <code className="layer-step-text mono clamp-2" translate="no" title={instruction(s.layer) || undefined}>
                    {instruction(s.layer) ? <Instruction text={instruction(s.layer)} /> : <span className="subtle">{`Layer ${s.layer + 1}`}</span>}
                  </code>
                </span>
                <span className="file-history-size num">{s.kind === KIND.file || s.change === "removed" ? formatBytes(s.size) : ""}</span>
              </AriaButton>
            </li>
          ))}
        </ol>
        <p className="file-history-foot">{present ? "In the final image." : "Not in the final image, but every copy above still takes space in its layer."}</p>
      </>
    );
  };

  return (
    <Popover className="popover file-history-popover" triggerRef={triggerRef} isOpen onOpenChange={(open) => !open && onClose()} placement="bottom end" offset={4}>
      <Dialog className="file-history" aria-label={`History of ${path}`}>
        <header className="file-history-head">
          <History size={16} aria-hidden="true" />
          <h3 className="file-history-title">History</h3>
          <span className="file-history-path mono truncate" title={path} translate="no">
            {path}
          </span>
        </header>
        {body()}
      </Dialog>
    </Popover>
  );
}

function Mark({ sighting }: { sighting: FileSighting }) {
  if (sighting.change === "unchanged") return <span className="change-mark">{SIGHTING_LABEL.unchanged}</span>;
  return <ChangeMark change={sighting.change} />;
}
