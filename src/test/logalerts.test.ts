import { describe, expect, it } from "vitest";
import {
  FIRED_RECENTLY_MS,
  firingHref,
  firingSentence,
  followingWords,
  ruleLamp,
  ruleState,
  rulesFor,
  scopeOf,
  watchesWords,
  whenWords,
  type AlertFiring,
  type AlertRuleView,
  type AlertsView,
} from "../lib/logalerts";
import type { QueryScope } from "../lib/logquery";
import { firingNotice } from "../components/logs/LogAlertsListener";

const dev: QueryScope = {
  kind: "devContainer",
  name: "storefront",
  folder: "C:\\Users\\dev\\src\\storefront",
  config: "C:\\Users\\dev\\src\\storefront\\.devcontainer\\devcontainer.json",
  key: "5da946c42726",
};

const firing = (over: Partial<AlertFiring> = {}): AlertFiring => ({
  rule: "r1",
  ruleName: "Checkout errors",
  at: 1_000,
  engine: "docker",
  scope: { kind: "app", name: "shop" },
  container: "shop-api-1",
  containerId: "abc123",
  kind: "atLeast",
  matches: 4,
  minutes: 10,
  query: "level>=error service:api",
  lines: [],
  changes: [],
  ...over,
});

const rule = (over: Partial<AlertRuleView> = {}): AlertRuleView => ({
  id: "r1",
  name: "Checkout errors",
  scope: { kind: "app", name: "shop" },
  query: "level>=error",
  when: { kind: "atLeast", count: 3, minutes: 10 },
  enabled: true,
  createdMs: 0,
  status: { following: ["shop-api-1"], fired: [] },
  ...over,
});

