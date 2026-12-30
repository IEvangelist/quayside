/**
 * Local domains with HTTPS (src-tauri/src/domains, docs/specs/w3-local-domains.md), behind the Labs
 * flag `local-domains`. Each running container that publishes a web port opens at a name such as
 * web.shop.localhost, through Quayside's own listeners on this computer's loopback addresses.
 *
 * The status is read once and kept fresh by the backend's `local-domains-changed` event, which
 * fires when the listeners, the certificate authority, its trust or the names change. Nothing polls.
 */
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef } from "react";
import { call, type EngineKind } from "./api";
import type { Endpoint } from "./endpoints";
import { useFeature } from "./features";
import { t } from "./i18n";
import { bindListener } from "./listen";
import type { StepStatus } from "./netdiag";

/** Why a listener passed over a port: another program has it, has it at [::1] only, or the system says no. */
export type Taken = "inUse" | "inUseIpv6" | "notAllowed" | "failed";

export interface DomainSkip {
  port: number;
  taken: Taken;
  /** "System (PID 4) holds port 80". */
  reason: string;
}

export interface DomainListener {
  /** The port it listens on, or null when it couldn't take one. */
  port: number | null;
  /** 80 for HTTP, 443 for HTTPS. */
  wanted: number;
  /** It listens on [::1] as well as 127.0.0.1. */
  ipv6: boolean;
  skipped: DomainSkip[];
}

export interface DomainAuthority {
  /** "Quayside local domains 1a2b3c4d". */
  name: string;
  sha256: string;
  createdMs: number;
  notAfterMs: number;
  /** Its certificate as PEM. Certificates are public. */
  certificate: string;
  /** The certificate's file, for the commands that take one. */
  path: string;
}

export type TrustStep =
  | { kind: "windowsStore"; add: boolean; location: string; store: string; shown: string }
  | { kind: "run"; program: string; args: string[]; what: string }
  | { kind: "show"; what: string; command: string; admin: boolean };

export interface TrustPlan {
  action: "trust" | "untrust";
  steps: TrustStep[];
  /** Quayside carries the steps out itself; otherwise they're commands to run (Linux). */
  runs: boolean;
  /** What the system asks while they run. */
  asks: string | null;
}

export interface DomainRoute {
  /** "web.shop.localhost", or "*.docs.localhost" for every name under docs.localhost. */
  name: string;
  source: "label" | "service" | "container";
  containerId: string;
  container: string;
  app?: string;
  service?: string;
  containerPort: number;
  hostPort: number;
  upstream: string;
  /** The address that opens it, or null for a wildcard. */
  url: string | null;
}

/** A remote engine's container's name, waiting for its port to be forwarded here. */
export interface DomainWaiting {
  name: string;
  containerId: string;
  container: string;
  app?: string;
  service?: string;
  containerPort: number;
}

export interface DomainsStatus {
  on: boolean;
  starting: boolean;
  os: "windows" | "macos" | "linux";
  http: DomainListener;
  https: DomainListener;
  authority: DomainAuthority | null;
  authorityProblem: string | null;
  /** This computer's own verifier accepts the names' certificates. */
  trusted: boolean;
  trust: TrustPlan | null;
  untrust: TrustPlan | null;
  /** Plain HTTP redirects to HTTPS. */
  redirects: boolean;
  engine: EngineKind | null;

  routes: DomainRoute[];
  /** On a remote engine: names that open once their container's port is forwarded to this computer. */
  waiting?: DomainWaiting[];
  conflicts: { name: string; container: string; keptFor: string }[];
  problems: { container: string; text: string }[];
  forwarded: number;
  /** Linux: the command that lets Quayside listen on ports 80 and 443, when it couldn't. */
  capability: string | null;
}

export interface DomainCheck {
  name: string;
  url: string;
  status: number | null;
  title: string | null;
  ms: number;
  trusted: boolean;
  error: string | null;
}

