import { save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  Box,
  BrainCircuit,
  ClipboardCopy,
  Copy,
  Download,
  ExternalLink,
  FileCode,
  Focus,
  Folder,
  Globe,
  Hammer,
  HardDrive,
  ImageDown,
  Maximize,
  Minus,
  Network as NetworkIcon,
  Plus,
  RotateCw,
  Route,
  Scan,
  ScrollText,
  SquareTerminal,
  Trash,
} from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { Button as AriaButton, Link, Tooltip, TooltipTrigger } from "react-aria-components";
import { useNavigate } from "react-router";
import { useActivity } from "../lib/activity";
import { api, type AppContainer, type AppModel, type Container, type ContainerState, type Network, type PortBinding } from "../lib/api";
import { baseName, layoutAppGraph, ROLE_LABEL, serviceLamp } from "../lib/apps";
import { useMenuResolver, type MenuSpec } from "../lib/contextMenu";
import { useFeature } from "../lib/features";
import { barycenterOrder, curve } from "../lib/graph";
import { fileStem, graphSvg, MERMAID_STATE_CLASSES, mermaidIds, mermaidLabel, svgToPng, type GraphDoc } from "../lib/graphExport";
import { appModelLamp, contextText, servedByText } from "../lib/models";
import { useContainerAction, useRemove } from "../lib/queries";
import { useUi } from "../lib/ui";
import { containerLamp, openPort } from "./status";
import { chosenWebPort, savedBrowserPorts } from "../lib/endpoints";
import { routesOfContainer, useNamedUrl, useRoutes } from "../lib/localDomains";
import { ActionMenu, IconButton, PlayIcon, StopIcon, type MenuAction } from "./ui";

const CONDITIONS: Record<string, string> = {
  service_healthy: "when healthy",
  service_completed_successfully: "after it finishes",
};

/* ───────────── Frame: fit, zoom, pan, export ───────────── */

const MIN_ZOOM = 0.25;
const MAX_ZOOM = 3;
/** Fit never blows a small graph past this, so three nodes don't turn into billboards. */
const FIT_MAX = 1.5;
const EDGE = 32;
/** Room above the graph for the legend and toolbar. */
const TOP = 60;
/** How much of the graph always stays on screen while panning. */
const KEEP = 80;

