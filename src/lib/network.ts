import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { call } from "./api";
import { t } from "./i18n";
import { bindListener } from "./listen";
import { formatLocale } from "./locale";
import { POLICY_EVENT } from "./policy";

/** Network settings: the proxy, its sign-in and added certificates (`src-tauri/src/http`). */

export type ProxyMode = "system" | "manual" | "pac" | "off";

export interface NetworkSettings {
  mode: ProxyMode;
  /** Manual: the proxy for http:// addresses. */
  httpProxy: string;
  /** Manual: the proxy for https:// addresses; empty uses the HTTP proxy. */
  httpsProxy: string;
  /** Manual: hosts, domains and networks that connect directly. */
  bypass: string;
  /** Pac: the auto-config script's address. */
  pacUrl: string;
  /** The proxy sign-in's user name; the password is in the credential store. */
  username: string;
  /** New containers get the proxy (`engineNetwork.ts` reads and changes it). */
  containerProxy?: boolean;
  /** New containers get the added certificates. */
  containerCertificates?: boolean;
}

/** Which values an organization's policy sets and locks. */
export interface NetworkLocks {
  mode: boolean;
  httpProxy: boolean;
  httpsProxy: boolean;
  bypass: boolean;
  pacUrl: boolean;
  containerProxy?: boolean;
  containerCertificates?: boolean;
}

export interface NetworkRoute {
  id: string;
  label: string;
  host: string;
  /** `proxy.contoso.com:8080`, or null when it connects directly. */
  proxy: string | null;
}

export interface NetworkNote {
  atMs: number;
  host: string;
  text: string;
}

export interface CertificateInfo {
  /** SHA-256, lowercase hex. */
  fingerprint: string;
  subject: string;
  issuer: string;
  notBeforeMs: number;
  notAfterMs: number;
  selfSigned: boolean;
  /** From the organization's policy: always trusted, and it can't be removed here. */
  managed?: boolean;
}

export interface NetworkStatus {
  settings: NetworkSettings;
  locks: NetworkLocks;
  system: { source: string; pac: boolean; pacReason: string | null; variables: string[] };
  signedIn: boolean;
  credentialStore: boolean;
  routes: NetworkRoute[];
  notes: NetworkNote[];
  certificates: CertificateInfo[];
  /** The bundle the tools Quayside runs get as SSL_CERT_FILE. */
  bundle: string | null;
  tools: string[];
}

export type InspectionState = "public" | "trusted" | "untrusted" | "failed";

/** Whether something on the network signs HTTPS with its own certificate authority. */
export interface Inspection {
  host: string;
  state: InspectionState;
  issuer: string | null;
  certificate: CertificateInfo | null;
  added: boolean;
  detail: string | null;
  checkedMs: number;
}

export type TestStepStatus = "pending" | "running" | "pass" | "warn" | "fail";

export interface TestStep {
  id: string;
  title: string;
  status: TestStepStatus;
  summary: string;
  detail: string | null;
  elapsedMs: number | null;
}

export type TestAction = "signIn" | "trustCertificate" | "useRelay";

export interface TestVerdict {
  status: TestStepStatus;
  summary: string;
  fix: string | null;
  action: TestAction | null;
  inspection: Inspection | null;
}

export interface TestReport {
  /** The settings tested aren't saved yet. */
  draft: boolean;
  mode: ProxyMode;
  startedMs: number;
  steps: TestStep[];
  verdict: TestVerdict | null;
}

export const networkApi = {
  status: () => call<NetworkStatus>("network_status"),
  save: (settings: NetworkSettings) => call<NetworkStatus>("network_save", { settings }),
  signIn: (username: string, password: string) => call<NetworkStatus>("network_sign_in", { username, password }),
  signOut: () => call<NetworkStatus>("network_sign_out"),
  test: (settings: NetworkSettings | null, jobId: string, onReport: (report: TestReport) => void) => {
    const channel = new Channel<TestReport>();
    channel.onmessage = onReport;
    return call<TestReport>("network_test", { settings, jobId, onReport: channel });
  },
  inspect: (refresh: boolean) => call<Inspection>("network_inspect", { refresh }),
  addCertificate: (path: string) => call<NetworkStatus>("network_cert_add", { path }),
  trustCertificate: (fingerprint: string) => call<NetworkStatus>("network_cert_trust", { fingerprint }),
  removeCertificate: (fingerprint: string) => call<NetworkStatus>("network_cert_remove", { fingerprint }),
};

export const NETWORK_KEY = ["network"];
export const INSPECTION_KEY = ["network", "inspection"];

/** The settings in effect and how the usual addresses connect. Read when Settings opens; no polling. */
export function useNetwork() {
  const client = useQueryClient();
  // A policy read again can set or lock the proxy, or add certificates.
  useEffect(() => bindListener(listen(POLICY_EVENT, () => void client.invalidateQueries({ queryKey: NETWORK_KEY })), POLICY_EVENT), [client]);
  return useQuery({ queryKey: NETWORK_KEY, queryFn: networkApi.status, staleTime: 60_000, refetchOnWindowFocus: false });
}

