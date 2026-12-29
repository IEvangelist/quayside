import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import type { DiffLine } from "./ai";
import { call, type EngineKind } from "./api";
import { t } from "./i18n";
import { useNetwork } from "./network";

/**
 * Proxies and certificates inside engines and the containers they run (`src-tauri/src/engine/proxy`):
 * each engine's row in Settings > Network, with Apply where Quayside runs the engine, and the two
 * switches that pass the proxy and the added certificates to new containers. Registry mirrors
 * (`lib/mirrors.ts`) show and apply their engine rows the same way, through an `EngineTopic`.
 */

export type ApplyState = "applied" | "needsRestart" | "notApplied" | "readOnly" | "unsupported" | "stopped" | "failed";
export type ChangeKind = "write" | "remove" | "run" | "restart";

/** One thing Apply does, for its preview. */
export interface EngineChange {
  kind: ChangeKind;
  /** A file, a folder or a command. */
  target: string;
  detail: string;
}

/** An engine's row of settings Quayside can apply: its proxy, or its registry mirrors. */
export interface ApplyRow {
  engine: EngineKind;
  /** "Docker Engine in Ubuntu-24.04", "Docker Desktop", "Podman machine podman-machine-default". */
  name: string;
  state: ApplyState;
  summary: string;
  /** Whether what it uses matches Quayside's settings, when Quayside can tell. */
  matches: boolean | null;
  /** What Apply does. Empty when it has nothing to do. */
  changes: EngineChange[];
  /** Applying takes effect when the engine restarts, which stops its running containers. */
  restart: boolean;
  /** Where to change it, for an engine Quayside only reads. */
  elsewhere: string | null;
  notes: string[];
  /** The setting to paste there. */
  snippet?: string | null;
  /** The file Apply edits, before and after, for its preview. */
  diff?: { path: string; lines: DiffLine[] } | null;
}

export interface EngineNetwork extends ApplyRow {
  /** What the engine pulls through now, `proxy.contoso.com:8080`, or null for directly or unknown. */
  proxy: string | null;
  /** How many of the added certificates it trusts, when Quayside can tell. */
  certificates: number | null;
}

/** One kind of settings each engine has a row for in Settings, read and applied the same way. */
export interface EngineTopic<R extends ApplyRow = ApplyRow> {
  /** The list's accessible name. */
  label: string;
  key: (engine: EngineKind) => unknown[];
  status: (engine: EngineKind, refresh: boolean) => Promise<R>;
  apply: (engine: EngineKind, restart: boolean) => Promise<R>;
  /** What an engine reads when it restarts, for the confirmation: "Quayside's proxy and certificates". */
  reads: string;
  /** What the list says before any engine is installed. */
  empty: string;
  /** The row's button when the engine has to read the settings again, without stopping anything. */
  reloadLabel(row: R): string;
  /** The name of a row's Check Again button, which has only an icon: "Check Docker Engine again". */
  checkLabel(name: string): string;
}

export interface ContainerVariable {
  name: string;
  value: string;
}

/** The container switches, and what new containers get now. */
export interface ContainersNetwork {
  proxy: boolean;
  certificates: boolean;
  locks: { proxy: boolean; certificates: boolean };
  variables: ContainerVariable[];
  /** Where the bundle is on this computer, while new containers get it. */
  bundle: string | null;
  /** Certificates added, the organization's included. */
  added: number;
  /** The proxy containers would get, even while the switch is off. */
  proxyHost: string | null;
  /** The proxy is an address on this computer, which containers reach only when it listens beyond loopback. */
  loopback: boolean;
  signInLeftOut: boolean;
}

export const BUNDLE_PATH = "/etc/ssl/quayside/ca-bundle.crt";
export const CERT_VARIABLES = ["SSL_CERT_FILE", "REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE", "GIT_SSL_CAINFO", "NODE_EXTRA_CA_CERTS"];

export const engineNetworkApi = {
  status: (engine: EngineKind, refresh: boolean) => call<EngineNetwork>("network_engine_status", { engine, refresh }),
  apply: (engine: EngineKind, restart: boolean) => call<EngineNetwork>("network_engine_apply", { engine, restart }),
  containers: () => call<ContainersNetwork>("network_containers_status"),
  saveContainers: (change: { proxy?: boolean; certificates?: boolean }) =>
    call<ContainersNetwork>("network_containers_save", { proxy: change.proxy ?? null, certificates: change.certificates ?? null }),
};

