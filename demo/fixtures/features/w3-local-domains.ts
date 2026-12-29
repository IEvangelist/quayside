/**
 * Local domains with HTTPS (docs/specs/w3-local-domains.md): the setup checklist in Settings, names
 * on the Ports page and the app graph, and Open in Browser by name. Names come from the demo world's
 * running containers, the way src-tauri/src/domains/names.rs makes them. `?flags=local-domains`
 * starts with local domains on and trusted; turning them on in Labs starts with a new certificate
 * authority this computer doesn't trust yet. The Ports page's own rows for Quayside's listeners
 * come from `domainEndpoints`, which w1-endpoints adds to its list as endpoints.rs does.
 */
import type { EngineErrorPayload } from "../../../src/lib/api";
import type { Answer, Endpoint, Owner } from "../../../src/lib/endpoints";
import type { DomainCheck, DomainHosts, DomainListener, DomainRoute, DomainsStatus, TrustPlan } from "../../../src/lib/localDomains";
import { flagOn } from "../params";
import { internals, type Handler } from "../plumbing";
import { HOUR, MIN } from "../util";
import { addContainer, containerList, onLinux, onMac, scenario } from "../world";
import { labels as securityLabels } from "./sec-review-4";
import { handlers as labs, type DemoFlag } from "./w0-flags-policy";

const ID = "w3-local-domains";

export const scenarios = {
  [`${ID}-trusted`]: "Local domains set up and trusted, with the docs app's web service, docs-site, whose label adds docs.localhost and every name under it",
  [`${ID}-untrusted`]: "The certificate authority is made, but this computer doesn't trust it yet",
  [`${ID}-fallback`]: "vmware-hostd.exe holds port 443, so HTTPS listens on port 8443",
  [`${ID}-error`]: "The credential store won't keep the certificate authority's key, so HTTPS is off",
  [`${ID}-empty`]: "No running container publishes a web port, so nothing has a name",
  [`${ID}-remote`]: "The engine in use runs on another computer, so its containers' ports aren't on this one",
  [`${ID}-kept`]: "Local domains are off, and the certificate authority made before is still kept",
};

const is = (name: string) => scenario === `${ID}-${name}`;

export const flags: DemoFlag[] = [
  {
    id: "local-domains",
    title: "Local domains and HTTPS",
    summary: "Opens containers at names such as web.shop.localhost over HTTPS, with a certificate authority that signs only .localhost names.",
    effects: [
      { kind: "listens", text: "Listens on 127.0.0.1 and ::1, ports 80 and 443" },
      { kind: "writes", text: "Keeps a certificate authority's key in the credential store" },
      { kind: "installs", text: "Adds it to your trusted roots once you choose Trust" },
    ],
    docs: "local-domains",
  },
];

/** A static site, the web service of the docs app, whose label adds names of its own under the app's name. */
if (is("trusted")) {
  addContainer({
    name: "docs-site",
    image: "ghcr.io/contoso/docs:2.1",
    command: "hugo server --bind 0.0.0.0 --port 1313",
    state: "running",
    health: null,
    upFor: 41 * MIN,
    createdAgo: 2 * HOUR,
    ports: [{ hostIp: "127.0.0.1", hostPort: 1313, containerPort: 1313, protocol: "tcp" }],
    project: "docs",
    service: "web",
    networks: ["bridge"],
    ips: { bridge: "172.17.0.7" },
    env: ["HUGO_ENV=development"],
    mounts: [],
    restart: "unless-stopped",
    cpu: 0.3,
    mem: 41_000_000,
    limit: 8_250_000_000,
    pids: 11,
  });
}

export interface Label {
  /** Names, each with the container port it asks for. */
  names: [string, number | null][];
  /** Its image set it, so it counts for nothing. */
  fromImage?: boolean;
}

/** Each container's dev.quayside.domain label, by name, with the ones sec-review-4's scenarios add. */
const LABELS: Record<string, Label> = {
  "docs-site": {
    names: [
      ["docs.localhost", null],
      ["*.docs.localhost", null],
    ],
  },
  ...securityLabels,
};

const DAY = 24 * HOUR;
const os = onMac ? "macos" : onLinux ? "linux" : "windows";
const startedOn = flagOn("local-domains") || is("kept");

// ───────────── State ─────────────

interface Authority {
  id: string;
  createdMs: number;
}

