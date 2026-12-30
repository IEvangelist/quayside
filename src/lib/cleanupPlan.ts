/**
 * A cleanup's words and work (src/lib/cleanup.ts starts it), loaded the first time one runs: the
 * confirmation, which lists what goes with each one's size and a total, then what stays with why;
 * the removal of exactly that list; and the toast that says what went and what it freed.
 */
import type { QueryClient } from "@tanstack/react-query";
import type { ConfirmItem, ConfirmOptions } from "../components/ui";
import type { ToastContent } from "./activity";
import { call, type CleanupItem, type CleanupKeep, type CleanupPlan, type CleanupResult, type EngineErrorPayload, type EngineKind, type PruneTarget } from "./api";
import { inUse, pinned, shortName } from "./dialogs";
import { formatBytes } from "./format";
import type { Translate } from "./i18n";

type Listed = Exclude<PruneTarget, "buildCache">;
type Category = "success" | "failure" | "info";

export const cleanupApi = {
  /** What a cleanup would take and leave; nothing is removed. */
  plan: (engine: EngineKind, target: PruneTarget) => call<CleanupPlan>("prune_plan", { engine, target }),
  /** Removes exactly `ids`, items the plan listed to go; the build cache takes none. */
  prune: (engine: EngineKind, target: PruneTarget, ids?: string[]) => call<CleanupResult>("prune", { engine, target, ids }),
};

/** The lists a cleanup changes. */
const changes: Record<PruneTarget, string[]> = {
  containers: ["containers"],
  danglingImages: ["images"],
  unusedImages: ["images"],
  volumes: ["volumes"],
  networks: ["networks"],
  buildCache: [],
};

/** Why one stays, said in its row. */
export function keptBecause(keep: CleanupKeep, t: Translate): string {
  switch (keep.reason) {
    case "pinned":
      return pinned(t);
    case "rollBack":
      return t("cleanup.keep.rollBack", "Kept so the update to {{reference}} can be rolled back", { reference: keep.reference });
    case "inUse":
      return inUse(keep.by, t, keep.count);
    case "cluster":
      return t("cleanup.keep.cluster", "Part of Quayside's Kubernetes cluster, so it stays");
    case "named":
      return t("cleanup.keep.named", "Named, so it stays");
    case "pod":
      return t("cleanup.keep.pod", "Part of the pod {{pod}}, so it stays", { pod: keep.pod });
  }
}

/** An item as people know it: an untagged image by its repository and short ID. */
function shown(item: CleanupItem, t: Translate): string {
  const id = shortName(item.name);
  return item.repository && id ? t("cleanup.untaggedRepository", "{{repository}} (untagged {{id}})", { repository: item.repository, id }) : item.name;
}

/** One row: the name in mono, its size while it goes, why while it stays. */
export function cleanupRow(item: CleanupItem, t: Translate): ConfirmItem {
  const name = shown(item, t);
  return {
    name,
    short: name === item.name ? shortName(item.name) : undefined,
    detail: !item.keep && item.sizeBytes != null ? formatBytes(item.sizeBytes) : undefined,
    skip: item.keep ? keptBecause(item.keep, t) : undefined,
  };
}

/** The space what goes takes, when the engine measured every one of them. */
export function cleanupTotal(items: CleanupItem[]): number | null {
  const going = items.filter((i) => !i.keep);
  return going.length > 0 && going.every((i) => i.sizeBytes != null) ? going.reduce((sum, i) => sum + (i.sizeBytes ?? 0), 0) : null;
}