/** Whether the network inspects HTTPS. The backend keeps an answer for ten minutes. */
export function useInspection() {
  return useQuery({ queryKey: INSPECTION_KEY, queryFn: () => networkApi.inspect(false), staleTime: 10 * 60_000, refetchOnWindowFocus: false });
}

export const modeLabels: Record<ProxyMode, string> = {
  get system() { return t("network.modeLabels.system", "System"); },
  get manual() { return t("network.modeLabels.manual", "Manual"); },
  get pac() { return t("network.modeLabels.pac", "PAC Script"); },
  get off() { return t("network.modeLabels.off", "Off"); },
};

/** The fields a mode reads. Fields for other modes keep their values but don't count. */
export function sameSettings(a: NetworkSettings, b: NetworkSettings): boolean {
  return a.mode === b.mode && a.httpProxy.trim() === b.httpProxy.trim() && a.httpsProxy.trim() === b.httpsProxy.trim() && a.bypass.trim() === b.bypass.trim() && a.pacUrl.trim() === b.pacUrl.trim();
}

/** What's missing before a mode can be saved, or null when it's ready. The backend checks the rest. */
export function missingField(s: NetworkSettings): string | null {
  if (s.mode === "manual" && !s.httpProxy.trim() && !s.httpsProxy.trim()) return t("network.missingField.proxy", "Enter a proxy address, such as {{example}}.", { example: "http://proxy.contoso.com:8080" });
  if (s.mode === "pac" && !s.pacUrl.trim()) return t("network.missingField.pacUrl", "Enter the auto-config script's address, such as {{example}}.", { example: "http://wpad.contoso.com/wpad.dat" });
  return null;
}

/** "Docker Hub and GitHub Container Registry", in a sentence. */
export function joinNames(names: string[]): string {
  if (names.length <= 1) return names.join("");
  return t("network.joinNames.joined", "{{names}} and {{last}}", { names: names.slice(0, -1).join(", "), last: names[names.length - 1] });
}

/** How the usual addresses connect, grouped: "Docker Hub and GitHub Container Registry connect through proxy:8080. Quayside updates connect directly." */
export function routeSentence(routes: NetworkRoute[]): string {
  const groups = new Map<string, string[]>();
  for (const r of routes) groups.set(r.proxy ?? "", [...(groups.get(r.proxy ?? "") ?? []), r.label]);
  return [...groups.entries()]
    .map(([proxy, labels]) =>
      proxy
        ? t("network.routeSentence.through", { one: "{{names}} connects through {{proxy}}.", other: "{{names}} connect through {{proxy}}." }, { count: labels.length, names: joinNames(labels), proxy })
        : t("network.routeSentence.direct", { one: "{{names}} connects directly.", other: "{{names}} connect directly." }, { count: labels.length, names: joinNames(labels) }),
    )
    .join(" ");
}

const DAY = 24 * 60 * 60 * 1000;
const date = (ms: number) => new Intl.DateTimeFormat(formatLocale(), { dateStyle: "medium" }).format(ms);

/** A certificate's dates as a lamp tone and a word, per the Lamp Rule. */
export function expiry(cert: CertificateInfo, now = Date.now()): { tone: "ok" | "warn" | "danger"; label: string; detail: string } {
  if (cert.notAfterMs < now) return { tone: "danger", label: t("network.expiry.expired", "Expired"), detail: t("network.expiry.expiredOn", "Expired {{date}}", { date: date(cert.notAfterMs) }) };
  if (cert.notBeforeMs > now) return { tone: "warn", label: t("network.expiry.notYetValid", "Not yet valid"), detail: t("network.expiry.validFrom", "Valid from {{date}}", { date: date(cert.notBeforeMs) }) };
  const days = Math.floor((cert.notAfterMs - now) / DAY);
  if (days <= 30) return { tone: "warn", label: t("network.expiry.soon", "Expires soon"), detail: t("network.expiry.expiresIn", { "=0": "Expires today", one: "Expires in {{count}} day", other: "Expires in {{count}} days" }, { count: days }) };
  return { tone: "ok", label: t("network.expiry.valid", "Valid"), detail: t("network.expiry.validUntil", "Valid until {{date}}", { date: date(cert.notAfterMs) }) };
}

/** `88:F6:AF:03:…`, as certificate viewers show a fingerprint; `groups` keeps the first few. */
export function formatFingerprint(fingerprint: string, groups?: number): string {
  const pairs = fingerprint.toUpperCase().match(/.{1,2}/g) ?? [];
  const shown = groups ? pairs.slice(0, groups) : pairs;
  return shown.join(":") + (groups && pairs.length > groups ? "…" : "");
}
