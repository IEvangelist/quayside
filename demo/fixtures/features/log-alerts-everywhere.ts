/**
 * Alert rules on every log (docs/specs/log-alerts-everywhere.md): rules on Kubernetes apps, Podman
 * pods and dev containers, beside the containers' and Compose apps' rules. The rules live in
 * w2-log-queries.ts, which answers the log_alert_* commands; this file says what each new kind of
 * rule follows (from the demo's cluster, pods and dev containers), seeds its scenarios' rules and
 * makes a new rule fire, as the backend's runner would on the logs in front of it.
 */
import type { DevContainerApp } from "../../../src/lib/devcontainers";
import type { AlertFiring, AlertRule } from "../../../src/lib/logalerts";
import type { Pod } from "../../../src/lib/podman";
import { kubeApps, kubeStatus } from "../kube";
import { demoEngine } from "../params";
import { internals, type Handler } from "../plumbing";
import { containerId, scenario } from "../world";
import { handlers as devHandlers, seedDevContainers } from "./w2-devcontainers";
import { alertSavedHooks, alertStatusHooks, fireAlert, seedAlertRules, type DemoRule } from "./w2-log-queries";
import { handlers as podHandlers } from "./w2-podman-extras";

const ID = "log-alerts-everywhere";

export const scenarios = {
  [`${ID}-kube`]: "Log alert rules on: payments, a Kubernetes app, has a rule that fired 3 minutes ago on its crash-looping worker, following its pods on kind-quayside",
  [`${ID}-kube-fired`]: "Log alert rules on: a rule saved on the payments Kubernetes app fires a moment later on its crash-looping worker",
  [`${ID}-kube-unreachable`]: "Log alert rules on: payments has a rule, and the cluster can't be reached",
  [`${ID}-pod-fired`]: "Log alert rules on Podman (?engine=podman): a rule saved on a pod fires a moment later on one of its containers",
  [`${ID}-dev`]: "Log alert rules on, with the dev containers: storefront has a rule that follows its container, and the new one after Rebuild",
  [`${ID}-dev-fired`]: "Log alert rules on, with the dev containers: a rule saved on a dev container fires a moment later on its container",
};

const is = (name: string) => scenario === `${ID}-${name}`;
const mine = scenario.startsWith(`${ID}-`);

const PAYMENTS = "k8s/payments/payments";
const WORKER_POD = "worker-6c8d9e7f5-m4n5b";
const UNREACHABLE =
  "Can't reach the cluster: Unable to connect to the server: dial tcp 127.0.0.1:43521: connectex: No connection could be made because the target machine actively refused it.";
const NO_CONTEXT = "Choose a Kubernetes context on the Apps page first.";

if (is("dev") || is("dev-fired")) seedDevContainers();

// ───────────── What each kind follows ─────────────

/** A Kubernetes app's running containers, as `pod/container`, the way the backend lists what it follows. */
function kubeFollowing(id: string, context: string): string[] {
  const app = kubeApps(context, null).apps.find((a) => a.kube?.id === id);
  if (!app) return [];
  return app.workloads.flatMap((w) =>
    (w.pods ?? []).flatMap((p) => w.containers.filter((c) => c.role !== "init" && (c.state === "running" || c.state === "restarting")).map((c) => `${p.name}/${c.containerName ?? c.name}`)),
  );
}

async function pods(): Promise<Pod[]> {
  return ((await podHandlers.podman_pods({ engine: "podman" })) as Pod[] | undefined) ?? [];
}

async function devContainers(): Promise<DevContainerApp[]> {
  return ((await devHandlers.devcontainers_list({ engine: demoEngine ?? "wslc" })) as DevContainerApp[] | undefined) ?? [];
}

/** A dev container's running containers, by name: whichever its last rebuild made. */
async function devRunning(key: string): Promise<{ name: string; id: string }[]> {
  const dev = (await devContainers()).find((d) => d.devcontainer.key === key);
  return (dev?.workloads ?? []).flatMap((w) => w.containers).flatMap((c) => (c.state === "running" && c.containerName && c.containerId ? [{ name: c.containerName, id: c.containerId }] : []));
}

alertStatusHooks.push(async (rule) => {
  const s = rule.scope;
  if (s.kind === "app" && s.name.startsWith("k8s/")) {
    const context = kubeStatus().context;
    if (!context) return { following: [], problem: NO_CONTEXT };
    if (is("kube-unreachable")) return { following: [], problem: UNREACHABLE, context };
    return { following: kubeFollowing(s.name, context), context };
  }
  if (s.kind === "pod") {
    const pod = (await pods()).find((p) => p.name === s.name);
    return { following: (pod?.members ?? []).filter((m) => !m.infra && m.state === "running").map((m) => m.name) };
  }
  if (s.kind === "devContainer") return { following: (await devRunning(s.key)).map((c) => c.name) };
  return null;
});

