/**
 * Proxies and certificates inside engines and containers (docs/specs/w1-proxy-engines.md): each
 * engine's row in Settings > Network with Apply, the container switches, and the insight for pulls
 * that fail on the network. Answered from memory, so Apply, Restart and the switches all work.
 *
 * These scenarios have the manual proxy and the two added certificates of
 * `w0-http-proxy-ca-manual`, which that feature's fixture gives them. `?policy=` with
 * `{"network":{"containerProxy":true}}` locks a switch, as managed settings do.
 */
import type { EngineKind } from "../../../src/lib/api";
import type { ContainersNetwork, EngineChange, EngineNetwork } from "../../../src/lib/engineNetwork";
import type { Insight } from "../../../src/lib/insights";
import { policySection } from "../policy";
import type { Handler } from "../plumbing";
import { onLinux, onMac, scenario } from "../world";

const ID = "w1-proxy-engines";

export const scenarios = {
  [`${ID}-applied`]: "A manual proxy and two certificates, applied to Docker Engine, with both container switches on.",
  [`${ID}-pending`]: "A manual proxy and two certificates that Docker Engine doesn't have yet; Apply shows what changes.",
  [`${ID}-restart`]: "Quayside wrote the proxy into Docker Engine's distro, and it reads it once it restarts.",
  [`${ID}-desktop`]: "Docker Desktop, which keeps its own proxy settings; its row says where to change them.",
  [`${ID}-pull`]: "A pull failed on a certificate Docker Engine doesn't trust, and an insight says how to fix it.",
};

const is = (name: string) => scenario === `${ID}-${name}`;
const mine = scenario.startsWith(`${ID}-`);
const PROXY = "proxy.contoso.com:8080";
const proxyUrl = mine ? `http://${PROXY}` : null;
const NO_PROXY = "localhost,127.0.0.1,::1,.contoso.com,10.0.0.0/8,host.docker.internal,host.containers.internal,host.wslc.internal";
const ADDED = mine ? 2 : 0;
const DISTRO = "Ubuntu-24.04";
const CERT_VARS = ["SSL_CERT_FILE", "REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE", "GIT_SSL_CAINFO", "NODE_EXTRA_CA_CERTS"];
const BUNDLE_PATH = "/etc/ssl/quayside/ca-bundle.crt";
const SIGN_IN_NOTE = "Your proxy sign-in is written into the engine's settings, where only root can read it.";

const row = (engine: EngineKind, name: string, state: EngineNetwork["state"], summary: string, more: Partial<EngineNetwork> = {}): EngineNetwork => ({
  engine,
  name,
  state,
  summary,
  proxy: null,
  certificates: null,
  matches: null,
  changes: [],
  restart: false,
  elsewhere: null,
  notes: [],
  ...more,
});

const what = mine ? `${PROXY} and ${ADDED} added certificates` : "";
const restartChange: EngineChange = {
  kind: "restart",
  target: "systemctl restart docker",
  detail: "Restarts Docker Engine so it reads them. Running containers stop; ones with a restart policy start again.",
};

function dockerChanges(): EngineChange[] {
  return [
    { kind: "write", target: "/etc/systemd/system/docker.service.d/quayside-proxy.conf", detail: "Gives dockerd the proxy from /etc/quayside/proxy.env." },
    { kind: "write", target: "/etc/quayside/proxy.env", detail: `HTTP_PROXY, HTTPS_PROXY and NO_PROXY, for ${PROXY}, with your proxy sign-in. Only root can read it.` },
    { kind: "write", target: "/usr/local/share/ca-certificates/quayside/", detail: "Contoso TLS Inspection Root and Contoso Build Mirror CA" },
    { kind: "run", target: "update-ca-certificates", detail: "Adds them to the distro's trusted certificates." },
    { kind: "run", target: "systemctl daemon-reload", detail: "systemd reads the drop-in." },
    restartChange,
  ];
}

function nativePodmanChanges(): EngineChange[] {
  return [
    {
      kind: "write",
      target: "/home/you/.config/containers/containers.conf.d/quayside-proxy.conf",
      detail: `Podman pulls and builds through ${what}, with Quayside's certificate bundle as SSL_CERT_FILE.`,
    },
  ];
}

const applied = (engine: EngineKind, name: string, notes: string[] = []) =>
  mine
    ? row(engine, name, "applied", `Pulls go through ${what}, as Quayside's do.`, { proxy: PROXY, certificates: ADDED, matches: true, notes })
    : row(engine, name, "applied", "Pulls connect directly. Quayside has no proxy or certificates to add.", { certificates: 0, matches: true });