export const ENGINE_NETWORK_KEY = ["network", "engine"];
export const CONTAINERS_NETWORK_KEY = ["network", "containers"];

export const engineNetworkKey = (engine: EngineKind) => [...ENGINE_NETWORK_KEY, engine];

/** Settings > Network's Engines rows: each engine's proxy and certificates. */
export const proxyTopic: EngineTopic<EngineNetwork> = {
  get label() { return t("engineNetwork.proxyTopic.label", "Engines"); },
  key: engineNetworkKey,
  status: (engine, refresh) => engineNetworkApi.status(engine, refresh),
  apply: (engine, restart) => engineNetworkApi.apply(engine, restart),
  get reads() { return t("engineNetwork.proxyTopic.reads", "Quayside's proxy and certificates"); },
  get empty() { return t("engineNetwork.proxyTopic.empty", "No engine is installed here yet. Once one is, its proxy and certificates show here."); },
  reloadLabel: (row) => t("engineNetwork.proxyTopic.restart", "Restart {{engine}}", { engine: shortName(row) }),
  checkLabel: (name) => t("engineNetwork.proxyTopic.check", "Check {{name}} again", { name }),
};

/** One engine's row. Read when Settings shows it, kept a minute by the backend; nothing polls. */
export function useEngineNetwork(engine: EngineKind, enabled = true) {
  return useQuery({ queryKey: engineNetworkKey(engine), queryFn: () => engineNetworkApi.status(engine, false), enabled, staleTime: 60_000, refetchOnWindowFocus: false });
}

/** The container switches. The Run dialog reads them too, to say what a new container gets. */
export function useContainerNetwork(enabled = true) {
  return useQuery({ queryKey: CONTAINERS_NETWORK_KEY, queryFn: engineNetworkApi.containers, enabled, staleTime: 30_000, refetchOnWindowFocus: false });
}

/** Reads the engines' rows and the switches again whenever the network settings change: a new proxy, sign-in or certificate. */
export function useFollowNetwork() {
  const client = useQueryClient();
  const at = useNetwork().dataUpdatedAt;
  useEffect(() => {
    if (!at) return;
    void client.invalidateQueries({ queryKey: ENGINE_NETWORK_KEY });
    void client.invalidateQueries({ queryKey: CONTAINERS_NETWORK_KEY });
  }, [at, client]);
}

/** The word an engine's lamp shows. */
export function stateWord(row: Pick<ApplyRow, "state" | "matches">): string {
  switch (row.state) {
    case "applied":
      return t("engineNetwork.stateWord.applied", "Applied");
    case "needsRestart":
      return t("engineNetwork.stateWord.needsRestart", "Needs restart");
    case "notApplied":
      return t("engineNetwork.stateWord.notApplied", "Not applied");
    case "readOnly":
      return row.matches === false ? t("engineNetwork.stateWord.differs", "Differs") : t("engineNetwork.stateWord.setElsewhere", "Set elsewhere");
    case "unsupported":
      return t("engineNetwork.stateWord.unsupported", "Not supported");
    case "stopped":
      return t("engineNetwork.stateWord.stopped", "Not running");
    case "failed":
      return t("engineNetwork.stateWord.failed", "Couldn't check");
  }
}

/** What the row's button does, if it has one. */
export function rowAction(row: Pick<ApplyRow, "state" | "changes">): "apply" | "restart" | null {
  if (row.state === "notApplied" && row.changes.length > 0) return "apply";
  if (row.state === "needsRestart") return "restart";
  return null;
}

/** "Docker Engine" from "Docker Engine in Ubuntu-24.04", for button labels. */
export function shortName(row: Pick<ApplyRow, "engine" | "name">): string {
  // i18n-ignore-start: product names
  if (row.engine === "docker" && row.name.startsWith("Docker Engine")) return "Docker Engine";
  if (row.engine === "podman") return "Podman";
  // i18n-ignore-end
  return row.name;
}

/** "a, b and c". */
export function listOf(items: string[]): string {
  if (items.length <= 1) return items.join("");
  return t("engineNetwork.listOf.joined", "{{items}} and {{last}}", { items: items.slice(0, -1).join(", "), last: items[items.length - 1] });
}

