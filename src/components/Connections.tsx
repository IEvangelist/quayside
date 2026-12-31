import { Download, TriangleExclamationPoint } from "lucide-react";
import { useId, useState } from "react";
import { Link } from "react-aria-components";
import { graphNodes, useConnections, type ConnectionsReport, type Peer } from "../lib/connections";
import { formatDateTime, formatRelative } from "../lib/format";
import { useT } from "../lib/i18n";
import { Section } from "./Section";
import { Banner, Button, SkeletonRows } from "./ui";

/** Shown in the graph per side; the tables list every one. */
const GRAPH_MAX = 8;

/** A container's live TCP connections, on its Network tab. */
export function ContainerConnections({ id, name, running }: { id: string; name: string; running: boolean }) {
  const t = useT();
  const [allowPull, setAllowPull] = useState(false);
  const query = useConnections(id, running, allowPull);
  const report = query.data;
  const open = report?.peers.filter((p) => p.now > 0).length;

  let body;
  if (!running) {
    body = <p className="summary-empty">{t("connections.startContainer", "Start {{name}} to see what connects to it and what it connects to.", { name })}</p>;
  } else if (query.isError && !report) {
    body = (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("connections.failed", "Couldn't read its connections")}>
        {query.error.message}
      </Banner>
    );
  } else if (!report) {
    body = <SkeletonRows rows={3} label={t("connections.loading", "Reading the connections of {{name}}", { name })} />;
  } else {
    body = <Report report={report} name={name} onPull={() => setAllowPull(true)} pulling={allowPull && query.isFetching} />;
  }

  return (
    <Section id="net-connections" title={t("connections.title", "Connections")} count={open || undefined}>
      {body}
    </Section>
  );
}

function Report({ report, name, onPull, pulling }: { report: ConnectionsReport; name: string; onPull: () => void; pulling: boolean }) {
  const t = useT();
  switch (report.status) {
    case "networkOff":
      return <p className="summary-empty">{t("connections.networkOff", "Networking is turned off for {{name}}, so it has no connections.", { name })}</p>;
    case "hostNetwork":
      return <p className="summary-empty">{t("connections.hostNetwork", "{{name}} uses the engine host's network, so its connections are the host's and aren't listed here.", { name })}</p>;
    case "unsupported":
      return <p className="summary-empty">{report.note ?? t("connections.unsupported", "This engine can't show a container's connections.")}</p>;
    case "stopped":
      return <p className="summary-empty">{t("connections.startContainer", "Start {{name}} to see what connects to it and what it connects to.", { name })}</p>;
    case "needsHelper":
      return (
        <div className="connections-helper">
          <p className="summary-empty">
            {t(
              "connections.helperNote",
              "Quayside reads connections from a small helper container that joins the network of {{name}}, so it works with any image. It needs {{image}} (about 2 MB) first, and removes the helper when you leave this tab.",
              { name, image: report.helperImage },
            )}
          </p>
          <Button size="sm" icon={Download} isPending={pulling} onPress={onPull}>
            {t("connections.pullAndWatch", "Pull Helper and Watch")}
          </Button>
        </div>
      );
    case "watching":
      return <Watching report={report} name={name} />;
  }
}

function Watching({ report, name }: { report: ConnectionsReport; name: string }) {
  const t = useT();
  const incoming = report.peers.filter((p) => p.direction === "in");
  const outgoing = report.peers.filter((p) => p.direction === "out");
  const since = report.sinceMs ? formatDateTime(report.sinceMs / 1000) : null;
  return (
    <div className="connections">
      <p className="summary-empty">
        {t(
          "connections.intro",
          "Quayside looks every {{seconds}} seconds while this tab is open, and has since {{since}}. A connection that opens and closes between two looks can be missed.",
          { seconds: report.intervalSecs, since: since ?? "—" },
        )}
        {report.listening.length > 0 && <> {t("connections.listening", "It listens on {{ports}}.", { ports: report.listening.join(", ") })}</>}
      </p>
      {report.peers.length === 0 ? (
        <p className="summary-empty">{t("connections.none", "Nothing has connected to {{name}}, and it hasn't connected anywhere, since Quayside started looking.", { name })}</p>
      ) : (
        <>
          <Graph peers={report.peers} name={name} />
          <PeerTable peers={incoming} title={t("connections.incoming", "Connect to it")} empty={t("connections.noIncoming", "Nothing has connected to it yet.")} />
          <PeerTable peers={outgoing} title={t("connections.outgoing", "It connects to")} empty={t("connections.noOutgoing", "It hasn't connected anywhere yet.")} />
        </>
      )}
    </div>
  );
}