/** Each engine's row as the scenario starts. */
function initial(engine: EngineKind): EngineNetwork {
  switch (engine) {
    case "windows":
      return row(
        "windows",
        "Windows Containers",
        "unsupported",
        "Quayside can't set the Windows engine's proxy yet: it goes in its daemon.json, in a folder only administrators can change. It trusts the certificates Windows trusts for the whole PC.",
        { elsewhere: "C:\\ProgramData\\Quayside Windows Engine\\config\\daemon.json, as administrator" },
      );
    case "wslc":
      return row(
        "wslc",
        "WSL Containers",
        "unsupported",
        "WSL Containers has no proxy or certificate setting yet: WSL starts its engine without them, so pulls connect directly. New containers still get both from the switches below.",
        { notes: ["microsoft/WSL#40981 asks for a proxy setting."] },
      );
    case "apple":
      return row("apple", "Apple Containers", "readOnly", "Apple's container services pull with your Mac's proxy settings and trust the certificates in your keychain.", {
        elsewhere: "System Settings > Network, and Keychain Access for certificates",
      });
    case "podman":
      if (onLinux) {
        if (is("pending")) return row("podman", "Podman", "notApplied", `Podman doesn't have Quayside's ${what} yet.`, { changes: nativePodmanChanges(), matches: false });
        return applied("podman", "Podman");
      }
      return row("podman", "Podman", "stopped", "Podman machine podman-machine-default is stopped. Start it to check its proxy and certificates.");
    case "docker": {
      if (onMac) {
        return row("docker", "Colima", "readOnly", mine ? `Colima sets its own proxy and pulls through ${PROXY}, the same as Quayside. Colima's VM keeps its own trusted certificates.` : "Colima sets its own proxy and pulls directly.", {
          proxy: mine ? PROXY : null,
          matches: true,
          elsewhere: "the proxy variables set when you run colima start",
        });
      }
      if (onLinux) {
        return row("docker", "Docker Engine", "readOnly", mine ? "Docker Engine sets its own proxy and pulls directly. dockerd trusts the system's certificates. Add yours with update-ca-certificates." : "Docker Engine sets its own proxy and pulls directly.", {
          matches: !mine,
          elsewhere: "a systemd drop-in for docker.service, or \"proxies\" in /etc/docker/daemon.json",
        });
      }
      const name = `Docker Engine in ${DISTRO}`;
      if (is("pending") || is("pull")) {
        return row("docker", name, "notApplied", `Docker Engine pulls directly; Quayside uses ${PROXY}.`, { certificates: 0, matches: false, changes: dockerChanges(), restart: true, notes: [SIGN_IN_NOTE] });
      }
      if (is("restart")) {
        return row("docker", name, "needsRestart", `Quayside wrote ${what} into ${DISTRO}. Docker Engine uses them once it restarts.`, {
          certificates: ADDED,
          matches: true,
          changes: [restartChange],
          restart: true,
          notes: [SIGN_IN_NOTE],
        });
      }
      if (is("desktop")) {
        return row("docker", "Docker Desktop", "readOnly", "Docker Desktop pulls through its own proxy, which follows its proxy settings. Docker Desktop trusts the certificates in Windows' certificate store.", {
          elsewhere: "Docker Desktop's Settings > Resources > Proxies",
        });
      }
      return applied("docker", name, mine ? [SIGN_IN_NOTE] : []);
    }
  }
}

const rows = new Map<EngineKind, EngineNetwork>();
const rowOf = (engine: EngineKind) => {
  if (!rows.has(engine)) rows.set(engine, initial(engine));
  return { ...rows.get(engine)! };
};

const after = <T,>(ms: number, value: () => T) => new Promise<T>((resolve) => window.setTimeout(() => resolve(value()), ms));
const fail = (message: string) => Promise.reject({ code: "invalidInput", message, detail: null });

function apply(engine: EngineKind, restart: boolean): EngineNetwork {
  const current = rowOf(engine);
  const done = engine === "podman" ? applied("podman", current.name) : applied(engine, current.name, mine ? [SIGN_IN_NOTE] : []);
  let next = current;
  if (current.state === "notApplied") {
    next = current.restart && !restart
      ? row(engine, current.name, "needsRestart", `Quayside wrote ${what} into ${DISTRO}. Docker Engine uses them once it restarts.`, {
          certificates: ADDED,
          matches: true,
          changes: [restartChange],
          restart: true,
          notes: current.notes,
        })
      : done;
  } else if (current.state === "needsRestart" && restart) {
    next = done;
  }
  rows.set(engine, next);
  return { ...next };
}