export interface DomainHosts {
  path: string;
  present: string[];
  missing: string[];
  wildcards: string[];
  lines: string[];
  /** The command that adds the missing lines, for an administrator's terminal. Null when none are missing. */
  command: string | null;
  removeCommand: string;
  problem: string | null;
}

export const DOMAINS_EVENT = "local-domains-changed";
export const DOMAINS_KEY = ["local-domains"];
/** The label that gives a container names of its own. */
export const DOMAIN_LABEL = "dev.quayside.domain";

export const domainsApi = {
  /** `check` asks again whether this computer trusts the authority, and reads the containers again. */
  status: (check = false) => call<DomainsStatus>("local_domains_status", { check }),
  trust: () => call<DomainsStatus>("local_domains_trust"),
  removeAuthority: () => call<DomainsStatus>("local_domains_remove_authority"),
  createAuthority: () => call<DomainsStatus>("local_domains_create_authority"),
  check: (name?: string) => call<DomainCheck>("local_domains_check", { name: name ?? null }),
  hosts: () => call<DomainHosts>("local_domains_hosts"),
};

/**
 * Where local domains stand, while the flag is on, or always with `whenOff` (Settings offers to
 * remove a certificate authority left from before). Kept fresh by the backend's event.
 */
export function useDomains(options?: { whenOff?: boolean }) {
  const on = useFeature("local-domains");
  const enabled = on || !!options?.whenOff;
  const client = useQueryClient();
  useEffect(() => {
    if (!enabled) return;
    return bindListener(
      listen<DomainsStatus>(DOMAINS_EVENT, (e) => client.setQueryData(DOMAINS_KEY, e.payload)),
      DOMAINS_EVENT,
    );
  }, [client, enabled]);
  // Turning the flag on or off starts or stops the listeners: read where they stand again. That
  // includes a turn made while nothing here was mounted (Settings builds only the open group's
  // sections), which left the status read before it.
  const was = useRef(on);
  useEffect(() => {
    const read = client.getQueryData<DomainsStatus>(DOMAINS_KEY);
    const turned = was.current !== on;
    was.current = on;
    const behind = read !== undefined && read.on !== on && !read.starting && client.isFetching({ queryKey: DOMAINS_KEY }) === 0;
    if (turned || behind) void client.invalidateQueries({ queryKey: DOMAINS_KEY });
  }, [client, on]);
  return useQuery({ queryKey: DOMAINS_KEY, queryFn: () => domainsApi.status(false), enabled, staleTime: Infinity, refetchOnWindowFocus: false });
}

const SOURCE_RANK: Record<DomainRoute["source"], number> = { label: 0, service: 1, container: 2 };

/** A container port's names, strongest first: a label's, then an app service's, then the container's own. Wildcards last. */
export function routesFor(routes: DomainRoute[] | undefined, container: { id?: string; name?: string }, containerPort: number): DomainRoute[] {
  return (routes ?? [])
    .filter((r) => r.containerPort === containerPort && ((container.id != null && r.containerId === container.id) || (container.name != null && r.container === container.name)))
    .sort((a, b) => Number(a.name.startsWith("*.")) - Number(b.name.startsWith("*.")) || SOURCE_RANK[a.source] - SOURCE_RANK[b.source] || a.name.localeCompare(b.name));
}

/** The names of what's behind an endpoint, when it's a container's port. */
export function routesOfEndpoint(routes: DomainRoute[] | undefined, e: Pick<Endpoint, "target">): DomainRoute[] {
  const t = e.target;
  if (t.kind === "container") return routesFor(routes, { id: t.id, name: t.name }, t.port);
  if (t.kind === "service") return routesFor(routes, { id: t.containerId, name: t.container }, t.port);
  return [];
}

