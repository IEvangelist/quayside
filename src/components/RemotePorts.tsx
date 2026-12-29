import { useQueryClient } from "@tanstack/react-query";
import { CircleCheck, CircleDashed, CircleX, ExternalLink, Globe, LoaderCircle, MonitorDown, RotateCw, TriangleExclamationPoint, Unplug } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Button as AriaButton, Switch } from "react-aria-components";
import { useActivity } from "../lib/activity";
import type { Container, PortBinding } from "../lib/api";
import { holdersOf, type Endpoint, type Owner } from "../lib/endpoints";
import { useEngine } from "../lib/engine";
import { useT, type Translate } from "../lib/i18n";
import type { DomainWaiting } from "../lib/localDomains";
import { forwardOf, hostAddress, isOpenHere, remotePortsApi, remotePortsKey, useRemotePorts, type Forward, type RemotePorts } from "../lib/remotePorts";
import { portHost } from "../lib/remoteEngines";
import { Lamp, openPort, type LampSpec } from "./status";
import { Button, IconButton } from "./ui";

/**
 * Forward to This Computer and Forward This App's Ports (docs/specs/remote-ports.md): the Ports
 * page's remote rows, a container's endpoints, an app's switch and local domains' waiting names.
 * These load with the pages that show ports.
 */

/** Why a forward listens on another port here, as the row says it: "since 8080 is taken here". */
export function movedNote(f: Pick<Forward, "moved" | "hostPort">, t: Translate): string | null {
  const port = String(f.hostPort);
  switch (f.moved) {
    case "taken":
      return t("remotePorts.moved.taken", "since {{port}} is taken here", { port });
    case "forwarded":
      return t("remotePorts.moved.forwarded", "since another forward has {{port}}", { port });
    case "reserved":
      return t("remotePorts.moved.reserved", "since this computer keeps {{port}} from programs", { port });
    default:
      return null;
  }
}

/** A forward that isn't working as a lamp and the line under it; null while it listens and answers, so the port's own check shows. */
export function forwardStatus(f: Forward | null, engine: string, t: Translate): { lamp: LampSpec; detail: string | null } | null {
  if (!f) return { lamp: { tone: "idle", label: t("remotePorts.lamp.notForwarded", "Not forwarded"), icon: CircleDashed }, detail: t("remotePorts.lamp.notForwardedDetail", "Forward it to open it here") };
  switch (f.state.kind) {
    case "starting":
      return { lamp: { tone: "info", label: t("remotePorts.lamp.starting", "Forwarding…"), icon: LoaderCircle, spin: true }, detail: t("remotePorts.lamp.startingDetail", "Signing in to {{engine}}", { engine }) };
    case "reconnecting":
      return {
        lamp: { tone: "warn", label: t("remotePorts.lamp.reconnecting", "Reconnecting"), icon: Unplug },
        detail: f.problem?.message ?? t("remotePorts.lamp.reconnectingDetail", "Trying again in {{seconds}} s", { seconds: String(Math.max(1, Math.round(f.state.retryMs / 1000))) }),
      };
    case "failed":
      return { lamp: { tone: "danger", label: t("remotePorts.lamp.failed", "Can't forward"), icon: CircleX }, detail: f.problem?.message ?? null };
    default:
      return f.problem ? { lamp: { tone: "warn", label: t("remotePorts.lamp.noReply", "No reply"), icon: TriangleExclamationPoint }, detail: f.problem.message } : null;
  }
}

/** The Ports page's status for a remote engine's port: its forward's, or null for the port's own check. */
export function remoteStatus(e: Endpoint, t: Translate): { lamp: LampSpec; detail: string | null } | null {
  return e.remote ? forwardStatus(e.remote.forward, e.remote.engine, t) : null;
}

