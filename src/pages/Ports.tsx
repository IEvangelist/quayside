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
import { ActionMenu, Banner, Button, DialogBody, EmptyState, IconButton, type MenuAction, SearchFilter, Segmented, SkeletonRows } from "../components/ui";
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
  probesKey,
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
import { routesOfEndpoint, useListening, useRoutes, type DomainRoute } from "../lib/localDomains";
import { looksInfra, podOfEndpoint, useNothingInside, usePods, type Pod } from "../lib/podman";
import { isOpenHere } from "../lib/remotePorts";
import { portHost } from "../lib/remoteEngines";
import { matches, SortableColumn, sortBy, TableFrame, useListState } from "../lib/list";
import { formatCount } from "../lib/format";
import { T, t as translate, useT, type Translate } from "../lib/i18n";

type ColumnId = "address" | "name" | "status" | "target" | "holder" | "engine" | "actions";
type PortColumn = ColumnSpec & { id: ColumnId; label: string; className: string; sortable: boolean };

function portColumns(t: Translate): PortColumn[] {
  return [
    { id: "address", label: t("ports.columns.address", "Address"), className: "", min: 128, max: 240, grow: 1, sortable: true },
    { id: "status", label: t("ports.columns.status", "Status"), className: "", min: 132, max: 320, grow: 1, sortable: true },
    { id: "target", label: t("ports.columns.target", "Goes to"), className: "", min: 140, max: 340, grow: 1, sortable: true },
    { id: "holder", label: t("ports.columns.holder", "Held by"), className: "", min: 112, max: 240, hide: 2, sortable: true },
    { id: "engine", label: t("ports.columns.engine", "Engine"), className: "", min: 96, max: 200, hide: 1, sortable: true },
    { id: "actions", label: t("ports.columns.actions", "Actions"), className: "col-actions-wide", fixed: true, sortable: false },
  ];
}

/** With local domains on, each port's name follows its address. */
function namedColumns(t: Translate): PortColumn[] {
  const columns = portColumns(t);
  // With names on, the address keeps room for a five-digit port such as localhost:18888.
  return [{ ...columns[0], min: 156 }, { id: "name", label: t("ports.columns.name", "Name"), className: "", min: 128, max: 260, grow: 1, sortable: true }, ...columns.slice(1)];
}

type Show = "all" | "web" | "problems";

function reachText(reach: Endpoint["reach"], t: Translate): string {
  switch (reach) {
    case "everywhere":
      return t("ports.reach.everywhere", "Every network interface");
    case "thisComputer":
      return t("ports.reach.thisComputer", "This computer only");
    case "address":
      return t("ports.reach.address", "This address only");
  }
}