let authority: Authority | null = is("error") ? null : { id: "1a2b3c4d", createdMs: startedOn ? Date.now() - 7 * DAY : Date.now() };
/** A new authority starts untrusted; the one from before is trusted unless a scenario says so, and on Linux, where trusting it is by hand. */
let trusted = startedOn && !is("untrusted") && !is("error") && !is("kept") && !onLinux;
/** Whether the authority has been made: it stays, as local-domains.json does, after local domains go off. */
let made = startedOn;
/** The credential store refuses the key until Make One tries again and it takes it. */
let keyRefused = is("error");

function on(): boolean {
  const view = labs.features_list({}) as { features: { id: string; active: boolean }[] };
  return view.features.some((f) => f.id === "local-domains" && f.active);
}

const PEM = "-----BEGIN CERTIFICATE-----\nMIIBszCCAVmgAwIBAgIQQ3VheXNpZGUgbG9jYWwgZG9tYWluczAKBggqhkjOPQQDAjA8\nMSUwIwYDVQQDExxRdWF5c2lkZSBsb2NhbCBkb21haW5zIDFhMmIzYzRkMRMwEQYD\nVQQKEwpRdWF5c2lkZQ==\n-----END CERTIFICATE-----\n";
const SHA = "4F:1C:2A:9B:77:E0:3D:51:C8:6A:0B:93:2E:F4:15:D7:88:C2:6E:09:A1:5B:3F:E7:44:90:BD:12:7C:E5:38:6F";
const KEY_FILE = { windows: "C:\\Users\\dev\\.quayside\\local-domains-ca.pem", macos: "/Users/dev/.quayside/local-domains-ca.pem", linux: "/home/dev/.quayside/local-domains-ca.pem" }[os];

const idle = (wanted: number): DomainListener => ({ port: null, wanted, ipv6: false, skipped: [] });

function listeners(): { http: DomainListener; https: DomainListener; capability: string | null } {
  if (onLinux) {
    const right = (port: number) => `Linux lets only programs with the CAP_NET_BIND_SERVICE capability use port ${port}`;
    return {
      http: {
        port: null,
        wanted: 80,
        ipv6: false,
        skipped: [
          { port: 80, taken: "notAllowed", reason: right(80) },
          { port: 8080, taken: "inUse", reason: "docker-proxy (PID 2211) holds port 8080" },
        ],
      },
      https: authority ? { port: 8443, wanted: 443, ipv6: true, skipped: [{ port: 443, taken: "notAllowed", reason: right(443) }] } : idle(443),
      capability: "sudo setcap cap_net_bind_service=+ep '/usr/bin/quayside'",
    };
  }
  const http: DomainListener = { port: 80, wanted: 80, ipv6: true, skipped: [] };
  if (!authority) return { http, https: idle(443), capability: null };
  if (is("fallback")) return { http, https: { port: 8443, wanted: 443, ipv6: true, skipped: [{ port: 443, taken: "inUse", reason: "vmware-hostd.exe (PID 5120) holds port 443" }] }, capability: null };
  return { http, https: { port: 443, wanted: 443, ipv6: true, skipped: [] }, capability: null };
}

const WEB = [80, 8080, 3000, 5173, 4200, 8000, 5000, 8888, 18888, 8081, 4000, 3001, 9000, 1313];
const NOT_WEB = [22, 443, 1433, 3306, 4317, 5432, 5672, 6379, 8443, 9092, 27017, 50051];
const RANK = { service: 0, container: 1, label: 2 } as const;
const LABEL = "dev.quayside.domain";
const piece = (text: string) =>
  text
    .toLowerCase()
    .replace(/[_. ]+/g, "-")
    .replace(/[^a-z0-9-]/g, "")
    .replace(/^-+|-+$/g, "");
/** Whether a name, or a wildcard, is `space` or under it. */
const within = (name: string, space: string) => {
  const bare = name.startsWith("*.") ? name.slice(2) : name;
  return bare === space || bare.endsWith(`.${space}`);
};

function url(name: string): string | null {
  if (name.startsWith("*.")) return null;
  const { http, https } = listeners();
  if (https.port != null && (trusted || http.port == null)) return `https://${name}${https.port === 443 ? "" : `:${https.port}`}/`;
  if (http.port != null) return `http://${name}${http.port === 80 ? "" : `:${http.port}`}/`;
  return null;
}

type Names = Pick<DomainsStatus, "routes" | "conflicts" | "problems">;

/**
 * The names the demo world's running containers get, as names.rs gives them: an app's service
 * names beat container names, which beat labels, and a label names hosts only under its app's name
 * or its own container's. A label its image set counts for nothing.
 */
