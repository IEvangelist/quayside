import { describe, expect, it } from "vitest";
import type { Endpoint } from "../lib/endpoints";
import { routesFor, routesOfContainer, routesOfEndpoint, setupSteps, setupVerdict, type DomainRoute, type DomainsStatus } from "../lib/localDomains";

const route = (name: string, more: Partial<DomainRoute> = {}): DomainRoute => ({
  name,
  source: "container",
  containerId: "abc",
  container: "shop-web-1",
  app: "shop",
  service: "web",
  containerPort: 80,
  hostPort: 8080,
  upstream: "127.0.0.1:8080",
  url: name.startsWith("*.") ? null : `https://${name}/`,
  ...more,
});

const status = (more: Partial<DomainsStatus> = {}): DomainsStatus => ({
  on: true,
  starting: false,
  os: "windows",
  http: { port: 80, wanted: 80, ipv6: true, skipped: [] },
  https: { port: 443, wanted: 443, ipv6: true, skipped: [] },
  authority: { name: "Quayside local domains 1a2b3c4d", sha256: "AB:CD", createdMs: Date.UTC(2026, 11, 1), notAfterMs: Date.UTC(2036, 11, 1), certificate: "", path: "" },
  authorityProblem: null,
  trusted: true,
  trust: { action: "trust", steps: [], runs: true, asks: null },
  untrust: { action: "untrust", steps: [], runs: true, asks: null },
  redirects: true,
  engine: "docker",
  routes: [route("web.shop.localhost", { source: "service" }), route("shop-web-1.localhost")],
  conflicts: [],
  problems: [],
  forwarded: 0,
  capability: null,
  ...more,
});

const byId = (s: DomainsStatus, check?: Parameters<typeof setupSteps>[1], checking = false) => Object.fromEntries(setupSteps(s, check, checking).map((step) => [step.id, step]));

describe("a container port's names", () => {
  const routes = [
    route("shop-web-1.localhost"),
    route("*.docs.localhost", { source: "label" }),
    route("web.shop.localhost", { source: "service" }),
    route("docs.localhost", { source: "label" }),
    route("api.shop.localhost", { source: "service", containerId: "def", container: "shop-api-1", service: "api" }),
    route("shop-web-1-admin.localhost", { containerPort: 9000 }),
  ];

  it("puts a label's names first, then the app service's, then the container's, and wildcards last", () => {
    expect(routesFor(routes, { id: "abc" }, 80).map((r) => r.name)).toEqual(["docs.localhost", "web.shop.localhost", "shop-web-1.localhost", "*.docs.localhost"]);
  });

  it("finds them by container name when the ID isn't known, and by an app service's container", () => {
    expect(routesFor(routes, { name: "shop-api-1" }, 80).map((r) => r.name)).toEqual(["api.shop.localhost"]);
    const service: Pick<Endpoint, "target"> = { target: { kind: "service", app: "shop", service: "api", containerId: "def", container: "shop-api-1", image: "shop/api", port: 80 } };
    expect(routesOfEndpoint(routes, service).map((r) => r.name)).toEqual(["api.shop.localhost"]);
    const forward: Pick<Endpoint, "target"> = { target: { kind: "forward", id: "f1", context: "kind", namespace: "default", resource: "svc/web", port: 80 } };
    expect(routesOfEndpoint(routes, forward)).toEqual([]);
  });

  it("lists every port's names for a container, and none while local domains are off", () => {
    expect(routesOfContainer(routes, { id: "abc" }).map((r) => r.name)).toContain("shop-web-1-admin.localhost");
    expect(routesFor(undefined, { id: "abc" }, 80)).toEqual([]);
  });
});

