import { describe, expect, it } from "vitest";
import { certificatesHint, proxyHint, rowAction, runNote, shortName, shownVariables, stateWord, stoppingSentence, type ContainersNetwork, type EngineNetwork } from "../lib/engineNetwork";

const row = (more: Partial<EngineNetwork>): EngineNetwork => ({
  engine: "docker",
  name: "Docker Engine in Ubuntu-24.04",
  state: "applied",
  summary: "",
  proxy: null,
  certificates: null,
  matches: null,
  changes: [],
  restart: false,
  elsewhere: null,
  notes: [],
  ...more,
});

const view = (more: Partial<ContainersNetwork>): ContainersNetwork => ({
  proxy: false,
  certificates: false,
  locks: { proxy: false, certificates: false },
  variables: [],
  bundle: null,
  added: 0,
  proxyHost: null,
  loopback: false,
  signInLeftOut: false,
  ...more,
});

describe("engine rows", () => {
  it("say what's set elsewhere differently when it differs from Quayside's", () => {
    expect(stateWord(row({ state: "readOnly", matches: true }))).toBe("Set elsewhere");
    expect(stateWord(row({ state: "readOnly", matches: false }))).toBe("Differs");
    expect(stateWord(row({ state: "needsRestart" }))).toBe("Needs restart");
    expect(stateWord(row({ state: "stopped" }))).toBe("Not running");
  });

  it("offer Apply only with something to change, and Restart once written", () => {
    const write = { kind: "write" as const, target: "/etc/quayside/proxy.env", detail: "" };
    expect(rowAction(row({ state: "notApplied", changes: [write] }))).toBe("apply");
    expect(rowAction(row({ state: "notApplied", changes: [] }))).toBeNull();
    expect(rowAction(row({ state: "needsRestart" }))).toBe("restart");
    expect(rowAction(row({ state: "readOnly" }))).toBeNull();
    expect(shortName(row({}))).toBe("Docker Engine");
    expect(shortName(row({ name: "Docker Desktop" }))).toBe("Docker Desktop");
  });

  it("name the containers a restart stops, and count the rest", () => {
    expect(stoppingSentence([])).toBe("No containers are running, so nothing stops.");
    expect(stoppingSentence(["web"])).toBe("Running container web stops; ones with a restart policy start again.");
    expect(stoppingSentence(["web", "api"])).toBe("Running containers web and api stop; ones with a restart policy start again.");
    expect(stoppingSentence(["a", "b", "c", "d", "e"])).toBe("Running containers a, b, c and 2 more stop; ones with a restart policy start again.");
  });
});

describe("container switches", () => {
  const proxyVars = ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "NO_PROXY", "no_proxy"].map((name) => ({ name, value: "http://proxy:8080" }));

  it("say what a new container gets, or nothing when it gets nothing", () => {
    expect(runNote(undefined)).toBeNull();
    expect(runNote(view({}))).toBeNull();
    expect(runNote(view({ variables: proxyVars, proxyHost: "proxy:8080" }))?.title).toBe("Proxy passed in");
    const both = runNote(view({ variables: proxyVars, proxyHost: "proxy:8080", bundle: "C:\\certs\\ca-bundle.crt" }));
    expect(both?.title).toBe("Proxy and certificates passed in");
    expect(both?.detail).toBe("This container gets HTTP_PROXY, HTTPS_PROXY and NO_PROXY for proxy:8080, and the added certificates at /etc/ssl/quayside/ca-bundle.crt, from Settings > Network. Variables you set here win.");
    expect(runNote(view({ bundle: "/certs/ca-bundle.crt" }))?.title).toBe("Certificates passed in");
  });

  it("show each variable once in the manifest", () => {
    expect(shownVariables(view({ variables: proxyVars })).map((v) => v.name)).toEqual(["HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY"]);
  });

  it("explain what's missing and what stays out", () => {
    expect(proxyHint(view({}))).toMatch(/^No proxy is set/);
    const hint = proxyHint(view({ proxyHost: "127.0.0.1:3128", loopback: true, signInLeftOut: true }));
    expect(hint).toContain("for 127.0.0.1:3128, unless they set their own");
    expect(hint).toContain("Your proxy sign-in stays out");
    expect(hint).toContain("containers get it at host.docker.internal, or host.containers.internal on Podman");
    expect(certificatesHint(view({}))).toMatch(/^No certificates are added/);
    expect(certificatesHint(view({ added: 2 }))).toContain("the 2 added certificates");
    expect(certificatesHint(view({ added: 1 }))).toContain("Java's trust store isn't covered");
  });
});
