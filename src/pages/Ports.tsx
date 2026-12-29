import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Ban,
  Blocks,
  Box,
  CircleAlert,
  CircleCheck,
  CircleDashed,
  CircleDot,
  CircleX,
  Copy,
  Ellipsis,
  ExternalLink,
  Globe,
  Group,
  Info,
  LoaderCircle,
  Lock,
  MonitorDown,
  Pause,
  RotateCw,
  Route,
  ScanSearch,
  ShieldCheck,
  ShipWheel,
  Star,
  StarOff,
  TriangleExclamationPoint,
  Unplug,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Button as AriaButton, Cell, Dialog, Heading, Input, Label, Link, Modal, ModalOverlay, Row, Table, TableBody, TableHeader, TextField } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { CopyButton } from "../components/DetailLayout";
import { NoResults } from "../components/NoResults";
import { PageHeading } from "../components/PageHeading";
import { Section } from "../components/Section";
import { Snippet } from "../components/Snippet";
import { Lamp, openPort, type LampSpec } from "../components/status";
import { ActionMenu, Banner, Button, EmptyState, IconButton, SearchFilter, Segmented, SkeletonRows, type MenuAction } from "../components/ui";
import { RemoteAddress, RemoteHolder, remoteStatus, useForwarding } from "../components/RemotePorts";
import { useActivity } from "../lib/activity";
import { engineCli, engineNames } from "../lib/api";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { useActiveKind, useEngine } from "../lib/engine";
import {
  candidatesAfter,
  checkPort,
  dynamicMoved,
  endpointsApi,
  freeingSteps,
  holdersOf,
  isRelay,
  parsePort,
  programName,
  rangeText,
  rememberBrowserPort,
  urlOf,
  useBrowserPorts,
  useEndpoints,
  useOwners,
  useProbes,
  useReserved,
  webPorts,
  type Endpoint,
  type Owner,
  type PortCheck,
  type Probe,
  type Reserved,
} from "../lib/endpoints";
import { kubeApi } from "../lib/kube";
import { useT } from "../lib/i18n";
import { routesOfEndpoint, useListening, useRoutes, type DomainRoute } from "../lib/localDomains";
import { looksInfra, podOfEndpoint, useNothingInside, usePods, type Pod } from "../lib/podman";
import { isOpenHere } from "../lib/remotePorts";
import { portHost } from "../lib/remoteEngines";
import { matches, SortableColumn, sortBy, TableFrame, useListState } from "../lib/list";
import { formatCount, pluralize } from "../lib/format";

type ColumnId = "address" | "name" | "status" | "target" | "holder" | "engine" | "actions";

const COLUMNS: (ColumnSpec & { id: ColumnId; label: string; className: string; sortable: boolean })[] = [
  { id: "address", label: "Address", className: "", min: 128, max: 240, grow: 1, sortable: true },
  { id: "status", label: "Status", className: "", min: 132, max: 320, grow: 1, sortable: true },
  { id: "target", label: "Goes to", className: "", min: 140, max: 340, grow: 1, sortable: true },
  { id: "holder", label: "Held by", className: "", min: 112, max: 240, hide: 2, sortable: true },
  { id: "engine", label: "Engine", className: "", min: 96, max: 200, hide: 1, sortable: true },
  { id: "actions", label: "Actions", className: "col-actions-wide", fixed: true, sortable: false },
];

/** With local domains on, each port's name follows its address. */
// With names on, the address keeps room for a five-digit port such as localhost:18888.
const NAMED_COLUMNS: typeof COLUMNS = [{ ...COLUMNS[0], min: 156 }, { id: "name", label: "Name", className: "", min: 128, max: 260, grow: 1, sortable: true }, ...COLUMNS.slice(1)];

type Show = "all" | "web" | "problems";

const reachText = { everywhere: "Every network interface", thisComputer: "This computer only", address: "This address only" } as const;

/** What answers at an endpoint, as a lamp and the line under it. `emptyInside`: Podman's forwarder answered, but nothing listens in the container. */
export function statusOf(e: Endpoint, probe: Probe | undefined, emptyInside = false): { lamp: LampSpec; detail: string | null } {
  if (e.phase === "paused") return { lamp: { tone: "idle", label: "Paused", icon: Pause }, detail: "Nothing answers while it's paused" };
  if (e.phase === "restarting") return { lamp: { tone: "warn", label: "Restarting", icon: LoaderCircle, spin: true }, detail: null };
  if (e.phase === "starting") return { lamp: { tone: "info", label: "Starting", icon: LoaderCircle, spin: true }, detail: "kubectl is opening the port" };
  if (e.protocol === "udp") return { lamp: { tone: "idle", label: "UDP", icon: CircleDashed }, detail: "Quayside checks TCP ports" };
  if (!e.check) return { lamp: { tone: "idle", label: "Not checked", icon: CircleDashed }, detail: `Published on ${e.hostIp ?? "one address"} only` };
  if (!probe) return { lamp: { tone: "info", label: "Checking…", icon: LoaderCircle, spin: true }, detail: null };
  const a = probe.answer;
  switch (a.kind) {
    case "http": {
      const [tone, icon] = a.status >= 500 ? (["danger", CircleX] as const) : a.status >= 400 ? (["warn", CircleAlert] as const) : (["ok", CircleCheck] as const);
      const detail = a.title ?? (a.redirect ? `Redirects to ${a.redirect}` : a.landed ? `Lands on ${a.landed}` : a.contentType);
      return { lamp: { tone, label: `HTTP ${a.status}`, icon }, detail };
    }
    case "https":
      return {
        lamp: { tone: "ok", label: "HTTPS", icon: Lock },
        detail: a.trusted ? (a.title ?? (a.redirect ? `Redirects to ${a.redirect}` : a.status ? `HTTP ${a.status}` : null)) : "Its certificate isn't trusted here",
      };
    case "tcp":
      if (emptyInside) return { lamp: { tone: "warn", label: "No reply", icon: TriangleExclamationPoint }, detail: "Nothing listens inside the container" };
      return { lamp: { tone: "info", label: "TCP open", icon: CircleDot }, detail: a.banner ?? (a.slow ? "No HTTP answer within a second" : "Answers, but not with HTTP") };
    case "noReply":
      return { lamp: { tone: "warn", label: "No reply", icon: TriangleExclamationPoint }, detail: "Nothing listens behind it" };
    case "closed":
      return { lamp: { tone: "danger", label: "Closed", icon: CircleX }, detail: "Nothing listens on this port" };
  }
}

