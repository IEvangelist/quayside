import { Check, Layers, Link2, ScrollText, Zap } from "lucide-react";
import { useMemo } from "react";
import { Checkbox, Link } from "react-aria-components";
import { useNavigate } from "react-router";
import type { BuildStatus } from "../lib/api";
import { baseName, layoutBake, type BakeDefinition, type BakeTarget, type TargetRun } from "../lib/buildkit";
import { curve } from "../lib/graph";
import { mermaidIds, mermaidLabel, MERMAID_STATE_CLASSES, type GraphDoc, type Tone } from "../lib/graphExport";
import type { MenuSpec } from "../lib/contextMenu";
import { GraphFrame, useHighlight } from "./Graphs";
import { StepTrack, targetLamp } from "./BakeParts";
import { Lamp } from "./status";

/** Where a target's Dockerfile is, said short: `api/Dockerfile`, or that it's inline. */
export function dockerfileWords(t: BakeTarget, folder: string) {
  if (t.dockerfileInline) return "Inline Dockerfile";
  const path = t.dockerfilePath ?? t.dockerfile ?? "Dockerfile";
  const inside = path.toLowerCase().startsWith(folder.toLowerCase()) ? path.slice(folder.length).replace(/^[\\/]/, "") : baseName(path);
  return inside.replaceAll("\\", "/");
}

const TONES: Record<BuildStatus, Tone> = { running: "info", succeeded: "ok", failed: "danger", cancelled: "idle", interrupted: "warn" };

/**
 * A definition's targets as a graph: each sits right of the targets it builds on through
 * `target:` contexts, and the edge between them names the context. Each node can be chosen for
 * the run, and during and after one it shows the target's steps and how it ended. The Targets tab
 * says the same in a table.
 */
