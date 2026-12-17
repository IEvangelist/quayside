import { Hammer, HardDrive } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-aria-components";
import type { AppSummary, ComposeProject, Container, Network } from "../lib/api";
import { barycenterOrder, curve, depthColumns } from "../lib/graph";
import { containerLamp, type LampSpec } from "./status";

const CONDITIONS: Record<string, string> = {
  service_healthy: "when healthy",
  service_completed_successfully: "after it finishes",
};

const NOT_CREATED: LampSpec = { tone: "idle", label: "Not started", icon: HardDrive };

/**
 * An app's services as a dependency graph: each column waits on the one before it, edges say what
 * a service waits for, and colored chips show which networks services share. The Services table is
 * the text equivalent; every node links to its container.
 */
export function ServiceGraph({ app, project }: { app: AppSummary; project: ComposeProject | undefined }) {
  const [active, setActive] = useState<string | null>(null);
  const W = 208;
  const H = 92;
  const GAP_X = 88;
  const GAP_Y = 18;

  const model = useMemo(() => {
    const defs = new Map((project?.services ?? []).map((s) => [s.name, s]));
    const nodes = app.services.map((s) => ({ id: s.name, deps: defs.get(s.name)?.dependsOn.map((d) => d.service) ?? [] }));
    const depth = depthColumns(nodes);
    const columns: string[][] = [];
    for (const n of [...nodes].sort((a, b) => a.id.localeCompare(b.id))) (columns[depth.get(n.id) ?? 0] ??= []).push(n.id);
    const pos = new Map<string, { x: number; y: number }>();
    columns.forEach((col, ci) => col.forEach((id, ri) => pos.set(id, { x: ci * (W + GAP_X), y: ri * (H + GAP_Y) })));
    const edges = app.services.flatMap((s) =>
      (defs.get(s.name)?.dependsOn ?? []).filter((d) => pos.has(d.service)).map((d) => ({ from: d.service, to: s.name, condition: CONDITIONS[d.condition] })),
    );
    const networkKeys = [...new Set((project?.services ?? []).flatMap((s) => s.networks.map((n) => n.key)))];
    const rows = Math.max(1, ...columns.map((c) => c?.length ?? 0));
    return { defs, pos, edges, networkKeys, width: columns.length * (W + GAP_X) - GAP_X, height: rows * (H + GAP_Y) - GAP_Y };
  }, [app.services, project]);

  const linked = (id: string) => (active ? active === id || model.edges.some((e) => (e.from === active && e.to === id) || (e.to === active && e.from === id)) : true);
  const networkName = (key: string) => project?.networks.find((n) => n.key === key)?.name ?? key;

  return (
    <div className="graph">
      {model.networkKeys.length > 0 && (
        <div className="graph-legend" aria-label="Networks">
          {model.networkKeys.map((k, i) => (
            <span key={k} className="graph-chip" data-color={i % 8}>
              <span className="app-dot" aria-hidden="true" />
              {networkName(k)}
            </span>
          ))}
        </div>
      )}
      <div className="graph-scroll">
        <div className="graph-canvas" style={{ width: Math.max(model.width, W), height: model.height }}>
          <svg className="graph-edges" width={Math.max(model.width, W)} height={model.height} aria-hidden="true">
            <defs>
              <marker id="graph-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
                <path d="M0 0 L8 4 L0 8 z" fill="context-stroke" />
              </marker>
            </defs>
            {model.edges.map((e) => {
              const a = model.pos.get(e.from)!;
              const b = model.pos.get(e.to)!;
              const on = !active || e.from === active || e.to === active;
              return (
                <g key={`${e.from}-${e.to}`} className="graph-edge" data-dim={!on || undefined} data-gated={!!e.condition || undefined}>
                  <path d={curve(a.x + W, a.y + H / 2, b.x - 4, b.y + H / 2)} markerEnd="url(#graph-arrow)" />
                  {e.condition && (
                    <text x={(a.x + W + b.x) / 2} y={(a.y + b.y + H) / 2 - 6} textAnchor="middle">
                      {e.condition}
                    </text>
                  )}
                </g>
              );
            })}
          </svg>
          {app.services.map((s) => {
            const p = model.pos.get(s.name)!;
            const def = model.defs.get(s.name);
            const lamp = s.state ? containerLamp({ state: s.state, health: s.health }) : NOT_CREATED;
            const waits = def?.dependsOn.map((d) => `${d.service}${CONDITIONS[d.condition] ? ` (${CONDITIONS[d.condition]})` : ""}`) ?? [];
            const volumes = def?.mounts.filter((m) => m.kind === "volume" && m.source).map((m) => m.source!) ?? [];
            const ports = s.ports.filter((pt) => pt.hostPort).map((pt) => pt.hostPort);
            const body = (
              <>
                <span className="graph-node-head">
                  <span className="graph-lamp" data-tone={lamp.tone} aria-hidden="true" />
                  <span className="graph-node-name mono" translate="no">
                    {s.name}
                  </span>
                  {def?.build && <Hammer size={12} className="subtle" aria-label="Built from source" />}
                </span>
                <span className="graph-node-image mono subtle" translate="no">
                  {s.image}
                </span>
                <span className="graph-node-meta">
                  {def?.networks.map((n) => (
                    <span key={n.key} className="graph-dot" data-color={model.networkKeys.indexOf(n.key) % 8} title={`On ${networkName(n.key)}`} aria-hidden="true" />
                  ))}
                  {ports.length > 0 && <span className="num">:{ports.join(", :")}</span>}
                  {volumes.length > 0 && (
                    <span className="graph-vol" title={volumes.join(", ")}>
                      <HardDrive size={11} aria-hidden="true" /> {volumes.join(", ")}
                    </span>
                  )}
                </span>
                <span className="visually-hidden">
                  , {lamp.label}
                  {waits.length ? `, starts after ${waits.join(" and ")}` : ""}
                </span>
              </>
            );
            const common = {
              className: "graph-node",
              style: { left: p.x, top: p.y, width: W, height: H },
              "data-dim": !linked(s.name) || undefined,
              onHoverStart: () => setActive(s.name),
              onHoverEnd: () => setActive((a) => (a === s.name ? null : a)),
              onFocus: () => setActive(s.name),
              onBlur: () => setActive((a) => (a === s.name ? null : a)),
            };
            return s.containerId ? (
              <Link key={s.name} href={`/containers/${encodeURIComponent(s.containerId)}`} {...common}>
                {body}
              </Link>
            ) : (
              <div key={s.name} className={common.className} style={common.style} data-dim={common["data-dim"]} role="group" aria-label={s.name}>
                {body}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

/**
 * Networks and the containers on them. Containers on more than one network bridge them, which is
 * the thing a list hides; they're marked. Every node links to its detail page.
 */
export function NetworkMap({ networks, containers }: { networks: Network[]; containers: Container[] }) {
  const [active, setActive] = useState<string | null>(null);
  const W = 220;
  const H = 50;
  const GAP_Y = 12;
  const GAP_X = 180;

  const model = useMemo(() => {
    const attached = containers.filter((c) => c.networks.length > 0);
    const memberCount = (n: string) => attached.filter((c) => c.networks.includes(n)).length;
    const nets = [...networks].sort((a, b) => memberCount(b.name) - memberCount(a.name) || a.name.localeCompare(b.name));
    const netIndex = new Map(nets.map((n, i) => [n.name, i]));
    const ordered = barycenterOrder(
      attached,
      (c) => c.networks.map((n) => netIndex.get(n) ?? 0),
      (a, b) => a.name.localeCompare(b.name),
    );
    const rows = Math.max(nets.length, ordered.length, 1);
    // Center the shorter column against the taller one.
    const offset = (count: number) => ((rows - count) * (H + GAP_Y)) / 2;
    const netY = new Map(nets.map((n, i) => [n.name, offset(nets.length) + i * (H + GAP_Y)]));
    const boxY = new Map(ordered.map((c, i) => [c.id, offset(ordered.length) + i * (H + GAP_Y)]));
    return { nets, ordered, netY, boxY, memberCount, height: rows * (H + GAP_Y) - GAP_Y, width: W * 2 + GAP_X };
  }, [networks, containers]);

  const on = (net: string, box: string) => !active || active === `n:${net}` || active === `c:${box}`;
  const hover = (key: string) => ({
    onHoverStart: () => setActive(key),
    onHoverEnd: () => setActive((a) => (a === key ? null : a)),
    onFocus: () => setActive(key),
    onBlur: () => setActive((a) => (a === key ? null : a)),
  });
  const lit = (key: string, related: boolean) => !active || active === key || related;

  return (
    <div className="graph">
      <div className="graph-scroll">
        <div className="graph-canvas" style={{ width: model.width, height: model.height }}>
          <svg className="graph-edges" width={model.width} height={model.height} aria-hidden="true">
            {model.ordered.flatMap((c) =>
              c.networks
                .filter((n) => model.netY.has(n))
                .map((n) => (
                  <g key={`${n}-${c.id}`} className="graph-edge" data-dim={!on(n, c.id) || undefined}>
                    <path d={curve(W, model.netY.get(n)! + H / 2, W + GAP_X, model.boxY.get(c.id)! + H / 2)} />
                  </g>
                )),
            )}
          </svg>
          {model.nets.map((n) => {
            const count = model.memberCount(n.name);
            const related = !!active?.startsWith("c:") && !!model.ordered.find((c) => `c:${c.id}` === active)?.networks.includes(n.name);
            return (
              <Link
                key={n.name}
                href={`/networks/${encodeURIComponent(n.name)}`}
                className="graph-node graph-net"
                style={{ left: 0, top: model.netY.get(n.name), width: W, height: H }}
                data-dim={!lit(`n:${n.name}`, related) || undefined}
                data-empty={count === 0 || undefined}
                {...hover(`n:${n.name}`)}
              >
                <span className="graph-node-name mono" translate="no">
                  {n.name}
                </span>
                <span className="subtle">
                  {n.driver} · {count} {count === 1 ? "container" : "containers"}
                </span>
              </Link>
            );
          })}
          {model.ordered.map((c) => {
            const lamp = containerLamp(c);
            const related = !!active?.startsWith("n:") && c.networks.includes(active.slice(2));
            return (
              <Link
                key={c.id}
                href={`/containers/${encodeURIComponent(c.id)}`}
                className="graph-node graph-box"
                style={{ left: W + GAP_X, top: model.boxY.get(c.id), width: W, height: H }}
                data-dim={!lit(`c:${c.id}`, related) || undefined}
                data-bridge={c.networks.length > 1 || undefined}
                {...hover(`c:${c.id}`)}
              >
                <span className="graph-node-head">
                  <span className="graph-lamp" data-tone={lamp.tone} aria-hidden="true" />
                  <span className="graph-node-name mono" translate="no">
                    {c.name}
                  </span>
                  {c.networks.length > 1 && <span className="graph-bridge">Bridges {c.networks.length}</span>}
                </span>
                <span className="visually-hidden">
                  , {lamp.label}, on {c.networks.join(" and ")}
                </span>
              </Link>
            );
          })}
        </div>
      </div>
    </div>
  );
}