/** Forward to This Computer, Stop Forwarding and Forward This App's Ports, with what they did said in Activity. */
export function useForwarding() {
  const t = useT();
  const { notify } = useActivity();
  const client = useQueryClient();
  const remote = useEngine().active?.remote ?? null;
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const hold = (key: string, on: boolean) => setBusy((s) => (on ? new Set(s).add(key) : new Set([...s].filter((k) => k !== key))));
  const settled = (overview: RemotePorts) => client.setQueryData(remotePortsKey(remote?.id), overview);

  const forward = async (container: Pick<Container, "id" | "name">, port: number | null, shown: string) => {
    const key = `${container.id}:${port ?? "*"}`;
    hold(key, true);
    try {
      const forwards = await remotePortsApi.forward(container.id, port);
      const failed = forwards.find((f) => f.state.kind === "failed");
      if (failed) {
        notify({ tone: "danger", title: t("remotePorts.toast.failed", "Couldn't forward {{address}}", { address: shown }), description: [failed.problem?.message, failed.problem?.fix].filter(Boolean).join(" ") }, "failure");
        return;
      }
      for (const f of forwards.filter(isOpenHere)) {
        const local = `localhost:${f.localPort}`;
        const moved = movedNote(f, t);
        notify(
          {
            tone: "ok",
            title: t("remotePorts.toast.forwarded", "{{remote}} opens at {{local}}", { remote: hostAddress(f.host, f.hostPort), local }),
            description: moved ? t("remotePorts.toast.moved", "On port {{port}} here, {{why}}.", { port: String(f.localPort), why: moved }) : undefined,
            action: { label: t("remotePorts.toast.open", "Open in Browser"), run: () => openPort(`http://${local}`) },
          },
          "success",
        );
      }
    } catch (e) {
      notify({ tone: "danger", title: t("remotePorts.toast.failed", "Couldn't forward {{address}}", { address: shown }), description: (e as { message: string }).message }, "failure");
    } finally {
      hold(key, false);
    }
  };

  const unforward = async (f: Forward) => {
    hold(f.id, true);
    try {
      settled(await remotePortsApi.unforward(f.id));
      notify({ tone: "ok", title: t("remotePorts.toast.stopped", "Stopped forwarding {{address}}", { address: hostAddress(f.host, f.hostPort) }) }, "info");
    } catch (e) {
      notify({ tone: "danger", title: t("remotePorts.toast.stopFailed", "Couldn't stop the forward"), description: (e as { message: string }).message }, "failure");
    } finally {
      hold(f.id, false);
    }
  };

  const setApp = async (app: string, on: boolean) => {
    const key = `app:${app}`;
    hold(key, true);
    try {
      const overview = await remotePortsApi.app(app, on);
      settled(overview);
      const failed = overview.forwards.find((f) => f.app === app && f.state.kind === "failed");
      if (failed) notify({ tone: "danger", title: t("remotePorts.toast.failed", "Couldn't forward {{address}}", { address: hostAddress(failed.host, failed.hostPort) }), description: failed.problem?.message }, "failure");
    } catch (e) {
      notify({ tone: "danger", title: t("remotePorts.toast.appFailed", "Couldn't change forwarding for {{app}}", { app }), description: (e as { message: string }).message }, "failure");
    } finally {
      hold(key, false);
    }
  };

  return { forward, unforward, setApp, busy: (key: string) => busy.has(key), remote };
}

// ───────────── The Ports page ─────────────

/** A remote engine's port's address: here, once it's forwarded, with where it comes from under it. */
export function RemoteAddress({ e, openable, onOpen }: { e: Endpoint; openable: boolean; onOpen: () => void }) {
  const t = useT();
  const side = e.remote!;
  const f = side.forward;
  const here = !!f && isOpenHere(f);
  const moved = f && here ? movedNote(f, t) : null;
  const linked = openable && (here ? f!.state.kind === "listening" : portHost(side.hostIp) != null);
  return (
    <span className="cell-primary">
      {linked ? (
        <AriaButton className="cell-title cell-link mono ports-address" onPress={onOpen}>
          <span title={t("remotePorts.address.open", "Open {{address}} in your browser", { address: e.address })} translate="no">
            {e.address}
          </span>
        </AriaButton>
      ) : (
        <span className="cell-title mono" translate="no">
          {e.address}
        </span>
      )}
      <span className="cell-sub remote-ports-from" title={moved ? `${e.address}, ${moved}` : undefined}>
        {here ? (
          <>
            <span aria-hidden="true">→ </span>
            <span className="visually-hidden">{t("remotePorts.address.from", "from")} </span>
            <span className="mono" translate="no">
              {side.address}
            </span>
            {moved && <span>, {moved}</span>}
          </>
        ) : side.hostIp && /^(127\.|::1$|\[::1\]$)/.test(side.hostIp) ? (
          t("remotePorts.address.loopback", "{{engine}}'s loopback only", { engine: side.engine })
        ) : !side.hostIp || /^(0\.0\.0\.0|::|\[::\]|\*)$/.test(side.hostIp) ? (
          t("remotePorts.address.onHost", "Every interface on {{engine}}", { engine: side.engine })
        ) : (
          t("remotePorts.address.oneAddress", "One address on {{engine}}", { engine: side.engine })
        )}
      </span>
    </span>
  );
}