describe("alert rules", () => {
  it("say when they fire in words", () => {
    expect(whenWords({ kind: "atLeast", count: 1, minutes: 1 })).toBe("at least 1 match in 1 minute");
    expect(whenWords({ kind: "atLeast", count: 5, minutes: 10 })).toBe("at least 5 matches in 10 minutes");
    expect(whenWords({ kind: "none", minutes: 5 })).toBe("no match for 5 minutes");
    // A sentence opens with its own message, capitalized in it, since code can't capitalize every language.
    expect(whenWords({ kind: "atLeast", count: 1, minutes: 5 }, true)).toBe("At least 1 match in 5 minutes");
    expect(whenWords({ kind: "none", minutes: 5 }, true)).toBe("No match for 5 minutes");
  });

  it("put a firing in one sentence, with or without where, as the notification reads", () => {
    expect(firingSentence(firing())).toBe("4 lines matched level>=error service:api within 10 minutes on shop-api-1.");
    expect(firingSentence(firing({ kind: "none", matches: 0, minutes: 5, container: undefined }), false)).toBe("No line matched level>=error service:api for 5 minutes.");
    expect(firingNotice(firing({ kind: "none", container: undefined }))).toEqual({ title: "Checkout errors fired on shop", body: "No line matched level>=error service:api for 10 minutes." });
  });

  it("link a firing to the Logs tab it watches, with its query", () => {
    expect(firingHref(firing())).toBe("/apps/shop?tab=logs&q=level%3E%3Derror%20service%3Aapi");
    expect(firingHref(firing({ scope: { kind: "container", name: "web 1" }, containerId: undefined, container: "web 1", query: "x" }))).toBe("/containers/web%201?tab=logs&q=x");
    expect(firingHref(firing({ scope: { kind: "app", name: "k8s/payments/payments" }, query: "MemoryError" }))).toBe("/apps/k8s/payments/payments?tab=logs&q=MemoryError");
    expect(firingHref(firing({ scope: { kind: "pod", name: "ledger" }, query: "x" }))).toBe("/pods/ledger?tab=logs&q=x");
    expect(firingHref(firing({ scope: dev, query: "x" }))).toBe("/apps/devcontainer/5da946c42726?tab=logs&q=x");
  });

  it("name the pod and the container a rule on a Kubernetes app fired on", () => {
    const kube = firing({ scope: { kind: "app", name: "k8s/payments/payments" }, engine: undefined, context: "kind-quayside", container: "worker", containerId: undefined, pod: "worker-6c8d9e7f5-m4n5b", matches: 3, query: "MemoryError" });
    expect(firingSentence(kube)).toBe("3 lines matched MemoryError within 10 minutes on worker in pod worker-6c8d9e7f5-m4n5b.");
    expect(firingNotice(kube).title).toBe("Checkout errors fired on worker in pod worker-6c8d9e7f5-m4n5b");
    expect(firingNotice({ ...kube, kind: "none", container: undefined, pod: undefined }).title).toBe("Checkout errors fired on payments");
    expect(firingSentence(firing({ scope: { kind: "pod", name: "ledger" }, kind: "none", container: undefined }))).toBe("No line matched level>=error service:api for 10 minutes on pod ledger.");
    expect(firingSentence(firing({ scope: dev, kind: "none", container: undefined }))).toBe("No line matched level>=error service:api for 10 minutes on the storefront dev container.");
  });

  it("show a container its own rules and its app's", () => {
    const view: AlertsView = {
      on: true,
      rules: [rule(), rule({ id: "r2", scope: { kind: "container", name: "shop-api-1" } }), rule({ id: "r3", scope: { kind: "container", name: "shop-web-1" } }), rule({ id: "r4", scope: { kind: "app", name: "blog" } })],
    };
    expect(rulesFor(view, { kind: "container", name: "shop-api-1", app: "shop" }).map((r) => r.id)).toEqual(["r1", "r2"]);
    expect(rulesFor(view, { kind: "app", name: "shop" }).map((r) => r.id)).toEqual(["r1"]);
    expect(rulesFor(undefined, { kind: "container", name: "shop-api-1", app: "shop" })).toEqual([]);
  });

  it("show a Kubernetes app, a pod and a dev container the rules on each", () => {
    const view: AlertsView = {
      on: true,
      rules: [
        rule({ id: "kube", scope: { kind: "app", name: "k8s/payments/payments" } }),
        rule({ id: "pod", scope: { kind: "pod", name: "ledger" } }),
        rule({ id: "dev", scope: dev }),
        // Saved on the dev container's container before dev containers had rules of their own.
        rule({ id: "old", scope: { kind: "container", name: "vigorous_hopper" } }),
        // A Compose app named like the pod, and a pod named like the Kubernetes app.
        rule({ id: "app", scope: { kind: "app", name: "ledger" } }),
        rule({ id: "pod2", scope: { kind: "pod", name: "payments" } }),
      ],
    };
    expect(rulesFor(view, { kind: "kube", id: "k8s/payments/payments", name: "payments", context: "kind-quayside" }).map((r) => r.id)).toEqual(["kube"]);
    expect(rulesFor(view, { kind: "pod", name: "ledger" }).map((r) => r.id)).toEqual(["pod"]);
    const target = { kind: "devContainer" as const, name: "storefront", folder: "C:\\Users\\dev\\src\\storefront", config: "C:\\Users\\dev\\src\\storefront\\.devcontainer\\devcontainer.json", key: "5da946c42726" };
    expect(rulesFor(view, { ...target, containers: ["vigorous_hopper"] }).map((r) => r.id)).toEqual(["dev", "old"]);
    expect(rulesFor(view, { ...target, containers: ["eloquent_lovelace"] }).map((r) => r.id), "after Rebuild, the rule on the old container's name stays with that name").toEqual(["dev"]);
    expect(scopeOf({ ...target, containers: [] })).toEqual(dev);
    expect(scopeOf({ kind: "kube", id: "k8s/payments/payments", name: "payments", context: null })).toEqual({ kind: "app", name: "k8s/payments/payments" });
    expect(scopeOf({ kind: "container", name: "shop-api-1", app: "shop" }, true)).toEqual({ kind: "app", name: "shop" });
  });

  it("say what each kind of rule watches and follows", () => {
    expect(watchesWords({ kind: "app", name: "shop" })).toBe("every container in shop");
    expect(watchesWords({ kind: "app", name: "k8s/payments/payments" })).toBe("every container in the pods of payments");
    expect(watchesWords({ kind: "pod", name: "ledger" })).toBe("every container in pod ledger");
    expect(watchesWords(dev)).toBe("the storefront dev container");
    expect(watchesWords({ kind: "container", name: "shop-api-1" })).toBe("shop-api-1");
    const kube = rule({ scope: { kind: "app", name: "k8s/shop/shop" }, status: { following: ["web-1/web", "web-1/metrics", "web-2/web"], fired: [], context: "kind-quayside" } });
    expect(followingWords(kube)).toBe("3 containers in 2 pods");
    expect(followingWords(rule({ status: { following: ["a", "b", "c"], fired: [] } }))).toBe("a, b and c");
  });

  it("tell their state for the lamp", () => {
    const now = 10 * 60 * 60_000;
    expect(ruleState(rule(), false, now)).toBe("off");
    expect(ruleState(rule({ enabled: false }), true, now)).toBe("paused");
    expect(ruleState(rule(), true, now)).toBe("watching");
    expect(ruleState(rule({ status: { following: [], fired: [] } }), true, now)).toBe("waiting");
    expect(ruleState(rule({ status: { following: [], fired: [firing({ at: now - 60_000 })] } }), true, now)).toBe("fired");
    expect(ruleState(rule({ status: { following: ["a"], fired: [firing({ at: now - FIRED_RECENTLY_MS - 1 })] } }), true, now)).toBe("watching");
    const unreachable = rule({ status: { following: [], fired: [firing({ at: now - 60_000 })], problem: "Can't reach the cluster: connection refused" } });
    expect(ruleState(unreachable, true, now)).toBe("problem");
    expect(ruleState({ ...unreachable, enabled: false }, true, now)).toBe("paused");
    expect(ruleLamp("problem")).toMatchObject({ tone: "warn", label: "Can't follow" });
  });
});