function words(target: Listed, count: number, t: Translate) {
  switch (target) {
    case "containers":
      return {
        title: t("cleanup.containers.title", { one: "Remove {{count}} stopped container?", other: "Remove {{count}} stopped containers?" }, { count }),
        body: t(
          "cleanup.containers.body",
          { one: "The container is deleted with the files it wrote. Its image and volumes stay.", other: "These containers are deleted with the files they wrote. Their images and volumes stay." },
          { count },
        ),
        items: t("cleanup.containers.items", "Stopped containers"),
        confirm: t("cleanup.containers.confirm", { one: "Remove {{count}} Container", other: "Remove {{count}} Containers" }, { count }),
      };
    case "danglingImages":
      return {
        title: t("cleanup.untagged.title", { one: "Remove {{count}} untagged image?", other: "Remove {{count}} untagged images?" }, { count }),
        body: t(
          "cleanup.untagged.body",
          {
            one: "The image has no tag, and no container uses it. Pulling or building again brings it back if you need it.",
            other: "These images have no tag, and no container uses them. Pulling or building again brings back any you need.",
          },
          { count },
        ),
        items: t("cleanup.images.items", "Images"),
        confirm: t("cleanup.images.confirm", { one: "Remove {{count}} Image", other: "Remove {{count}} Images" }, { count }),
      };
    case "unusedImages":
      return {
        title: t("cleanup.unused.title", { one: "Remove {{count}} unused image?", other: "Remove {{count}} unused images?" }, { count }),
        body: t(
          "cleanup.unused.body",
          {
            one: "No container uses the image, running or stopped. You'll need to pull or build it again to use it.",
            other: "No container uses these images, running or stopped. You'll need to pull or build them again to use them.",
          },
          { count },
        ),
        items: t("cleanup.images.items", "Images"),
        confirm: t("cleanup.images.confirm", { one: "Remove {{count}} Image", other: "Remove {{count}} Images" }, { count }),
      };
    case "volumes":
      return {
        title: t("cleanup.volumes.title", { one: "Delete {{count}} unused volume?", other: "Delete {{count}} unused volumes?" }, { count }),
        body: t(
          "cleanup.volumes.body",
          {
            one: "No container uses the anonymous volume. It's deleted with its data, which can't be undone.",
            other: "No container uses these anonymous volumes. They're deleted with their data, which can't be undone.",
          },
          { count },
        ),
        items: t("cleanup.volumes.items", "Volumes"),
        confirm: t("cleanup.volumes.confirm", { one: "Delete {{count}} Volume", other: "Delete {{count}} Volumes" }, { count }),
      };
    case "networks":
      return {
        title: t("cleanup.networks.title", { one: "Remove {{count}} unused network?", other: "Remove {{count}} unused networks?" }, { count }),
        body: t("cleanup.networks.body", { one: "No container is on the network, running or stopped.", other: "No container is on these networks, running or stopped." }, { count }),
        items: t("cleanup.networks.items", "Networks"),
        confirm: t("cleanup.networks.confirm", { one: "Remove {{count}} Network", other: "Remove {{count}} Networks" }, { count }),
      };
  }
}

/** "No unused images to remove", for a cleanup with nothing to take. */
function nothing(target: Listed, staying: number, t: Translate): ToastContent {
  return {
    tone: "info",
    title: t(
      "cleanup.none",
      {
        containers: "No stopped containers to remove",
        danglingImages: "No untagged images to remove",
        unusedImages: "No unused images to remove",
        volumes: "No unused volumes to remove",
        other: "No unused networks to remove",
      },
      { select: target },
    ),
    description:
      staying > 0
        ? t(
            "cleanup.noneWhy",
            {
              containers: "Stopped containers that are part of Quayside's Kubernetes cluster or of a pod stay.",
              danglingImages: "Untagged images a container uses, and versions kept for Roll Back, stay.",
              unusedImages: "Pinned images, images a container uses and versions kept for Roll Back stay.",
              volumes: "Named volumes, volumes a container uses and the cluster's volumes stay.",
              other: "Networks a container is on, and the cluster's network, stay.",
            },
            { select: target },
          )
        : undefined,
  };
}

/**
 * The confirmation for a cleanup: what goes, then what stays, and the IDs to take back to `prune`.
 * With nothing to take, a toast says so instead. The build cache has no list.
 */