/** Every name a container has, on any of its ports, strongest first. */
export function routesOfContainer(routes: DomainRoute[] | undefined, container: { id?: string | null; name?: string | null }): DomainRoute[] {
  const ports = new Set((routes ?? []).filter((r) => (container.id != null && r.containerId === container.id) || (container.name != null && r.container === container.name)).map((r) => r.containerPort));
  return [...ports].flatMap((port) => routesFor(routes, { id: container.id ?? undefined, name: container.name ?? undefined }, port));
}

/** The names while local domains are on, or none. */
export function useRoutes(): DomainRoute[] | undefined {
  const on = useFeature("local-domains");
  const { data } = useDomains();
  return on && data?.on ? data.routes : undefined;
}

/** Which ports Quayside's own listeners hold, "80:443", or "off": it changes when their rows on the Ports page do. */
export function useListening(): string {
  const on = useFeature("local-domains");
  const { data } = useDomains();
  return on && data?.on ? `${data.http.port ?? ""}:${data.https.port ?? ""}` : "off";
}

/**
 * The name Open in Browser opens for a container port, while local domains are on: a function of
 * the container's name (or ID) and port, or null where there's none.
 */
export function useNamedUrl(): (container: { id?: string; name?: string }, containerPort: number) => DomainRoute | null {
  const routes = useRoutes();
  return useCallback((container, port) => routesFor(routes, container, port).find((r) => r.url) ?? null, [routes]);
}

/** A step in the setup checklist, shaped like a trace's steps so it reuses their rows. */
export interface SetupStep {
  id: "listen" | "authority" | "trust" | "open";
  status: StepStatus;
  title: string;
  summary: string;
  explanation: string | null;
  evidence: { command: string; output: string }[];
  elapsedMs: number | null;
}

function listenStep(s: DomainsStatus): SetupStep {
  const { http, https } = s;
  const step = (status: StepStatus, summary: string, explanation: string | null = null, evidence: SetupStep["evidence"] = []): SetupStep => ({
    id: "listen",
    status,
    title: t("localDomains.listenStep.title", "Listen on this computer"),
    summary,
    explanation,
    evidence,
    elapsedMs: null,
  });
  if (s.starting) return step("running", t("localDomains.listenStep.opening", "Opening ports 80 and 443…"));
  const skipped = [...http.skipped, ...https.skipped];
  const both = http.port != null && https.port != null;
  const lowPorts = !!s.capability;
  // With Linux's command to give, one sentence covers every low port it refused.
  const reasons = skipped.filter((k) => !(lowPorts && k.taken === "notAllowed" && k.port < 1024)).map((k) => k.reason);
  const explanation = [
    reasons.length ? `${reasons.join(". ")}.` : null,
    lowPorts ? t("localDomains.listenStep.capability", "Linux lets only programs with the CAP_NET_BIND_SERVICE capability use ports below 1024. Give it to Quayside with this command, then turn Local domains off and on again.") : null,
  ]
    .filter(Boolean)
    .join(" ");
  const evidence = s.capability ? [{ command: s.capability, output: "" }] : [];
  if (http.port == null && https.port == null) return step("fail", t("localDomains.listenStep.failed", "Quayside couldn't take a port for HTTP or HTTPS"), explanation || null, evidence);
  const values = { select: both ? "both" : http.port != null ? "http" : "https", http: String(http.port), https: String(https.port), ipv4: "127.0.0.1", ipv6: "::1" };
  const ports =
    http.ipv6 || https.ipv6
      ? t("localDomains.listenStep.portsDualStack", { both: "HTTP on port {{http}} and HTTPS on port {{https}}, at {{ipv4}} and {{ipv6}}", http: "HTTP on port {{http}}, at {{ipv4}} and {{ipv6}}", other: "HTTPS on port {{https}}, at {{ipv4}} and {{ipv6}}" }, values)
      : t("localDomains.listenStep.ports", { both: "HTTP on port {{http}} and HTTPS on port {{https}}, at {{ipv4}}", http: "HTTP on port {{http}}, at {{ipv4}}", other: "HTTPS on port {{https}}, at {{ipv4}}" }, values);
  if (!skipped.length && both) return step("pass", ports);
  if (!s.authority && https.port == null && http.port != null && !https.skipped.length) return step("pass", ports);
  return step("warn", ports, explanation || null, evidence);
}

