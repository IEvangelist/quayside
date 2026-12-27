import { describe, expect, it } from "vitest";
import { proxyHint } from "../components/NetworkSettings";
import { expiry, formatFingerprint, joinNames, missingField, routeSentence, sameSettings, type CertificateInfo, type NetworkSettings, type NetworkStatus } from "../lib/network";

const DAY = 24 * 60 * 60 * 1000;
const now = Date.UTC(2026, 11, 27, 12);

const settings = (change: Partial<NetworkSettings> = {}): NetworkSettings => ({ mode: "system", httpProxy: "", httpsProxy: "", bypass: "", pacUrl: "", username: "", ...change });

const cert = (notBeforeMs: number, notAfterMs: number): CertificateInfo => ({ fingerprint: "ab".repeat(32), subject: "Contoso Root", issuer: "Contoso Root", notBeforeMs, notAfterMs, selfSigned: true });

describe("network settings", () => {
  it("groups the usual addresses by how they connect", () => {
    const routes = [
      { id: "hub", label: "Docker Hub", host: "registry-1.docker.io", proxy: "proxy:8080" },
      { id: "ghcr", label: "GitHub Container Registry", host: "ghcr.io", proxy: "proxy:8080" },
      { id: "updates", label: "Quayside updates", host: "github.com", proxy: null },
    ];
    expect(routeSentence(routes)).toBe("Docker Hub and GitHub Container Registry connect through proxy:8080. Quayside updates connects directly.");
    expect(routeSentence(routes.map((r) => ({ ...r, proxy: null })))).toBe("Docker Hub, GitHub Container Registry and Quayside updates connect directly.");
    expect(joinNames([])).toBe("");
  });

  it("gives every certificate date a lamp and a word", () => {
    expect(expiry(cert(now - DAY, now - 1), now)).toMatchObject({ tone: "danger", label: "Expired" });
    expect(expiry(cert(now + DAY, now + 400 * DAY), now)).toMatchObject({ tone: "warn", label: "Not yet valid" });
    expect(expiry(cert(now - DAY, now + 12 * DAY + 1000), now)).toMatchObject({ tone: "warn", label: "Expires soon", detail: "Expires in 12 days" });
    expect(expiry(cert(now - DAY, now + 1000), now)).toMatchObject({ detail: "Expires today" });
    expect(expiry(cert(now - DAY, now + 400 * DAY), now)).toMatchObject({ tone: "ok", label: "Valid" });
  });

  it("writes fingerprints the way certificate viewers do", () => {
    expect(formatFingerprint("88f6af03", 2)).toBe("88:F6…");
    expect(formatFingerprint("88f6af03")).toBe("88:F6:AF:03");
  });

  it("asks for what a mode needs before saving, and ignores stray spaces", () => {
    expect(missingField(settings({ mode: "manual" }))).toMatch(/proxy address/);
    expect(missingField(settings({ mode: "manual", httpsProxy: "p:1" }))).toBeNull();
    expect(missingField(settings({ mode: "pac" }))).toMatch(/script/);
    expect(missingField(settings({ mode: "off" }))).toBeNull();
    expect(sameSettings(settings({ httpProxy: " p:1 " }), settings({ httpProxy: "p:1" }))).toBe(true);
    expect(sameSettings(settings({ mode: "manual" }), settings())).toBe(false);
  });

  it("says what System follows, on each platform", () => {
    const status = { system: { source: "Windows proxy settings", pac: true, pacReason: null, variables: [] } } as unknown as NetworkStatus;
    expect(proxyHint(status, "system")).toBe("Follows Windows proxy settings, including automatic detection and auto-config scripts.");
    const linux = { system: { source: "your desktop's proxy settings", pac: false, pacReason: "", variables: [] } } as unknown as NetworkStatus;
    expect(proxyHint(linux, "system")).toMatch(/aren't supported on Linux/);
    const variables = { system: { source: "", pac: true, pacReason: null, variables: ["HTTPS_PROXY", "NO_PROXY"] } } as unknown as NetworkStatus;
    expect(proxyHint(variables, "system")).toBe("HTTPS_PROXY and NO_PROXY are set, so Quayside follows them.");
  });
});
