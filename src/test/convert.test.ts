import { describe, expect, it } from "vitest";
import blogSample from "../../samples/compose/blog/docker-compose.yml?raw";
import shopSample from "../../samples/compose/shop/compose.yaml?raw";
import { BLOG_COMPOSE, SHOP_COMPOSE } from "../../demo/fixtures/world";
import type { KubeClusterStatus, KubeStatus } from "../lib/api";
import { defaultTarget, deployTargets, namespaceProblem, reportSummary } from "../lib/convert";

const status = (over: Partial<KubeStatus> = {}): KubeStatus => ({
  kubectl: "kubectl",
  version: "v1.37.0",
  contexts: [
    { name: "kind-dev", cluster: "kind-dev", server: "https://127.0.0.1:43521", namespace: null },
    { name: "quayside", cluster: "quayside", server: "https://127.0.0.1:6443", namespace: null },
  ],
  current: "kind-dev",
  context: null,
  namespace: null,
  problem: null,
  ...over,
});

const cluster = (state: KubeClusterStatus["state"]): KubeClusterStatus =>
  ({ support: "available", state, kind: "wsl", kubectl: "kubectl", context: "quayside" }) as KubeClusterStatus;

describe("where an app can be deployed", () => {
  it("lists Quayside's cluster once, before your kubeconfig's contexts", () => {
    const targets = deployTargets(status(), cluster("running"));
    expect(targets.map((t) => [t.id, t.label, t.own])).toEqual([
      ["quayside", "Quayside's cluster", true],
      ["kind-dev", "kind-dev", false],
    ]);
    expect(defaultTarget(targets, status())?.id).toBe("quayside");
  });

  it("starts with the context the Apps page shows while Quayside's cluster can't take a deploy", () => {
    const targets = deployTargets(status({ context: "kind-dev" }), cluster("stopped"));
    expect(targets[0].blocked).toBe("Quayside's cluster isn't running. Start it first.");
    expect(defaultTarget(targets, status({ context: "kind-dev" }))?.id).toBe("kind-dev");
  });

  it("says why nothing can deploy without kubectl, and has nothing to start with without a cluster", () => {
    const none = status({ kubectl: null, contexts: [], current: null, problem: "kubectl isn't on PATH." });
    expect(deployTargets(none, cluster("notInstalled"))).toEqual([]);
    expect(defaultTarget([], none)).toBeNull();
    const [other] = deployTargets(status({ kubectl: null, problem: "kubectl isn't on PATH." }), undefined);
    expect(other.blocked).toBe("kubectl isn't on PATH.");
  });
});

describe("a namespace", () => {
  it("takes a DNS label and says what's wrong with anything else", () => {
    expect(namespaceProblem("shop-staging")).toBeNull();
    expect(namespaceProblem("")).toBe("Enter a namespace.");
    expect(namespaceProblem("Shop")).toMatch(/^Lowercase letters/);
    expect(namespaceProblem("-shop")).toMatch(/^Lowercase letters/);
    expect(namespaceProblem("a".repeat(64))).toBe("Up to 63 characters.");
  });
});

describe("the report's summary", () => {
  it("names what's most pressing first and leaves out what's zero", () => {
    expect(reportSummary({ objects: 17, check: 1, changed: 12, leftOut: 1, kept: 0 })).toBe("1 to check, 12 that change, 1 left out");
    expect(reportSummary({ objects: 3, check: 0, changed: 0, leftOut: 0, kept: 0 })).toBe("Nothing changes meaning");
  });
});

describe("the demo's apps", () => {
  // The converter's goldens and its live test use the samples; the demo shows them as apps, so
  // what Preview for Kubernetes shows in the demo is what the converter makes of the real file.
  it("are the Compose samples", () => {
    expect(SHOP_COMPOSE).toBe(shopSample.replace(/\r\n/g, "\n"));
    expect(BLOG_COMPOSE).toBe(blogSample.replace(/\r\n/g, "\n"));
  });
});