function names(): Names {
  if (is("empty") || is("remote")) return { routes: [], conflicts: [], problems: [] };
  type Claim = Omit<DomainRoute, "url"> & { spaces: string[] };
  const claims: Claim[] = [];
  const problems: Names["problems"] = [];
  for (const c of containerList()) {
    if (c.state !== "running") continue;
    const ports = c.ports.filter((p) => p.hostPort != null && p.protocol === "tcp" && (p.hostIp == null || ["0.0.0.0", "::", "127.0.0.1", "::1"].includes(p.hostIp)));
    const ranked = ports
      .filter((p) => !NOT_WEB.includes(p.containerPort))
      .sort((a, b) => (WEB.indexOf(a.containerPort) + 1 || 1000 + a.containerPort) - (WEB.indexOf(b.containerPort) + 1 || 1000 + b.containerPort));
    const web = ranked[0];
    const app = c.composeProject && c.composeService ? { app: c.composeProject, service: c.composeService } : {};
    const spaces = [...(c.composeProject && c.composeService ? [`${piece(c.composeProject)}.localhost`] : []), `${piece(c.name)}.localhost`];
    const route = (name: string, source: DomainRoute["source"], port: (typeof ports)[number]) =>
      claims.push({ name, source, containerId: c.id, container: c.name, ...app, containerPort: port.containerPort, hostPort: port.hostPort!, upstream: `127.0.0.1:${port.hostPort}`, spaces });
    const label = LABELS[c.name];
    if (label?.fromImage) problems.push({ container: c.name, text: `Its image sets ${LABEL}, which only counts when the container sets it: in Compose's labels or with docker run --label.` });
    for (const [name, wanted] of label && !label.fromImage ? label.names : []) {
      const port = wanted == null ? web : ports.find((p) => p.containerPort === wanted);
      if (port) route(name, "label", port);
    }
    if (!web) continue;
    if (c.composeProject && c.composeService) route(`${piece(c.composeService)}.${piece(c.composeProject)}.localhost`, "service", web);
    route(`${piece(c.name)}.localhost`, "container", web);
  }
  const kept = new Map<string, Claim>();
  const conflicts: Names["conflicts"] = [];
  for (const claim of claims.sort((a, b) => RANK[a.source] - RANK[b.source])) {
    const outside = claim.source === "label" && !claim.spaces.some((s) => within(claim.name, s));
    const holder = kept.get(claim.name);
    if (holder && !(outside && holder.source === "label")) {
      const replica = claim.source === "service" && holder.source === "service" && holder.app === claim.app && holder.service === claim.service;
      if (!replica && holder.containerId !== claim.containerId) conflicts.push({ name: claim.name, container: claim.container, keptFor: holder.container });
      continue;
    }
    if (outside) {
      problems.push({ container: claim.container, text: `${LABEL}: A label can only name hosts under ${claim.spaces.join(" or ")}, so ${claim.name} was left out.` });
      continue;
    }
    kept.set(claim.name, claim);
  }
  const routes = [...kept.values()].sort((a, b) => a.name.localeCompare(b.name)).map(({ spaces: _, ...r }) => ({ ...r, url: url(r.name) }));
  return { routes, conflicts, problems };
}

/** The names, as the Ports page and the graph read them. */
function routes(): DomainRoute[] {
  return names().routes;
}

