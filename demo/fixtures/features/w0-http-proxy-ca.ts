/**
 * Settings > Network (docs/specs/w0-http-proxy-ca.md): the proxy, its sign-in, the connection test,
 * HTTPS inspection and added certificates, answered from memory so saving, signing in and adding or
 * removing certificates all work in the demo.
 */
import type { CertificateInfo, Inspection, NetworkSettings, NetworkStatus, TestReport, TestStep } from "../../../src/lib/network";
import { job, sender, type Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";

export const scenarios = {
  "w0-http-proxy-ca-manual": "A manual proxy with a sign-in and two added certificates.",
  "w0-http-proxy-ca-intercepted":
    "The system's proxy, and a network that inspects HTTPS with a root this computer doesn't trust; the test fails at Docker Hub and offers the certificate.",
  "w0-http-proxy-ca-ntlm": "A proxy that only offers Windows sign-in.",
  "w0-http-proxy-ca-locked": "A manual proxy set and locked by the organization's policy.",
};

const DAY = 24 * 60 * 60 * 1000;
const PROXY = "proxy.contoso.com:8080";
const id = "w0-http-proxy-ca";
const is = (name: string) => scenario === `${id}-${name}`;
/** w1-proxy-engines' scenarios start from this feature's manual proxy, sign-in and certificates. */
const engines = scenario.startsWith("w1-proxy-engines-");

const contosoRoot: CertificateInfo = {
  fingerprint: "88f6af03a968e5825d41ed496aced8e877fe454493675d2811cd22b6a6c9da86",
  subject: "Contoso TLS Inspection Root",
  issuer: "Contoso TLS Inspection Root",
  notBeforeMs: Date.now() - 400 * DAY,
  notAfterMs: Date.now() + 3250 * DAY,
  selfSigned: true,
};

const buildCa: CertificateInfo = {
  fingerprint: "3c1d0e5f7a2b9c8d4e6f1a0b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f",
  subject: "Contoso Build Mirror CA",
  issuer: "Contoso Enterprise Root",
  notBeforeMs: Date.now() - 700 * DAY,
  notAfterMs: Date.now() + 12 * DAY,
  selfSigned: false,
};

const manual = is("manual") || is("ntlm") || is("locked") || engines;

let settings: NetworkSettings = {
  mode: manual ? "manual" : "system",
  httpProxy: manual ? `http://${PROXY}` : "",
  httpsProxy: "",
  bypass: manual ? ".contoso.com, 10.0.0.0/8, <local>" : "",
  pacUrl: "",
  username: is("manual") || engines ? "build-agent" : "",
};
let signedIn = is("manual") || engines;
let certificates: CertificateInfo[] = is("manual") || engines ? [contosoRoot, buildCa] : [];
let addedCount = 0;
const locked = is("locked");

/** Where the usual addresses go under the current settings. */
function proxied(): boolean {
  if (settings.mode === "off") return false;
  if (settings.mode === "manual") return !!(settings.httpProxy || settings.httpsProxy);
  return is("intercepted") || settings.mode === "pac";
}

function status(): NetworkStatus {
  const via = proxied() ? (settings.mode === "manual" ? (settings.httpsProxy || settings.httpProxy).replace(/^https?:\/\//, "").replace(/\/$/, "") : PROXY) : null;
  return {
    settings: { ...settings },
    locks: { mode: locked, httpProxy: locked, httpsProxy: false, bypass: false, pacUrl: false },
    system: {
      source: onMac ? "macOS network settings" : onLinux ? "your desktop's proxy settings" : "Windows proxy settings",
      pac: !onLinux,
      pacReason: onLinux ? "Quayside can't run proxy auto-config scripts on Linux yet. Choose Manual and enter the proxy's address." : null,
      variables: [],
    },
    signedIn,
    credentialStore: true,
    routes: [
      { id: "hub", label: "Docker Hub", host: "registry-1.docker.io", proxy: via },
      { id: "ghcr", label: "GitHub Container Registry", host: "ghcr.io", proxy: via },
      { id: "updates", label: "Quayside updates", host: "github.com", proxy: via },
    ],
    notes: [],
    certificates: certificates.map((c) => ({ ...c })),
    bundle: certificates.length ? (onLinux ? "/home/dev/.quayside/ca-bundle.pem" : onMac ? "/Users/dev/.quayside/ca-bundle.pem" : "C:\\Users\\dev\\.quayside\\ca-bundle.pem") : null,
    tools: ["docker", "kubectl", "helm", "trivy", "grype", "syft", "cosign"],
  };
}

function inspection(): Inspection {
  const trusted = certificates.some((c) => c.fingerprint === contosoRoot.fingerprint);
  if (!is("intercepted") && !is("manual")) return { host: "registry-1.docker.io", state: "public", issuer: null, certificate: null, added: false, detail: null, checkedMs: Date.now() };
  return {
    host: "registry-1.docker.io",
    state: trusted || is("manual") ? "trusted" : "untrusted",
    issuer: contosoRoot.subject,
    certificate: { ...contosoRoot },
    added: trusted,
    detail: null,
    checkedMs: Date.now(),
  };
}

const step = (stepId: string, title: string): TestStep => ({ id: stepId, title, status: "pending", summary: "", detail: null, elapsedMs: null });

/** The test as a timeline: find the proxy, then connect to three addresses, then the verdict. */
function test(args: Record<string, unknown>) {
  const tested: NetworkSettings = (args.settings as NetworkSettings | null) ?? settings;
  const send = sender<TestReport>(args.onReport);
  const via = tested.mode === "off" ? null : tested.mode === "manual" ? (tested.httpsProxy || tested.httpProxy).replace(/^https?:\/\//, "").replace(/\/$/, "") || null : proxied() ? PROXY : null;
  const how = via ? `through ${via}` : "directly";
  const report: TestReport = {
    draft: !!args.settings,
    mode: tested.mode,
    startedMs: Date.now(),
    steps: [step("resolve", "Find the proxy"), step("hub", "Docker Hub"), step("ghcr", "GitHub Container Registry"), step("updates", "Quayside updates")],
    verdict: null,
  };
  const untrusted = is("intercepted") && !certificates.some((c) => c.fingerprint === contosoRoot.fingerprint);
  const ntlm = is("ntlm") && tested.mode !== "off";
  const answer = (i: number, ms: number) => {
    const s = report.steps[i];
    s.elapsedMs = ms;
    if (ntlm) {
      s.status = "fail";
      s.summary = `The proxy at ${via} asks for Windows sign-in (NTLM or Kerberos), which Quayside's own connections can't do.`;
    } else if (untrusted && i === 1) {
      s.status = "fail";
      s.summary = "registry-1.docker.io's certificate was signed by an authority this computer doesn't trust.";
      s.detail = "Your network may inspect HTTPS. Add the certificate it signs with, and Quayside and the tools it runs will trust it.";
    } else {
      s.status = "pass";
      s.summary = `Answered in ${ms} ms, ${how}`;
    }
  };
  const tick = (change: () => void) => {
    change();
    send(JSON.parse(JSON.stringify(report)) as TestReport);
  };
  return job<TestReport>(args.jobId as string | undefined, (resolve) => {
    const timers = [
      window.setTimeout(() => tick(() => (report.steps[0].status = "running")), 50),
      window.setTimeout(
        () =>
          tick(() => {
            const first = report.steps[0];
            first.status = "pass";
            first.elapsedMs = via && tested.mode !== "manual" ? 41 : 1;
            first.summary = via
              ? `Docker Hub, GitHub Container Registry and Quayside updates connect ${how}${tested.mode === "manual" ? " (Manual)" : tested.mode === "pac" ? " (from the auto-config script)" : ""}.`
              : `Docker Hub, GitHub Container Registry and Quayside updates connect directly${tested.mode === "off" ? " (no proxy)" : ""}.`;
            for (const s of report.steps.slice(1)) s.status = "running";
          }),
        450,
      ),
      window.setTimeout(() => tick(() => answer(2, 186)), 900),
      window.setTimeout(() => tick(() => answer(1, 243)), 1150),
      window.setTimeout(() => tick(() => answer(3, 312)), 1400),
      window.setTimeout(() => {
        tick(() => {
          report.verdict = ntlm
            ? {
                status: "fail",
                summary: `The proxy at ${via} asks for Windows sign-in (NTLM or Kerberos), which Quayside's own connections can't do.`,
                fix: "Run a local relay such as Px, which signs in for you, then choose Manual and enter the relay's address, such as http://127.0.0.1:3128.",
                action: "useRelay",
                inspection: null,
              }
            : untrusted
              ? {
                  status: "fail",
                  summary: "registry-1.docker.io's certificate was signed by an authority this computer doesn't trust.",
                  fix: "Your network may inspect HTTPS. Add the certificate it signs with, and Quayside and the tools it runs will trust it.",
                  action: "trustCertificate",
                  inspection: inspection(),
                }
              : { status: "pass", summary: "Quayside reaches Docker Hub, GitHub Container Registry and its updates.", fix: null, action: null, inspection: null };
        });
        resolve(JSON.parse(JSON.stringify(report)) as TestReport);
      }, 1600),
    ];
    return () => timers.forEach((t) => window.clearTimeout(t));
  });
}

const fail = (message: string) => Promise.reject({ code: "invalidInput", message, detail: null });

export const handlers: Record<string, Handler> = {
  network_status: () => status(),
  network_save: (args) => {
    const next = args.settings as NetworkSettings;
    if (locked && (next.mode !== settings.mode || next.httpProxy !== settings.httpProxy)) return fail("Your organization sets this, so it can't be changed here.");
    if (next.mode === "manual" && !next.httpProxy.trim() && !next.httpsProxy.trim()) return fail("Enter a proxy address, such as http://proxy.contoso.com:8080.");
    if ([next.httpProxy, next.httpsProxy].some((p) => /^socks/i.test(p.trim()))) return fail("HTTP proxy: SOCKS proxies aren't supported. Use an HTTP proxy.");
    if (next.mode === "pac" && !next.pacUrl.trim()) return fail("Enter the address of the auto-config script, such as http://wpad.contoso.com/wpad.dat.");
    settings = { ...next, username: settings.username };
    return status();
  },
  network_sign_in: (args) => {
    settings = { ...settings, username: String(args.username ?? "").trim() };
    signedIn = true;
    return status();
  },
  network_sign_out: () => {
    settings = { ...settings, username: "" };
    signedIn = false;
    return status();
  },
  network_test: (args) => test(args),
  network_inspect: () => inspection(),
  network_cert_add: (args) => {
    const name = String(args.path ?? "").split(/[\\/]/).pop()?.replace(/\.(pem|crt|cer|der)$/i, "") || "Added Root";
    addedCount += 1;
    certificates = [
      ...certificates,
      { ...contosoRoot, fingerprint: `${addedCount.toString(16).padStart(2, "0")}${contosoRoot.fingerprint.slice(2)}`, subject: name, issuer: name },
    ];
    return status();
  },
  network_cert_trust: (args) => {
    if (args.fingerprint !== contosoRoot.fingerprint) return fail("Check again: that certificate is no longer the one your network shows.");
    if (!certificates.some((c) => c.fingerprint === contosoRoot.fingerprint)) certificates = [...certificates, { ...contosoRoot }];
    return status();
  },
  network_cert_remove: (args) => {
    certificates = certificates.filter((c) => c.fingerprint !== args.fingerprint);
    return status();
  },
};