function authorityStep(s: DomainsStatus): SetupStep {
  const base = { id: "authority" as const, title: t("localDomains.authorityStep.title", "Make a certificate authority"), elapsedMs: null };
  if (s.starting && !s.authority) return { ...base, status: "running", summary: t("localDomains.authorityStep.making", "Making one…"), explanation: null, evidence: [] };
  if (s.authorityProblem) return { ...base, status: "fail", summary: t("localDomains.authorityStep.none", "There's none, so HTTPS is off"), explanation: s.authorityProblem, evidence: [] };
  if (!s.authority) return { ...base, status: "fail", summary: t("localDomains.authorityStep.none", "There's none, so HTTPS is off"), explanation: t("localDomains.authorityStep.makeOne", "Make One makes a new one, which signs only names under {{domain}}.", { domain: ".localhost" }), evidence: [] };
  const made = new Date(s.authority.createdMs).toLocaleDateString([], { year: "numeric", month: "short", day: "numeric" });
  return {
    ...base,
    status: "pass",
    summary: t("localDomains.authorityStep.made", "{{name}}, made {{date}}", { name: s.authority.name, date: made }),
    explanation: t("localDomains.authorityStep.scope", "It signs only names under {{domain}}, and its certificate says so, so browsers refuse anything it signed for another name. Its key is in this computer's credential store, never in a file.", { domain: ".localhost" }),
    evidence: [{ command: `SHA-256 ${s.authority.sha256}`, output: "" }],
  };
}

function trustStep(s: DomainsStatus): SetupStep {
  const base = { id: "trust" as const, title: t("localDomains.trustStep.title", "Trust it on this computer"), elapsedMs: null };
  if (!s.authority) return { ...base, status: "skipped", summary: t("localDomains.trustStep.waiting", "Waits for a certificate authority"), explanation: null, evidence: [] };
  if (s.trusted) {
    const summary = t("localDomains.trustStep.trusted", { windows: "Windows trusts it, so names open over HTTPS without a warning", macos: "macOS trusts it, so names open over HTTPS without a warning", other: "This computer trusts it, so names open over HTTPS without a warning" }, { select: s.os });
    return { ...base, status: "pass", summary, explanation: null, evidence: [] };
  }
  // Each command under a comment saying what it does, so a copied one still says so in the terminal.
  const commands = (s.trust?.steps ?? []).flatMap((step) => (step.kind === "show" ? [{ command: `# ${step.what}\n${step.command}`, output: "" }] : []));
  return {
    ...base,
    status: "warn",
    summary: t("localDomains.trustStep.notYet", "Not yet: browsers warn about HTTPS until it is"),
    explanation:
      s.os === "linux"
        ? t("localDomains.trustStep.linux", "Quayside can't change Linux's certificate stores itself. Run these in a terminal, then select Check Again.")
        : s.os === "windows"
          ? t("localDomains.trustStep.windows", "Trust adds it to your account's trusted roots. Windows shows a security warning and asks first.")
          : t("localDomains.trustStep.macos", "Trust adds it to your login keychain, trusted for SSL. macOS asks for your password."),
    evidence: commands,
  };
}

