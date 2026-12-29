import { useQuery } from "@tanstack/react-query";
import { CloudDownload, History, LoaderCircle } from "lucide-react";
import type { RefObject } from "react";
import { Button as AriaButton, Dialog, Popover } from "react-aria-components";
import { api, type FileSighting, type ImageLayers, type LayerInfo } from "../lib/api";
import { formatBytes } from "../lib/format";
import { T, useT } from "../lib/i18n";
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
  const t = useT();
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
              <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> {t("fileHistory.reading", "Reading the image's layers…")}
            </p>
          ) : (
            <p>
              {t(
                "fileHistory.missing",
                { one: "Its history needs every layer, and {{count}} layer isn't here yet.", other: "Its history needs every layer, and {{count}} layers aren't here yet." },
                { count: missing.length },
              )}
            </p>
          )}
          {!reading && onFetch && (
            <Button size="sm" icon={CloudDownload} onPress={() => onFetch(missing)}>
              {t("fileHistory.download", { one: "Download {{count}} Layer ({{size}})", other: "Download {{count}} Layers ({{size}})" }, { count: missing.length, size: formatBytes(bytes) })}
            </Button>
          )}
        </div>
      );
    }
    if (history.error) return <p className="file-history-note" role="alert">{history.error.message}</p>;
    if (!history.data) {
      return (
        <p className="file-history-note" role="status">
          <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> {t("fileHistory.following", "Following {{name}} through the layers…", { name })}
        </p>
      );
    }
    const { sightings, present } = history.data;
    if (sightings.length === 0) {
      return <p className="file-history-note">{t("fileHistory.noWrites", "No layer writes this path itself. It's a folder that exists only because of what's inside it.")}</p>;
    }
    return (
      <>
        <ol className="file-history-list" aria-label={t("fileHistory.list.label", "Layers that touched {{path}}", { path })}>
          {sightings.map((s, i) => (
            // Named by what it shows, with a little hidden punctuation so it reads as sentences.
            <li key={`${s.layer}-${i}`}>
              <AriaButton className="file-history-row" onPress={() => onShow(s.layer)}>
                <span className="layer-step-index num">
                  <T
                    id="fileHistory.row.index"
                    message="{{#hidden}}Layer {{/hidden}}{{number}}"
                    values={{ hidden: (text) => <span className="visually-hidden">{text}</span>, number: String(s.layer + 1) }}
                  />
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
                    {instruction(s.layer) ? <Instruction text={instruction(s.layer)} /> : <span className="subtle">{t("fileHistory.row.untitled", "Layer {{number}}", { number: String(s.layer + 1) })}</span>}
                  </code>
                </span>
                <span className="file-history-size num">{s.kind === KIND.file || s.change === "removed" ? formatBytes(s.size) : ""}</span>
              </AriaButton>
            </li>
          ))}
        </ol>
        <p className="file-history-foot">
          {present ? t("fileHistory.foot.present", "In the final image.") : t("fileHistory.foot.gone", "Not in the final image, but every copy above still takes space in its layer.")}
        </p>
      </>
    );
  };

  return (
    <Popover className="popover file-history-popover" triggerRef={triggerRef} isOpen onOpenChange={(open) => !open && onClose()} placement="bottom end" offset={4}>
      <Dialog className="file-history" aria-label={t("fileHistory.label", "History of {{path}}", { path })}>
        <header className="file-history-head">
          <History size={16} aria-hidden="true" />
          <h3 className="file-history-title">{t("fileHistory.title", "History")}</h3>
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
  useT();
  if (sighting.change === "unchanged") return <span className="change-mark">{SIGHTING_LABEL.unchanged}</span>;
  return <ChangeMark change={sighting.change} />;
}