/** What answers at an endpoint, as a lamp and the line under it. `emptyInside`: Podman's forwarder answered, but nothing listens in the container. */
export function statusOf(e: Endpoint, probe: Probe | undefined, emptyInside = false, t: Translate = translate): { lamp: LampSpec; detail: string | null } {
  if (e.phase === "paused") return { lamp: { tone: "idle", label: t("ports.status.paused", "Paused"), icon: Pause }, detail: t("ports.status.pausedDetail", "Nothing answers while it's paused") };
  if (e.phase === "restarting") return { lamp: { tone: "warn", label: t("ports.status.restarting", "Restarting"), icon: LoaderCircle, spin: true }, detail: null };
  if (e.phase === "starting") {
    return { lamp: { tone: "info", label: t("ports.status.starting", "Starting"), icon: LoaderCircle, spin: true }, detail: t("ports.status.startingDetail", "kubectl is opening the port") };
  }
  if (e.protocol === "udp") return { lamp: { tone: "idle", label: "UDP", icon: CircleDashed }, detail: t("ports.status.udpDetail", "Quayside checks TCP ports") };
  if (!e.check) {
    const detail = e.hostIp != null ? t("ports.status.publishedOn", "Published on {{address}} only", { address: e.hostIp }) : t("ports.status.publishedOnOne", "Published on one address only");
    return { lamp: { tone: "idle", label: t("ports.status.notChecked", "Not checked"), icon: CircleDashed }, detail };
  }
  if (!probe) return { lamp: { tone: "info", label: t("ports.status.checking", "Checking…"), icon: LoaderCircle, spin: true }, detail: null };
  const a = probe.answer;
  switch (a.kind) {
    case "http": {
      const [tone, icon] = a.status >= 500 ? (["danger", CircleX] as const) : a.status >= 400 ? (["warn", CircleAlert] as const) : (["ok", CircleCheck] as const);
      const detail = a.title ?? (a.redirect ? t("ports.status.redirects", "Redirects to {{url}}", { url: a.redirect }) : a.landed ? t("ports.status.lands", "Lands on {{url}}", { url: a.landed }) : a.contentType);
      return { lamp: { tone, label: `HTTP ${a.status}`, icon }, detail };
    }
    case "https":
      return {
        lamp: { tone: "ok", label: "HTTPS", icon: Lock },
        detail: a.trusted
          ? (a.title ?? (a.redirect ? t("ports.status.redirects", "Redirects to {{url}}", { url: a.redirect }) : a.status ? `HTTP ${a.status}` : null))
          : t("ports.status.untrusted", "Its certificate isn't trusted here"),
      };
    case "tcp":
      if (emptyInside) {
        return { lamp: { tone: "warn", label: t("ports.status.noReply", "No reply"), icon: TriangleExclamationPoint }, detail: t("ports.status.emptyInside", "Nothing listens inside the container") };
      }
      return {
        lamp: { tone: "info", label: t("ports.status.tcpOpen", "TCP open"), icon: CircleDot },
        detail: a.banner ?? (a.slow ? t("ports.status.tcpSlow", "No HTTP answer within a second") : t("ports.status.tcpNotHttp", "Answers, but not with HTTP")),
      };
    case "noReply":
      return { lamp: { tone: "warn", label: t("ports.status.noReply", "No reply"), icon: TriangleExclamationPoint }, detail: t("ports.status.nothingBehind", "Nothing listens behind it") };
    case "closed":
      return { lamp: { tone: "danger", label: t("ports.status.closed", "Closed"), icon: CircleX }, detail: t("ports.status.closedDetail", "Nothing listens on this port") };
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
function targetText(e: Endpoint, pod: Pick<Pod, "name"> | undefined, t: Translate): string {
  const target = e.target;
  switch (target.kind) {
    case "container":
      return pod ? `${pod.name} ${target.name}` : target.name;
    case "service":
      return `${target.app} ${target.service} ${target.container}`;
    case "sandbox":
      return target.name;
    case "forward":
      return `${target.resource} ${target.namespace} ${target.context}`;
    case "domains":
      return t("ports.localDomains", "Local domains");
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
  // i18n-ignore: product names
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
  const t = useT();
  const target = e.target;
  const to = (
    <span className="ports-to">
      <span aria-hidden="true">→ </span>
      <T
        id="ports.target.to"
        message="{{#hidden}}to port{{/hidden}} {{port}}"
        values={{ hidden: (text) => <span className="visually-hidden">{text}</span>, port: `${target.port}/${e.protocol}` }}
      />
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
  switch (target.kind) {
    case "container":
      return pod ? title(Group, pod.name, targetHref(e, pod), <T id="ports.target.pod" message="Pod {{to}}" values={{ to }} />) : title(Box, target.name, targetHref(e), to);
    case "service":
      return title(Blocks, `${target.app} / ${target.service}`, targetHref(e), (
        <>
          <span translate="no">{target.container}</span> {to}
        </>
      ));
    case "sandbox":
      return title(ShieldCheck, target.name, targetHref(e), <T id="ports.target.sandbox" message="Sandbox {{to}}" values={{ to }} />);
    case "forward":
      return title(ShipWheel, target.resource, null, (
        <T
          id="ports.target.forward"
          message="{{namespace}} on {{context}} {{to}}"
          values={{ namespace: <span translate="no">{target.namespace}</span>, context: <span translate="no">{target.context}</span>, to }}
        />
      ));
    case "domains":
      return title(
        Globe,
        t("ports.localDomains", "Local domains"),
        targetHref(e),
        <>{`${t("ports.target.names", { one: "{{count}} name", other: "{{count}} names" }, { count: target.names })} · ${target.https ? "HTTPS" : "HTTP"}`}</>,
      );
    default:
      return <span className="subtle">{e.address}</span>;
  }
}

/** A port's local domain names: the first opens in the browser, and the rest are counted. */
function NameCell({ e, names, openable }: { e: Endpoint; names: DomainRoute[]; openable: boolean }) {
  const t = useT();
  if (e.target.kind === "domains") return <span className="subtle">{t("ports.names.every", "Every name")}</span>;
  const shown = names.find((r) => r.url) ?? names[0];
  if (!shown) {
    return (
      <span className="subtle" title={t("ports.names.none", "No name opens this port")}>
        —
      </span>
    );
  }
  const more = names.length - 1;
  return (
    <span className="cell-primary">
      {shown.url && openable ? (
        <AriaButton className="cell-title cell-link mono ports-address" onPress={() => openPort(shown.url!)}>
          <span title={t("ports.row.openInBrowser", "Open {{address}} in your browser", { address: shown.url })} translate="no">
            {shown.name}
          </span>
        </AriaButton>
      ) : (
        <span className="cell-title mono" translate="no" title={shown.name}>
          {shown.name}
        </span>
      )}
      <span className="cell-sub" title={more > 0 ? names.map((r) => r.name).join("\n") : undefined}>
        {more > 0 ? t("ports.names.more", { one: "and {{count}} more name", other: "and {{count}} more names" }, { count: more }) : shown.url?.startsWith("https:") ? "HTTPS" : "HTTP"}
      </span>
    </span>
  );
}

function Holder({ e, owners, isError }: { e: Endpoint; owners: Owner[] | undefined; isError: boolean }) {
  const t = useT();
  if (e.remote) return <RemoteHolder e={e} owners={owners} isError={isError} />;
  if (!owners) return <span className="subtle">{isError ? t("ports.holder.unknown", "Unknown") : "…"}</span>;
  const { shown, others } = holdersOf(e, owners);
  if (!shown) {
    return (
      <span className="subtle" title={t("ports.holder.none", "No program on this computer listens on it; the engine may forward it another way.")}>
        —
      </span>
    );
  }
  const clash = others[0];
  const relay = isRelay(shown, e);
  const ours = e.target.kind === "domains";
  const pid = shown.pid != null ? t("ports.holder.pid", "PID {{pid}}", { pid: String(shown.pid) }) : t("ports.holder.pidUnknown", "PID unknown");
  const role = ours ? t("ports.localDomains", "Local domains") : relay ? (e.target.kind === "forward" ? t("ports.holder.portForward", "Port-forward") : t("ports.holder.relay", "Engine relay")) : null;
  const explain = ours
    ? t("ports.holder.ours", "Quayside listens on {{address}} for local domains, and opens each name's container.", { address: e.address })
    : relay
      ? e.target.kind === "forward"
        ? t("ports.holder.forwards", "kubectl forwards {{address}} to {{resource}}.", { address: e.address, resource: e.target.resource })
        : shown.process != null
          ? t("ports.holder.relays", "{{engine}} forwards {{address}} to the container through {{program}}.", { engine: engineText(e), address: e.address, program: shown.process })
          : t("ports.holder.relaysUnnamed", "{{engine}} forwards {{address}} to the container through this program.", { engine: engineText(e), address: e.address })
      : programName(shown);
  return (
    <span className="cell-primary">
      <span className="cell-title mono ports-program" translate="no" title={explain}>
        {shown.process ?? t("ports.holder.otherUser", "Another user's program")}
      </span>
      {clash ? (
        <span
          className="cell-sub ports-clash"
          title={t("ports.holder.clashExplain", "{{program}} listens on {{address}} too, so programs on this computer may reach it instead.", {
            program: programName(clash),
            address: `${clash.address}:${clash.port}`,
          })}
        >
          <TriangleExclamationPoint size={12} aria-hidden="true" />
          <span>
            <T
              id="ports.holder.clash"
              message="{{program}} listens too"
              values={{ program: <span translate="no">{clash.process ?? t("ports.holder.anotherProgram", "Another program")}</span> }}
            />
          </span>
        </span>
      ) : (
        <span className="cell-sub num">{role ? `${role} · ${pid}` : pid}</span>
      )}
    </span>
  );
}

export function PortsPage() {
  const t = useT();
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
      return matches(list.query, e.address, String(e.hostPort), targetText(e, podOfEndpoint(e, pods), t), engineText(e), title, shown?.process, ...others.map((o) => o.process), ...names);
    });
    return sortBy(filtered, list.sort, {
      address: (e) => e.hostPort * 2 + (e.protocol === "udp" ? 1 : 0),
      name: (e) => routesOfEndpoint(routes, e)[0]?.name ?? null,
      status: (e) => {
        const answer = e.check ? probes.byCheck.get(e.check)?.answer : undefined;
        const kind = answer?.kind === "tcp" && emptyInside.has(e.id) ? "noReply" : answer?.kind;
        return answer && kind ? STATUS_RANK[kind] * 1000 + (answer.kind === "http" ? answer.status : 0) : 9000;
      },
      target: (e) => targetText(e, podOfEndpoint(e, pods), t),
      holder: (e) => holdersOf(e, owners.data).shown?.process ?? "",
      engine: (e) => engineText(e),
    });
  }, [all, show, list.query, list.sort, probes.byCheck, owners.data, emptyInside, pods, routes, t]);

  // The columns change when names turn on or off, not each time the names are read again.
  const withNames = !!routes;
  const specs = useMemo(() => (withNames ? namedColumns(t) : portColumns(t)), [withNames, t]);
  const layout = useColumnLayout("ports", specs, [visible, probes.byCheck, owners.data, routes], visible.map((e) => e.id).join(","));
  const columns = layout.columns;

  const checkAgain = async () => {
    setChecking(true);
    try {
      // The shared container list, so a refresh costs the same as the other pages' own.
      await queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
      const fresh = await endpointsApi.probe(probes.checks, true, probes.owners);
      queryClient.setQueryData(probesKey(probes.checks, probes.owners), fresh);
      void queryClient.invalidateQueries({ queryKey: ["port-owners"] });
    } catch (e) {
      notify({ tone: "danger", title: t("ports.checkAgain.error", "Couldn't check the ports"), description: (e as { message: string }).message }, "failure");
    } finally {
      setChecking(false);
    }
  };

  const copy = (text: string, title: string) => void navigator.clipboard.writeText(text).then(() => notify({ tone: "ok", title }, "info"));

  const stopForward = async (id: string, address: string, resource: string) => {
    try {
      await kubeApi.forwardStop(id);
      notify({ tone: "ok", title: t("ports.forward.stopped", "Stopped forwarding {{address}} to {{resource}}", { address, resource }) }, "info");
    } catch (e) {
      notify({ tone: "danger", title: t("ports.forward.error", "Couldn't stop the port-forward"), description: (e as { message: string }).message }, "failure");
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
    const goto: Record<string, string> = {
      container: t("ports.menu.openContainer", "Open Container"),
      service: t("ports.menu.openApp", "Open App"),
      sandbox: t("ports.menu.openSandboxes", "Open Sandboxes"),
      forward: t("ports.menu.openKubernetes", "Open Kubernetes"),
      domains: t("ports.menu.openLocalDomains", "Open Local Domains"),
    };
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
      { id: "open", label: t("ports.action.openInBrowser", "Open in Browser"), icon: ExternalLink, disabled: !openable, hint: named ? bare(named) : undefined },
      ...(named ? [{ id: "open-address", label: t("ports.menu.openAddress", "Open {{address}}", { address: e.address }), icon: ExternalLink, disabled: !openable }] : []),
      ...(side && remoteHere && portHost(side.hostIp)
        ? [{ id: "open-remote", label: t("remotePorts.action.openRemote", "Open {{address}}", { address: side.address }), icon: ExternalLink, disabled: !openable }]
        : []),
      { id: "copy", label: t("ports.action.copyAddress", "Copy Address"), icon: Copy, separatorBefore: true },
      { id: "copy-url", label: t("ports.menu.copyUrl", "Copy URL"), icon: Copy, hint: (named ?? urlOf(e, probe?.answer)).replace(/\/$/, "") },
      ...(targetHref(e, pod) ? [{ id: "goto", label: pod ? t("ports.menu.openPod", "Open Pod") : (goto[e.target.kind] ?? t("ports.menu.open", "Open")), icon: gotoIcon, separatorBefore: true }] : []),
      ...(e.target.kind === "container" || e.target.kind === "service" ? [{ id: "trace", label: t("ports.menu.trace", "Trace a Request…"), icon: Route, disabled: e.phase !== "live" }] : []),
      ...(several
        ? [
            isDefault
              ? { id: "undefault", label: t("ports.menu.undefault", "Stop Opening This Port First"), icon: StarOff }
              : { id: "default", label: t("ports.menu.default", "Open This Port First"), icon: Star, hint: name ?? undefined },
          ]
        : []),
      ...(e.target.kind === "forward" ? [{ id: "stop-forward", label: t("ports.menu.stopForward", "Stop Forwarding"), icon: Unplug, separatorBefore: true }] : []),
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
        copy(e.address, t("ports.copied.address", "Copied address"));
        break;
      case "copy-url":
        copy(namedUrl(e) ?? urlOf(e, probe?.answer), t("ports.copied.url", "Copied URL"));
        break;
      case "goto": {
        const href = targetHref(e, podFor(e));
        if (href) navigate(href);
        break;
      }
      case "trace": {
        const target = e.target;
        const id = target.kind === "container" ? target.id : target.kind === "service" ? target.containerId : null;
        if (id) navigate(`/containers/${encodeURIComponent(id)}?tab=network`);
        break;
      }
      case "default":
        if (name) {
          rememberBrowserPort(name, e.target.port);
          notify({ tone: "ok", title: t("ports.browserPort.saved", "Open in Browser now opens {{address}} for {{name}}", { address: e.address, name }) }, "info");
        }
        break;
      case "undefault":
        if (name) {
          rememberBrowserPort(name, null);
          notify({ tone: "ok", title: t("ports.browserPort.cleared", "Open in Browser asks which port to open for {{name}}", { name }) }, "info");
        }
        break;
      case "stop-forward":
        if (e.target.kind === "forward") void stopForward(e.target.id, e.address, e.target.resource);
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

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>{t("ports.title", "Ports")}</PageHeading>
          {endpoints && (
            <span className="page-meta">
              {t("ports.meta.count", { one: "{{count}} port", other: "{{count}} ports" }, { count: all.length })}
              {forwarded > 0 ? ` · ${t("remotePorts.page.forwarded", "{{count}} forwarded here", { count: forwarded })}` : ""}
              {problems > 0 ? ` · ${t("ports.meta.needLook", { one: "{{count}} needs a look", other: "{{count}} need a look" }, { count: problems })}` : ""}
            </span>
          )}
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={RotateCw} isPending={checking} isDisabled={all.length === 0} onPress={() => void checkAgain()}>
            {t("ports.checkAgain.label", "Check Again")}
          </Button>
          <Button variant="primary" icon={ScanSearch} onPress={() => setParams((p) => (p.set("check", "1"), p), { replace: true })}>
            {t("ports.check.open", "Check a Port…")}
          </Button>
        </div>
      </header>

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter
            label={t("ports.filter.label", "Filter ports")}
            value={list.query}
            onChange={list.setQuery}
            placeholder={t("ports.filter.placeholder", "Filter by port, address or container…")}
          />
          <Segmented<Show>
            label={t("ports.show.label", "Show")}
            value={show}
            onChange={list.setFilter}
            options={[
              { id: "all", label: t("ports.show.all", "All") },
              { id: "web", label: t("ports.show.web", "Web") },
              { id: "problems", label: problems > 0 ? t("ports.show.problemsCount", "Problems ({{count}})", { count: problems }) : t("ports.show.problems", "Problems") },
            ]}
          />
          <span className="toolbar-spacer" />
          <span className="subtle ports-checked" role="status">
            {probes.isFetching || checking ? t("ports.toolbar.checking", "Checking…") : checkedAt ? t("ports.toolbar.checkedAt", "Checked at {{time}}", { time: checkedAt }) : ""}
          </span>
        </div>
      )}

      {containers.error && (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={
            activeInfo
              ? t("ports.containersError.title", "Couldn't list containers from {{engine}}", { engine: activeInfo.displayName })
              : t("ports.containersError.titleEngine", "Couldn't list containers from the engine")
          }
          actions={
            <Button size="sm" isPending={containers.isRefetching} onPress={() => void containers.refetch()}>
              {t("ports.containersError.retry", "Try Again")}
            </Button>
          }
        >
          {containers.error.message} {t("ports.containersError.missing", "Container ports are missing below until it answers.")}
        </Banner>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        {isPending ? (
          <SkeletonRows label={t("ports.list.loading", "Loading ports")} header />
        ) : all.length === 0 ? (
          containers.error ? null : (
            <EmptyState
              art={<ContainerArt />}
              title={t("ports.list.empty.title", "No published ports")}
              actions={
                <Button onPress={() => setParams((p) => (p.set("check", "1"), p), { replace: true })} icon={ScanSearch}>
                  {t("ports.check.open", "Check a Port…")}
                </Button>
              }
            >
              <T
                id="ports.list.empty.body"
                message="A port shows here once a running container publishes it, as {{command}} or a Compose file's {{ports}} do, and while Kubernetes forwards one from an app's page. Quayside then says what answers at each."
                values={{
                  // i18n-ignore: a command
                  command: <span className="mono ports-cli">{engineCli[engine]} run -p 8080:80</span>,
                  // i18n-ignore: the Compose file's key
                  ports: <span className="mono">ports</span>,
                }}
              />
            </EmptyState>
          )
        ) : visible.length === 0 ? (
          <NoResults
            what="ports"
            fact={list.query.trim() ? <T id="ports.list.noResults.query" message="No ports match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("ports.list.noResults.filters", "No ports match these filters.")}
            query={list.query}
            onClear={list.clear}
            clearLabel={t("ports.list.clearFilters", "Clear Filters")}
          />
        ) : (
          <TableFrame {...layout.containerProps}>
            <Table
              aria-label={t("ports.list.label", "Published ports")}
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
              <TableBody items={visible} dependencies={[columns, probes.byCheck, owners.data, owners.isError, saved, emptyInside, pods, routes, t]}>
                {(e) => {
                  const probe = probeOf(e);
                  const status = remoteStatus(e, t) ?? statusOf(e, probe, emptyInside.has(e.id), t);
                  const openable = openableOf(e);
                  const url = urlOf(e, probe?.answer);
                  const names = namesOf(e);
                  const named = names.find((r) => r.url);
                  return (
                    <Row id={e.id} columns={columns} dependencies={[probe, owners.data, owners.isError, saved, emptyInside, routes, t]} className="react-aria-Row row-enter">
                      {(col) => {
                        switch (col.id) {
                          case "name":
                            return (
                              <Cell textValue={e.target.kind === "domains" ? t("ports.names.every", "Every name") : names.map((r) => r.name).join(", ")}>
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
                                      <span title={t("ports.row.openInBrowser", "Open {{address}} in your browser", { address: url })} translate="no">
                                        {e.address}
                                      </span>
                                    </AriaButton>
                                  ) : (
                                    <span className="cell-title mono" translate="no">
                                      {e.address}
                                    </span>
                                  )}
                                  <span className="cell-sub">
                                    {reachText(e.reach, t)}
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
                              <Cell textValue={targetText(e, podFor(e), t)}>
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
                                      label={t("ports.row.openInBrowser", "Open {{address}} in your browser", { address: named?.name ?? e.address })}
                                      tooltip={t("ports.action.openInBrowser", "Open in Browser")}
                                      isDisabled={!openable}
                                      onPress={() => openPort(named?.url ?? url)}
                                    />
                                  )}
                                  <IconButton
                                    size="sm"
                                    icon={Copy}
                                    label={t("ports.row.copy", "Copy {{address}}", { address: e.address })}
                                    tooltip={t("ports.action.copyAddress", "Copy Address")}
                                    onPress={() => copy(e.address, t("ports.copied.address", "Copied address"))}
                                  />
                                  <ActionMenu
                                    label={t("ports.row.actions", "Actions for {{address}}", { address: e.address })}
                                    actions={menuFor(e)}
                                    onAction={(id) => run(e, id)}
                                    trigger={
                                      <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("ports.row.moreActions", "More actions for {{address}}", { address: e.address })}>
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
  const t = useT();
  const ranges = reserved.ranges;
  const nat = ranges.filter((r) => !r.administered).length;
  const administered = ranges.length - nat;
  const summary =
    administered > 0
      ? t(
          "ports.reserved.summary.both",
          { one: "{{nat}}, {{count}} range an administrator reserved.", other: "{{nat}}, {{count}} ranges an administrator reserved." },
          { count: administered, nat: t("ports.reserved.summary.natPart", { one: "{{count}} range Windows NAT keeps", other: "{{count}} ranges Windows NAT keeps" }, { count: nat }) },
        )
      : t("ports.reserved.summary.nat", { one: "{{count}} range Windows NAT keeps.", other: "{{count}} ranges Windows NAT keeps." }, { count: nat });
  // Folded until it matters: open when Windows' dynamic range lets its blocks land on common ports, or the read failed.
  const folded = !dynamicMoved(reserved) && !reserved.problem;
  return (
    <Section
      className="ports-section"
      id="reserved"
      elementId="reserved"
      titleId="ports-reserved"
      title={t("ports.reserved.title", "Reserved by Windows")}
      count={ranges.length ? formatCount(ranges.length) : undefined}
      defaultCollapsed={folded}
      actions={
        <Button size="sm" variant="quiet" icon={RotateCw} onPress={onRefresh}>
          {t("ports.reserved.readAgain", "Read Again")}
        </Button>
      }
    >
      <div className="ports-reserved">
        {reserved.problem ? (
          <Banner tone="warn" icon={TriangleExclamationPoint} title={t("ports.reserved.error", "Couldn't read Windows' reserved ports")}>
            {reserved.problem}
          </Banner>
        ) : ranges.length === 0 ? (
          <p className="summary-empty">
            <CircleCheck size={14} aria-hidden="true" className="net-ok-icon" /> {t("ports.reserved.none", "Windows hasn't reserved any TCP ports, so every free port can be published.")}
          </p>
        ) : (
          <>
            <p className="ports-note">
              {t(
                "ports.reserved.about",
                "Windows NAT sets blocks of ports aside for the network Hyper-V, WSL and Docker share. Nothing listens on them and no program can use them, so publishing one fails even though no program shows as using it. The blocks move each time Windows starts. A range an administrator reserved is kept for whoever reserved it, and a program can still listen there.",
              )}
            </p>
            {dynamicMoved(reserved) && (
              <Banner tone="warn" icon={TriangleExclamationPoint} title={t("ports.reserved.dynamic.title", "Windows lends ports from {{port}} up", { port: String(reserved.dynamic!.start) })}>
                {t("ports.reserved.dynamic.body", "Its reserved blocks can land on ports you use, like 3000, 5000 and 8080. Moving the range back below fixes it for good.")}
              </Banner>
            )}
            <table className="kv ports-ranges" aria-label={t("ports.reserved.table.label", "Reserved port ranges")}>
              <thead className="visually-hidden">
                <tr>
                  <th scope="col">{t("ports.reserved.table.ports", "Ports")}</th>
                  <th scope="col">{t("ports.reserved.table.keptFor", "Kept for")}</th>
                </tr>
              </thead>
              <tbody>
                {ranges.map((r) => (
                  <tr key={`${r.start}-${r.end}`}>
                    <th scope="row">
                      <span className="mono num">{rangeText(r)}</span>
                    </th>
                    <td>
                      {r.administered ? t("ports.reserved.table.administrator", "An administrator") : "Windows NAT"}
                      {r.ipv4 && r.ipv6 ? "" : r.ipv4 ? ` · ${t("ports.reserved.table.ipv4Only", "IPv4 only")}` : ` · ${t("ports.reserved.table.ipv6Only", "IPv6 only")}`}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <p className="subtle ports-note">
              {summary} {t("ports.reserved.readAt", "Read at {{time}}.", { time: new Date(reserved.readMs).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) })}
            </p>
          </>
        )}
        <FreeingSteps port={null} reserved={reserved} />
      </div>
    </Section>
  );
}

function FreeingSteps({ port, reserved }: { port: number | null; reserved: Reserved | undefined }) {
  const t = useT();
  return (
    <div className="ports-free">
      <h3 className="ports-free-title">{t("ports.free.title", "How to free a range")}</h3>
      <ol className="ports-steps">
        {freeingSteps(port, reserved).map((s) => (
          <li key={s.title} className="ports-step">
            <strong>{s.title}</strong>
            <span className="ports-step-detail">{s.detail}</span>
            <Snippet text={s.commands} label={t("ports.free.copy", "Copy the commands to {{step}}", { step: s.title.toLowerCase() })} lang="powershell" />
          </li>
        ))}
      </ol>
      <p className="subtle ports-note">
        <Info size={14} aria-hidden="true" className="ports-inline-icon" /> {t("ports.free.note", "Quayside never runs these. Each needs a terminal opened as an administrator.")}
      </p>
    </div>
  );
}

/** Who publishes a port, by the name people know it by: the container, the sandbox, or the forwarded resource. */
function publisherOf(e: Endpoint, t: Translate): string {
  const target = e.target;
  switch (target.kind) {
    case "container":
      return target.name;
    case "service":
      return target.container;
    case "sandbox":
      return t("ports.verdict.published.sandbox", "the sandbox {{name}}", { name: target.name });
    case "forward":
      return t("ports.verdict.published.forward", "a port-forward to {{resource}}", { resource: target.resource });
    default:
      return e.address;
  }
}

function verdictOf(check: PortCheck, reserved: Reserved | undefined, t: Translate): { tone: "ok" | "info" | "warn" | "danger"; icon: LucideIcon; title: string; body: string } {
  const p = String(check.port);
  const v = check.verdict;
  switch (v.kind) {
    case "free":
      return {
        tone: "ok",
        icon: CircleCheck,
        title: t("ports.verdict.free.title", "Port {{port}} is free", { port: p }),
        body: reserved?.supported ? t("ports.verdict.free.bodyWindows", "Nothing listens on it and Windows hasn't reserved it.") : t("ports.verdict.free.body", "Nothing listens on it."),
      };
    case "reserved":
      return {
        tone: "danger",
        icon: Ban,
        title: t("ports.verdict.reserved.title", "Windows reserved port {{port}}", { port: p }),
        body: t(
          "ports.verdict.reserved.body",
          "It's in {{range}}, which Windows NAT set aside for the network Hyper-V, WSL and Docker share. No program can listen on it, though none shows as using it.",
          { range: rangeText(v.range) },
        ),
      };
    case "published": {
      const names = [...new Set(v.endpoints.map((e) => publisherOf(e, t)))].reduce((list, name) => t("ports.verdict.published.and", "{{list}} and {{name}}", { list, name }));
      return {
        tone: "info",
        icon: Info,
        title: t("ports.verdict.published.title", "Port {{port}} is published by {{names}}", { port: p, names }),
        body: t("ports.verdict.published.body", "Nothing else can publish it while that holds it."),
      };
    }
    case "inUse":
      return {
        tone: "warn",
        icon: TriangleExclamationPoint,
        title: t("ports.verdict.inUse.title", "Port {{port}} is in use", { port: p }),
        body: [
          ...v.owners.map((o) => t("ports.verdict.inUse.listens", "{{program}} listens on {{address}}.", { program: programName(o), address: o.address })),
          t("ports.verdict.inUse.body", "A container that publishes it won't start until that program closes."),
        ].join(" "),
      };
  }
}

/** Says whether a port can be published here: who holds it, or why Windows won't let anything use it, and the next free one. */
function CheckPortDialog({ open, initial, endpoints, onClose }: { open: boolean; initial: number | null; endpoints: Endpoint[]; onClose: () => void }) {
  const t = useT();
  const hintId = useId();
  const [text, setText] = useState("");
  const [port, setPort] = useState<number | null>(null);
  const [invalid, setInvalid] = useState(false);
  const reserved = useReserved(open);
  useEffect(() => {
    if (!open) return;
    setText(initial ? String(initial) : "");
    setPort(initial);
    setInvalid(false);
  }, [open, initial]);
  const ranges = reserved.data?.ranges;
  const candidates = useMemo(() => (port ? [port, ...candidatesAfter(port, 32, ranges)] : []), [port, ranges]);
  // The ranges come first, so the free ports after a reserved block are the ones asked about.
  const ready = !!reserved.data || reserved.isError;
  const owners = useQuery({ queryKey: ["port-owners", candidates], queryFn: () => endpointsApi.owners(candidates), enabled: open && ready && candidates.length > 0, staleTime: 5_000 });
  const result = port && owners.data && (reserved.data || reserved.isError) ? checkPort(port, endpoints, owners.data, reserved.data, candidates) : null;
  const verdict = result ? verdictOf(result, reserved.data, t) : null;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const n = parsePort(text);
    if (n == null) {
      setInvalid(true);
      return;
    }
    setInvalid(false);
    setPort(n);
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen={open} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <Heading slot="title" className="dialog-title">
            {t("ports.check.title", "Check a Port")}
          </Heading>
          <DialogBody className="ports-check">
            <form className="ports-check-form" onSubmit={submit} aria-label={t("ports.check.formLabel", "Check a port")}>
              <TextField className="field" value={text} onChange={setText} autoFocus name="port">
                <Label className="field-label">{t("ports.check.port", "Port")}</Label>
                <Input className="input mono" inputMode="numeric" placeholder="5432…" autoComplete="off" spellCheck={false} aria-describedby={hintId} aria-invalid={invalid || undefined} />
              </TextField>
              <Button type="submit" variant="primary" icon={ScanSearch} isPending={!!port && owners.isFetching}>
                {t("ports.check.submit", "Check")}
              </Button>
              <p id={hintId} className="field-description ports-check-hint">
                {t("ports.check.hint", "Whether a container can publish it here: which program holds it, or why Windows won't let any program use it.")}
              </p>
              {invalid && (
                <p className="field-error ports-check-hint" role="alert">
                  {t("ports.check.invalid", "Enter a port from 1 to 65535.")}
                </p>
              )}
            </form>
            <div className="ports-check-result" aria-live="polite">
              {owners.isError && (
                <Banner tone="danger" icon={TriangleExclamationPoint} title={t("ports.check.error", "Couldn't check port {{port}}", { port: String(port) })} quiet>
                  {owners.error.message}
                </Banner>
              )}
              {result && verdict && (
                <>
                  <Banner tone={verdict.tone} icon={verdict.icon} title={verdict.title} quiet>
                    {verdict.body}
                    {result.administered &&
                      ` ${t("ports.check.administered", "An administrator reserved {{range}}, which doesn't stop a program listening on {{port}}.", {
                        range: rangeText(result.administered),
                        port: String(result.port),
                      })}`}
                  </Banner>
                  {result.next != null && (
                    <p className="ports-next">
                      <T id="ports.check.next" message="The next free port is {{port}}" values={{ port: <span className="mono num">{result.next}</span> }} />
                      <CopyButton value={String(result.next)} label={t("ports.check.copyNext", "Copy the free port")} />
                    </p>
                  )}
                  {result.verdict.kind === "reserved" && <FreeingSteps port={result.port} reserved={reserved.data} />}
                </>
              )}
            </div>
          </DialogBody>
          <div className="dialog-actions">
            <Button onPress={onClose}>{t("ports.check.close", "Close")}</Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
