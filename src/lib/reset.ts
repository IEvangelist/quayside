import type { ResetPreview } from "./api";
import { formatBytes, pluralize } from "./format";

/** What deleting everything removes, one line per kind of thing, counted from the preview. Kinds it holds none of are left out. */
export function deletedItems(preview: ResetPreview): string[] {
  const items: string[] = [];
  const size = (bytes: number | null) => (bytes ? ` (${formatBytes(bytes)})` : "");
  for (const c of preview.usage) {
    switch (c.kind) {
      case "containers":
        if (c.count > 0) items.push(`${pluralize(c.count, "container")}${c.active > 0 ? `, ${c.active} of them running` : ""}`);
        break;
      case "images":
        if (c.count > 0) items.push(`${pluralize(c.count, "image")}${size(c.sizeBytes)}`);
        break;
      case "volumes":
        if (c.count > 0) items.push(`${pluralize(c.count, "volume")} and ${c.count === 1 ? "its" : "their"} data${size(c.sizeBytes)}`);
        break;
      case "buildCache":
        if ((c.sizeBytes ?? 0) > 0) items.push(`The build cache${size(c.sizeBytes)}`);
        break;
    }
  }
  if (preview.networks > 0) items.push(`${pluralize(preview.networks, "network")} you created`);
  return items;
}