interface View {
  z: number;
  x: number;
  y: number;
  fit: boolean;
  smooth: boolean;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

type ExportKind = "copy-png" | "copy-mmd" | "png" | "svg" | "mmd";

const EXPORT_ACTIONS: MenuAction[] = [
  { id: "copy-png", label: "Copy Image", icon: ClipboardCopy },
  { id: "copy-mmd", label: "Copy as Mermaid", icon: Copy },
  { id: "png", label: "Save as PNG…", icon: ImageDown, separatorBefore: true },
  { id: "svg", label: "Save as SVG…", icon: FileCode },
  { id: "mmd", label: "Save as Mermaid…", icon: FileCode },
];

const SAVE_TYPES: Record<"png" | "svg" | "mmd", { name: string; what: string }> = {
  png: { name: "PNG image", what: "PNG" },
  svg: { name: "SVG image", what: "SVG" },
  mmd: { name: "Mermaid diagram", what: "Mermaid" },
};

/**
 * The canvas both graphs live in. It fills the space it's given and fits the graph to it; Ctrl+wheel
 * (or a pinch) zooms at the pointer, the wheel or a drag on empty canvas pans, and + − 0 1 work from
 * the keyboard. The toolbar and the canvas's context menu export what's on screen.
 */
export function GraphFrame({
  label,
  name,
  width,
  height,
  legend,
  doc,
  mermaid,
  nodeMenu,
  onClear,
  children,
}: {
  label: string;
  name: string;
  width: number;
  height: number;
  legend?: ReactNode;
  doc: () => GraphDoc;
  mermaid: () => string;
  nodeMenu: (id: string) => MenuSpec | null;
  onClear: () => void;
  children: ReactNode;
}) {
  const { notify } = useActivity();
  const root = useRef<HTMLDivElement | null>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });
  const [view, setView] = useState<View>({ z: 1, x: 0, y: 0, fit: true, smooth: false });
  const [panning, setPanning] = useState(false);
  const drag = useRef<{ id: number; x: number; y: number; moved: boolean } | null>(null);

  useLayoutEffect(() => {
    const el = viewport.current!;
    const measure = () => setSize({ w: el.clientWidth, h: el.clientHeight });
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const fitted = useCallback(
    (smooth: boolean): View => {
      const aw = Math.max(1, size.w - EDGE * 2);
      const ah = Math.max(1, size.h - TOP - EDGE);
      const z = clamp(Math.min(aw / width, ah / height), MIN_ZOOM, FIT_MAX);
      return { z, x: (size.w - width * z) / 2, y: Math.max(TOP, (size.h - height * z) / 2), fit: true, smooth };
    },
    [size, width, height],
  );

  // Stay fitted as the window or the graph changes, until someone zooms or pans.
  useLayoutEffect(() => {
    if (size.w > 0) setView((v) => (v.fit ? fitted(false) : v));
  }, [fitted, size.w]);

  const bound = useCallback(
    (v: View): View => ({
      ...v,
      x: clamp(v.x, KEEP - width * v.z, size.w - KEEP),
      y: clamp(v.y, KEEP - height * v.z, size.h - KEEP),
    }),
    [size, width, height],
  );

  const zoomAt = useCallback(
    (factor: number, smooth: boolean, px = size.w / 2, py = size.h / 2) =>
      setView((v) => {
        const z = clamp(v.z * factor, MIN_ZOOM, MAX_ZOOM);
        return bound({ z, x: px - (px - v.x) * (z / v.z), y: py - (py - v.y) * (z / v.z), fit: false, smooth });
      }),
    [bound, size],
  );
  const pan = useCallback((dx: number, dy: number) => setView((v) => bound({ ...v, x: v.x + dx, y: v.y + dy, fit: false, smooth: false })), [bound]);
  const fit = useCallback(() => setView(fitted(true)), [fitted]);
  const actual = useCallback(() => zoomAt(1 / view.z, true), [zoomAt, view.z]);

  useEffect(() => {
    const el = viewport.current!;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 16 : 1;
      if (e.ctrlKey || e.metaKey) {
        const r = el.getBoundingClientRect();
        zoomAt(Math.exp(-e.deltaY * unit * 0.0025), false, e.clientX - r.left, e.clientY - r.top);
      } else if (e.shiftKey) pan(-e.deltaY * unit, 0);
      else pan(-e.deltaX * unit, -e.deltaY * unit);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [zoomAt, pan]);

  // Tabbing to a node off screen makes the browser scroll the viewport; turn that into a pan.
  const onScroll = () => {
    const el = viewport.current!;
    const { scrollLeft: sx, scrollTop: sy } = el;
    if (!sx && !sy) return;
    el.scrollLeft = 0;
    el.scrollTop = 0;
    setView((v) => ({ ...v, x: v.x - sx - (sx ? EDGE : 0), y: v.y - sy - (sy ? EDGE : 0), fit: false, smooth: false }));
  };

  const onBackground = (target: EventTarget) => target instanceof Element && !target.closest("[data-node-id], .graph-toolbar, .graph-legend");

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !onBackground(e.target)) return;
    drag.current = { id: e.pointerId, x: e.clientX, y: e.clientY, moved: false };
    e.currentTarget.setPointerCapture(e.pointerId);
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d || d.id !== e.pointerId) return;
    const dx = e.clientX - d.x;
    const dy = e.clientY - d.y;
    if (!d.moved && Math.hypot(dx, dy) < 3) return;
    if (!d.moved) setPanning(true);
    d.moved = true;
    d.x = e.clientX;
    d.y = e.clientY;
    pan(dx, dy);
  };
  const onPointerUp = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d || d.id !== e.pointerId) return;
    drag.current = null;
    setPanning(false);
    if (!d.moved) onClear();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.ctrlKey || e.metaKey || e.altKey || (e.target as Element).closest("input, textarea, [role=menu]")) return;
    const handled = () => {
      e.preventDefault();
      e.stopPropagation();
    };
    if (e.key === "+" || e.key === "=") (handled(), zoomAt(1.25, true));
    else if (e.key === "-" || e.key === "_") (handled(), zoomAt(0.8, true));
    else if (e.key === "0") (handled(), fit());
    else if (e.key === "1") (handled(), actual());
    else if (e.key === "Escape") onClear();
    else if (e.target === viewport.current) {
      const step = e.shiftKey ? 160 : 48;
      const moves: Record<string, [number, number]> = { ArrowLeft: [step, 0], ArrowRight: [-step, 0], ArrowUp: [0, step], ArrowDown: [0, -step] };
      const m = moves[e.key];
      if (m) (handled(), pan(m[0], m[1]));
    }
  };

  const exportAs = async (kind: ExportKind) => {
    try {
      if (kind === "copy-mmd") {
        await navigator.clipboard.writeText(mermaid());
        notify({ tone: "ok", title: "Copied as Mermaid", description: "Paste it into a Markdown file inside a ```mermaid block." }, "info");
        return;
      }
      if (kind === "mmd") {
        const path = await save({ title: `Save ${label} as Mermaid`, defaultPath: `${fileStem(name)}.mmd`, filters: [{ name: SAVE_TYPES.mmd.name, extensions: ["mmd"] }] });
        if (!path) return;
        await api.exportSave(path, new TextEncoder().encode(mermaid()));
        return saved(path, "mmd");
      }
      const image = graphSvg(doc(), root.current!);
      if (kind === "svg") {
        const path = await save({ title: `Save ${label} as SVG`, defaultPath: `${fileStem(name)}.svg`, filters: [{ name: SAVE_TYPES.svg.name, extensions: ["svg"] }] });
        if (!path) return;
        await api.exportSave(path, new TextEncoder().encode(image.svg));
        return saved(path, "svg");
      }
      const png = await svgToPng(image.svg, image.width, image.height);
      if (kind === "copy-png") {
        await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
        notify({ tone: "ok", title: "Copied image" }, "info");
        return;
      }
      const path = await save({ title: `Save ${label} as PNG`, defaultPath: `${fileStem(name)}.png`, filters: [{ name: SAVE_TYPES.png.name, extensions: ["png"] }] });
      if (!path) return;
      await api.exportSave(path, new Uint8Array(await png.arrayBuffer()));
      saved(path, "png");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't export ${label}`, description: (e as { message?: string }).message ?? String(e) }, "failure");
    }
  };
  const saved = (path: string, kind: keyof typeof SAVE_TYPES) =>
    notify({ tone: "ok", title: `Saved ${SAVE_TYPES[kind].what}`, description: path, action: { label: "Show in Folder", run: () => void revealItemInDir(path) } }, "success");

  const canvasMenu = (): MenuSpec => ({
    label: label,
    actions: [
      { id: "fit", label: "Fit to View", icon: Scan, hint: "0" },
      { id: "actual", label: "Actual Size", icon: Maximize, hint: "1" },
      { id: "in", label: "Zoom In", icon: Plus, hint: "+" },
      { id: "out", label: "Zoom Out", icon: Minus, hint: "−" },
      ...EXPORT_ACTIONS.map((a, i) => (i === 0 ? { ...a, separatorBefore: true } : a)),
    ],
    onAction: (id) => {
      if (id === "fit") fit();
      else if (id === "actual") actual();
      else if (id === "in") zoomAt(1.25, true);
      else if (id === "out") zoomAt(0.8, true);
      else void exportAs(id as ExportKind);
    },
  });

  const menuRef = useMenuResolver((target) => {
    if (target.closest(".graph-toolbar")) return null;
    const node = target.closest("[data-node-id]");
    return (node && nodeMenu(node.getAttribute("data-node-id")!)) || canvasMenu();
  });

  const pct = Math.round(view.z * 100);
  return (
    <div
      className="graph"
      ref={(el) => {
        root.current = el;
        menuRef(el);
      }}
      onKeyDown={onKeyDown}
    >
      <div
        ref={viewport}
        className="graph-viewport"
        role="group"
        aria-roledescription="graph"
        aria-label={`${label}. Arrow keys pan, plus and minus zoom, 0 fits.`}
        tabIndex={0}
        data-panning={panning || undefined}
        onScroll={onScroll}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onDoubleClick={(e) => onBackground(e.target) && fit()}
      >
        <div className="graph-stage" data-smooth={view.smooth || undefined} style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.z})` }}>
          {children}
        </div>
      </div>
      {legend}
      <div className="graph-toolbar" role="toolbar" aria-label={`${label} view`}>
        <IconButton size="sm" icon={Minus} label="Zoom out" tooltip="Zoom out (−)" isDisabled={view.z <= MIN_ZOOM} onPress={() => zoomAt(0.8, true)} />
        <TooltipTrigger delay={500}>
          <AriaButton className="btn btn-quiet btn-sm graph-zoom" aria-label={`Zoom ${pct}%. Reset to actual size`} onPress={actual}>
            {pct}%
          </AriaButton>
          <Tooltip className="tooltip" offset={6}>
            Actual size (1)
          </Tooltip>
        </TooltipTrigger>
        <IconButton size="sm" icon={Plus} label="Zoom in" tooltip="Zoom in (+)" isDisabled={view.z >= MAX_ZOOM} onPress={() => zoomAt(1.25, true)} />
        <IconButton size="sm" icon={Scan} label="Fit to view" tooltip="Fit to view (0)" onPress={fit} />
        <span className="graph-toolbar-sep" aria-hidden="true" />
        <ActionMenu
          label={`Export ${label}`}
          actions={EXPORT_ACTIONS}
          onAction={(id) => void exportAs(id as ExportKind)}
          trigger={<IconButton size="sm" icon={Download} label="Export" tooltip="Export as image or Mermaid" />}
        />
      </div>
    </div>
  );
}

/* ───────────── Node menus ───────────── */

interface ContainerTarget {
  id: string | null;
  name: string;
  state: ContainerState | null;
  ports: PortBinding[];
  image?: string | null;
}

/** The same container actions the Containers page offers, for a node in either graph. */
function useContainerNodeMenu() {
  const navigate = useNavigate();
  const action = useContainerAction();
  const { notify } = useActivity();
  const named = useNamedUrl();
  return (t: ContainerTarget, copyLabel: string, pinned: boolean, onPin: () => void): MenuSpec => {
    const created = !!t.id;
    const running = t.state === "running";
    const active = running || t.state === "restarting" || t.state === "paused";
    // The remembered port, else the first; its name while local domains are on.
    const { choices, chosen } = chosenWebPort(t.name, t.ports, savedBrowserPorts());
    const port = chosen ?? choices[0];
    const url = running && port ? (named({ id: t.id ?? undefined, name: t.name }, port.containerPort)?.url ?? port.url) : null;
    const actions: MenuAction[] = [
      { id: "open", label: "Open Container", icon: Box, disabled: !created },
      { id: "logs", label: "View Logs", icon: ScrollText, disabled: !created },
      { id: "terminal", label: "Open Terminal", icon: SquareTerminal, disabled: !running, hint: created && !running ? "Not running" : undefined },
      { id: "trace", label: "Trace a Request…", icon: Route, disabled: !running, hint: created && !running ? "Not running" : undefined },
      ...(url ? [{ id: "browser", label: "Open in Browser", icon: ExternalLink, hint: url.replace(/^https?:\/\//, "") }] : []),
      active
        ? { id: "stop", label: "Stop", icon: StopIcon, separatorBefore: true }
        : { id: "start", label: "Start", icon: PlayIcon, separatorBefore: true, disabled: !created, hint: created ? undefined : "Not created" },
      { id: "restart", label: "Restart", icon: RotateCw, disabled: !active },
      { id: "pin", label: pinned ? "Clear Highlight" : "Highlight Connections", icon: Focus, separatorBefore: true },
      { id: "copy", label: copyLabel, icon: Copy },
      ...(t.image ? [{ id: "copy-image", label: "Copy Image Name", icon: Copy }] : []),
    ];
    const copy = (text: string, what: string) => void navigator.clipboard.writeText(text).then(() => notify({ tone: "ok", title: `Copied ${what}` }, "info"));
    return {
      label: t.name,
      actions,
      onAction: (id) => {
        const href = t.id ? `/containers/${encodeURIComponent(t.id)}` : null;
        if (id === "open" && href) navigate(href);
        else if (id === "logs" && href) navigate(`${href}?tab=logs`);
        else if (id === "terminal" && href) navigate(`${href}?tab=terminal`);
        else if (id === "trace" && href) navigate(`${href}?tab=network`);
        else if (id === "browser" && url) openPort(url);
        else if ((id === "start" || id === "stop" || id === "restart") && t.id) action.mutate({ id: t.id, name: t.name, action: id });
        else if (id === "pin") onPin();
        else if (id === "copy") copy(t.name, "name");
        else if (id === "copy-image" && t.image) copy(t.image, "image name");
      },
    };
  };
}

/** Hover highlights what a node connects to; "Highlight Connections" pins it until cleared. */
export function useHighlight() {
  const [hover, setHover] = useState<string | null>(null);
  const [pinned, setPinned] = useState<string | null>(null);
  const bind = (key: string) => ({
    onHoverStart: () => setHover(key),
    onHoverEnd: () => setHover((a) => (a === key ? null : a)),
    onFocus: () => setHover(key),
    onBlur: () => setHover((a) => (a === key ? null : a)),
  });
  return {
    active: hover ?? pinned,
    pinned,
    bind,
    toggle: (key: string) => setPinned((p) => (p === key ? null : key)),
    clear: () => setPinned(null),
  };
}

/* ───────────── App graph ───────────── */

/**
 * An app's services as a dependency graph: each column waits on the one before it, edges say what
 * a service waits for, and colored chips show which networks services share. Init containers sit
 * left of what waits on them with how they finished; sidecars hang under the main whose network
 * they share. The Services table is the text equivalent; every node links to its container, or to
 * the page `nodeHref` gives (none for a Kubernetes app, whose containers aren't the engine's).
 */
export function ServiceGraph({ app, nodeHref, menus = true }: { app: AppModel; nodeHref?: (c: AppContainer) => string | null; menus?: boolean }) {
  const hl = useHighlight();
  const containerMenu = useContainerNodeMenu();
  const navigate = useNavigate();
  const { notify } = useActivity();
  const modelsOn = useFeature("local-models");
  // While local domains are on, each container's names.
  const routes = useRoutes();

  const model = useMemo(() => {
    const layout = layoutAppGraph(app);
    const networkKeys = [...new Set(layout.containers.flatMap((c) => c.networks))];
    return { ...layout, networkKeys };
  }, [app]);
  /** Edges to and from models: a model to the services that use it, Ollama to the models it serves. */
  const modelEdges = [...model.serves, ...model.uses];

  const active = hl.active;
  const touches = (a: string, b: string) =>
    model.deps.some((e) => (e.from === a && e.to === b) || (e.to === a && e.from === b)) ||
    model.sidecars.some((s) => (s.main === a && s.side === b) || (s.side === a && s.main === b)) ||
    modelEdges.some((e) => (e.from === a && e.to === b) || (e.to === a && e.from === b));
  const linked = (id: string) => (active ? active === id || touches(active, id) : true);
  const networkName = (key: string) => app.networks.find((n) => n.key === key)?.name ?? key;
  const facts = (c: AppContainer) => {
    const binds = c.mounts.filter((m) => m.kind === "bind" && m.source);
    return {
      ports: c.ports.filter((pt) => pt.hostPort).map((pt) => pt.hostPort),
      volumes: c.mounts.filter((m) => m.kind === "volume" && m.source).map((m) => m.source!),
      binds: binds.length === 0 ? null : binds.length === 1 ? baseName(binds[0].source!) : `${binds.length} folders`,
      bindTitle: binds.map((m) => `${m.source} → ${m.target}${m.readOnly ? " (read-only)" : ""}`).join("\n"),
      dots: c.networks.map((n) => model.networkKeys.indexOf(n)).filter((i) => i >= 0),
      names: c.containerId || c.containerName ? routesOfContainer(routes, { id: c.containerId, name: c.containerName }).filter((r) => r.url) : [],
    };
  };
  const box = (name: string) => model.pos.get(name)!;
  const depPath = (from: string, to: string) => {
    const a = box(from);
    const b = box(to);
    return curve(a.x + a.w, a.y + a.h / 2, b.x - 4, b.y + b.h / 2);
  };
  const sidePath = (main: string, side: string) => {
    const a = box(main);
    const b = box(side);
    const x = a.x + (b.x - a.x) / 2;
    return `M ${x} ${a.y + a.h} L ${x} ${b.y + b.h / 2} L ${b.x} ${b.y + b.h / 2}`;
  };
  const edgeLabel = (from: string, to: string) => {
    const a = box(from);
    const b = box(to);
    return { x: (a.x + a.w + b.x) / 2, y: (a.y + a.h / 2 + b.y + b.h / 2) / 2 - 6 };
  };
  const roleTag = (c: AppContainer) => (c.role === "main" ? null : ROLE_LABEL[c.role]);

  const doc = (): GraphDoc => ({
    width: model.width,
    height: model.height,
    legend: model.networkKeys.map((k, i) => ({ label: networkName(k), color: i })),
    edges: [
      ...model.deps.map((e) => {
        const condition = e.condition ? CONDITIONS[e.condition] : undefined;
        return { d: depPath(e.from, e.to), dashed: !!condition, arrow: true, label: condition ? { ...edgeLabel(e.from, e.to), text: condition } : undefined };
      }),
      ...model.sidecars.map((s) => ({ d: sidePath(s.main, s.side), dashed: true, arrow: false })),
      ...modelEdges.map((e) => ({ d: depPath(e.from, e.to), arrow: true })),
    ],
    nodes: [
      ...model.containers.map((c) => {
        const { ports, volumes, binds, dots, names } = facts(c);
        const lamp = serviceLamp(c);
        const meta = [c.role === "init" ? lamp.label : "", ports.length ? `:${ports.join(", :")}` : "", [...volumes, binds ?? ""].filter(Boolean).join(", ")].filter(Boolean).join("  ·  ");
        const image = { text: c.image ?? "", mono: true, muted: true };
        return {
          id: c.name,
          ...box(c.name),
          title: c.name,
          badge: roleTag(c) ?? undefined,
          lamp: lamp.tone,
          lines:
            c.role === "sidecar"
              ? [image]
              : [image, ...(names.length ? [{ text: names[0].name, mono: true }] : []), ...(meta || dots.length ? [{ text: meta, dots }] : [])],
        };
      }),
      ...model.models.map(({ id, info }) => ({
        id,
        ...box(id),
        title: info.key,
        badge: "Model",
        lamp: appModelLamp(info).tone,
        lines: [
          { text: info.model, mono: true, muted: true },
          { text: servedByText(info, modelsOn) },
        ],
      })),
    ],
  });

  const mermaid = () => {
    const ids = mermaidIds(
      model.containers.map((c) => c.name),
      "svc",
    );
    const modelIds = mermaidIds(
      model.models.map((m) => m.id),
      "model",
    );
    const idOf = (name: string) => ids.get(name) ?? modelIds.get(name);
    const lines = ["---", `title: ${JSON.stringify(app.name)}`, "---", "flowchart LR"];
    for (const c of model.containers) {
      const { ports } = facts(c);
      const tag = roleTag(c);
      lines.push(`  ${ids.get(c.name)}[${mermaidLabel(tag ? `${c.name} (${tag.toLowerCase()})` : c.name, c.image, ports.length ? `:${ports.join(", :")}` : null)}]:::${serviceLamp(c).tone}`);
    }
    for (const { id, info } of model.models) lines.push(`  ${modelIds.get(id)}([${mermaidLabel(`${info.key} (model)`, info.model, servedByText(info, modelsOn))}]):::${appModelLamp(info).tone}`);
    for (const e of model.deps) {
      const condition = e.condition ? CONDITIONS[e.condition] : undefined;
      lines.push(condition ? `  ${ids.get(e.from)} -. ${condition} .-> ${ids.get(e.to)}` : `  ${ids.get(e.from)} --> ${ids.get(e.to)}`);
    }
    for (const s of model.sidecars) lines.push(`  ${ids.get(s.main)} -. shares network .- ${ids.get(s.side)}`);
    for (const e of modelEdges) lines.push(`  ${idOf(e.from)} --> ${idOf(e.to)}`);
    return [...lines, ...MERMAID_STATE_CLASSES].join("\n") + "\n";
  };

  const nodeMenu = (id: string) => {
    const m = model.models.find((x) => x.id === id);
    if (m) {
      if (!menus) return null;
      return {
        label: m.info.key,
        actions: [
          { id: "pin", label: hl.pinned === id ? "Clear Highlight" : "Highlight Connections", icon: Focus },
          { id: "copy", label: "Copy Model Name", icon: Copy },
          ...(modelsOn ? [{ id: "models", label: "Open Models", icon: BrainCircuit, separatorBefore: true }] : []),
        ],
        onAction: (action: string) => {
          if (action === "pin") hl.toggle(id);
          else if (action === "copy") void navigator.clipboard.writeText(m.info.model).then(() => notify({ tone: "ok", title: "Copied model name" }, "info"));
          else if (action === "models") navigate("/models");
        },
      };
    }
    const c = model.containers.find((x) => x.name === id);
    if (!c || !menus) return null;
    return containerMenu({ id: c.containerId, name: c.containerName ?? c.name, state: c.state, ports: c.ports, image: c.image }, "Copy Service Name", hl.pinned === id, () => hl.toggle(id));
  };

  const legend =
    model.networkKeys.length > 0 ? (
      <div className="graph-legend" aria-label="Networks">
        {model.networkKeys.map((k, i) => (
          <span key={k} className="graph-chip" data-color={i % 8}>
            <span className="app-dot" aria-hidden="true" />
            {networkName(k)}
          </span>
        ))}
      </div>
    ) : undefined;

  return (
    <GraphFrame
      label={`${app.name} graph`}
      name={app.name}
      width={model.width}
      height={model.height}
      legend={legend}
      doc={doc}
      mermaid={mermaid}
      nodeMenu={nodeMenu}
      onClear={hl.clear}
    >
      <div className="graph-canvas" style={{ width: model.width, height: model.height }}>
        <svg className="graph-edges" width={model.width} height={model.height} aria-hidden="true">
          <defs>
            <marker id="graph-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
              <path d="M0 0 L8 4 L0 8 z" fill="context-stroke" />
            </marker>
          </defs>
          {model.deps.map((e) => {
            const on = !active || e.from === active || e.to === active;
            const condition = e.condition ? CONDITIONS[e.condition] : undefined;
            const at = edgeLabel(e.from, e.to);
            return (
              <g key={`${e.from}-${e.to}`} className="graph-edge" data-dim={!on || undefined} data-gated={!!condition || undefined}>
                <path d={depPath(e.from, e.to)} markerEnd="url(#graph-arrow)" />
                {condition && (
                  <text x={at.x} y={at.y} textAnchor="middle">
                    {condition}
                  </text>
                )}
              </g>
            );
          })}
          {model.sidecars.map((s) => (
            <g key={`${s.main}~${s.side}`} className="graph-edge" data-sidecar="" data-dim={(active && active !== s.main && active !== s.side) || undefined}>
              <path d={sidePath(s.main, s.side)} />
            </g>
          ))}
          {modelEdges.map((e) => (
            <g key={`${e.from}>${e.to}`} className="graph-edge" data-model="" data-dim={(active && active !== e.from && active !== e.to) || undefined}>
              <path d={depPath(e.from, e.to)} markerEnd="url(#graph-arrow)" />
            </g>
          ))}
        </svg>
        {model.models.map(({ id, info }) => {
          const p = box(id);
          const lamp = appModelLamp(info);
          const served = servedByText(info, modelsOn);
          const users = info.usedBy.join(" and ");
          return (
            <div
              key={id}
              className="graph-node graph-model"
              style={{ left: p.x, top: p.y, width: p.w, height: p.h }}
              data-node-id={id}
              data-dim={!linked(id) || undefined}
              data-pinned={hl.pinned === id || undefined}
              role="group"
              aria-label={`${info.key}, model`}
              tabIndex={0}
              onPointerEnter={hl.bind(id).onHoverStart}
              onPointerLeave={hl.bind(id).onHoverEnd}
              onFocus={hl.bind(id).onFocus}
              onBlur={hl.bind(id).onBlur}
            >
              <span className="graph-node-head">
                <span className="graph-lamp" data-tone={lamp.tone} aria-hidden="true" />
                <span className="graph-node-name mono" translate="no">
                  {info.key}
                </span>
                <span className="graph-role">Model</span>
              </span>
              <span className="graph-node-image mono subtle" translate="no" title={info.model}>
                {info.model}
              </span>
              <span className="graph-node-meta">
                <span className="graph-state" data-tone={lamp.tone}>
                  {served}
                </span>
              </span>
              <span className="visually-hidden">
                , {lamp.label}, {served}
                {info.contextSize ? `, ${contextText(info.contextSize)} context` : ""}
                {users ? `, used by ${users}` : ""}
              </span>
            </div>
          );
        })}
        {model.containers.map((c) => {
          const { ports, volumes, binds, bindTitle, names } = facts(c);
          const p = box(c.name);
          const lamp = serviceLamp(c);
          const tag = roleTag(c);
          const waits = model.deps.filter((e) => e.to === c.name).map((e) => `${e.from}${e.condition && CONDITIONS[e.condition] ? ` (${CONDITIONS[e.condition]})` : ""}`);
          const sidecar = c.role === "sidecar" && c.sidecarOf && model.sidecars.some((s) => s.side === c.name);
          const body = (
            <>
              <span className="graph-node-head">
                <span className="graph-lamp" data-tone={lamp.tone} aria-hidden="true" />
                <span className="graph-node-name mono" translate="no">
                  {c.name}
                </span>
                {c.build && <Hammer size={12} className="subtle" aria-label="Built from source" />}
                {tag && <span className="graph-role">{tag}</span>}
              </span>
              <span className="graph-node-image mono subtle" translate="no">
                {c.image}
              </span>
              {!sidecar && names.length > 0 && (
                <span className="graph-node-domain mono" translate="no" title={names.map((r) => r.name).join("\n")}>
                  <Globe size={11} aria-hidden="true" />
                  <span className="graph-node-domain-name">{names[0].name}</span>
                  {names.length > 1 && <span className="subtle">+{names.length - 1}</span>}
                </span>
              )}
              {!sidecar && (
                <span className="graph-node-meta">
                  {c.role === "init" && <span className="graph-state" data-tone={lamp.tone}>{lamp.label}</span>}
                  {c.networks.map((n) => (
                    <span key={n} className="graph-dot" data-color={model.networkKeys.indexOf(n) % 8} title={`On ${networkName(n)}`} aria-hidden="true" />
                  ))}
                  {ports.length > 0 && <span className="num">:{ports.join(", :")}</span>}
                  {volumes.length > 0 && (
                    <span className="graph-vol" title={volumes.join(", ")}>
                      <HardDrive size={11} aria-hidden="true" /> {volumes.join(", ")}
                    </span>
                  )}
                  {binds && (
                    <span className="graph-vol" title={bindTitle}>
                      <Folder size={11} aria-hidden="true" /> {binds}
                    </span>
                  )}
                </span>
              )}
              <span className="visually-hidden">
                , {tag ? `${tag.toLowerCase()} container, ` : ""}
                {lamp.label}
                {sidecar ? `, shares ${c.sidecarOf}'s network` : ""}
                {waits.length ? `, starts after ${waits.join(" and ")}` : ""}
                {volumes.length ? `, mounts ${volumes.join(" and ")}` : ""}
                {!sidecar && names.length ? `, opens at ${names.map((r) => r.name).join(" and ")}` : ""}
              </span>
            </>
          );
          const common = {
            className: "graph-node",
            style: { left: p.x, top: p.y, width: p.w, height: p.h },
            "data-node-id": c.name,
            "data-role": c.role,
            "data-compact": sidecar || undefined,
            "data-dim": !linked(c.name) || undefined,
            "data-pinned": hl.pinned === c.name || undefined,
          };
          const href = nodeHref ? nodeHref(c) : c.containerId ? `/containers/${encodeURIComponent(c.containerId)}` : null;
          return href ? (
            <Link key={c.name} href={href} {...common} {...hl.bind(c.name)}>
              {body}
            </Link>
          ) : (
            <div
              key={c.name}
              {...common}
              role="group"
              aria-label={c.name}
              tabIndex={0}
              onPointerEnter={hl.bind(c.name).onHoverStart}
              onPointerLeave={hl.bind(c.name).onHoverEnd}
              onFocus={hl.bind(c.name).onFocus}
              onBlur={hl.bind(c.name).onBlur}
            >
              {body}
            </div>
          );
        })}
      </div>
    </GraphFrame>
  );
}