/** Who holds a remote engine's port: ssh here once it's forwarded, else the host it's on. */
export function RemoteHolder({ e, owners, isError }: { e: Endpoint; owners: Owner[] | undefined; isError: boolean }) {
  const t = useT();
  const side = e.remote!;
  if (!side.forward || !isOpenHere(side.forward)) {
    return (
      <span className="cell-primary">
        <span className="cell-title mono" translate="no" title={t("remotePorts.holder.remoteTitle", "{{engine}}'s engine listens on {{address}}", { engine: side.engine, address: side.address })}>
          {side.engine}
        </span>
        <span className="cell-sub">{t("remotePorts.holder.remote", "Remote host")}</span>
      </span>
    );
  }
  if (!owners) return <span className="subtle">{isError ? t("remotePorts.holder.unknown", "Unknown") : "…"}</span>;
  const shown = holdersOf(e, owners).shown;
  return (
    <span className="cell-primary">
      <span className="cell-title mono ports-program" translate="no" title={t("remotePorts.holder.sshTitle", "ssh carries {{local}} to {{remote}}", { local: e.address, remote: side.address })}>
        {shown?.process ?? "ssh"}
      </span>
      <span className="cell-sub num">
        {shown?.pid != null ? t("remotePorts.holder.sshPid", "SSH forward · PID {{pid}}", { pid: String(shown.pid) }) : t("remotePorts.holder.ssh", "SSH forward")}
      </span>
    </span>
  );
}

// ───────────── A container's and an app's ports ─────────────