function openStep(s: DomainsStatus, check: DomainCheck | null | undefined, checking: boolean): SetupStep {
  const base = { id: "open" as const, title: t("localDomains.openStep.title", "Open a name"), evidence: [] as SetupStep["evidence"], explanation: null as string | null };
  const first = s.routes.find((r) => r.url);
  if (checking) {
    const name = check?.name ?? first?.name;
    return { ...base, status: "running", summary: name != null ? t("localDomains.openStep.opening", "Opening {{name}}…", { name }) : t("localDomains.openStep.openingAny", "Opening a name…"), elapsedMs: null };
  }
  if (!first && s.waiting?.length) return { ...base, status: "skipped", summary: t("remotePorts.names.step", "Names wait for their container's port to be forwarded to this computer."), elapsedMs: null };
  if (!first) return { ...base, status: "skipped", summary: t("localDomains.openStep.noNames", "No container has a name yet. One that publishes a web port gets one."), elapsedMs: null };
  if (!check) return { ...base, status: "pending", summary: t("localDomains.openStep.pending", "Check opens {{name}} through Quayside", { name: first.name }), elapsedMs: null };
  if (check.error || check.status == null) {
    return { ...base, status: "fail", summary: t("localDomains.openStep.noAnswer", "{{name}} didn't answer", { name: check.name }), explanation: check.error, evidence: [{ command: check.url, output: "" }], elapsedMs: check.ms };
  }
  const answered = check.title
    ? t("localDomains.openStep.answeredTitle", "{{name}} answered HTTP {{status}}: {{title}}", { name: check.name, status: String(check.status), title: check.title })
    : t("localDomains.openStep.answered", "{{name}} answered HTTP {{status}}", { name: check.name, status: String(check.status) });
  const https = check.url.startsWith("https:");
  if (check.status >= 500) return { ...base, status: "fail", summary: answered, evidence: [{ command: check.url, output: "" }], elapsedMs: check.ms };
  if (https && !check.trusted) return { ...base, status: "warn", summary: t("localDomains.openStep.untrusted", "{{answer}}. Browsers warn about its certificate until this computer trusts it.", { answer: answered }), evidence: [{ command: check.url, output: "" }], elapsedMs: check.ms };
  return { ...base, status: check.status >= 400 ? "warn" : "pass", summary: answered, evidence: [{ command: check.url, output: "" }], elapsedMs: check.ms };
}

/** The setup checklist: listening, the certificate authority, trusting it, and opening a name. */
export function setupSteps(s: DomainsStatus, check?: DomainCheck | null, checking = false): SetupStep[] {
  return [listenStep(s), authorityStep(s), trustStep(s), openStep(s, check, checking)];
}

export type Verdict = { tone: "ok" | "warn" | "danger"; title: string; body: string | null };

/** One sentence for where things stand, after the steps. */
export function setupVerdict(s: DomainsStatus): Verdict {
  if (s.starting) return { tone: "warn", title: t("localDomains.setupVerdict.starting", "Local domains are starting"), body: null };
  if (s.http.port == null && s.https.port == null) return { tone: "danger", title: t("localDomains.setupVerdict.notListening", "Local domains aren't listening"), body: t("localDomains.setupVerdict.freePort", "Free one of the ports in step 1, then turn Local domains off and on again.") };

  if (!s.authority || s.https.port == null) return { tone: "warn", title: t("localDomains.setupVerdict.http", "Names open over HTTP"), body: t("localDomains.setupVerdict.httpsNeeds", "HTTPS needs a certificate authority and port 443 or 8443.") };
  if (!s.trusted) {
    return s.http.port != null
      ? { tone: "warn", title: t("localDomains.setupVerdict.http", "Names open over HTTP"), body: t("localDomains.setupVerdict.trustHint", "Trust the certificate authority to open them over HTTPS without a warning.") }
      : { tone: "warn", title: t("localDomains.setupVerdict.httpsWarning", "Names open over HTTPS with a warning"), body: t("localDomains.setupVerdict.untrusted", "Browsers warn about the names' certificates until this computer trusts the certificate authority.") };
  }
  return { tone: "ok", title: t("localDomains.setupVerdict.https", "Names open over HTTPS without a warning"), body: s.redirects ? t("localDomains.setupVerdict.redirects", "Plain HTTP redirects to HTTPS.") : null };
}
