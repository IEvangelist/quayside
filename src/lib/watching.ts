import type { QueryClient } from "@tanstack/react-query";
import type { ToastContent } from "./activity";
import { api, type AppModel, type EngineKind, type WatchSpec, type WatchStatus } from "./api";

/** Whether an app is or can be watched, and turning it on and off. Kept apart from lib/watch (lamps and icons) so the command palette stays small. */

export function hasWatchRules(spec: WatchSpec | null | undefined): boolean {
  return !!spec && spec.workloads.some((w) => w.rules.length > 0);
}

export function isWatching(status: WatchStatus | null | undefined): boolean {
  return !!status && status.state !== "stopped";
}

/** Turns watching an app on or off (from its Watch toggle or the command palette), saying plainly when it can't. */
export async function setWatching(
  engine: EngineKind,
  app: Pick<AppModel, "name" | "file">,
  on: boolean,
  { notify, queryClient }: { notify: (content: ToastContent, category: "failure") => void; queryClient: QueryClient },
): Promise<void> {
  try {
    if (on && app.file) await api.watchStart(engine, app.name, app.file);
    else await api.watchStop(engine, app.name);
  } catch (e) {
    notify({ tone: "danger", title: on ? `Couldn't watch ${app.name}` : `Couldn't stop watching ${app.name}`, description: (e as { message: string }).message }, "failure");
  } finally {
    void queryClient.invalidateQueries({ queryKey: [engine, "watch"] });
  }
}
