import { describe, expect, it } from "vitest";
import type { KubeClusterStatus, KubeReach, KubeReachKind, KubeStatus } from "../lib/api";
import { t } from "../lib/i18n";
import { addressOf, canStart, reachOf, reachText, serverOf } from "../lib/kubeRecovery";

const reach = (kind: KubeReachKind, address: string | null = null, host: string | null = null): KubeReach => ({ kind, address, host });

describe("what kubectl's error means", () => {
  it("says the maintainer's refused connection in a sentence, with the address kubectl tried", () => {
    expect(reachText(t, reach("refused", "127.0.0.1:6443"), "kind-dev", null)).toEqual({
      title: "Nothing answers at 127.0.0.1:6443",
      body: "The cluster may be stopped, or this context points at an old address.",
    });
  });

  it("gives every kind its own sentence", () => {
    const kinds: KubeReachKind[] = ["refused", "timeout", "noRoute", "certificate", "credentials", "dns", "closed"];
    const said = kinds.map((k) => reachText(t, reach(k, "10.0.0.5:6443", "prod.example.com"), "prod", null));
    expect(new Set(said.map((s) => s.title)).size).toBe(kinds.length);
    expect(new Set(said.map((s) => s.body)).size).toBe(kinds.length);
    expect(said[1].title).toBe("10.0.0.5:6443 didn't answer in time");
    expect(said[3].body).toContain("needs the new certificate authority");
    expect(said[4].title).toBe("The cluster refused prod's credentials");
    expect(said[5].title).toBe("prod.example.com doesn't resolve to an address");
  });

  it("falls back to where the context points, then to the context's name", () => {
    expect(reachText(t, reach("timeout"), "prod", "prod.k8s.example.com:443").title).toBe("prod.k8s.example.com:443 didn't answer in time");
    expect(reachText(t, reach("refused"), "prod", null).title).toBe("Nothing answers at prod's address");
    expect(reachText(t, reach("dns"), "prod", null).title).toBe("prod's cluster name doesn't resolve to an address");
  });

  it("reads the reach off the backend's error only when it couldn't reach the cluster", () => {
    expect(reachOf({ code: "unreachable", message: "Nothing answers…", detail: null, reach: reach("refused") })).toEqual(reach("refused"));
    expect(reachOf({ code: "command", message: "pods is forbidden", detail: null })).toBeNull();
    expect(reachOf(null)).toBeNull();
    expect(reachOf(new Error("boom"))).toBeNull();
  });

  it("takes the address from a context's server", () => {
    expect(addressOf("https://127.0.0.1:6443")).toBe("127.0.0.1:6443");
    expect(addressOf("https://prod.k8s.example.com")).toBe("prod.k8s.example.com:443");
    expect(addressOf("http://localhost")).toBe("localhost:80");
    expect(addressOf("not a url")).toBeNull();
    expect(addressOf(null)).toBeNull();
    const status = { contexts: [{ name: "quayside", cluster: "quayside", server: "https://127.0.0.1:16443", namespace: null }] } as KubeStatus;
    expect(serverOf(status, "quayside")).toBe("127.0.0.1:16443");
    expect(serverOf(status, "gone")).toBeNull();
  });
});

describe("whether Quayside's cluster can start as it is", () => {
  const s = (state: KubeClusterStatus["state"], damage: KubeClusterStatus["damage"] = null) => ({ state, damage });
  it("starts a stopped or failed cluster, and one whose network a prune took", () => {
    expect(canStart(s("stopped"))).toBe(true);
    expect(canStart(s("failed"))).toBe(true);
    expect(canStart(s("stopped", { kind: "network", network: "k3d-quayside" }))).toBe(true);
  });
  it("doesn't start one that runs, or one missing parts or its distro", () => {
    expect(canStart(s("running"))).toBe(false);
    expect(canStart(s("starting"))).toBe(false);
    expect(canStart(s("failed", { kind: "parts", containers: ["k3d-quayside-server-0"], volumes: [] }))).toBe(false);
    expect(canStart(s("notInstalled", { kind: "unregistered", distro: "quayside-k3s" }))).toBe(false);
  });
});