/* ───────────── Network map ───────────── */

/**
 * Networks and the containers on them. Containers on more than one network bridge them, which is
 * the thing a list hides; they're marked. Every node links to its detail page.
 */
export function NetworkMap({ networks, containers }: { networks: Network[]; containers: Container[] }) {
  const hl = useHighlight();
  const navigate = useNavigate();
  const containerMenu = useContainerNodeMenu();
  const remove = useRemove("network");
  const { confirm } = useUi();
  const { notify } = useActivity();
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

  const active = hl.active;
  const on = (net: string, box: string) => !active || active === `n:${net}` || active === `c:${box}`;
  const lit = (key: string, related: boolean) => !active || active === key || related;
  const links = model.ordered.flatMap((c) => c.networks.filter((n) => model.netY.has(n)).map((n) => ({ n, c })));
  const link = (n: string, id: string) => curve(W, model.netY.get(n)! + H / 2, W + GAP_X, model.boxY.get(id)! + H / 2);

  const doc = (): GraphDoc => ({
    width: model.width,
    height: model.height,
    edges: links.map(({ n, c }) => ({ d: link(n, c.id) })),
    nodes: [
      ...model.nets.map((n) => {
        const count = model.memberCount(n.name);
        return {
          id: `n:${n.name}`,
          x: 0,
          y: model.netY.get(n.name)!,
          w: W,
          h: H,
          title: n.name,
          stripe: count ? ("accent" as const) : ("muted" as const),
          lines: [{ text: `${n.driver} · ${count} ${count === 1 ? "container" : "containers"}`, muted: true }],
        };
      }),
      ...model.ordered.map((c) => ({
        id: `c:${c.id}`,
        x: W + GAP_X,
        y: model.boxY.get(c.id)!,
        w: W,
        h: H,
        title: c.name,
        lamp: containerLamp(c).tone,
        badge: c.networks.length > 1 ? `Bridges ${c.networks.length}` : undefined,
      })),
    ],
  });

  const mermaid = () => {
    const netIds = mermaidIds(
      model.nets.map((n) => n.name),
      "net",
    );
    const boxIds = mermaidIds(
      model.ordered.map((c) => c.id),
      "ctr",
    );
    const lines = ["---", "title: Networks", "---", "flowchart LR"];
    for (const n of model.nets) lines.push(`  ${netIds.get(n.name)}{{${mermaidLabel(n.name, `${n.driver} network`)}}}`);
    for (const c of model.ordered) lines.push(`  ${boxIds.get(c.id)}[${mermaidLabel(c.name, c.image)}]:::${containerLamp(c).tone}`);
    for (const { n, c } of links) lines.push(`  ${netIds.get(n)} --- ${boxIds.get(c.id)}`);
    return [...lines, ...MERMAID_STATE_CLASSES].join("\n") + "\n";
  };

  const nodeMenu = (key: string): MenuSpec | null => {
    const pinned = hl.pinned === key;
    if (key.startsWith("c:")) {
      const c = model.ordered.find((x) => x.id === key.slice(2));
      return c ? containerMenu({ id: c.id, name: c.name, state: c.state, ports: c.ports, image: c.image }, "Copy Name", pinned, () => hl.toggle(key)) : null;
    }
    const n = model.nets.find((x) => x.name === key.slice(2));
    if (!n) return null;
    const count = model.memberCount(n.name);
    return {
      label: n.name,
      actions: [
        { id: "open", label: "Open Network", icon: NetworkIcon },
        { id: "pin", label: pinned ? "Clear Highlight" : "Highlight Connections", icon: Focus, separatorBefore: true },
        { id: "copy", label: "Copy Name", icon: Copy },
        {
          id: "remove",
          label: "Remove…",
          icon: Trash,
          danger: true,
          separatorBefore: true,
          disabled: n.builtin || count > 0,
          hint: n.builtin ? "Built-in" : count > 0 ? "In use" : undefined,
        },
      ],
      onAction: async (id) => {
        if (id === "open") navigate(`/networks/${encodeURIComponent(n.name)}`);
        else if (id === "pin") hl.toggle(key);
        else if (id === "copy") void navigator.clipboard.writeText(n.name).then(() => notify({ tone: "ok", title: "Copied network name" }, "info"));
        else if (id === "remove") {
          const ok = await confirm({ title: `Remove network ${n.name}?`, body: "No containers are connected to it.", confirmLabel: "Remove Network" });
          if (ok) remove.mutate({ id: n.name, name: n.name });
        }
      },
    };
  };

  return (
    <GraphFrame label="Network map" name="networks" width={model.width} height={model.height} doc={doc} mermaid={mermaid} nodeMenu={nodeMenu} onClear={hl.clear}>
      <div className="graph-canvas" style={{ width: model.width, height: model.height }}>
        <svg className="graph-edges" width={model.width} height={model.height} aria-hidden="true">
          {links.map(({ n, c }) => (
            <g key={`${n}-${c.id}`} className="graph-edge" data-dim={!on(n, c.id) || undefined}>
              <path d={link(n, c.id)} />
            </g>
          ))}
        </svg>
        {model.nets.map((n) => {
          const key = `n:${n.name}`;
          const count = model.memberCount(n.name);
          const related = !!active?.startsWith("c:") && !!model.ordered.find((c) => `c:${c.id}` === active)?.networks.includes(n.name);
          return (
            <Link
              key={n.name}
              href={`/networks/${encodeURIComponent(n.name)}`}
              className="graph-node graph-net"
              style={{ left: 0, top: model.netY.get(n.name), width: W, height: H }}
              data-node-id={key}
              data-dim={!lit(key, related) || undefined}
              data-pinned={hl.pinned === key || undefined}
              data-empty={count === 0 || undefined}
              {...hl.bind(key)}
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
          const key = `c:${c.id}`;
          const lamp = containerLamp(c);
          const related = !!active?.startsWith("n:") && c.networks.includes(active.slice(2));
          return (
            <Link
              key={c.id}
              href={`/containers/${encodeURIComponent(c.id)}`}
              className="graph-node graph-box"
              style={{ left: W + GAP_X, top: model.boxY.get(c.id), width: W, height: H }}
              data-node-id={key}
              data-dim={!lit(key, related) || undefined}
              data-pinned={hl.pinned === key || undefined}
              data-bridge={c.networks.length > 1 || undefined}
              {...hl.bind(key)}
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
    </GraphFrame>
  );
}