const STATUS_RANK: Record<string, number> = { closed: 0, noReply: 1, http: 2, https: 3, tcp: 4 };

/** The page a target opens, if it has one. A pod's port opens the pod. */
function targetHref(e: Endpoint, pod?: Pick<Pod, "name">): string | null {
  const t = e.target;
  if (pod) return `/pods/${encodeURIComponent(pod.name)}`;
  switch (t.kind) {
    case "container":
      return `/containers/${encodeURIComponent(t.id)}`;
    case "service":
      return `/apps/${encodeURIComponent(t.app)}`;
    case "sandbox":
      return "/sandboxes";
    case "forward":
      return "/kubernetes";
    case "domains":
      return "/settings?section=local-domains";
    default:
      return null;
  }
}

/** Words for what's behind a port, for search, sorting and labels. */
function targetText(e: Endpoint, pod?: Pick<Pod, "name">): string {
  const t = e.target;
  switch (t.kind) {
    case "container":
      return pod ? `${pod.name} ${t.name}` : t.name;
    case "service":
      return `${t.app} ${t.service} ${t.container}`;
    case "sandbox":
      return t.name;
    case "forward":
      return `${t.resource} ${t.namespace} ${t.context}`;
    case "domains":
      return "Local domains";
    default:
      return e.address;
  }
}

function containerNameOf(e: Endpoint): string | null {
  const t = e.target;
  return t.kind === "container" ? t.name : t.kind === "service" ? t.container : null;
}

function engineText(e: Endpoint): string {
  if (e.remote) return e.remote.engine;
  return e.engine ? engineNames[e.engine] : e.target.kind === "domains" ? "Quayside" : "Kubernetes";
}

/** Whether a port is on this computer: every port but a remote engine's that isn't forwarded here. */
function onThisComputer(e: Endpoint): boolean {
  return !e.remote || (!!e.remote.forward && isOpenHere(e.remote.forward));
}

/** Whether Open in Browser can open a port: a live TCP one here, a remote engine's once its forward listens, or one its host publishes where this computer reaches it. */
function openableOf(e: Endpoint): boolean {
  if (e.protocol !== "tcp" || e.phase !== "live") return false;
  const side = e.remote;
  if (!side) return true;
  return side.forward && isOpenHere(side.forward) ? side.forward.state.kind === "listening" : portHost(side.hostIp) != null;
}

/** The container behind a remote engine's port, for Forward to This Computer. */
function remoteContainer(e: Endpoint): { id: string; name: string } | null {
  const t = e.target;
  if (t.kind === "container") return { id: t.id, name: t.name };
  if (t.kind === "service") return { id: t.containerId, name: t.container };
  if (t.kind === "sandbox") return { id: t.containerId, name: t.name };
  return null;
}

function needsLook(e: Endpoint, probe: Probe | undefined, owners: Owner[] | undefined, emptyInside = false): boolean {
  const forward = e.remote?.forward;
  if (forward && (forward.state.kind === "failed" || forward.state.kind === "reconnecting" || forward.problem)) return true;
  const kind = probe?.answer.kind;
  return (e.phase === "live" && (kind === "noReply" || kind === "closed" || (kind === "tcp" && emptyInside))) || holdersOf(e, owners).others.length > 0;
}

