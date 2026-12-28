import { describe, expect, it } from "vitest";
import { doctorMarkdown, hopHeading, possessive, verdictTitle, type DoctorReport } from "../lib/doctor";
import { doctorHref, imageTarget, isNetworkError, registryTarget, transferReference } from "../lib/doctorLinks";

const report: DoctorReport = {
  engine: "docker",
  source: "api",
  sourceLabel: "api",
  target: "registry-1.docker.io",
  host: "registry-1.docker.io",
  port: 443,
  tls: true,
  url: "https://registry-1.docker.io/",
  helperImage: "busybox:1.37",
  proxy: null,
  hops: [
    { hop: "container", label: "api", status: "warn" },
    { hop: "engine", label: "Docker Engine", status: "pass" },
    { hop: "host", label: "This PC", status: "pass" },
    { hop: "proxy", label: "No proxy", status: "skipped" },
    { hop: "target", label: "registry-1.docker.io", status: "pass" },
  ],
  startedMs: Date.UTC(2026, 11, 28, 9, 30),
  elapsedMs: 6120,
  steps: [
    {
      id: "containerTls",
      hop: "container",
      title: "Check TLS from api",
      status: "warn",
      summary: "TLS 1.3, signed by Contoso TLS Inspection Root, which isn't a public authority",
      explanation: "Something between api and registry-1.docker.io reads HTTPS and signs it again.",
      evidence: [{ command: "docker exec -i quayside-helper-doctor-1 nc registry-1.docker.io 443", output: "0 registry-1.docker.io\n  issued by Contoso TLS Inspection CA 2" }],
      elapsedMs: 212,
    },
    { id: "proxy", hop: "proxy", title: "Find the proxy", status: "skipped", summary: "No proxy: this PC connects to registry-1.docker.io directly", explanation: null, evidence: [], elapsedMs: null },
  ],
  verdict: {
    status: "fail",
    summary: "Your network signs HTTPS for registry-1.docker.io as Contoso TLS Inspection Root, which isn't a public authority.",
    hop: "container",
    fixes: [
      {
        kind: "setDns",
        title: "Turn on WSL's DNS tunneling",
        detail: "With DNS tunneling, WSL asks Windows to look names up.",
        snippet: "[wsl2]\ndnsTunneling=true",
        engine: "docker",
        certificate: null,
        network: null,
        subnet: null,
        avoid: [],
        href: null,
      },
    ],
  },
};

describe("Network Doctor's links", () => {
  it("offers itself for failures the way out explains, and not for a registry's own answers", () => {
    for (const message of [
      "Get \"https://registry-1.docker.io/v2/\": net/http: TLS handshake timeout",
      "dial tcp: lookup registry-1.docker.io on 10.255.255.254:53: no such host",
      "tls: failed to verify certificate: x509: certificate signed by unknown authority",
      "proxyconnect tcp: dial tcp 10.0.0.8:8080: connect: connection refused",
      "Get \"https://ghcr.io/v2/\": context deadline exceeded",
      "read tcp 172.17.0.2:41236->54.236.113.205:443: read: connection reset by peer",
    ]) {
      expect(isNetworkError(message), message).toBe(true);
    }
    for (const message of [
      "manifest unknown: manifest unknown",
      "pull access denied for app, repository does not exist or may require 'docker login'",
      "unauthorized: authentication required",
      "toomanyrequests: You have reached your pull rate limit.",
      "",
      null,
    ]) {
      expect(isNetworkError(message), String(message)).toBe(false);
    }
  });

  it("checks the registry an image comes from, never this computer", () => {
    expect(imageTarget("nginx:1.29")).toBe("registry-1.docker.io");
    expect(imageTarget("library/redis")).toBe("registry-1.docker.io");
    expect(imageTarget("ghcr.io/dotnet/aspire-dashboard:9.5")).toBe("ghcr.io");
    expect(imageTarget("mcr.microsoft.com/dotnet/sdk:10.0")).toBe("mcr.microsoft.com");
    expect(imageTarget("localhost:5000/app:dev")).toBeNull();
    expect(registryTarget("docker.io")).toBe("registry-1.docker.io");
    expect(registryTarget("127.0.0.1:5000")).toBeNull();
  });

  it("reads the image from a pull's or push's job title", () => {
    expect(transferReference("Pull nginx:1.29")).toBe("nginx:1.29");
    expect(transferReference("Push ghcr.io/you/app:1 · asked by Claude")).toBe("ghcr.io/you/app:1");
    expect(transferReference("Build app")).toBeNull();
  });

  it("links to Diagnostics with the target, and starts at once only when asked", () => {
    expect(doctorHref()).toBe("/diagnostics?tab=network");
    expect(doctorHref({ target: "ghcr.io", from: "api", run: true })).toBe("/diagnostics?tab=network&target=ghcr.io&from=api&run=1");
  });
});

describe("Network Doctor's words", () => {
  it("names hops and owners plainly", () => {
    expect(possessive("WSL Containers")).toBe("WSL Containers'");
    expect(possessive("api")).toBe("api's");
    expect(hopHeading("engine", report)).toBe("Where Docker Engine runs");
    expect(hopHeading("proxy", report)).toBe("The proxy");
    expect(hopHeading("proxy", { ...report, hops: report.hops.map((h) => (h.hop === "proxy" ? { ...h, label: "proxy.contoso.com:8080" } : h)) })).toBe("The proxy at proxy.contoso.com:8080");
    expect(hopHeading("container", { ...report, hops: report.hops.map((h) => (h.hop === "container" ? { ...h, label: "New container" } : h)) })).toBe("A new container");
    expect(verdictTitle(report.verdict!)).toBe("The way out is broken: Your network signs HTTPS for registry-1.docker.io as Contoso TLS Inspection Root, which isn't a public authority.");
  });

  it("copies a run as Markdown, grouped by hop, with fixes and evidence", () => {
    const md = doctorMarkdown(report);
    expect(md).toContain("# Network Doctor: api to registry-1.docker.io");
    expect(md).toContain("- Proxy: none");
    expect(md).toContain("**The way out is broken: Your network signs HTTPS");
    expect(md).toContain("- **Turn on WSL's DNS tunneling.** With DNS tunneling");
    expect(md).toContain("  dnsTunneling=true");
    expect(md).toMatch(/## api\n\n- \*\*Check TLS from api\*\*: Warning\. TLS 1\.3, signed by Contoso/);
    expect(md).toContain("  $ docker exec -i quayside-helper-doctor-1 nc registry-1.docker.io 443");
    expect(md).toContain("## The proxy\n\n- **Find the proxy**: Skipped.");
    expect(md).not.toMatch(/\n{3,}/);
  });
});