function plans(): { trust: TrustPlan; untrust: TrustPlan } {
  const cn = `Quayside local domains ${authority?.id ?? "1a2b3c4d"}`;
  if (os === "windows") {
    const step = (add: boolean) => ({ kind: "windowsStore" as const, add, location: "CurrentUser", store: "Root", shown: "Trusted Root Certification Authorities, for your account only" });
    return {
      trust: { action: "trust", steps: [step(true)], runs: true, asks: "Windows shows a security warning and asks whether to install it." },
      untrust: { action: "untrust", steps: [step(false)], runs: true, asks: "Windows asks whether to delete it from your trusted roots." },
    };
  }
  if (os === "macos") {
    const keychain = "/Users/dev/Library/Keychains/login.keychain-db";
    const asks = "macOS asks for your password to change certificate trust settings.";
    return {
      trust: {
        action: "trust",
        steps: [{ kind: "run", program: "/usr/bin/security", args: ["add-trusted-cert", "-r", "trustRoot", "-p", "ssl", "-k", keychain, KEY_FILE], what: "Adds it to your login keychain, trusted for SSL" }],
        runs: true,
        asks,
      },
      untrust: {
        action: "untrust",
        steps: [
          { kind: "run", program: "/usr/bin/security", args: ["remove-trusted-cert", KEY_FILE], what: "Takes back its trust for SSL" },
          { kind: "run", program: "/usr/bin/security", args: ["delete-certificate", "-c", cn, keychain], what: "Deletes it from your login keychain" },
        ],
        runs: true,
        asks,
      },
    };
  }
  const nss = (db: string, add: boolean) => (add ? `certutil -d sql:${db} -A -t "C,," -n "${cn}" -i '${KEY_FILE}'` : `certutil -d sql:${db} -D -n "${cn}"`);
  const firefox = (add: boolean) => `for profile in "$HOME"/.mozilla/firefox/*/ "$HOME"/snap/firefox/common/.mozilla/firefox/*/; do [ -f "$profile/cert9.db" ] && ${nss('"$profile"', add)}; done`;
  return {
    trust: {
      action: "trust",
      steps: [
        { kind: "show", what: "Trust it system-wide, for curl and most programs", command: `sudo cp '${KEY_FILE}' /usr/local/share/ca-certificates/quayside-local-domains.crt && sudo update-ca-certificates`, admin: true },
        { kind: "show", what: "Trust it in Chrome and Chromium (certutil comes with libnss3-tools or nss-tools)", command: `mkdir -p "$HOME/.pki/nssdb" && ${nss('"$HOME/.pki/nssdb"', true)}`, admin: false },
        { kind: "show", what: "Trust it in Firefox, in every profile", command: firefox(true), admin: false },
      ],
      runs: false,
      asks: null,
    },
    untrust: {
      action: "untrust",
      steps: [
        { kind: "show", what: "Take it out of the system's store", command: "sudo rm -f /usr/local/share/ca-certificates/quayside-local-domains.crt && sudo update-ca-certificates --fresh", admin: true },
        { kind: "show", what: "Take it out of Chrome and Chromium", command: `mkdir -p "$HOME/.pki/nssdb" && ${nss('"$HOME/.pki/nssdb"', false)}`, admin: false },
        { kind: "show", what: "Take it out of Firefox", command: firefox(false), admin: false },
      ],
      runs: false,
      asks: null,
    },
  };
}

function status(): DomainsStatus {
  const live = on();
  if (live) made = true;
  const kept = made ? authority : null;
  const { http, https, capability } = live ? listeners() : { http: idle(80), https: idle(443), capability: null };
  const { trust, untrust } = plans();
  return {
    on: live,
    starting: false,
    os,
    http,
    https,
    authority: kept
      ? {
          name: `Quayside local domains ${kept.id}`,
          sha256: SHA,
          createdMs: kept.createdMs,
          notAfterMs: kept.createdMs + 3650 * DAY,
          certificate: PEM,
          path: KEY_FILE,
        }
      : null,
    authorityProblem:
      live && keyRefused
        ? onMac
          ? "Quayside couldn't keep the certificate authority's key in the credential store: User interaction is not allowed."
          : onLinux
            ? "Quayside couldn't keep the certificate authority's key in the credential store: The Secret Service is locked. On Linux this needs a Secret Service such as GNOME Keyring or KWallet, unlocked."
            : "Quayside couldn't keep the certificate authority's key in the credential store: Access is denied. (os error 5)"
        : null,
    trusted: live && !!authority && trusted,
    trust: kept ? trust : null,
    untrust: kept ? untrust : null,
    redirects: live && !!authority && trusted && http.port != null && https.port != null,
    engine: live ? (onMac ? "apple" : onLinux ? "docker" : "wslc") : null,
    unsupported: live && is("remote") ? "Docker Engine runs on build-box, so its containers' ports aren't on this computer. Local domains open containers on this computer's engines." : null,
    ...(live ? names() : { routes: [], conflicts: [], problems: [] }),
    forwarded: live ? 128 : 0,
    capability,
  };
}

function changed(): DomainsStatus {
  const next = status();
  void internals().invoke("plugin:event|emit", { event: "local-domains-changed", payload: next });
  return next;
}

const fail = (code: EngineErrorPayload["code"], message: string): Promise<never> => Promise.reject({ code, message, detail: null } satisfies EngineErrorPayload);
const after = <T>(ms: number, value: () => T) => new Promise<T>((resolve) => window.setTimeout(() => resolve(value()), ms));

/** What each container answers with, as w1-endpoints' fixture has its ports answer. */
const TITLES: Record<number, string | null> = { 8080: "Shop · Handmade ceramics", 3000: null, 18888: "Aspire Dashboard", 1313: "Contoso Docs" };

function check(name: string | null): Promise<DomainCheck> | DomainCheck {
  const all = routes();
  const route = name ? all.find((r) => r.name === name) : all.find((r) => r.url);
  if (!route?.url) return fail("invalidInput", "No container has a name to open yet.");
  return after(300, () => ({
    name: route.name,
    url: route.url!,
    status: 200,
    title: TITLES[route.hostPort] ?? null,
    ms: 4,
    trusted: trusted && route.url!.startsWith("https:"),
    error: null,
  }));
}

