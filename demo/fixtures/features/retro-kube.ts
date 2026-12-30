/**
 * Following a context's pods (docs/specs/retro-0.12.md#retro-kube). `kube_apps_watch` comes up a
 * moment after a page asks, as a watch of a kind cluster does, and holds until `job_cancel`; with
 * nothing changing it tells the page nothing more, so the page reads its apps once a minute. In the
 * `retro-kube-rollout` scenario the shop app's web Deployment rolls out a few seconds after its pods
 * are watched: a pod of a new ReplicaSet replaces one of the old, the watch says the pods changed,
 * and the app's page reads them again without waiting out its minute. In `retro-kube-no-watch`
 * Quayside can't watch them, so the page reads on its timer and shows the same rollout then.
 */
import type { AppModel, AppWorkload, EngineErrorPayload, KubeApps } from "../../../src/lib/api";
import type { KubeAppsWatch } from "../../../src/lib/kube";
import { job, sender, type Handler } from "../plumbing";
import { scenario } from "../world";

const id = "retro-kube";

export const scenarios: Record<string, string> = {
  [`${id}-rollout`]: "The shop app's web Deployment rolls out while its page shows: the watch of its pods says they changed, and the page shows the new pod.",
  [`${id}-no-watch`]: "Quayside can't watch the shop namespace's pods, and the web Deployment rolls out: the page reads on its timer and shows the new pod then.",
};

const rolling = scenario === `${id}-rollout`;
const refused = scenario === `${id}-no-watch`;
/** How long a watch takes to come up, and when the rollout happens after that. */
const UP_MS = 1_000;
const ROLLOUT_MS = 3_000;
const OLD_POD = "web-7d9f8c6b5-x2k4q";
const NEW_POD = "web-5c4b3a2d1-r7t8y";
let rolledOut = false;

/** The web Deployment after its rollout: the old ReplicaSet's first pod replaced by the new one's. */
function rollOut(w: AppWorkload): AppWorkload {
  if (w.name !== "web") return w;
  return {
    ...w,
    pods: (w.pods ?? []).map((p) => (p.name === OLD_POD ? { ...p, name: NEW_POD, restarts: 0 } : p)),
    containers: w.containers.map((c) => (c.containerId === OLD_POD ? { ...c, containerId: NEW_POD, restarts: 0 } : c)),
  };
}

const rolled = (app: AppModel): AppModel => (app.name === "shop" ? { ...app, workloads: app.workloads.map(rollOut) } : app);

export const handlers: Record<string, Handler> = {
  kube_apps_watch: (a) => {
    if (refused) {
      if (a.namespace === "shop") window.setTimeout(() => (rolledOut = true), ROLLOUT_MS);
      const denied: EngineErrorPayload = { code: "command", message: 'pods is forbidden: User "dev" cannot watch resource "pods" in API group "" in the namespace "shop"', detail: null };
      return Promise.reject(denied);
    }
    const send = sender<KubeAppsWatch>(a.onEvent);
    return job<void>(a.jobId, () => {
      const timers = [window.setTimeout(() => send({ kind: "watching" }), UP_MS)];
      if (rolling && a.namespace === "shop" && !rolledOut) {
        timers.push(
          window.setTimeout(() => {
            rolledOut = true;
            send({ kind: "changed" });
          }, UP_MS + ROLLOUT_MS),
        );
      }
      return () => timers.forEach((t) => window.clearTimeout(t));
    });
  },
};

export const wraps: Record<string, (base: Handler) => Handler> = {
  kube_apps: (base) => (a) => (rolledOut ? Promise.resolve(base(a) as KubeApps | Promise<KubeApps>).then((found) => ({ ...found, apps: found.apps.map(rolled) })) : base(a)),
};