// ───────────── Firing ─────────────

const base = (rule: AlertRule, at: number): AlertFiring => ({
  rule: rule.id,
  ruleName: rule.name,
  at,
  scope: rule.scope,
  kind: rule.when.kind,
  matches: rule.when.kind === "atLeast" ? rule.when.count : 0,
  minutes: rule.when.minutes,
  query: rule.query,
  lines: [],
  changes: [],
});

/** What a new rule of each kind fires on: the worker's out-of-memory crash, a ledger error, a failed compile. */
async function firingFor(rule: AlertRule, at: number): Promise<AlertFiring | null> {
  const f = base(rule, at);
  const quiet = rule.when.kind === "none";
  const s = rule.scope;
  if (s.kind === "app" && s.name === PAYMENTS) {
    return {
      ...f,
      context: kubeStatus().context ?? undefined,
      ...(quiet ? {} : { container: "worker", pod: WORKER_POD }),
      lines: quiet ? [] : ["Traceback (most recent call last):", "    model = load_model(MODEL_PATH)", "MemoryError"],
    };
  }
  if (s.kind === "pod") {
    return {
      ...f,
      engine: "podman",
      ...(quiet ? {} : { container: "ledger-api", containerId: containerId("ledger-api") }),
      lines: quiet ? [] : ['{"level":"error","msg":"posting failed","account":"4410","err":"deadlock detected"}'],
    };
  }
  if (s.kind === "devContainer") {
    const running = (await devRunning(s.key))[0];
    return {
      ...f,
      engine: demoEngine ?? "wslc",
      ...(quiet || !running ? {} : { container: running.name, containerId: running.id }),
      lines: quiet ? [] : ["ERROR in ./src/pages/checkout.tsx", "Module not found: Error: Can't resolve './cart'"],
    };
  }
  return null;
}

alertSavedHooks.push((rule) => {
  const s = rule.scope;
  const fires = (is("kube-fired") && s.kind === "app" && s.name === PAYMENTS) || (is("pod-fired") && s.kind === "pod") || (is("dev-fired") && s.kind === "devContainer");
  if (!fires || !rule.enabled) return;
  window.setTimeout(() => void firingFor(rule, Date.now()).then((f) => f && fireAlert(f)), 1_500);
});

// ───────────── The scenarios' rules ─────────────

const workerCrash = (fired: AlertFiring[]): DemoRule => ({
  id: "r-worker-crash",
  name: "Worker crash",
  scope: { kind: "app", name: PAYMENTS },
  query: "MemoryError OR OOMKilled",
  when: { kind: "atLeast", count: 3, minutes: 10 },
  webhook: { host: "hooks.slack.com", lines: true },
  enabled: true,
  createdMs: Date.now() - 2 * 86_400_000,
  fired,
  delivery: { at: Date.now() - 3 * 60_000 + 280, ok: true, status: 200, tookMs: 191 },
});

if (is("kube") || is("kube-unreachable")) {
  const at = Date.now() - (is("kube") ? 3 : 42) * 60_000;
  const rule = workerCrash([]);
  const firing: AlertFiring = {
    ...base(rule, at),
    context: "kind-quayside",
    container: "worker",
    pod: WORKER_POD,
    lines: ["Loading the fraud model (1.2 GB)…", "MemoryError", "MemoryError"],
  };
  seedAlertRules([{ ...rule, fired: [firing] }]);
}

if (is("dev")) {
  void devContainers().then((list) => {
    const storefront = list.find((d) => d.name === "storefront");
    if (!storefront) return;
    const info = storefront.devcontainer;
    seedAlertRules([
      {
        id: "r-dev-errors",
        name: "Dev server errors",
        scope: { kind: "devContainer", name: storefront.name, folder: info.folder, config: info.configFile, key: info.key },
        query: "level>=error",
        when: { kind: "atLeast", count: 1, minutes: 5 },
        enabled: true,
        createdMs: Date.now() - 86_400_000,
        fired: [],
      },
    ]);
  });
}

/**
 * Rebuild makes a new container; the backend stops following the old one and follows the new one,
 * and tells the window, which reads the rules again.
 */
export const wraps: Record<string, (base: Handler) => Handler> = {
  devcontainer_job: (run) => (a) => {
    const result = run(a);
    if (!mine) return result;
    return Promise.resolve(result).then((value) => {
      void internals().invoke("plugin:event|emit", { event: "log-alerts://changed", payload: null });
      return value;
    });
  },
};