/** One published port of a remote engine's container: forwarded here and open, or on the host with the button that brings it here. */
function RemotePort({
  container,
  port,
  forward,
  running,
  label,
  compact = false,
}: {
  container: Pick<Container, "id" | "name">;
  port: PortBinding;
  forward: Forward | null;
  running: boolean;
  label?: ReactNode;
  /** Forward to This Computer as an icon, where a switch above does the same for every port. */
  compact?: boolean;
}) {
  const t = useT();
  const forwarding = useForwarding();
  const remote = forwarding.remote;
  const host = remote ? hostAddress(remote.host, port.hostPort ?? 0) : `${port.hostPort}`;
  const target = `${port.containerPort}/${port.protocol}`;
  const here = !!forward && isOpenHere(forward);
  const key = `${container.id}:${port.containerPort}`;
  const working = forwarding.busy(key) || forward?.state.kind === "starting";
  const to = (
    <span className="endpoint-target mono">
      <span aria-hidden="true">→ </span>
      <span className="visually-hidden"> {t("remotePorts.endpoint.to", "to")} </span>
      {label ?? target}
    </span>
  );
  if (here && forward!.state.kind !== "starting") {
    const local = `localhost:${forward!.localPort}`;
    const url = `http://${local}`;
    const moved = movedNote(forward!, t);
    const lamp = forwardStatus(forward, remote?.name ?? "", t);
    return (
      <li className="remote-endpoint" data-state={forward!.state.kind}>
        <AriaButton className="endpoint" data-state="live" onPress={() => openPort(url)}>
          <Globe size={14} className="endpoint-icon" aria-hidden="true" />
          <span className="endpoint-host mono">{local}</span>
          <span className="endpoint-target mono">
            <span aria-hidden="true">→ </span>
            <span className="visually-hidden"> {t("remotePorts.endpoint.to", "to")} </span>
            {host}
          </span>
          <span className="visually-hidden">{t("remotePorts.endpoint.open", ", open in your browser")}</span>
          <ExternalLink size={14} className="endpoint-go" aria-hidden="true" />
        </AriaButton>
        <IconButton
          size="sm"
          icon={Unplug}
          label={t("remotePorts.endpoint.stopLabel", "Stop forwarding {{remote}} to {{local}}", { remote: host, local })}
          tooltip={t("remotePorts.action.stop", "Stop Forwarding")}
          isDisabled={forwarding.busy(forward!.id)}
          onPress={() => void forwarding.unforward(forward!)}
        />
        {(moved || lamp) && (
          <span className="remote-endpoint-note">
            {lamp ? <Lamp spec={lamp.lamp} /> : <CircleCheck size={12} aria-hidden="true" />}
            <span>{lamp?.detail ?? `${local}, ${moved}`}</span>
          </span>
        )}
      </li>
    );
  }
  const failed = forward?.state.kind === "failed" ? forward : null;
  return (
    <li className="remote-endpoint" data-state={failed ? "failed" : "remote"}>
      <span className="endpoint" data-state="idle" title={t("remotePorts.endpoint.remoteTitle", "Published on {{remote}}. Forward it to open it at localhost here.", { remote: host })}>
        <Globe size={14} className="endpoint-icon" aria-hidden="true" />
        <span className="endpoint-host mono">{host}</span>
        {to}
      </span>
      {running && port.protocol === "tcp" && !compact && (
        <Button size="sm" icon={failed ? RotateCw : MonitorDown} isPending={working} onPress={() => void forwarding.forward(container, port.containerPort, host)}>
          {failed ? t("remotePorts.action.tryAgain", "Try Again") : t("remotePorts.action.forward", "Forward to This Computer")}
        </Button>
      )}
      {running && port.protocol === "tcp" && compact && (
        <IconButton
          size="sm"
          icon={failed ? RotateCw : MonitorDown}
          label={t("remotePorts.action.forwardLabel", "Forward {{address}} to this computer", { address: host })}
          tooltip={failed ? t("remotePorts.action.tryAgain", "Try Again") : t("remotePorts.action.forward", "Forward to This Computer")}
          isDisabled={working}
          onPress={() => void forwarding.forward(container, port.containerPort, host)}
        />
      )}
      {failed?.problem && (
        <p className="remote-endpoint-problem field-warning" role="status">
          <CircleX size={14} aria-hidden="true" />
          <span>
            {failed.problem.message}
            {failed.problem.fix && <span className="remote-endpoint-fix"> {failed.problem.fix}</span>}
          </span>
        </p>
      )}
    </li>
  );
}

/** The ports a list shows for a container: one per container port and protocol, published ones first. */
function shownPorts(ports: PortBinding[]): PortBinding[] {
  const unique = ports.filter((p, i) => ports.findIndex((q) => q.containerPort === p.containerPort && q.protocol === p.protocol && (q.hostPort == null) === (p.hostPort == null)) === i);
  return [...unique.filter((p) => p.hostPort != null), ...unique.filter((p) => p.hostPort == null)];
}

/** A remote engine's container's ports on its page: each forwarded here, or with Forward to This Computer. */
export function RemoteEndpoints({ container }: { container: Pick<Container, "id" | "name" | "ports" | "state"> }) {
  const t = useT();
  const { data } = useRemotePorts();
  const ports = shownPorts(container.ports);
  if (ports.length === 0) return <span className="subtle">{t("remotePorts.endpoint.none", "No ports published")}</span>;
  const running = container.state === "running";
  return (
    <ul className="endpoints remote-endpoints" aria-label={t("remotePorts.endpoint.listLabel", "Ports of {{container}}", { container: container.name })}>
      {ports.map((p) =>
        p.hostPort == null ? (
          <li key={`${p.containerPort}/${p.protocol}`} className="endpoint" data-state="unpublished" title={t("remotePorts.endpoint.unpublishedTitle", "Exposed by the image but not published")}>
            <span className="endpoint-host mono">{`${p.containerPort}/${p.protocol}`}</span>
            <span className="endpoint-target">{t("remotePorts.endpoint.unpublished", "not published")}</span>
          </li>
        ) : (
          <RemotePort key={`${p.hostIp}-${p.hostPort}-${p.containerPort}-${p.protocol}`} container={container} port={p} running={running} forward={p.protocol === "tcp" ? forwardOf(data?.forwards, container, p.containerPort) : null} />
        ),
      )}
    </ul>
  );
}