export function BakeGraph({
  def,
  chosen,
  inRun,
  runs,
  onToggle,
  onOnly,
}: {
  def: BakeDefinition;
  /** Targets chosen to bake. */
  chosen: Set<string>;
  /** Targets the run builds, chosen or not (what they build on). */
  inRun: Set<string>;
  runs: Map<string, TargetRun>;
  onToggle: (name: string) => void;
  onOnly: (name: string) => void;
}) {
  const hl = useHighlight();
  const navigate = useNavigate();
  const layout = useMemo(() => layoutBake(def), [def]);
  const box = (name: string) => layout.nodes.find((n) => n.name === name)!;
  const target = (name: string) => def.targets.find((t) => t.name === name)!;
  const edgePath = (from: string, to: string) => {
    const a = box(from);
    const b = box(to);
    return curve(a.x + a.w, a.y + a.h / 2, b.x - 4, b.y + b.h / 2);
  };
  const contextName = (from: string, to: string) => target(to).contexts.find((c) => c.target === from)?.name ?? from;
  const touches = (a: string, b: string) => layout.edges.some((e) => (e.from === a && e.to === b) || (e.to === a && e.from === b));
  const linked = (name: string) => (hl.active ? hl.active === name || touches(hl.active, name) : true);

  const doc = (): GraphDoc => ({
    width: layout.width,
    height: layout.height,
    legend: [],
    edges: layout.edges.map((e) => ({ d: edgePath(e.from, e.to), dashed: false, arrow: true })),
    nodes: layout.nodes.map((n) => {
      const t = target(n.name);
      const run = runs.get(n.name);
      return {
        id: n.name,
        ...n,
        title: n.name,
        lamp: run ? TONES[run.status] : undefined,
        lines: [{ text: dockerfileWords(t, def.folder), mono: true, muted: true }, ...(t.tags[0] ? [{ text: t.tags[0], mono: true }] : []), ...(t.platforms.length ? [{ text: t.platforms.join(", "), muted: true }] : [])],
      };
    }),
  });

  const mermaid = () => {
    const ids = mermaidIds(
      def.targets.map((t) => t.name),
      "target",
    );
    const lines = ["---", `title: ${JSON.stringify(`Bake ${baseName(def.folder)}`)}`, "---", "flowchart LR"];
    for (const t of def.targets) {
      const run = runs.get(t.name);
      lines.push(`  ${ids.get(t.name)}[${mermaidLabel(t.name, dockerfileWords(t, def.folder), t.tags[0] ?? null)}]${run ? `:::${TONES[run.status]}` : ""}`);
    }
    for (const e of layout.edges) {
      const name = contextName(e.from, e.to);
      lines.push(name === e.from ? `  ${ids.get(e.from)} --> ${ids.get(e.to)}` : `  ${ids.get(e.from)} -- ${name} --> ${ids.get(e.to)}`);
    }
    return [...lines, ...MERMAID_STATE_CLASSES].join("\n") + "\n";
  };

  const nodeMenu = (name: string): MenuSpec | null => {
    const run = runs.get(name);
    return {
      label: name,
      actions: [
        { id: "choose", label: chosen.has(name) ? "Don't Bake" : "Choose to Bake", icon: Check },
        { id: "only", label: `Bake Only ${name}`, icon: Layers },
        ...(run ? [{ id: "build", label: "View Build", icon: ScrollText }] : []),
        { id: "highlight", label: hl.pinned === name ? "Stop Highlighting" : "Highlight Connections", icon: Link2, separatorBefore: true },
      ],
      onAction: (id) => {
        if (id === "choose") onToggle(name);
        else if (id === "only") onOnly(name);
        else if (id === "build" && run) navigate(`/builds/${run.build}`);
        else if (id === "highlight") hl.toggle(name);
      },
    };
  };

  return (
    <GraphFrame label={`Bake targets in ${baseName(def.folder)}`} name={`bake-${baseName(def.folder)}`} width={layout.width} height={layout.height} doc={doc} mermaid={mermaid} nodeMenu={nodeMenu} onClear={hl.clear}>
      <div className="graph-canvas" style={{ width: layout.width, height: layout.height }}>
        <svg className="graph-edges" width={layout.width} height={layout.height} aria-hidden="true">
          <defs>
            <marker id="bake-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
              <path d="M0 0 L8 4 L0 8 z" fill="context-stroke" />
            </marker>
          </defs>
          {layout.edges.map((e) => {
            const name = contextName(e.from, e.to);
            const a = box(e.from);
            const b = box(e.to);
            const on = !hl.active || e.from === hl.active || e.to === hl.active;
            return (
              <g key={`${e.from}-${e.to}`} className="graph-edge" data-dim={!on || undefined} data-gated={inRun.has(e.from) && inRun.has(e.to) ? "" : undefined}>
                <path d={edgePath(e.from, e.to)} markerEnd="url(#bake-arrow)" />
                {name !== e.from && (
                  <text x={(a.x + a.w + b.x) / 2} y={(a.y + a.h / 2 + b.y + b.h / 2) / 2 - 6} textAnchor="middle">
                    as {name}
                  </text>
                )}
              </g>
            );
          })}
        </svg>
        {layout.nodes.map((n) => {
          const t = target(n.name);
          const run = runs.get(n.name);
          const lamp = targetLamp(run);
          const users = layout.edges.filter((e) => e.from === n.name).map((e) => e.to);
          return (
            <div
              key={n.name}
              className="graph-node bake-node"
              role="group"
              aria-label={n.name}
              style={{ left: n.x, top: n.y, width: n.w, height: n.h }}
              data-node-id={n.name}
              data-chosen={chosen.has(n.name) || undefined}
              data-in-run={inRun.has(n.name) || undefined}
              data-dim={!linked(n.name) || undefined}
              data-pinned={hl.pinned === n.name || undefined}
              onPointerEnter={hl.bind(n.name).onHoverStart}
              onPointerLeave={hl.bind(n.name).onHoverEnd}
              onFocus={hl.bind(n.name).onFocus}
              onBlur={hl.bind(n.name).onBlur}
            >
              <span className="graph-node-head">
                <Checkbox className="checkbox bake-check" isSelected={chosen.has(n.name)} onChange={() => onToggle(n.name)} aria-label={`Bake ${n.name}`}>
                  {({ isSelected }) => (
                    <span className="checkbox-box" aria-hidden="true">
                      {isSelected && <Check size={12} strokeWidth={3} />}
                    </span>
                  )}
                </Checkbox>
                <span className="graph-node-name mono" translate="no" title={n.name}>
                  {n.name}
                </span>
                {lamp && <Lamp spec={lamp} hideLabel size={12} />}
              </span>
              <span className="graph-node-image mono subtle" translate="no" title={t.dockerfilePath ?? t.dockerfile ?? undefined}>
                {dockerfileWords(t, def.folder)}
                {t.stage && ` · ${t.stage}`}
              </span>
              <span className="graph-node-image mono" translate="no" title={t.tags.join("\n") || undefined}>
                {t.tags[0] ?? <span className="subtle">No tag</span>}
                {t.tags.length > 1 && <span className="subtle"> +{t.tags.length - 1}</span>}
              </span>
              {run ? (
                <span className="bake-node-run">
                  <StepTrack progress={run.progress} status={run.status} />
                  <Link className="cell-link bake-node-link" href={`/builds/${run.build}`} aria-label={`${lamp?.label}. View the build of ${n.name}`}>
                    {lamp?.label}
                  </Link>
                </span>
              ) : (
                <span className="graph-node-meta">
                  {t.platforms.length > 0 && <span className="bake-node-chip" title={t.platforms.join(", ")}>{t.platforms.length === 1 ? t.platforms[0] : `${t.platforms.length} platforms`}</span>}
                  {(t.cacheFrom.length > 0 || t.cacheTo.length > 0) && (
                    <span className="bake-node-chip" title={[...t.cacheFrom.map((c) => `From ${c}`), ...t.cacheTo.map((c) => `To ${c}`)].join("\n")}>
                      <Zap size={11} aria-hidden="true" /> Cache
                    </span>
                  )}
                  {users.length > 0 && <span className="subtle">Feeds {users.join(", ")}</span>}
                </span>
              )}
              <span className="visually-hidden">
                {t.dependsOn.length ? `, builds on ${t.dependsOn.join(" and ")}` : ""}
                {lamp ? `, ${lamp.label}` : ""}
              </span>
            </div>
          );
        })}
      </div>
    </GraphFrame>
  );
}