export function confirmation(target: PruneTarget, plan: CleanupPlan | null, t: Translate): { confirm: ConfirmOptions; ids?: string[] } | { notice: ToastContent } {
  if (target === "buildCache" || !plan) {
    return {
      confirm: {
        title: t("cleanup.buildCache.title", "Clear the build cache?"),
        body: t("cleanup.buildCache.body", "Cached build steps are deleted, so your next builds run every step again."),
        confirmLabel: t("cleanup.buildCache.confirm", "Clear Cache"),
      },
    };
  }
  const going = plan.items.filter((i) => !i.keep);
  if (going.length === 0) return { notice: nothing(target, plan.items.length, t) };
  const w = words(target, going.length, t);
  const total = cleanupTotal(plan.items);
  return {
    confirm: {
      title: w.title,
      body: w.body,
      items: plan.items.map((i) => cleanupRow(i, t)),
      itemsLabel: w.items,
      total: total == null ? undefined : { label: t("cleanup.total", "Total"), value: formatBytes(total) },
      confirmLabel: w.confirm,
    },
    ids: going.map((i) => i.id),
  };
}

function failedTitle(target: PruneTarget, t: Translate): string {
  return t(
    "cleanup.failed",
    {
      containers: "Couldn't remove stopped containers",
      danglingImages: "Couldn't remove untagged images",
      unusedImages: "Couldn't remove unused images",
      volumes: "Couldn't delete unused volumes",
      networks: "Couldn't remove unused networks",
      other: "Couldn't clear the build cache",
    },
    { select: target },
  );
}

/** The cleanup didn't run: the engine refused it whole. */
export function failed(target: PruneTarget, error: EngineErrorPayload, t: Translate): ToastContent {
  return { tone: "danger", title: failedTitle(target, t), description: error.message };
}

/** Quayside couldn't read what the cleanup would take. */
export function readFailed(error: EngineErrorPayload, t: Translate): ToastContent {
  return { tone: "danger", title: t("cleanup.readFailed", "Couldn't check what to remove"), description: error.message };
}

function done(target: Listed, count: number, freed: string | null, t: Translate): string {
  if (target === "networks") return t("cleanup.done.networks", { one: "Removed {{count}} network", other: "Removed {{count}} networks" }, { count });
  if (target === "volumes")
    return freed
      ? t("cleanup.freed.volumes", { one: "Deleted {{count}} volume, freed {{size}}", other: "Deleted {{count}} volumes, freed {{size}}" }, { count, size: freed })
      : t("cleanup.done.volumes", { one: "Deleted {{count}} volume", other: "Deleted {{count}} volumes" }, { count });
  if (target === "containers")
    return freed
      ? t("cleanup.freed.containers", { one: "Removed {{count}} stopped container, freed {{size}}", other: "Removed {{count}} stopped containers, freed {{size}}" }, { count, size: freed })
      : t("cleanup.done.containers", { one: "Removed {{count}} stopped container", other: "Removed {{count}} stopped containers" }, { count });
  return freed
    ? t("cleanup.freed.images", { one: "Removed {{count}} image, freed {{size}}", other: "Removed {{count}} images, freed {{size}}" }, { count, size: freed })
    : t("cleanup.done.images", { one: "Removed {{count}} image", other: "Removed {{count}} images" }, { count });
}

function partly(target: Listed, removed: number, count: number, t: Translate): string {
  switch (target) {
    case "containers":
      return t("cleanup.partial.containers", { one: "Removed {{removed}} of {{count}} stopped container", other: "Removed {{removed}} of {{count}} stopped containers" }, { removed, count });
    case "volumes":
      return t("cleanup.partial.volumes", { one: "Deleted {{removed}} of {{count}} volume", other: "Deleted {{removed}} of {{count}} volumes" }, { removed, count });
    case "networks":
      return t("cleanup.partial.networks", { one: "Removed {{removed}} of {{count}} network", other: "Removed {{removed}} of {{count}} networks" }, { removed, count });
    default:
      return t("cleanup.partial.images", { one: "Removed {{removed}} of {{count}} image", other: "Removed {{removed}} of {{count}} images" }, { removed, count });
  }
}