/** What Forward This App's Ports needs of each of the app's containers. */
export interface AppPorts {
  id: string;
  name: string;
  service: string;
  running: boolean;
  ports: PortBinding[];
}

/** An app's switch, Forward This App's Ports, and each of its published ports with its forward. */
export function AppForward({ app, containers }: { app: string; containers: AppPorts[] }) {
  const t = useT();
  const forwarding = useForwarding();
  const { data } = useRemotePorts();
  const on = !!data?.apps.includes(app);
  const remote = forwarding.remote;
  const published = containers.flatMap((c) => shownPorts(c.ports.filter((p) => p.hostPort != null && p.protocol === "tcp")).map((p) => ({ c, p })));
  const open = (data?.forwards ?? []).filter((f) => f.app === app && isOpenHere(f)).length;
  return (
    <div className="remote-app">
      <Switch className="switch remote-app-switch" isSelected={on} isDisabled={forwarding.busy(`app:${app}`)} onChange={(next) => void forwarding.setApp(app, next)}>
        <span className="remote-app-switch-text">{t("remotePorts.app.switch", "Forward This App's Ports")}</span>
        <span className="switch-track" aria-hidden="true">
          <span className="switch-thumb" />
        </span>
      </Switch>
      <p className="remote-app-note subtle">
        {on
          ? t("remotePorts.app.on", { "=0": "Each port {{app}} publishes opens at localhost here, including containers that start later.", other: "{{count}} of its ports open at localhost here, and containers that start later join them." }, { app, count: open })
          : t("remotePorts.app.off", "Its ports open on {{engine}}. Forward them all to open them at localhost here, as long as {{engine}} is in use.", { engine: remote?.name ?? t("remotePorts.app.theHost", "the remote host") })}
      </p>
      {published.length > 0 && (
        <ul className="endpoints remote-endpoints" aria-label={t("remotePorts.app.listLabel", "Published ports of {{app}}", { app })}>
          {published.map(({ c, p }) => (
            <RemotePort
              key={`${c.id}-${p.hostPort}-${p.containerPort}`}
              container={c}
              port={p}
              running={c.running}
              forward={forwardOf(data?.forwards, c, p.containerPort)}
              label={`${c.service}:${p.containerPort}`}
              compact
            />
          ))}
        </ul>
      )}
    </div>
  );
}

// ───────────── Local domains ─────────────

/** Names of a remote engine's containers whose port isn't forwarded yet, each with the button that forwards it. */
export function WaitingNames({ waiting }: { waiting: DomainWaiting[] }) {
  const t = useT();
  const forwarding = useForwarding();
  if (waiting.length === 0) return null;
  return (
    <ul className="domains-name-list remote-waiting" aria-label={t("remotePorts.names.label", "Names waiting for a forward")}>
      {waiting.map((w) => (
        <li key={w.name} className="domains-name remote-waiting-name">
          <Globe size={14} className="domains-name-icon" aria-hidden="true" />
          <span className="mono domains-name-text" translate="no">
            {w.name}
          </span>
          <span className="subtle domains-name-to">{t("remotePorts.names.waiting", "Forward its port to use this name")}</span>
          <Button
            size="sm"
            variant="quiet"
            icon={MonitorDown}
            isPending={forwarding.busy(`${w.containerId}:${w.containerPort}`)}
            onPress={() => void forwarding.forward({ id: w.containerId, name: w.container }, w.containerPort, `${w.container}:${w.containerPort}`)}
            aria-label={t("remotePorts.names.forwardLabel", "Forward to This Computer, for {{name}}", { name: w.name })}
          >
            {t("remotePorts.action.forward", "Forward to This Computer")}
          </Button>
        </li>
      ))}
    </ul>
  );
}