function Target({ e, pod }: { e: Endpoint; pod?: Pick<Pod, "name"> }) {
  const t = e.target;
  const to = (
    <span className="ports-to">
      <span aria-hidden="true">→ </span>
      <span className="visually-hidden">to port </span>
      {t.port}/{e.protocol}
    </span>
  );
  const title = (icon: LucideIcon, label: string, href: string | null, sub: ReactNode) => {
    const Icon = icon;
    return (
      <span className="cell-primary">
        <span className="ports-target">
          <Icon size={14} className="ports-target-icon" aria-hidden="true" />
          {href ? (
            <Link className="cell-title cell-link" href={href} translate="no">
              <span title={label}>{label}</span>
            </Link>
          ) : (
            <span className="cell-title mono" translate="no" title={label}>
              {label}
            </span>
          )}
        </span>
        <span className="cell-sub">{sub}</span>
      </span>
    );
  };
  switch (t.kind) {
    case "container":
      return pod ? title(Group, pod.name, targetHref(e, pod), <>Pod {to}</>) : title(Box, t.name, targetHref(e), to);
    case "service":
      return title(Blocks, `${t.app} / ${t.service}`, targetHref(e), (
        <>
          <span translate="no">{t.container}</span> {to}
        </>
      ));
    case "sandbox":
      return title(ShieldCheck, t.name, targetHref(e), <>Sandbox {to}</>);
    case "forward":
      return title(ShipWheel, t.resource, null, (
        <>
          <span translate="no">{t.namespace}</span> on <span translate="no">{t.context}</span> {to}
        </>
      ));
    case "domains":
      return title(Globe, "Local domains", targetHref(e), <>{`${pluralize(t.names, "name")} · ${t.https ? "HTTPS" : "HTTP"}`}</>);
    default:
      return <span className="subtle">{e.address}</span>;
  }
}

/** A port's local domain names: the first opens in the browser, and the rest are counted. */
function NameCell({ e, names, openable }: { e: Endpoint; names: DomainRoute[]; openable: boolean }) {
  if (e.target.kind === "domains") return <span className="subtle">Every name</span>;
  const shown = names.find((r) => r.url) ?? names[0];
  if (!shown) {
    return (
      <span className="subtle" title="No name opens this port">
        —
      </span>
    );
  }
  const more = names.length - 1;
  return (
    <span className="cell-primary">
      {shown.url && openable ? (
        <AriaButton className="cell-title cell-link mono ports-address" onPress={() => openPort(shown.url!)}>
          <span title={`Open ${shown.url} in your browser`} translate="no">
            {shown.name}
          </span>
        </AriaButton>
      ) : (
        <span className="cell-title mono" translate="no" title={shown.name}>
          {shown.name}
        </span>
      )}
      <span className="cell-sub" title={more > 0 ? names.map((r) => r.name).join("\n") : undefined}>
        {more > 0 ? `and ${pluralize(more, "more name")}` : shown.url?.startsWith("https:") ? "HTTPS" : "HTTP"}
      </span>
    </span>
  );
}

function Holder({ e, owners, isError }: { e: Endpoint; owners: Owner[] | undefined; isError: boolean }) {
  if (e.remote) return <RemoteHolder e={e} owners={owners} isError={isError} />;
  if (!owners) return <span className="subtle">{isError ? "Unknown" : "…"}</span>;
  const { shown, others } = holdersOf(e, owners);
  if (!shown) {
    return (
      <span className="subtle" title="No program on this computer listens on it; the engine may forward it another way.">
        —
      </span>
    );
  }
  const clash = others[0];
  const relay = isRelay(shown, e);
  const ours = e.target.kind === "domains";
  const pid = shown.pid != null ? `PID ${shown.pid}` : "PID unknown";
  const role = ours ? "Local domains" : relay ? (e.target.kind === "forward" ? "Port-forward" : "Engine relay") : null;
  const explain = ours
    ? `Quayside listens on ${e.address} for local domains, and opens each name's container.`
    : relay
      ? e.target.kind === "forward"
        ? `kubectl forwards ${e.address} to ${e.target.resource}.`
        : `${engineText(e)} forwards ${e.address} to the container through ${shown.process ?? "this program"}.`
      : programName(shown);
  return (
    <span className="cell-primary">
      <span className="cell-title mono ports-program" translate="no" title={explain}>
        {shown.process ?? "Another user's program"}
      </span>
      {clash ? (
        <span className="cell-sub ports-clash" title={`${programName(clash)} listens on ${clash.address}:${clash.port} too, so programs on this computer may reach it instead.`}>
          <TriangleExclamationPoint size={12} aria-hidden="true" />
          <span>
            <span translate="no">{clash.process ?? "Another program"}</span> listens too
          </span>
        </span>
      ) : (
        <span className="cell-sub num">{role ? `${role} · ${pid}` : pid}</span>
      )}
    </span>
  );
}

