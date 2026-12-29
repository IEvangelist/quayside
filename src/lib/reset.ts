import type { ResetPreview } from "./api";
import { formatBytes } from "./format";
import { t } from "./i18n";

/** What deleting everything removes, one line per kind of thing, counted from the preview. Kinds it holds none of are left out. */
export function deletedItems(preview: ResetPreview): string[] {
  const items: string[] = [];
  for (const c of preview.usage) {
    const values = { count: c.count, running: c.active, size: c.sizeBytes ? formatBytes(c.sizeBytes) : "" };
    switch (c.kind) {
      case "containers":
        if (c.count > 0)
          items.push(
            c.active > 0
              ? t("reset.deletedItems.containersRunning", { one: "{{count}} container, {{running}} of them running", other: "{{count}} containers, {{running}} of them running" }, values)
              : t("reset.deletedItems.containers", { one: "{{count}} container", other: "{{count}} containers" }, values),
          );
        break;
      case "images":
        if (c.count > 0)
          items.push(
            c.sizeBytes
              ? t("reset.deletedItems.imagesSize", { one: "{{count}} image ({{size}})", other: "{{count}} images ({{size}})" }, values)
              : t("reset.deletedItems.images", { one: "{{count}} image", other: "{{count}} images" }, values),
          );
        break;
      case "volumes":
        if (c.count > 0)
          items.push(
            c.sizeBytes
              ? t("reset.deletedItems.volumesSize", { one: "{{count}} volume and its data ({{size}})", other: "{{count}} volumes and their data ({{size}})" }, values)
              : t("reset.deletedItems.volumes", { one: "{{count}} volume and its data", other: "{{count}} volumes and their data" }, values),
          );
        break;
      case "buildCache":
        if ((c.sizeBytes ?? 0) > 0) items.push(t("reset.deletedItems.buildCache", "The build cache ({{size}})", values));
        break;
    }
  }
  if (preview.networks > 0) items.push(t("reset.deletedItems.networks", { one: "{{count}} network you created", other: "{{count}} networks you created" }, { count: preview.networks }));
  return items;
}