/** Running containers that stop when the engine restarts, named, with the rest counted. */
export function stoppingSentence(names: string[], max = 3): string {
  if (!names.length) return t("engineNetwork.stoppingSentence.none", "No containers are running, so nothing stops.");
  const shown = names.slice(0, max);
  const more = names.length - shown.length;
  const list = more > 0 ? t("engineNetwork.stoppingSentence.andMore", { one: "{{names}} and {{count}} more", other: "{{names}} and {{count}} more" }, { names: shown.join(", "), count: more }) : listOf(shown);
  return t("engineNetwork.stoppingSentence.named", { one: "Running container {{list}} stops; ones with a restart policy start again.", other: "Running containers {{list}} stop; ones with a restart policy start again." }, { count: names.length, list });
}

/** The variables a manifest shows: one per name, upper case, since each proxy variable also comes in lower case. */
export function shownVariables(view: Pick<ContainersNetwork, "variables">): ContainerVariable[] {
  return view.variables.filter((v) => v.name === v.name.toUpperCase());
}

/** The Run dialog's note: what a new container gets from Settings > Network, or null when nothing. */
export function runNote(view: ContainersNetwork | undefined): { title: string; detail: string } | null {
  if (!view) return null;
  const proxy = view.variables.some((v) => v.name === "HTTPS_PROXY" || v.name === "HTTP_PROXY");
  const certs = !!view.bundle;
  if (!proxy && !certs) return null;
  const title = proxy && certs ? t("engineNetwork.runNote.both", "Proxy and certificates passed in") : proxy ? t("engineNetwork.runNote.proxy", "Proxy passed in") : t("engineNetwork.runNote.certificates", "Certificates passed in");
  const known = view.proxyHost != null;
  const detail = t(
    "engineNetwork.runNote.detail",
    {
      proxy: "This container gets HTTP_PROXY, HTTPS_PROXY and NO_PROXY for {{host}}, from Settings > Network. Variables you set here win.",
      anyProxy: "This container gets HTTP_PROXY, HTTPS_PROXY and NO_PROXY for the proxy, from Settings > Network. Variables you set here win.",
      both: "This container gets HTTP_PROXY, HTTPS_PROXY and NO_PROXY for {{host}}, and the added certificates at {{path}}, from Settings > Network. Variables you set here win.",
      bothAnyProxy: "This container gets HTTP_PROXY, HTTPS_PROXY and NO_PROXY for the proxy, and the added certificates at {{path}}, from Settings > Network. Variables you set here win.",
      other: "This container gets the added certificates at {{path}}, from Settings > Network. Variables you set here win.",
    },
    { select: !proxy ? "certificates" : certs ? (known ? "both" : "bothAnyProxy") : known ? "proxy" : "anyProxy", host: view.proxyHost ?? "", path: BUNDLE_PATH },
  );
  return { title, detail };
}

/** The proxy switch's hint. */
export function proxyHint(view: ContainersNetwork): string {
  if (!view.proxyHost) return t("engineNetwork.proxyHint.none", "No proxy is set in Settings > Network, so new containers get nothing from this yet.");
  const passed = t("engineNetwork.proxyHint.passed", "Containers you run, apps you start and Docker API clients get HTTP_PROXY, HTTPS_PROXY and NO_PROXY for {{host}}, unless they set their own.", { host: view.proxyHost });
  const signIn = view.signInLeftOut ? ` ${t("engineNetwork.proxyHint.signInLeftOut", "Your proxy sign-in stays out, since anyone who can inspect a container can read its variables.")}` : "";
  const loopback = view.loopback
    ? ` ${t("engineNetwork.proxyHint.loopback", "{{host}} is on this computer, so containers get it at {{dockerHost}}, or {{podmanHost}} on Podman. Containers of Docker Engine in a WSL distro can't reach it there.", { host: view.proxyHost, dockerHost: "host.docker.internal", podmanHost: "host.containers.internal" })}`
    : "";
  return `${passed}${signIn}${loopback}`;
}

/** The certificate switch's hint. */
export function certificatesHint(view: ContainersNetwork): string {
  if (!view.added) return t("engineNetwork.certificatesHint.none", "No certificates are added, so new containers keep their own. Add one above and they get it with this computer's trusted certificates.");
  return t(
    "engineNetwork.certificatesHint.added",
    {
      one: "New containers get this computer's trusted certificates and the added certificate in one bundle, mounted read-only at {{path}}, with {{variables}} pointing at it. Java's trust store isn't covered.",
      other: "New containers get this computer's trusted certificates and the {{count}} added certificates in one bundle, mounted read-only at {{path}}, with {{variables}} pointing at it. Java's trust store isn't covered.",
    },
    { count: view.added, path: BUNDLE_PATH, variables: listOf(CERT_VARIABLES) },
  );
}