function hosts(): DomainHosts {
  const names = routes().map((r) => r.name);
  const path = os === "windows" ? "C:\\Windows\\System32\\drivers\\etc\\hosts" : "/etc/hosts";
  const present = names.filter((n): boolean => n === "web.shop.localhost");
  const missing = names.filter((n) => !n.startsWith("*.") && !present.includes(n));
  const lines = missing.map((n) => `127.0.0.1 ${n} # Quayside local domains`);
  const command = !lines.length
    ? null
    : os === "windows"
      ? `Add-Content -Path "${path}" -Value "", ${lines.map((l) => `"${l}"`).join(", ")}`
      : `printf '%s\\n' '' ${lines.map((l) => `'${l}'`).join(" ")} | sudo tee -a '${path}' > /dev/null${os === "macos" ? " && sudo killall -HUP mDNSResponder" : ""}`;
  const removeCommand =
    os === "windows"
      ? `(Get-Content -Path "${path}") | Where-Object { $_ -notlike '*# Quayside local domains' } | Set-Content -Path "${path}"`
      : os === "macos"
        ? `sudo sed -i '' '/# Quayside local domains/d' '${path}'`
        : `sudo sed -i '/# Quayside local domains/d' '${path}'`;
  return { path, present, missing, wildcards: names.filter((n) => n.startsWith("*.")), lines, command, removeCommand, problem: null };
}

/** Quayside's own listeners, for the Ports page while local domains are on. */
export function domainEndpoints(): Endpoint[] {
  if (!on()) return [];
  const { http, https } = listeners();
  const names = routes().length;
  return [
    [http.port, false],
    [https.port, true],
  ].flatMap(([port, secure]) =>
    port == null
      ? []
      : [
          {
            id: `domains:${secure ? "https" : "http"}`,
            address: `localhost:${port}`,
            hostIp: "127.0.0.1",
            hostPort: port as number,
            protocol: "tcp" as const,
            reach: "thisComputer" as const,
            phase: "live" as const,
            target: { kind: "domains" as const, names, https: secure as boolean, port: port as number },
            engine: null,
            check: `127.0.0.1:${port}`,
          },
        ],
  );
}

/** What Quayside's own listeners answer at their loopback address: the list of names. */
export function domainAnswer(port: number): Answer | null {
  const { http, https } = listeners();
  if (!on()) return null;
  if (port === http.port) return { kind: "http", status: 200, title: "Quayside local domains", contentType: "text/html", landed: null, redirect: null };
  if (port === https.port) return { kind: "https", status: trusted ? 200 : null, title: trusted ? "Quayside local domains" : null, trusted, redirect: null };
  return null;
}

/** Quayside itself holds its listeners' ports. */
export function domainOwners(ports: number[]): Owner[] {
  if (!on()) return [];
  const { http, https } = listeners();
  const process = onMac || onLinux ? "quayside" : "quayside.exe";
  return [...new Set(ports)].filter((p) => p === http.port || p === https.port).map((port) => ({ port, protocol: "tcp", address: "127.0.0.1", pid: 9120, process, role: null }));
}

export const handlers: Record<string, Handler> = {
  local_domains_status: () => status(),
  local_domains_trust: () => {
    if (!on()) return fail("unsupported", "Local domains and HTTPS is off. The user can turn it on in Quayside under Settings > Labs.");
    if (!authority) return fail("invalidInput", "There's no certificate authority to trust yet.");
    if (os === "linux") return fail("invalidInput", "Quayside can't change Linux's certificate stores itself. Run the commands it shows, then select Check Again.");
    // The system's own prompt takes a moment to answer.
    return after(600, () => {
      trusted = true;
      return changed();
    });
  },
  local_domains_remove_authority: () =>
    after(400, () => {
      authority = null;
      trusted = false;
      return changed();
    }),
  local_domains_create_authority: () => {
    if (!on()) return fail("unsupported", "Local domains and HTTPS is off. The user can turn it on in Quayside under Settings > Labs.");
    authority = { id: "5e6f7a8b", createdMs: Date.now() };
    trusted = false;
    keyRefused = false;
    return changed();
  },
  local_domains_check: (a) => {
    if (!on()) return fail("unsupported", "Local domains and HTTPS is off. The user can turn it on in Quayside under Settings > Labs.");
    return check((a.name as string | null) ?? null);
  },
  local_domains_hosts: () => (on() ? hosts() : fail("unsupported", "Local domains and HTTPS is off. The user can turn it on in Quayside under Settings > Labs.")),
};