function usePeerLabel() {
  const t = useT();
  return (p: Peer) => (p.kind === "container" && p.name ? p.name : p.kind === "host" ? t("connections.host", "Engine host") : p.address);
}

/** Callers on the left, the container in the middle, what it calls on the right. The tables below say the same for assistive technology. */
function Graph({ peers, name }: { peers: Peer[]; name: string }) {
  const t = useT();
  const label = usePeerLabel();
  const side = (direction: Peer["direction"]) => {
    const all = graphNodes(peers, direction);
    return { nodes: all.slice(0, GRAPH_MAX), more: Math.max(0, all.length - GRAPH_MAX) };
  };
  const left = side("in");
  const right = side("out");
  const rows = (s: typeof left) => s.nodes.length + (s.more ? 1 : 0);
  const links = (s: typeof left, toCenter: boolean) => {
    const n = Math.max(1, rows(s));
    return (
      <svg className="connections-links" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
        {s.nodes.map((node, i) => {
          const y = ((i + 0.5) / n) * 100;
          return <line key={node.key} x1={toCenter ? 0 : 100} y1={y} x2={toCenter ? 100 : 0} y2={50} data-open={node.open || undefined} />;
        })}
      </svg>
    );
  };
  const column = (s: typeof left, empty: string) => (
    <ul className="connections-nodes">
      {s.nodes.length === 0 && <li className="connections-node connections-node-empty">{empty}</li>}
      {s.nodes.map((node) => (
        <li key={node.key} className="connections-node" data-open={node.open || undefined} data-kind={node.peer.kind}>
          <span className="connections-node-name mono" title={node.peer.kind === "container" ? node.peer.address : undefined}>
            {label(node.peer)}
          </span>
          <span className="connections-node-ports subtle">{[...node.ports].join(", ")}</span>
        </li>
      ))}
      {s.more > 0 && <li className="connections-node connections-node-more subtle">{t("connections.more", { one: "and {{count}} more", other: "and {{count}} more" }, { count: s.more })}</li>}
    </ul>
  );
  return (
    <div className="connections-graph" aria-hidden="true">
      {column(left, t("connections.graphNoIncoming", "Nothing yet"))}
      {links(left, true)}
      <div className="connections-center mono">{name}</div>
      {links(right, false)}
      {column(right, t("connections.graphNoOutgoing", "Nothing yet"))}
    </div>
  );
}

function PeerTable({ peers, title, empty }: { peers: Peer[]; title: string; empty: string }) {
  const t = useT();
  const label = usePeerLabel();
  const headingId = useId();
  const now = (p: Peer) => {
    if (p.now === 0) return t("connections.closed", "Closed");
    if (p.phase === "opening") return t("connections.opening", "Opening");
    if (p.phase === "closing") return t("connections.closing", "Closing");
    return t("connections.open", { one: "{{count}} open", other: "{{count}} open" }, { count: p.now });
  };
  return (
    <div className="connections-table">
      <h3 id={headingId} className="connections-heading">
        {title} <span className="summary-count num">{peers.length}</span>
      </h3>
      {peers.length === 0 ? (
        <p className="summary-empty">{empty}</p>
      ) : (
        <table className="kv connections-kv" aria-labelledby={headingId}>
          <thead>
            <tr>
              <th scope="col">{t("connections.peer", "Peer")}</th>
              <th scope="col">{t("connections.port", "Port")}</th>
              <th scope="col">{t("connections.now", "Now")}</th>
              <th scope="col">{t("connections.lastSeen", "Last seen")}</th>
            </tr>
          </thead>
          <tbody>
            {peers.map((p) => (
              <tr key={`${p.direction}-${p.address}-${p.port}`} data-open={p.now > 0 || undefined}>
                <th scope="row">
                  <span className="kv-source">
                    {p.kind === "container" && p.containerId ? (
                      <Link className="link mono" href={`/containers/${encodeURIComponent(p.containerId)}?tab=network`}>
                        {label(p)}
                      </Link>
                    ) : (
                      <span className="mono">{label(p)}</span>
                    )}
                    {p.kind !== "address" && <span className="subtle mono">{p.address}</span>}
                  </span>
                </th>
                <td>
                  <span className="mono">{p.port}</span>
                  {p.protocol && <span className="tag connections-protocol">{p.protocol}</span>}
                </td>
                <td>{now(p)}</td>
                <td>{p.now > 0 ? t("connections.rightNow", "Now") : <time dateTime={new Date(p.lastSeenMs).toISOString()}>{formatRelative(p.lastSeenMs / 1000)}</time>}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