describe("the setup checklist", () => {
  it("passes every step once names open over HTTPS without a warning", () => {
    const steps = byId(status(), { name: "web.shop.localhost", url: "https://web.shop.localhost/", status: 200, title: "Shop", ms: 4, trusted: true, error: null });
    expect(Object.values(steps).map((s) => s.status)).toEqual(["pass", "pass", "pass", "pass"]);
    expect(steps.listen.summary).toBe("HTTP on port 80 and HTTPS on port 443, at 127.0.0.1 and ::1");
    expect(steps.open.summary).toBe("web.shop.localhost answered HTTP 200: Shop");
    expect(setupVerdict(status())).toEqual({ tone: "ok", title: "Names open over HTTPS without a warning", body: "Plain HTTP redirects to HTTPS." });
  });

  it("says which ports it took instead and why, when another program holds 80 or 443", () => {
    const s = status({ https: { port: 8443, wanted: 443, ipv6: true, skipped: [{ port: 443, taken: "inUse", reason: "vmware-hostd.exe (PID 5120) holds port 443" }] } });
    const { listen } = byId(s);
    expect(listen.status).toBe("warn");
    expect(listen.summary).toBe("HTTP on port 80 and HTTPS on port 8443, at 127.0.0.1 and ::1");
    expect(listen.explanation).toBe("vmware-hostd.exe (PID 5120) holds port 443.");
  });

  it("says 127.0.0.1 alone when this computer has no IPv6 loopback", () => {
    const s = status({ http: { port: 80, wanted: 80, ipv6: false, skipped: [] }, https: { port: 443, wanted: 443, ipv6: false, skipped: [] } });
    expect(byId(s).listen.summary).toBe("HTTP on port 80 and HTTPS on port 443, at 127.0.0.1");
  });

  it("fails when it couldn't listen at all, and gives Linux's command for low ports", () => {
    const right = (port: number) => ({ port, taken: "notAllowed" as const, reason: `Linux lets a program use port ${port} only with the right to (CAP_NET_BIND_SERVICE)` });
    const s = status({
      os: "linux",
      http: { port: null, wanted: 80, ipv6: false, skipped: [right(80), { port: 8080, taken: "inUse", reason: "docker-proxy (PID 2211) holds port 8080" }] },
      https: { port: null, wanted: 443, ipv6: false, skipped: [right(443), { port: 8443, taken: "inUse", reason: "java (PID 77) holds port 8443" }] },
      capability: "sudo setcap cap_net_bind_service=+ep '/usr/bin/quayside'",
    });
    const { listen } = byId(s);
    expect(listen.status).toBe("fail");
    expect(listen.explanation).toContain("docker-proxy (PID 2211) holds port 8080");
    expect(listen.explanation).toContain("Give it to Quayside with this command");
    // The low ports Linux refused read as one sentence, not one per port.
    expect(listen.explanation).not.toContain("port 80 only");
    expect(listen.evidence).toEqual([{ command: "sudo setcap cap_net_bind_service=+ep '/usr/bin/quayside'", output: "" }]);
    expect(setupVerdict(s).tone).toBe("danger");
  });

  it("says names open over HTTPS with a warning when only HTTPS listens and this computer doesn't trust the authority yet", () => {
    const s = status({ os: "linux", trusted: false, http: { port: null, wanted: 80, ipv6: true, skipped: [{ port: 80, taken: "notAllowed", reason: "Linux says no" }] } });
    expect(setupVerdict(s)).toMatchObject({ tone: "warn", title: "Names open over HTTPS with a warning" });
    expect(setupVerdict(status({ trusted: false })).title).toBe("Names open over HTTP");
  });

  it("shows the credential store's error when there's no certificate authority, and waits to trust one", () => {
    const s = status({ authority: null, authorityProblem: "Quayside couldn't keep the certificate authority's key in the credential store: Access is denied. (os error 5)", trusted: false, https: { port: null, wanted: 443, ipv6: false, skipped: [] } });
    const steps = byId(s);
    expect(steps.listen.status).toBe("pass");
    expect(steps.authority.status).toBe("fail");
    expect(steps.authority.explanation).toContain("Access is denied");
    expect(steps.trust.status).toBe("skipped");
    expect(setupVerdict(s)).toMatchObject({ tone: "warn", title: "Names open over HTTP" });
  });

  it("lists Linux's commands to trust it, since Quayside can't change those stores", () => {
    const s = status({
      os: "linux",
      trusted: false,
      trust: { action: "trust", runs: false, asks: null, steps: [{ kind: "show", what: "Trust it system-wide", command: "sudo update-ca-certificates", admin: true }] },
    });
    const { trust } = byId(s);
    expect(trust.status).toBe("warn");
    expect(trust.explanation).toContain("Run these in a terminal");
    expect(trust.evidence).toEqual([{ command: "# Trust it system-wide\nsudo update-ca-certificates", output: "" }]);
  });

  it("warns when a name answers over HTTPS this computer doesn't trust yet, and fails when it doesn't answer", () => {
    const s = status({ trusted: false });
    const answered = byId(s, { name: "web.shop.localhost", url: "https://web.shop.localhost/", status: 200, title: null, ms: 4, trusted: false, error: null });
    expect(answered.open.status).toBe("warn");
    expect(answered.open.summary).toContain("Browsers warn about its certificate");
    const silent = byId(s, { name: "web.shop.localhost", url: "https://web.shop.localhost/", status: null, title: null, ms: 10_000, trusted: false, error: "Nothing answered within 10 seconds." });
    expect(silent.open).toMatchObject({ status: "fail", summary: "web.shop.localhost didn't answer", explanation: "Nothing answered within 10 seconds." });
    expect(byId(s, null, true).open).toMatchObject({ status: "running", summary: "Opening web.shop.localhost…" });
  });

  it("explains names waiting for a remote engine's ports to be forwarded, and a world with no names", () => {
    const waiting = status({ routes: [], waiting: [{ name: "web.shop.localhost", containerId: "abc", container: "shop-web-1", app: "shop", service: "web", containerPort: 80 }] });
    expect(byId(waiting).open).toMatchObject({ status: "skipped", summary: "Names wait for their container's port to be forwarded to this computer." });
    expect(setupVerdict(waiting).title).toBe("Names open over HTTPS without a warning");
    expect(byId(status({ routes: [] })).open.summary).toBe("No container has a name yet. One that publishes a web port gets one.");
  });
});
