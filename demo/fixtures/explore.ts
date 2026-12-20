/**
 * A path's history through an image's layers, and Dive and Dredge, for the web demo. History
 * follows layers/history.rs over the fixture images; the explorers draw a still of their screens.
 */
import type { Explorer, FileHistory, FileSighting } from "../../src/lib/api";
import { images, type FileDef } from "./images";

const KIND = { file: 0, dir: 1, symlink: 2 } as const;

function sighting(layer: number, change: FileSighting["change"], f: FileDef, cause: FileSighting["cause"] = null, via: string | null = null): FileSighting {
  const kind = f.kind === "dir" ? KIND.dir : f.kind === "symlink" ? KIND.symlink : KIND.file;
  return { layer, change, kind, size: kind === KIND.dir ? 0 : (f.size ?? 0), mode: f.mode ?? (kind === KIND.dir ? 0o755 : 0o644), uid: f.uid ?? 0, gid: f.gid ?? f.uid ?? 0, mtime: 0, link: f.link ?? "", cause, via };
}

export function layerFileHistory(chain: string[], raw: string): FileHistory {
  const image = images.find((i) => i.layers.length === chain.length && chain.every((d, n) => i.layers[n].diffId === d)) ?? images[0];
  const path = `/${raw.split("/").filter(Boolean).join("/")}`;
  const sightings: FileSighting[] = [];
  let current: FileDef | null = null;
  image.layers.forEach((layer, n) => {
    const own = layer.files.find((f) => f.path === path && !f.removed);
    const gone = current && layer.files.find((f) => f.removed && (f.path === path || path.startsWith(`${f.path}/`)));
    // Folders appear with the first file written inside them.
    const implied = !own && !current && layer.files.some((f) => !f.removed && f.path.startsWith(`${path}/`)) ? ({ path, kind: "dir", mode: 0o755 } as FileDef) : null;
    const wrote = own ?? implied;
    if (wrote) {
      const before: FileDef | null = current;
      const same = before && (before.kind ?? "file") === (wrote.kind ?? "file") && (before.size ?? 0) === (wrote.size ?? 0) && before.mode === wrote.mode && before.link === wrote.link;
      const change = !before ? "added" : same ? "unchanged" : "modified";
      if (!(change === "unchanged" && wrote.kind === "dir")) sightings.push(sighting(n, change, wrote));
      current = wrote;
    } else if (gone && current) {
      sightings.push(sighting(n, "removed", current, gone.path === path ? "whiteout" : "folderWhiteout", gone.path.slice(1)));
      current = null;
    }
  });
  return { path: path.slice(1), sightings, present: current !== null };
}

export const explorers: Explorer[] = [
  { kind: "dive", path: "C:\\Users\\you\\AppData\\Roaming\\dev.quayside.app\\tools\\dive.exe", version: "0.13.1", managed: true, pinned: "0.13.1", opensLocal: true },
  { kind: "dredge", path: null, version: null, managed: false, pinned: "8.0.0", opensLocal: false },
];

/** A still of the tool's first screen, in the terminal's colors. */
export function explorerScreen(kind: string, reference: string): string {
  const bold = (s: string) => `\x1b[1m${s}\x1b[0m`;
  const dim = (s: string) => `\x1b[2m${s}\x1b[0m`;
  const rows =
    kind === "dive"
      ? [
          `${bold("│ Layers │")}${"─".repeat(40)}  ${bold("│ Current Layer Contents │")}`,
          `Cmp   Size  Command                                 Permission     UID:GID       Size  Filetree`,
          `     8.5 MB  FROM blobs                              drwxr-xr-x         0:0     813 kB  ├── bin`,
          `     154 MB  RUN addgroup -g 1000 node && …          -rwxr-xr-x         0:0     813 kB  │   ├── busybox`,
          `     5.4 MB  RUN apk add --no-cache --virtual …      drwxr-xr-x         0:0      20 MB  ├── usr`,
          `      388 B  COPY docker-entrypoint.sh /usr/local/…  -rwxr-xr-x         0:0     118 MB  │   └── local/bin/node`,
          ``,
          `${bold("│ Image Details │")}`,
          `Image name: ${reference}`,
          `Total Image size: 168 MB`,
          `Potential wasted space: 69 kB`,
          `Image efficiency score: 99 %`,
          ``,
          dim("▏^C Quit ▏Tab Switch view ▏^F Filter ▏^L Show layer changes ▏^A Show aggregated changes ▏"),
        ]
      : [
          `${bold(" dredge ")} ${reference}  linux/amd64  ${dim("3.9 MB download   100% efficient")}`,
          `┏━ Layers ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓╭─ Changes in layer 0 ─────────────────────╮`,
          `┃▌0   8.5 MB ADD alpine-minirootfs.tar.gz ┃│ + 470 added   ~ 0 modified   − 0 deleted  │`,
          `┃    CMD ["/bin/sh"]                      ┃│ + drwxr-xr-x  0:0  813 KB  ▸ bin/          │`,
          `┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛╰───────────────────────────────────────────╯`,
          dim(" Tab  Files │ p  Packages │ a  Whole filesystem │ ?  Help │ q  Quit"),
        ];
  return rows.join("\r\n");
}