export function PortsPage() {
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const list = useListState<ColumnId>({ sort: "address" });
  const saved = useBrowserPorts();
  const { endpoints, isPending, containers } = useEndpoints();
  const probes = useProbes(endpoints);
  // A remote engine's port that isn't forwarded is on its host: nothing here holds it.
  const ports = useMemo(() => (endpoints ?? []).filter(onThisComputer).map((e) => e.hostPort), [endpoints]);
  const owners = useOwners(ports);
  const reserved = useReserved();
  const [checking, setChecking] = useState(false);
  const all = useMemo(() => endpoints ?? [], [endpoints]);
  const here = useMemo(() => all.filter(onThisComputer), [all]);
  const forwarded = all.filter((e) => e.remote?.forward && isOpenHere(e.remote.forward)).length;
  const t = useT();
  const forwarding = useForwarding();
  const show = (list.filter as Show) ?? "all";
  // Local domains, while they're on: each container port's names.
  const routes = useRoutes();
  const namesOf = (e: Endpoint) => routesOfEndpoint(routes, e);
  const namedUrl = (e: Endpoint) => namesOf(e).find((r) => r.url)?.url ?? null;
  // Quayside's own listeners are rows too: list again as soon as they start, move or stop.
  const listening = useListening();
  const listened = useRef(listening);
  useEffect(() => {
    if (listened.current === listening) return;
    listened.current = listening;
    void queryClient.invalidateQueries({ queryKey: [engine, "endpoints"] });
  }, [listening, engine, queryClient]);

  const probeOf = (e: Endpoint) => (e.check ? probes.byCheck.get(e.check) : undefined);
  // Podman: a pod's ports belong to its infra container, shown as the pod; and ports its forwarder
  // answers for with nothing listening in the container.
  const infraTargets = useMemo(() => (endpoints ?? []).some((e) => e.target.kind === "container" && looksInfra(e.target)), [endpoints]);
  const pods = usePods({ enabled: infraTargets }).data;
  const podFor = (e: Endpoint) => podOfEndpoint(e, pods);
  const emptyInside = useNothingInside(endpoints, probes.byCheck, containers.data, pods);
  const problems = all.filter((e) => needsLook(e, probeOf(e), owners.data, emptyInside.has(e.id))).length;

  const visible = useMemo(() => {
    const filtered = all.filter((e) => {
      const probe = e.check ? probes.byCheck.get(e.check) : undefined;
      const kind = probe?.answer.kind;
      if (show === "web" && kind !== "http" && kind !== "https") return false;
      if (show === "problems" && !needsLook(e, probe, owners.data, emptyInside.has(e.id))) return false;
      const title = probe?.answer.kind === "http" || probe?.answer.kind === "https" ? probe.answer.title : null;
      const { shown, others } = holdersOf(e, owners.data);
      const names = routesOfEndpoint(routes, e).map((r) => r.name);
      return matches(list.query, e.address, String(e.hostPort), targetText(e, podOfEndpoint(e, pods)), engineText(e), title, shown?.process, ...others.map((o) => o.process), ...names);
    });
    return sortBy(filtered, list.sort, {
      address: (e) => e.hostPort * 2 + (e.protocol === "udp" ? 1 : 0),
      name: (e) => routesOfEndpoint(routes, e)[0]?.name ?? null,
      status: (e) => {
        const answer = e.check ? probes.byCheck.get(e.check)?.answer : undefined;
        const kind = answer?.kind === "tcp" && emptyInside.has(e.id) ? "noReply" : answer?.kind;
        return answer && kind ? STATUS_RANK[kind] * 1000 + (answer.kind === "http" ? answer.status : 0) : 9000;
      },
      target: (e) => targetText(e, podOfEndpoint(e, pods)),
      holder: (e) => holdersOf(e, owners.data).shown?.process ?? "",
      engine: (e) => engineText(e),
    });
  }, [all, show, list.query, list.sort, probes.byCheck, owners.data, emptyInside, pods, routes]);

  const layout = useColumnLayout("ports", routes ? NAMED_COLUMNS : COLUMNS, [visible, probes.byCheck, owners.data, routes], visible.map((e) => e.id).join(","));
  const columns = layout.columns;

  const checkAgain = async () => {
    setChecking(true);
    try {
      // The shared container list, so a refresh costs the same as the other pages' own.
      await queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
      const fresh = await endpointsApi.probe(probes.checks, true);
      queryClient.setQueryData(["endpoint-probes", probes.checks], fresh);
      void queryClient.invalidateQueries({ queryKey: ["port-owners"] });
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't check the ports", description: (e as { message: string }).message }, "failure");
    } finally {
      setChecking(false);
    }
  };

  const copy = (text: string, what: string) => void navigator.clipboard.writeText(text).then(() => notify({ tone: "ok", title: `Copied ${what}` }, "info"));

  const stopForward = async (id: string, shown: string) => {
    try {
      await kubeApi.forwardStop(id);
      notify({ tone: "ok", title: `Stopped forwarding ${shown}` }, "info");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't stop the port-forward", description: (e as { message: string }).message }, "failure");
    } finally {
      void queryClient.invalidateQueries({ queryKey: [engine, "endpoints"] });
      void queryClient.invalidateQueries({ queryKey: [engine, "kubeApps"] });
    }
  };

  const menuFor = (e: Endpoint): MenuAction[] => {
    const probe = probeOf(e);
    const openable = openableOf(e);
    const name = containerNameOf(e);
    const container = name ? containers.data?.find((c) => c.name === name) : undefined;
    const several = container ? webPorts(container.ports).length > 1 : false;
    const isDefault = name ? saved[name] === e.target.port : false;
    const goto: Record<string, string> = { container: "Open Container", service: "Open App", sandbox: "Open Sandboxes", forward: "Open Kubernetes", domains: "Open Local Domains" };
    const pod = podFor(e);
    const named = namedUrl(e);
    const bare = (url: string) => url.replace(/^https?:\/\//, "").replace(/\/$/, "");
    const gotoIcon = pod ? Group : e.target.kind === "service" ? Blocks : e.target.kind === "forward" ? ShipWheel : e.target.kind === "domains" ? Globe : Box;
    const side = e.remote;
    const remoteHere = !!side?.forward && isOpenHere(side.forward);
    const remoteItems: MenuAction[] = !side
      ? []
      : remoteHere
        ? [{ id: "unforward", label: t("remotePorts.action.stop", "Stop Forwarding"), icon: Unplug, separatorBefore: true }]
        : [
            {
              id: "forward",
              label: side.forward ? t("remotePorts.action.tryAgain", "Try Again") : t("remotePorts.action.forward", "Forward to This Computer"),
              icon: side.forward ? RotateCw : MonitorDown,
              disabled: e.protocol !== "tcp" || e.phase !== "live",
              separatorBefore: true,
            },
          ];
    return [
      { id: "open", label: "Open in Browser", icon: ExternalLink, disabled: !openable, hint: named ? bare(named) : undefined },
      ...(named ? [{ id: "open-address", label: `Open ${e.address}`, icon: ExternalLink, disabled: !openable }] : []),
      ...(side && remoteHere && portHost(side.hostIp)
        ? [{ id: "open-remote", label: t("remotePorts.action.openRemote", "Open {{address}}", { address: side.address }), icon: ExternalLink, disabled: !openable }]
        : []),
      { id: "copy", label: "Copy Address", icon: Copy, separatorBefore: true },
      { id: "copy-url", label: "Copy URL", icon: Copy, hint: (named ?? urlOf(e, probe?.answer)).replace(/\/$/, "") },
      ...(targetHref(e, pod) ? [{ id: "goto", label: pod ? "Open Pod" : (goto[e.target.kind] ?? "Open"), icon: gotoIcon, separatorBefore: true }] : []),
      ...(e.target.kind === "container" || e.target.kind === "service" ? [{ id: "trace", label: "Trace a Request…", icon: Route, disabled: e.phase !== "live" }] : []),
      ...(several
        ? [isDefault ? { id: "undefault", label: "Stop Opening This Port First", icon: StarOff } : { id: "default", label: "Open This Port First", icon: Star, hint: name ?? undefined }]
        : []),
      ...(e.target.kind === "forward" ? [{ id: "stop-forward", label: "Stop Forwarding", icon: Unplug, separatorBefore: true }] : []),
      ...remoteItems,
    ];
  };

  const run = (e: Endpoint, id: string) => {
    const probe = probeOf(e);
    const name = containerNameOf(e);
    switch (id) {
      case "open":
        openPort(namedUrl(e) ?? urlOf(e, probe?.answer));
        break;
      case "open-address":
        openPort(urlOf(e, probe?.answer));
        break;
      case "copy":
        copy(e.address, "address");
        break;
      case "copy-url":
        copy(namedUrl(e) ?? urlOf(e, probe?.answer), "URL");
        break;
      case "goto": {
        const href = targetHref(e, podFor(e));
        if (href) navigate(href);
        break;
      }
      case "trace": {
        const t = e.target;
        const id = t.kind === "container" ? t.id : t.kind === "service" ? t.containerId : null;
        if (id) navigate(`/containers/${encodeURIComponent(id)}?tab=network`);
        break;
      }
      case "default":
        if (name) {
          rememberBrowserPort(name, e.target.port);
          notify({ tone: "ok", title: `Open in Browser now opens ${e.address} for ${name}` }, "info");
        }
        break;
      case "undefault":
        if (name) {
          rememberBrowserPort(name, null);
          notify({ tone: "ok", title: `Open in Browser asks which port to open for ${name}` }, "info");
        }
        break;
      case "stop-forward":
        if (e.target.kind === "forward") void stopForward(e.target.id, `${e.address} to ${e.target.resource}`);
        break;
      case "forward": {
        const container = remoteContainer(e);
        if (container && e.remote) void forwarding.forward(container, e.target.port, e.remote.address);
        break;
      }
      case "unforward":
        if (e.remote?.forward) void forwarding.unforward(e.remote.forward);
        break;
      case "open-remote":
        if (e.remote) openPort(`http://${e.remote.address}/`);
        break;
    }
  };

  const checkedAt = probes.dataUpdatedAt ? new Date(probes.dataUpdatedAt).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : null;
  const engineName = activeInfo?.displayName ?? "the engine";

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Ports</PageHeading>
          {endpoints && (
            <span className="page-meta">
              {pluralize(all.length, "port")}
              {forwarded > 0 ? ` · ${t("remotePorts.page.forwarded", "{{count}} forwarded here", { count: forwarded })}` : ""}
              {problems > 0 ? ` · ${formatCount(problems)} ${problems === 1 ? "needs" : "need"} a look` : ""}
            </span>
          )}
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={RotateCw} isPending={checking} isDisabled={all.length === 0} onPress={() => void checkAgain()}>
            Check Again
          </Button>
          <Button variant="primary" icon={ScanSearch} onPress={() => setParams((p) => (p.set("check", "1"), p), { replace: true })}>
            Check a Port…
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter label="Filter ports" value={list.query} onChange={list.setQuery} placeholder="Filter by port, address or container…" />
          <Segmented<Show>
            label="Show"
            value={show}
            onChange={list.setFilter}
            options={[
              { id: "all", label: "All" },
              { id: "web", label: "Web" },
              { id: "problems", label: problems > 0 ? `Problems (${formatCount(problems)})` : "Problems" },
            ]}
          />
          <span className="toolbar-spacer" />
          <span className="subtle ports-checked" role="status">
            {probes.isFetching || checking ? "Checking…" : checkedAt ? `Checked at ${checkedAt}` : ""}
          </span>
        </div>
      )}

      {containers.error && (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={`Couldn't list containers from ${engineName}`}
          actions={
            <Button size="sm" isPending={containers.isRefetching} onPress={() => void containers.refetch()}>
              Try Again
            </Button>
          }
        >
          {containers.error.message} Container ports are missing below until it answers.
        </Banner>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        {isPending ? (
          <SkeletonRows label="Loading ports" header />
        ) : all.length === 0 ? (
          containers.error ? null : (
            <EmptyState
              art={<ContainerArt />}
              title="No published ports"
              actions={
                <Button onPress={() => setParams((p) => (p.set("check", "1"), p), { replace: true })} icon={ScanSearch}>
                  Check a Port…
                </Button>
              }
            >
              A port shows here once a running container publishes it, as <span className="mono ports-cli">{engineCli[engine]} run -p 8080:80</span> or a Compose file's{" "}
              <span className="mono">ports</span> do, and while Kubernetes forwards one from an app's page. Quayside then says what answers at each.
            </EmptyState>
          )
        ) : visible.length === 0 ? (
          <NoResults what="ports" query={list.query} onClear={list.clear} clearLabel="Clear Filters" />
        ) : (
          <TableFrame {...layout.containerProps}>
            <Table
              aria-label="Published ports"
              className="table ports-table"
              sortDescriptor={list.sort}
              onSortChange={list.setSort}
              onRowAction={(key) => {
                const e = all.find((x) => x.id === key);
                const href = e && targetHref(e, podFor(e));
                if (href) navigate(href);
              }}
            >
              <TableHeader columns={columns} dependencies={[layout.columnProps]}>
                {(col) => (
                  <SortableColumn id={col.id} className={col.className} allowsSorting={col.sortable} isRowHeader={col.id === "address"} {...layout.columnProps(col.id)}>
                    {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                  </SortableColumn>
                )}
              </TableHeader>
              <TableBody items={visible} dependencies={[columns, probes.byCheck, owners.data, owners.isError, saved, emptyInside, pods, routes]}>
                {(e) => {
                  const probe = probeOf(e);
                  const status = remoteStatus(e, t) ?? statusOf(e, probe, emptyInside.has(e.id));
                  const openable = openableOf(e);
                  const url = urlOf(e, probe?.answer);
                  const names = namesOf(e);
                  const named = names.find((r) => r.url);
                  return (
                    <Row id={e.id} columns={columns} dependencies={[probe, owners.data, owners.isError, saved, emptyInside, routes]} className="react-aria-Row row-enter">
                      {(col) => {
                        switch (col.id) {
                          case "name":
                            return (
                              <Cell textValue={e.target.kind === "domains" ? "Every name" : names.map((r) => r.name).join(", ")}>
                                <NameCell e={e} names={names} openable={openable} />
                              </Cell>
                            );
                          case "address":
                            return e.remote ? (
                              <Cell textValue={e.address}>
                                <RemoteAddress e={e} openable={openable} onOpen={() => openPort(url)} />
                              </Cell>
                            ) : (
                              <Cell textValue={e.address}>
                                <span className="cell-primary">
                                  {openable ? (
                                    <AriaButton className="cell-title cell-link mono ports-address" onPress={() => openPort(url)}>
                                      <span title={`Open ${url} in your browser`} translate="no">
                                        {e.address}
                                      </span>
                                    </AriaButton>
                                  ) : (
                                    <span className="cell-title mono" translate="no">
                                      {e.address}
                                    </span>
                                  )}
                                  <span className="cell-sub">
                                    {reachText[e.reach]}
                                    {e.protocol === "udp" ? " · UDP" : ""}
                                  </span>
                                </span>
                              </Cell>
                            );
                          case "status":
                            return (
                              <Cell textValue={`${status.lamp.label}${status.detail ? `, ${status.detail}` : ""}`}>
                                <span className="cell-primary">
                                  <Lamp spec={status.lamp} />
                                  {status.detail && (
                                    <span className="cell-sub" title={status.detail} translate="no">
                                      {status.detail}
                                    </span>
                                  )}
                                </span>
                              </Cell>
                            );
                          case "target":
                            return (
                              <Cell textValue={targetText(e, podFor(e))}>
                                <Target e={e} pod={podFor(e)} />
                              </Cell>
                            );
                          case "holder":
                            return (
                              <Cell textValue={holdersOf(e, owners.data).shown?.process ?? ""}>
                                <Holder e={e} owners={owners.data} isError={owners.isError} />
                              </Cell>
                            );
                          case "engine":
                            return (
                              <Cell textValue={engineText(e)}>
                                <span className="cell-primary">
                                  <span>{engineText(e)}</span>
                                  {e.target.kind === "forward" && (
                                    <span className="cell-sub" translate="no">
                                      {e.target.context}
                                    </span>
                                  )}
                                </span>
                              </Cell>
                            );
                          default:
                            return (
                              <Cell>
                                <span className="cell-actions">
                                  {e.remote && !onThisComputer(e) ? (
                                    <IconButton
                                      size="sm"
                                      icon={e.remote.forward ? RotateCw : MonitorDown}
                                      label={t("remotePorts.action.forwardLabel", "Forward {{address}} to this computer", { address: e.remote.address })}
                                      tooltip={e.remote.forward ? t("remotePorts.action.tryAgain", "Try Again") : t("remotePorts.action.forward", "Forward to This Computer")}
                                      isDisabled={e.protocol !== "tcp" || e.phase !== "live" || e.remote.forward?.state.kind === "starting"}
                                      onPress={() => run(e, "forward")}
                                    />
                                  ) : (
                                    <IconButton
                                      size="sm"
                                      icon={ExternalLink}
                                      label={`Open ${named?.name ?? e.address} in your browser`}
                                      tooltip="Open in Browser"
                                      isDisabled={!openable}
                                      onPress={() => openPort(named?.url ?? url)}
                                    />
                                  )}
                                  <IconButton size="sm" icon={Copy} label={`Copy ${e.address}`} tooltip="Copy Address" onPress={() => copy(e.address, "address")} />
                                  <ActionMenu
                                    label={`Actions for ${e.address}`}
                                    actions={menuFor(e)}
                                    onAction={(id) => run(e, id)}
                                    trigger={
                                      <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${e.address}`}>
                                        <Ellipsis size={16} aria-hidden="true" />
                                      </AriaButton>
                                    }
                                  />
                                </span>
                              </Cell>
                            );
                        }
                      }}
                    </Row>
                  );
                }}
              </TableBody>
            </Table>
          </TableFrame>
        )}
      </div>

      {owners.isError && all.length > 0 && (
        <p className="subtle ports-note" role="status">
          {owners.error.message}
        </p>
      )}

      {reserved.data?.supported && <ReservedSection reserved={reserved.data} onRefresh={() => void endpointsApi.reserved(true).then((r) => queryClient.setQueryData(["reserved-ports"], r))} />}

      <CheckPortDialog
        open={params.has("check")}
        initial={parsePort(params.get("check") ?? "")}
        endpoints={here}
        onClose={() => setParams((p) => (p.delete("check"), p), { replace: true })}
      />
    </div>
  );
}

/** Windows' reserved ranges: what keeps them, and how to free one. Quayside shows the commands and never runs them. */
function ReservedSection({ reserved, onRefresh }: { reserved: Reserved; onRefresh: () => void }) {
  const ranges = reserved.ranges;
  const nat = ranges.filter((r) => !r.administered).length;
  // Folded until it matters: open when Windows' dynamic range lets its blocks land on common ports, or the read failed.
  const folded = !dynamicMoved(reserved) && !reserved.problem;
  return (
    <Section
      className="ports-section"
      id="reserved"
      elementId="reserved"
      titleId="ports-reserved"
      title="Reserved by Windows"
      count={ranges.length ? formatCount(ranges.length) : undefined}
      defaultCollapsed={folded}
      actions={
        <Button size="sm" variant="quiet" icon={RotateCw} onPress={onRefresh}>
          Read Again
        </Button>
      }
    >
      <div className="ports-reserved">
        {reserved.problem ? (
          <Banner tone="warn" icon={TriangleExclamationPoint} title="Couldn't read Windows' reserved ports">
            {reserved.problem}
          </Banner>
        ) : ranges.length === 0 ? (
          <p className="summary-empty">
            <CircleCheck size={14} aria-hidden="true" className="net-ok-icon" /> Windows hasn't reserved any TCP ports, so every free port can be published.
          </p>
        ) : (
          <>
            <p className="ports-note">
              Windows NAT sets blocks of ports aside for the network Hyper-V, WSL and Docker share. Nothing listens on them and no program can use them, so publishing one
              fails even though no program shows as using it. The blocks move each time Windows starts. A range an administrator reserved is kept for whoever reserved
              it, and a program can still listen there.
            </p>
            {dynamicMoved(reserved) && (
              <Banner tone="warn" icon={TriangleExclamationPoint} title={`Windows lends ports from ${reserved.dynamic!.start} up`}>
                Its reserved blocks can land on ports you use, like 3000, 5000 and 8080. Moving the range back below fixes it for good.
              </Banner>
            )}
            <table className="kv ports-ranges" aria-label="Reserved port ranges">
              <thead className="visually-hidden">
                <tr>
                  <th scope="col">Ports</th>
                  <th scope="col">Kept for</th>
                </tr>
              </thead>
              <tbody>
                {ranges.map((r) => (
                  <tr key={`${r.start}-${r.end}`}>
                    <th scope="row">
                      <span className="mono num">{rangeText(r)}</span>
                    </th>
                    <td>
                      {r.administered ? "An administrator" : "Windows NAT"}
                      {r.ipv4 && r.ipv6 ? "" : r.ipv4 ? " · IPv4 only" : " · IPv6 only"}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <p className="subtle ports-note">
              {pluralize(nat, "range")} Windows NAT keeps
              {ranges.length > nat ? `, ${pluralize(ranges.length - nat, "range")} an administrator reserved` : ""}. Read at{" "}
              {new Date(reserved.readMs).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}.
            </p>
          </>
        )}
        <FreeingSteps port={null} reserved={reserved} />
      </div>
    </Section>
  );
}

function FreeingSteps({ port, reserved }: { port: number | null; reserved: Reserved | undefined }) {
  return (
    <div className="ports-free">
      <h3 className="ports-free-title">How to free a range</h3>
      <ol className="ports-steps">
        {freeingSteps(port, reserved).map((s) => (
          <li key={s.title} className="ports-step">
            <strong>{s.title}</strong>
            <span className="ports-step-detail">{s.detail}</span>
            <Snippet text={s.commands} label={`Copy the commands to ${s.title.toLowerCase()}`} lang="powershell" />
          </li>
        ))}
      </ol>
      <p className="subtle ports-note">
        <Info size={14} aria-hidden="true" className="ports-inline-icon" /> Quayside never runs these. Each needs a terminal opened as an administrator.
      </p>
    </div>
  );
}

/** Who publishes a port, by the name people know it by: the container, the sandbox, or the forwarded resource. */
function publisherOf(e: Endpoint): string {
  const t = e.target;
  switch (t.kind) {
    case "container":
      return t.name;
    case "service":
      return t.container;
    case "sandbox":
      return `the sandbox ${t.name}`;
    case "forward":
      return `a port-forward to ${t.resource}`;
    default:
      return e.address;
  }
}

function verdictOf(check: PortCheck, reserved: Reserved | undefined): { tone: "ok" | "info" | "warn" | "danger"; icon: LucideIcon; title: string; body: string } {
  const p = check.port;
  const v = check.verdict;
  switch (v.kind) {
    case "free":
      return {
        tone: "ok",
        icon: CircleCheck,
        title: `Port ${p} is free`,
        body: reserved?.supported ? "Nothing listens on it and Windows hasn't reserved it." : "Nothing listens on it.",
      };
    case "reserved":
      return {
        tone: "danger",
        icon: Ban,
        title: `Windows reserved port ${p}`,
        body: `It's in ${rangeText(v.range)}, which Windows NAT set aside for the network Hyper-V, WSL and Docker share. No program can listen on it, though none shows as using it.`,
      };
    case "published": {
      const names = [...new Set(v.endpoints.map(publisherOf))];
      return { tone: "info", icon: Info, title: `Port ${p} is published by ${names.join(" and ")}`, body: "Nothing else can publish it while that holds it." };
    }
    case "inUse":
      return {
        tone: "warn",
        icon: TriangleExclamationPoint,
        title: `Port ${p} is in use`,
        body: `${v.owners.map((o) => `${programName(o)} listens on ${o.address}`).join(". ")}. A container that publishes it won't start until that program closes.`,
      };
  }
}

/** Says whether a port can be published here: who holds it, or why Windows won't let anything use it, and the next free one. */
function CheckPortDialog({ open, initial, endpoints, onClose }: { open: boolean; initial: number | null; endpoints: Endpoint[]; onClose: () => void }) {
  const hintId = useId();
  const [text, setText] = useState("");
  const [port, setPort] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const reserved = useReserved(open);
  useEffect(() => {
    if (!open) return;
    setText(initial ? String(initial) : "");
    setPort(initial);
    setError(null);
  }, [open, initial]);
  const ranges = reserved.data?.ranges;
  const candidates = useMemo(() => (port ? [port, ...candidatesAfter(port, 32, ranges)] : []), [port, ranges]);
  // The ranges come first, so the free ports after a reserved block are the ones asked about.
  const ready = !!reserved.data || reserved.isError;
  const owners = useQuery({ queryKey: ["port-owners", candidates], queryFn: () => endpointsApi.owners(candidates), enabled: open && ready && candidates.length > 0, staleTime: 5_000 });
  const result = port && owners.data && (reserved.data || reserved.isError) ? checkPort(port, endpoints, owners.data, reserved.data, candidates) : null;
  const verdict = result ? verdictOf(result, reserved.data) : null;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const n = parsePort(text);
    if (n == null) {
      setError("Enter a port from 1 to 65535.");
      return;
    }
    setError(null);
    setPort(n);
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen={open} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <Heading slot="title" className="dialog-title">
            Check a Port
          </Heading>
          <div className="dialog-body ports-check">
            <form className="ports-check-form" onSubmit={submit} aria-label="Check a port">
              <TextField className="field" value={text} onChange={setText} autoFocus name="port">
                <Label className="field-label">Port</Label>
                <Input className="input mono" inputMode="numeric" placeholder="5432…" autoComplete="off" spellCheck={false} aria-describedby={hintId} aria-invalid={!!error || undefined} />
              </TextField>
              <Button type="submit" variant="primary" icon={ScanSearch} isPending={!!port && owners.isFetching}>
                Check
              </Button>
              <p id={hintId} className="field-description ports-check-hint">
                Whether a container can publish it here: which program holds it, or why Windows won't let any program use it.
              </p>
              {error && (
                <p className="field-error ports-check-hint" role="alert">
                  {error}
                </p>
              )}
            </form>
            <div className="ports-check-result" aria-live="polite">
              {owners.isError && (
                <Banner tone="danger" icon={TriangleExclamationPoint} title={`Couldn't check port ${port}`} quiet>
                  {owners.error.message}
                </Banner>
              )}
              {result && verdict && (
                <>
                  <Banner tone={verdict.tone} icon={verdict.icon} title={verdict.title} quiet>
                    {verdict.body}
                    {result.administered && ` An administrator reserved ${rangeText(result.administered)}, which doesn't stop a program listening on ${result.port}.`}
                  </Banner>
                  {result.next != null && (
                    <p className="ports-next">
                      The next free port is <span className="mono num">{result.next}</span>
                      <CopyButton value={String(result.next)} label="Copy the free port" />
                    </p>
                  )}
                  {result.verdict.kind === "reserved" && <FreeingSteps port={result.port} reserved={reserved.data} />}
                </>
              )}
            </div>
          </div>
          <div className="dialog-actions">
            <Button onPress={onClose}>Close</Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