/** What the cleanup did: the count and the space freed, and anything that stayed with why. */
export function outcome(target: PruneTarget, result: CleanupResult, t: Translate): { content: ToastContent; category: Category } {
  const freed = result.freedBytes ? formatBytes(result.freedBytes) : null;
  if (target === "buildCache") {
    const title = freed ? t("cleanup.buildCache.freed", "Cleared the build cache, freed {{size}}", { size: freed }) : t("cleanup.buildCache.done", "Cleared the build cache");
    return { content: { tone: "ok", title }, category: "success" };
  }
  const removed = result.removed.length;
  const count = removed + result.failed.length + result.kept.length;
  // Each line is a name and what happened to it, as a bulk action's failures read.
  const lines = [...result.failed.map((f) => `${f.name}: ${f.message}`), ...result.kept.map((k) => `${shown(k, t)}: ${k.keep ? keptBecause(k.keep, t) : ""}`)];
  if (count === 0) return { content: nothing(target, 0, t), category: "info" };
  if (lines.length === 0) return { content: { tone: "ok", title: done(target, removed, freed, t) }, category: "success" };
  if (removed === 0 && result.failed.length === 0) {
    return { content: { tone: "info", title: t("cleanup.nothingRemoved", "Nothing was removed"), description: lines.join("\n") }, category: "info" };
  }
  if (removed === 0) return { content: { tone: "danger", title: failedTitle(target, t), description: lines.join("\n") }, category: "failure" };
  const description = freed ? [t("cleanup.freedLine", "Freed {{size}}.", { size: freed }), ...lines] : lines;
  return { content: { tone: result.failed.length ? "danger" : "warn", title: partly(target, removed, count, t), description: description.join("\n") }, category: result.failed.length ? "failure" : "info" };
}

export interface CleanupRun {
  engine: EngineKind;
  target: PruneTarget;
  queryClient: QueryClient;
  notify: (content: ToastContent, category: Category) => void;
  confirm: (options: ConfirmOptions) => Promise<boolean>;
  t: Translate;
  /** Busy while the plan is read, shown only once the read has taken 200 ms, so a quick one doesn't flicker. */
  setReading: (reading: boolean) => void;
}

/** Reads what the cleanup would take, asks, removes exactly what it listed, and says what went. */
export async function cleanUp({ engine, target, queryClient, notify, confirm, t, setReading }: CleanupRun): Promise<void> {
  const slow = window.setTimeout(() => setReading(true), 200);
  let plan: CleanupPlan | null = null;
  try {
    plan = target === "buildCache" ? null : await cleanupApi.plan(engine, target);
  } catch (error) {
    const e = error as EngineErrorPayload;
    if (e.code !== "engineChanged") notify(readFailed(e, t), "failure");
    return;
  } finally {
    window.clearTimeout(slow);
    setReading(false);
  }
  const asked = confirmation(target, plan, t);
  if ("notice" in asked) return notify(asked.notice, "info");
  if (!(await confirm(asked.confirm))) return;
  // In the query client's mutation cache, so every button for this cleanup shows it running (useIsMutating).
  const removal = queryClient.getMutationCache().build(queryClient, { mutationKey: [engine, "prune", target], mutationFn: (ids: string[] | undefined) => cleanupApi.prune(engine, target, ids) });
  try {
    const { content, category } = outcome(target, await removal.execute(asked.ids), t);
    notify(content, category);
  } catch (error) {
    const e = error as EngineErrorPayload;
    if (e.code !== "engineChanged") notify(failed(target, e, t), "failure");
  } finally {
    for (const list of [...changes[target], "disk"]) void queryClient.invalidateQueries({ queryKey: [engine, list] });
  }
}