// ───────────── The container switches ─────────────

/** What the policy in `?policy=` sets for a container switch: a value alone locks it. */
function pinned(key: string): { value: boolean; locked: boolean } | null {
  const network = policySection("network");
  const raw = network?.[key];
  if (raw === undefined) return null;
  if (raw && typeof raw === "object") {
    const { value, locked } = raw as { value?: unknown; locked?: unknown };
    return { value: value === true, locked: locked !== false };
  }
  return { value: raw === true || raw === 1 || raw === "true", locked: true };
}

const switches = {
  proxy: pinned("containerProxy")?.value ?? is("applied"),
  certificates: pinned("containerCertificates")?.value ?? is("applied"),
};

function containersView(): ContainersNetwork {
  const locks = { proxy: !!pinned("containerProxy")?.locked, certificates: !!pinned("containerCertificates")?.locked };
  const variables: { name: string; value: string }[] = [];
  if (switches.proxy && proxyUrl) {
    for (const [name, value] of [
      ["HTTP_PROXY", proxyUrl],
      ["HTTPS_PROXY", proxyUrl],
      ["NO_PROXY", NO_PROXY],
    ]) {
      variables.push({ name, value }, { name: name.toLowerCase(), value });
    }
  }
  const bundled = switches.certificates && ADDED > 0;
  if (bundled) variables.push(...CERT_VARS.map((name) => ({ name, value: BUNDLE_PATH })));
  const folder = onLinux ? "/home/you/.quayside/container-certificates" : onMac ? "/Users/you/.quayside/container-certificates" : "C:\\Users\\you\\.quayside\\container-certificates";
  return {
    proxy: switches.proxy,
    certificates: switches.certificates,
    locks,
    variables,
    bundle: bundled ? `${folder}${onLinux || onMac ? "/" : "\\"}ca-bundle.crt` : null,
    added: ADDED,
    proxyHost: mine ? PROXY : null,
    loopback: false,
    signInLeftOut: mine,
  };
}

/** The insight a pull failing on an untrusted certificate brings, for `?scenario=w1-proxy-engines-pull`. */
export function pullInsight(engine: EngineKind): Insight | null {
  if (!is("pull") || engine !== "docker") return null;
  const message = "Get \"https://registry-1.docker.io/v2/\": tls: failed to verify certificate: x509: certificate signed by unknown authority";
  return {
    id: "pullNetwork:certificate",
    kind: "pullNetwork",
    severity: "problem",
    subject: { kind: "engine", id: "", name: "Docker Engine" },
    title: `Pulls fail on a certificate Docker Engine in ${DISTRO} doesn't trust`,
    detail: `Pulling nginx:1.29 failed: ${message}. The registry, or a proxy that inspects HTTPS, presented a certificate signed by an authority the engine doesn't trust. Quayside's own connections go through ${PROXY} and trust 2 added certificates.`,
    recommendation: `Apply Quayside's proxy and certificates to Docker Engine in ${DISTRO} in Settings > Network.`,
    evidence: [`nginx:1.29: ${message}`, `Quayside's proxy: ${PROXY}`, `Settings > Network, Docker Engine in ${DISTRO}: Docker Engine pulls directly; Quayside uses ${PROXY}.`],
    action: { kind: "open", href: "/settings?section=network", label: "Open Network Settings" },
  };
}

export const handlers: Record<string, Handler> = {
  network_engine_status: (args) => (args.refresh ? after(400, () => rowOf(args.engine as EngineKind)) : rowOf(args.engine as EngineKind)),
  network_engine_apply: (args) => {
    const engine = args.engine as EngineKind;
    if (engine !== "docker" && engine !== "podman") return fail(`Quayside can't set ${rowOf(engine).name}'s proxy.`);
    return after(args.restart ? 1600 : 900, () => apply(engine, !!args.restart));
  },
  network_containers_status: () => containersView(),
  network_containers_save: (args) => {
    const locks = containersView().locks;
    const proxy = args.proxy as boolean | null;
    const certificates = args.certificates as boolean | null;
    if ((proxy != null && locks.proxy && proxy !== switches.proxy) || (certificates != null && locks.certificates && certificates !== switches.certificates)) {
      return fail("Your organization sets this, so it can't be changed here.");
    }
    if (proxy != null) switches.proxy = proxy;
    if (certificates != null) switches.certificates = certificates;
    return containersView();
  },
};
