/**
 * Bulk confirmations (docs/specs/dialogs.md): what a bulk action from a list's selection bar affects,
 * one row each, and why it leaves any of them alone. The pages build their confirmation from these,
 * and ConfirmDialog in components/ui.tsx lists the rows.
 */
import type { ConfirmItem } from "../components/ui";
import type { Container, Image, Network, Volume } from "./api";
import { formatBytes } from "./format";
import type { Translate } from "./i18n";
import { formatLocale } from "./locale";

const HEX_ID = /^(?:sha256:)?([0-9a-f]{64})$/;

/** A 64-character id's first 12 characters, as Quayside shows ids; nothing for any other name. */
export function shortName(name: string): string | undefined {
  return HEX_ID.exec(name)?.[1].slice(0, 12);
}

/** "shop-api-1 and shop-db-1", or the first three "and 2 more", in the window's language. */
export function nameList(names: string[], t: Translate): string {
  if (names.length <= 3) return new Intl.ListFormat(formatLocale(), { style: "long", type: "conjunction" }).format(names);
  return t("dialogs.confirm.names.more", "{{names}}, and {{count}} more", { names: names.slice(0, 3).join(", "), count: names.length - 3 });
}

/** "In use by shop-api-1, so it stays"; how many, when the engine counted the containers without naming them. */
export const inUse = (names: string[], t: Translate, count = names.length) =>
  names.length
    ? t("dialogs.confirm.inUse", "In use by {{containers}}, so it stays", { containers: nameList(names, t) })
    : t("dialogs.confirm.inUseCount", { one: "In use by {{count}} container, so it stays", other: "In use by {{count}} containers, so it stays" }, { count });

export const pinned = (t: Translate) => t("dialogs.confirm.pinned", "Pinned, so it stays");

/** A part of Quayside's own cluster goes if asked, but its row says what that costs. */
const clusterPart = (part: { cluster?: boolean }, t: Translate) => (part.cluster ? t("dialogs.confirm.cluster", "Quayside's Kubernetes cluster can't start without it") : undefined);

/** Rows the action takes first, then the ones it leaves alone, each group in the order it came. */
const ordered = (items: ConfirmItem[]) => [...items.filter((i) => !i.skip), ...items.filter((i) => i.skip)];

/** The chosen items in the order the list shows them, so the confirmation reads like the selection; any filtered out of view follow. */
export function inShownOrder<T>(chosen: T[], shown: T[]): T[] {
  const at = new Map(shown.map((item, i) => [item, i]));
  return [...chosen].sort((a, b) => (at.get(a) ?? Infinity) - (at.get(b) ?? Infinity));
}

/**
 * Volumes to delete: the driver beside each. A volume a container mounts stays; `users` is
 * `volumes_used_by`'s answer, the containers that mount each volume.
 */
export function volumeItems(volumes: Volume[], users: Record<string, { name: string }[]>, t: Translate): ConfirmItem[] {
  return ordered(
    volumes.map((v) => {
      const mounting = users[v.name]?.map((u) => u.name) ?? [];
      const skip = mounting.length ? inUse(mounting, t) : undefined;
      return { name: v.name, short: shortName(v.name), detail: v.driver || undefined, skip, warn: skip ? undefined : clusterPart(v, t) };
    }),
  );
}

/** Whether a container runs this image: by its reference ("nginx" for nginx:latest), or by its id. */
function runs(c: Container, image: Image, name: string) {
  const id = shortName(image.id);
  return c.image === name || (name.endsWith(":latest") && c.image === name.slice(0, -":latest".length)) || c.image === image.id || (!!id && c.image.startsWith(id));
}

/**
 * Images to remove, each with its size. A pinned image stays, and so does one a container uses: by
 * name when the container list says which, otherwise by how many the engine counted.
 */
export function imageItems(images: { image: Image; name: string }[], containers: Container[], t: Translate): ConfirmItem[] {
  return ordered(
    images.map(({ image, name }) => {
      const users = containers.filter((c) => runs(c, image, name)).map((c) => c.name);
      const count = image.containers ?? 0;
      const skip = image.pin ? pinned(t) : users.length || count > 0 ? inUse(users, t, count) : undefined;
      return { name, short: shortName(name), detail: image.sizeBytes != null ? formatBytes(image.sizeBytes) : undefined, skip };
    }),
  );
}

/** Networks to remove, each with its driver. A built-in network stays, and so does one a container is connected to. */
export function networkItems(networks: Network[], containers: Container[], t: Translate): ConfirmItem[] {
  return ordered(
    networks.map((n) => {
      const users = containers.filter((c) => c.networks.includes(n.name)).map((c) => c.name);
      const skip = n.builtin ? t("dialogs.confirm.builtIn", "Built-in, so it stays") : users.length ? inUse(users, t) : undefined;
      return { name: n.name, detail: n.driver && n.driver !== "null" ? n.driver : undefined, skip, warn: skip ? undefined : clusterPart(n, t) };
    }),
  );
}
