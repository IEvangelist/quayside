import { useQueryClient } from "@tanstack/react-query";
import { Ban, Check, Circle, CircleArrowUp, CircleX, GripVertical, Layers, LoaderCircle, Moon, Truck, Unplug } from "lucide-react";
import { useCallback, useDeferredValue, useMemo, useState, type CSSProperties, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Link } from "react-aria-components";
import { useNavigate } from "react-router";
import { EngineGlyph } from "../components/art";
import { EngineAction } from "../components/EngineAction";
import { engineSentence } from "../components/EngineSwitcher";
import { EngineUpdateButton, versionSentence } from "../components/EngineUpdateButton";
import { updateStep, useEngineVersions, versionsOf } from "../components/EngineUpdates";
import { NoResults } from "../components/NoResults";
import { PageHeading } from "../components/PageHeading";
import { LiveUpdatesButton, pausedTime } from "../components/LiveUpdatesControls";
import { useLiveUpdatesPausedAt } from "../lib/liveUpdates";
import { AddRemoteButton, LatencyLamp, RemoteChip, remoteStateLamp, useRemoteCheck, useUseRemote } from "../components/RemoteEngines";
import { Sparkline } from "../components/Sparkline";
import { containerLamp, engineLamp, Lamp, type LampSpec } from "../components/status";
import { Button, SearchFilter, SkeletonRows } from "../components/ui";
import { RefreshButton } from "../components/RefreshButton";
import { useActivity } from "../lib/activity";
import { engineNames, type EngineErrorPayload, type EngineInfo } from "../lib/api";
import { enginesElsewhere, useEngine } from "../lib/engine";
import {
  cargoOf,
  countForwards,
  engineRows,
  findContainers,
  findImages,
  GLANCE_INTERVAL,
  moveHref,
  moveRefusal,
  notSearched,
  sameImages,
  searchedRows,
  series,
  TILE_ROWS,
  useDragToMove,
  useGlances,
  useImageLists,
  useTrends,
  type Cargo,
  type Change,
  type Dragged,
  type DragState,
  type EngineRow,
  type Glance,
  type GlanceItem,
  type GlanceState,
  type ImageHit,
  type Moving,
  type Sample,
  type Skip,
} from "../lib/engineOverview";
import { formatBytes, formatCount, formatPercent, formatRelative } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { useListState } from "../lib/list";
import { formatLocale } from "../lib/locale";
import { checkRemotes } from "../lib/remoteEngines";
import { useRemotePorts } from "../lib/remotePorts";
import { restText, saverLamp, useResourceSaver, useSaverActive, wakeNow } from "../lib/resourceSaver";
import { useUi } from "../lib/ui";
import { DocsButton } from "../components/DocsButton";

/** "WSL Containers and build-box", in the window's language. */
function listOf(names: string[]): string {
  return new Intl.ListFormat(formatLocale(), { style: "long", type: "conjunction" }).format(names);
}

/** The last change as a sentence: "shop-db-1 stopped with exit code 137". */
function changeText(t: Translate, change: Change): string {
  const failed = change.what === "stopped" && change.exitCode != null && change.exitCode !== 0;
  return t(
    "engines.overview.change",
    {
      started: "{{name}} started",
      stopped: "{{name}} stopped",
      failed: "{{name}} stopped with exit code {{code}}",
      created: "{{name}} was created",
      paused: "{{name}} was paused",
      restarting: "{{name}} is restarting",
      removed: "{{name}} was removed",
      other: "{{name}} changed",
    },
    { select: failed ? "failed" : change.what, name: change.name, code: String(change.exitCode ?? "") },
  );
}

/** When it happened: "4 minutes ago", or "about 3 hours ago" when read from status text. */
function whenText(t: Translate, change: Change, now: number): string {
  const when = formatRelative(Math.floor(change.atMs / 1000), now);
  return change.about && now - change.atMs >= 60_000 ? t("engines.overview.about", "about {{when}}", { when }) : when;
}

// ───────────── A tile's lamp and action ─────────────

function tileLamp(t: Translate, row: EngineRow, glance: GlanceState | undefined, connected: boolean, saver: LampSpec | null): LampSpec {
  if (row.resting && saver) return saver;
  if (row.remote && !row.inUse) return remoteStateLamp(row.remote, false, true);
  if (!row.running) return engineLamp(row.info.state, true);
  if (glance?.error) return { tone: "danger", label: t("engines.overview.lamp.notResponding", "Not responding"), icon: CircleX };
  if (glance?.data?.reach === "stopped") return { tone: "idle", label: t("engines.overview.lamp.stopped", "Stopped"), icon: Circle };
  return engineLamp(row.info.state, row.inUse ? connected : true);
}

/** The remote engine's switch: Use, as the switcher has it. */
function UseRemote({ row }: { row: EngineRow }) {
  const t = useT();
  const { pending, use } = useUseRemote();
  if (!row.remote) return null;
  const view = row.remote;
  return (
    <Button size="sm" variant={row.running ? "primary" : "default"} isPending={pending === view.id} onPress={() => void use(view)}>
      {t("engines.overview.useRemote", "Use {{name}}", { name: view.name })}
    </Button>
  );
}

function WakeButton({ row }: { row: EngineRow }) {
  const t = useT();
  const { notify } = useActivity();
  const [waking, setWaking] = useState(false);
  return (
    <Button
      size="sm"
      variant="primary"
      icon={Moon}
      isPending={waking}
      onPress={async () => {
        setWaking(true);
        try {
          await wakeNow(row.info.kind);
        } catch (e) {
          const error = e as EngineErrorPayload;
          notify({ tone: "danger", title: t("engines.overview.wakeFailed", "{{name}} didn't wake", { name: row.name }), description: error.detail ?? error.message }, "failure");
        } finally {
          setWaking(false);
        }
      }}
    >
      {t("engines.overview.wake", "Wake Now")}
    </Button>
  );
}

function TileAction({ row }: { row: EngineRow }) {
  const t = useT();
  if (row.inUse && !row.resting) {
    return (
      <span className="engine-card2-inuse">
        <Check size={14} aria-hidden="true" /> {t("engines.overview.inUse", "In use")}
      </span>
    );
  }
  if (row.resting) return <WakeButton row={row} />;
  if (row.remote) return <UseRemote row={row} />;
  return <EngineAction info={row.info} isCurrent={false} />;
}

/**
 * An engine on this computer with an update out: what's new, and the button that installs it. The
 * engine in use also says so in a toast once per release; the others only here and in Settings.
 */
function TileUpdate({ info }: { info: EngineInfo }) {
  const versions = useEngineVersions();
  const v = versionsOf(versions.data, info.kind);
  // A missing or outdated engine gets its install or update from the tile's own button.
  if (!v || info.state.kind === "missing" || info.state.kind === "outdated" || updateStep(v, info)?.action !== "update") return null;
  return (
    <div className="engine-tile-update">
      <CircleArrowUp size={14} aria-hidden="true" />
      <span className="engine-tile-update-text">{versionSentence(v)}</span>
      <span className="engine-tile-update-actions">
        <EngineUpdateButton info={info} primary={false} />
      </span>
    </div>
  );
}

// ───────────── What's on an engine ─────────────

function cargoLamp(t: Translate, cargo: Cargo): LampSpec {
  if (cargo.kind === "container") return containerLamp(cargo.items[0]);
  if (cargo.running === 0) return { tone: "idle", label: t("engines.overview.app.stopped", "Stopped"), icon: Circle };
  return cargo.running === cargo.items.length
    ? { tone: "ok", label: t("engines.overview.app.running", "Running"), icon: Circle, filled: true }
    : { tone: "warn", label: t("engines.overview.app.partly", "Partly running"), icon: Circle };
}

interface MoveContext {
  inUse: EngineRow | undefined;
  onMove: (from: EngineRow, moving: Moving) => void;
  startDrag: (event: React.PointerEvent, dragged: Dragged) => void;
}

function CargoRow({ row, cargo, move }: { row: EngineRow; cargo: Cargo; move: MoveContext }) {
  const t = useT();
  const refusal = moveRefusal(row, move.inUse);
  const movable = refusal === null && !!move.inUse;
  const detail =
    cargo.kind === "app"
      ? t("engines.overview.app.detail", { one: "App · {{running}} of 1 running", other: "App · {{running}} of {{count}} running" }, { count: cargo.items.length, running: cargo.running })
      : cargo.items[0].image;
  const href = cargo.kind === "app" ? `/apps/${encodeURIComponent(cargo.name)}` : `/containers/${encodeURIComponent(cargo.items[0].id)}`;
  return (
    <li className="engine-cargo-row" data-movable={movable || undefined}>
      {movable && (
        <span
          className="engine-cargo-grip"
          aria-hidden="true"
          title={t("engines.overview.dragHint", "Drag onto {{engine}} to move it there", { engine: move.inUse?.name ?? "" })}
          onPointerDown={(e) => move.startDrag(e, { from: row.key, cargo: { kind: cargo.kind, name: cargo.name } })}
        >
          <GripVertical size={14} />
        </span>
      )}
      <Lamp spec={cargoLamp(t, cargo)} hideLabel size={10} />
      <span className="engine-cargo-text">
        <span className="engine-cargo-name mono truncate" title={cargo.name} translate="no">
          {cargo.name}
        </span>
        <span className="engine-cargo-detail truncate" title={detail}>
          {detail}
        </span>
      </span>
      {row.inUse ? (
        <Link className="btn btn-sm btn-quiet" href={href} aria-label={t("engines.overview.openName", "Open {{name}}", { name: cargo.name })}>
          {t("engines.overview.open", "Open")}
        </Link>
      ) : movable ? (
        <Button size="sm" variant="quiet" icon={Truck} aria-label={t("engines.overview.moveHereName", "Move Here: {{name}}", { name: cargo.name })} onPress={() => move.onMove(row, cargo)}>
          {t("engines.overview.moveHere", "Move Here")}
        </Button>
      ) : null}
    </li>
  );
}

function CargoList({ row, items, move }: { row: EngineRow; items: GlanceItem[]; move: MoveContext }) {
  const t = useT();
  const [all, setAll] = useState(false);
  const cargo = useMemo(() => cargoOf(items), [items]);
  if (!cargo.length) return <p className="engine-tile-empty subtle">{t("engines.overview.noContainers", "No containers.")}</p>;
  const shown = all ? cargo : cargo.slice(0, TILE_ROWS);
  const refusal = moveRefusal(row, move.inUse);
  return (
    <div className="engine-tile-cargo">
      <h3 className="engine-tile-label stencil">{t("engines.overview.cargo", "Apps and containers")}</h3>
      <ul className="engine-cargo" aria-label={t("engines.overview.cargoOn", "Apps and containers on {{engine}}", { engine: row.name })}>
        {shown.map((c) => (
          <CargoRow key={`${c.kind}:${c.name}`} row={row} cargo={c} move={move} />
        ))}
      </ul>
      {cargo.length > TILE_ROWS && (
        <Button size="sm" variant="quiet" onPress={() => setAll((v) => !v)}>
          {all ? t("engines.overview.fewer", "Show Fewer") : t("engines.overview.all", "Show All {{count}}", { count: cargo.length })}
        </Button>
      )}
      {refusal === "windows" && !row.inUse && move.inUse?.info.kind === "windows" && (
        <p className="engine-tile-note subtle">{t("engines.overview.moveToWindows", "{{engine}} runs Windows images only, so these can't move there.", { engine: move.inUse.name })}</p>
      )}
    </div>
  );
}

// ───────────── A tile ─────────────

function Fact({ label, children, wide, title }: { label: string; children: ReactNode; wide?: boolean; title?: string }) {
  return (
    <div className="engine-fact" data-wide={wide || undefined} title={title}>
      <dt className="stencil">{label}</dt>
      <dd>{children}</dd>
    </div>
  );
}

/**
 * The remote engine in use: how many of its ports are forwarded to this computer, and any that are
 * reconnecting or refused. The forwards are the ones the window already keeps, so this asks nothing.
 */
function ForwardsFact({ engine }: { engine: string }) {
  const t = useT();
  const forwards = useRemotePorts().data?.forwards;
  if (!forwards) return null;
  const count = countForwards(forwards, engine);
  return (
    <Fact label={t("engines.overview.fact.forwarded", "Forwarded here")} wide>
      <span className="engine-forwards">
        {count.open > 0 ? (
          <Link
            className="link num"
            href="/ports"
            aria-label={t("engines.overview.forwardsLink", { one: "1 port forwarded here, on the Ports page", other: "{{count}} ports forwarded here, on the Ports page" }, { count: count.open })}
          >
            {t("engines.overview.forwards", { one: "1 port", other: "{{count}} ports" }, { count: count.open })}
          </Link>
        ) : (
          <span className="subtle">{t("engines.overview.noForwards", "None")}</span>
        )}
        {count.reconnecting > 0 && (
          <Lamp spec={{ tone: "warn", label: t("engines.overview.forwardsReconnecting", "{{count}} reconnecting", { count: count.reconnecting }), icon: Unplug }} size={12} />
        )}
        {count.failed > 0 && <Lamp spec={{ tone: "danger", label: t("engines.overview.forwardsFailed", "{{count}} can't forward", { count: count.failed }), icon: CircleX }} size={12} />}
      </span>
    </Fact>
  );
}

function Facts({ row, glance, trend }: { row: EngineRow; glance: Glance; trend: Sample[] }) {
  const t = useT();
  const cpu = series(trend, (s) => s.cpu);
  const memory = series(trend, (s) => s.memory);
  const disk = glance.disk;
  const diskTitle = !disk
    ? undefined
    : disk.source === "drive"
      ? t("engines.overview.disk.drive", "{{what}}, on this computer's drive", { what: disk.detail ?? row.name })
      : t("engines.overview.disk.engine", "Its images, containers, volumes and build cache, as the engine counts them");
  return (
    <dl className="engine-facts">
      <Fact label={t("engines.overview.fact.containers", "Containers")}>
        <span className="num">{t("engines.overview.running", "{{running}} of {{total}} running", { running: glance.running, total: glance.total })}</span>
      </Fact>
      <Fact label={t("engines.overview.fact.disk", "Disk")} title={diskTitle}>
        {disk ? (
          <span className="num">{formatBytes(disk.bytes)}</span>
        ) : glance.measuring ? (
          <span className="subtle">{t("engines.overview.measuring", "Measuring…")}</span>
        ) : (
          <span className="subtle">—</span>
        )}
      </Fact>
      <Fact label={t("engines.overview.fact.cpu", "CPU")} title={t("engines.overview.cpuHint", "What its running containers use, added up: 100% is one CPU")}>
        {glance.cpuPercent != null ? (
          <span className="engine-usage">
            <span className="num">{formatPercent(glance.cpuPercent)}</span>
            <Sparkline values={cpu} label={t("engines.overview.cpuTrend", "CPU on {{engine}}", { engine: row.name })} format={formatPercent} />
          </span>
        ) : (
          <span className="subtle" title={glance.problem ?? undefined}>
            {t("engines.overview.noReading", "No reading")}
          </span>
        )}
      </Fact>
      <Fact label={t("engines.overview.fact.memory", "Memory")} title={t("engines.overview.memoryHint", "What its running containers use, added up")}>
        {glance.memoryBytes != null ? (
          <span className="engine-usage">
            <span className="num">{formatBytes(glance.memoryBytes)}</span>
            <Sparkline values={memory} label={t("engines.overview.memoryTrend", "Memory on {{engine}}", { engine: row.name })} format={formatBytes} />
          </span>
        ) : (
          <span className="subtle" title={glance.problem ?? undefined}>
            {t("engines.overview.noReading", "No reading")}
          </span>
        )}
      </Fact>
      {row.remote && row.inUse && <ForwardsFact engine={row.remote.id} />}
      <Fact label={t("engines.overview.fact.lastChange", "Last change")} wide>
        {glance.last ? (
          <span className="engine-last-change">
            {changeText(t, glance.last)}
            <span className="subtle">
              {" · "}
              {whenText(t, glance.last, glance.atMs)}
              {glance.last.more > 0 && <> · {t("engines.overview.more", { one: "and 1 more", other: "and {{count}} more" }, { count: glance.last.more })}</>}
            </span>
          </span>
        ) : (
          <span className="subtle">{t("engines.overview.noChange", "Nothing yet")}</span>
        )}
      </Fact>
    </dl>
  );
}

/** Where an engine is and its version. Why it isn't running is the tile's body. */
function where(t: Translate, row: EngineRow): string {
  const s = row.info.state;
  const version = "version" in s ? s.version : null;
  if (row.remote) {
    const host = row.remote.label;
    const engine = engineNames[row.remote.kind];
    return version ? t("engines.overview.thereVersion", "{{host}} · {{engine}} {{version}}", { host, engine, version }) : t("engines.overview.there", "{{host}} · {{engine}}", { host, engine });
  }
  return version ? t("engines.overview.here", "This computer · {{version}}", { version }) : t("engines.overview.hereOnly", "This computer");
}

/** Why an engine isn't running, without the version and place the line above it shows. */
function whyNot(t: Translate, row: EngineRow): string {
  const info = row.info;
  const s = info.state;
  if (row.remote && row.remote.checkedMs == null) return t("engines.overview.remoteUnchecked", "Not checked yet.");
  switch (s.kind) {
    case "stopped":
      if (info.kind === "docker") return t("engines.overview.stopped.distro", "Its WSL distro, {{machine}}, is stopped.", { machine: s.machine });
      if (info.kind === "apple") return t("engines.overview.stopped.apple", "Apple's container services are stopped.");
      if (info.kind === "windows") return t("engines.overview.stopped.service", "Its service is stopped until Quayside needs it.");
      return t("engines.overview.stopped.machine", "The {{machine}} machine is stopped.", { machine: s.machine });
    case "setupRequired":
    case "unreachable":
      return s.reason;
    default:
      return engineSentence(info);
  }
}

function TileBody({ row, glance, trend, move }: { row: EngineRow; glance: GlanceState | undefined; trend: Sample[]; move: MoveContext }) {
  const t = useT();
  const saver = useResourceSaver().data;
  const queryClient = useQueryClient();
  if (row.resting) return <p className="engine-tile-why">{t("engines.overview.resting", "{{rest}} It wakes when you start something on it.", { rest: restText(saver?.lastRest ?? null) })}</p>;
  if (!row.running) return <p className="engine-tile-why">{whyNot(t, row)}</p>;
  if (glance?.error) {
    return (
      <div className="engine-tile-why" data-tone="danger">
        <p>{glance.error.detail ?? glance.error.message}</p>
        <Button size="sm" isPending={glance.fetching} onPress={() => void queryClient.refetchQueries({ queryKey: ["overview", "glance", row.key] })}>
          {t("engines.overview.tryAgain", "Try Again")}
        </Button>
      </div>
    );
  }
  if (!glance?.data) return <SkeletonRows rows={3} label={t("engines.overview.reading", "Reading {{engine}}", { engine: row.name })} />;
  if (glance.data.reach !== "answered") return <p className="engine-tile-why">{glance.data.why}</p>;
  return (
    <>
      <Facts row={row} glance={glance.data} trend={trend} />
      <CargoList row={row} items={glance.data.containers} move={move} />
    </>
  );
}

function EngineTile({ row, glance, trend, move, drag }: { row: EngineRow; glance: GlanceState | undefined; trend: Sample[]; move: MoveContext; drag: DragState | null }) {
  const t = useT();
  const { connected } = useEngine();
  const saver = useSaverActive(row.resting ? row.info.kind : undefined);
  const lamp = tileLamp(t, row, glance, connected, saverLamp(saver));
  const dropping = !!drag && row.inUse && drag.dragged.from !== row.key;
  const over = dropping && drag?.over === row.key;
  const dragged = drag?.dragged.cargo.name ?? "";
  return (
    <li
      className="engine-tile"
      data-in-use={row.inUse || undefined}
      data-running={row.running || undefined}
      data-drop-engine={row.inUse ? row.key : undefined}
      data-dropping={dropping || undefined}
      data-over={over || undefined}
    >
      <div className="engine-tile-head">
        <EngineGlyph kind={row.info.kind} size={32} />
        <div className="engine-tile-title">
          <h2 className="engine-tile-name">
            <span className="truncate" translate="no">
              {row.name}
            </span>
            {row.remote && <RemoteChip />}
          </h2>
          <span className="engine-tile-where truncate" title={where(t, row)}>
            {where(t, row)}
          </span>
        </div>
        <span className="engine-tile-lamp">{row.remote && row.inUse ? <LatencyLamp id={row.remote.id} name={row.name} latency={row.remote.latency} /> : <Lamp spec={lamp} size={12} />}</span>
      </div>
      {row.info.kind === "windows" && <p className="engine-tile-note subtle">{t("engines.overview.windowsOnly", "Runs Windows images only. Linux images need one of your other engines.")}</p>}
      {!row.remote && <TileUpdate info={row.info} />}
      <div className="engine-tile-body">
        <TileBody row={row} glance={glance} trend={trend} move={move} />
      </div>
      <div className="engine-tile-foot">
        <TileAction row={row} />
      </div>
      {dropping && (
        <div className="engine-tile-drop" aria-hidden="true">
          <Truck size={18} />
          <span>{t("engines.overview.drop", "Drop to move {{name}} to {{engine}}", { name: dragged, engine: row.name })}</span>
        </div>
      )}
    </li>
  );
}

// ───────────── Finding things ─────────────

function skipText(t: Translate, row: EngineRow, skip: Skip): string {
  const state = whyNot(t, row);
  switch (skip.kind) {
    case "stopped":
      return t("engines.search.skip.stopped", "{{why}} Quayside doesn't start an engine to search it.", { why: skip.why ?? state });
    case "resting":
      return t("engines.search.skip.resting", "Resting. Wake it to search it.");
    case "notReady":
      return state;
    case "failed":
      return t("engines.search.skip.failed", "Didn't answer: {{why}}", { why: skip.why });
    case "reading":
      return t("engines.search.skip.reading", "Still reading…");
  }
}

function ResultRow({ row, item, move }: { row: EngineRow; item: GlanceItem; move: MoveContext }) {
  const t = useT();
  const refusal = moveRefusal(row, move.inUse);
  const moving: Moving = item.app ? { kind: "app", name: item.app } : { kind: "container", name: item.name };
  return (
    <li className="engines-result">
      <Lamp spec={containerLamp(item)} hideLabel size={10} />
      <span className="engines-result-text">
        <span className="mono truncate" translate="no" title={item.name}>
          {item.name}
        </span>
        <span className="subtle truncate" title={item.image}>
          {item.app ? t("engines.search.inApp", "{{image}} · in {{app}}", { image: item.image, app: item.app }) : item.image}
        </span>
      </span>
      {row.inUse ? (
        <Link className="btn btn-sm btn-quiet" href={`/containers/${encodeURIComponent(item.id)}`} aria-label={t("engines.overview.openName", "Open {{name}}", { name: item.name })}>
          {t("engines.overview.open", "Open")}
        </Link>
      ) : refusal === null ? (
        <Button
          size="sm"
          variant="quiet"
          icon={Truck}
          aria-label={t("engines.overview.moveHereName", "Move Here: {{name}}", { name: moving.name })}
          onPress={() => move.onMove(row, moving)}
        >
          {t("engines.overview.moveHere", "Move Here")}
        </Button>
      ) : null}
    </li>
  );
}

function ImageRow({ hit, move }: { hit: ImageHit; move: MoveContext }) {
  const t = useT();
  const { openPull } = useUi();
  const here = hit.on.some((o) => o.row.inUse);
  const source = hit.on.find((o) => moveRefusal(o.row, move.inUse) === null)?.row;
  // A Windows image doesn't run on a Linux engine, nor a Linux one on Windows Containers.
  const pullable = !!move.inUse?.running && hit.on.some((o) => sameImages(o.row, move.inUse!));
  const names = listOf(hit.on.map((o) => o.row.name));
  return (
    <li className="engines-result">
      <Layers size={14} className="subtle" aria-hidden="true" />
      <span className="engines-result-text">
        <span className="engines-image-on">{t("engines.search.imageOn", "{{image}} is on {{engines}}", { image: hit.reference, engines: names })}</span>
      </span>
      {here ? (
        <Link className="btn btn-sm btn-quiet" href={`/images/${encodeURIComponent(hit.reference)}`} aria-label={t("engines.overview.openName", "Open {{name}}", { name: hit.reference })}>
          {t("engines.overview.open", "Open")}
        </Link>
      ) : source ? (
        <Button
          size="sm"
          variant="quiet"
          icon={Truck}
          aria-label={t("engines.overview.moveHereName", "Move Here: {{name}}", { name: hit.reference })}
          onPress={() => move.onMove(source, { kind: "image", name: hit.reference })}
        >
          {t("engines.overview.moveHere", "Move Here")}
        </Button>
      ) : pullable ? (
        <Button size="sm" variant="quiet" aria-label={t("engines.search.pullHereName", "Pull Here: {{name}}", { name: hit.reference })} onPress={() => openPull(hit.reference)}>
          {t("engines.search.pullHere", "Pull Here")}
        </Button>
      ) : null}
    </li>
  );
}

function SearchResults({
  rows,
  glances,
  query,
  loading,
  onClear,
  move,
}: {
  rows: EngineRow[];
  glances: Map<string, GlanceState>;
  query: string;
  /** True until Quayside knows which engines there are. */
  loading: boolean;
  onClear: () => void;
  move: MoveContext;
}) {
  const t = useT();
  const lists = useImageLists(rows, query.trim().length > 0);
  const skipped = useMemo(() => notSearched(rows, glances, lists), [rows, glances, lists]);
  const read = useMemo(() => searchedRows(rows, skipped), [rows, skipped]);
  const containers = useMemo(() => findContainers(read, glances, query), [read, glances, query]);
  const images = useMemo(() => findImages(read, lists, query), [read, lists, query]);
  const searched = read.length;
  const reading = loading || skipped.some((s) => s.skip.kind === "reading");
  const found = containers.reduce((n, g) => n + g.items.length, 0);
  const summary = t("engines.search.summary", "{{containers}} and {{images}}, from {{engines}}.", {
    containers: t("engines.search.containersFound", { one: "1 container", other: "{{count}} containers" }, { count: found }),
    images: t("engines.search.imagesFound", { one: "1 image", other: "{{count}} images" }, { count: images.length }),
    engines: t("engines.search.enginesSearched", { one: "1 engine searched", other: "{{count}} engines searched" }, { count: searched }),
  });
  return (
    <div className="engines-results">
      {found + images.length > 0 || reading ? (
        <p className="engines-results-summary" role="status">
          {reading && found + images.length === 0 ? t("engines.search.searching", "Searching every running engine…") : summary}
        </p>
      ) : (
        <NoResults
          // i18n-ignore: the quip's seed, in English
          what="containers or images"
          fact={query.trim() ? <T id="engines.search.noResults.query" message="No containers or images match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("engines.search.noResults.filters", "No containers or images match these filters.")}
          query={query}
          onClear={onClear}
          clearLabel={t("engines.search.clear", "Clear Search")}
        />
      )}
      {containers.length > 0 && (
        <section className="engines-results-section" aria-labelledby="engines-results-containers">
          <h2 id="engines-results-containers" className="engines-results-title">
            {t("engines.search.containers", "Containers")}
          </h2>
          {containers.map(({ row, items }) => (
            <div key={row.key} className="engines-result-group">
              <h3 className="engines-result-engine">
                <EngineGlyph kind={row.info.kind} size={16} />
                <span translate="no">{row.name}</span>
                {row.remote && <RemoteChip />}
                <span className="subtle num">{formatCount(items.length)}</span>
              </h3>
              <ul className="engines-result-list">
                {items.map((item) => (
                  <ResultRow key={item.id} row={row} item={item} move={move} />
                ))}
              </ul>
            </div>
          ))}
        </section>
      )}
      {images.length > 0 && (
        <section className="engines-results-section" aria-labelledby="engines-results-images">
          <h2 id="engines-results-images" className="engines-results-title">
            {t("engines.search.images", "Images")}
          </h2>
          <ul className="engines-result-list">
            {images.map((hit) => (
              <ImageRow key={hit.reference} hit={hit} move={move} />
            ))}
          </ul>
        </section>
      )}
      {skipped.length > 0 && (
        <section className="engines-skipped" aria-labelledby="engines-skipped-title">
          <h2 id="engines-skipped-title" className="field-label">
            {t("engines.search.notSearched", "Not searched")}
          </h2>
          <ul>
            {skipped.map(({ row, skip }) => (
              <li key={row.key}>
                {skip.kind === "reading" ? <LoaderCircle size={12} className="pull-spinner subtle" aria-hidden="true" /> : <Ban size={12} className="subtle" aria-hidden="true" />}
                <span>
                  <strong translate="no">{row.name}</strong> <span className="subtle">{skipText(t, row, skip)}</span>
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

// ───────────── The page ─────────────

const NO_TREND: Sample[] = [];

/** What's being dragged, following the pointer. It sits on the body, so no transformed ancestor moves it. */
function DragGhost({ drag }: { drag: DragState }) {
  const style = { "--drag-x": `${drag.x}px`, "--drag-y": `${drag.y}px` } as CSSProperties;
  return createPortal(
    <div className="engine-drag-ghost" style={style} aria-hidden="true" data-over={drag.over ? true : undefined}>
      <Truck size={14} />
      <span className="mono">{drag.dragged.cargo.name}</span>
    </div>,
    document.body,
  );
}

/** Every engine at once: a tile per engine, here and remote, and finding things on all of them. */
export function EnginesPage() {
  const t = useT();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { engines, detecting, remotes, active, refresh, phase } = useEngine();
  const { notify } = useActivity();
  const saver = useSaverActive(active && !active.remote ? active.kind : undefined);
  const saverKnown = !useResourceSaver().isPending;
  const restingKind = saver && saver.phase !== "awake" ? saver.engine : null;
  const rows = useMemo(() => engineRows(engines, remotes, active, restingKind), [engines, remotes, active, restingKind]);
  const checkingRemotes = useRemoteCheck(remotes.length > 0);
  // The engine in use waits until Resource saver says whether it rests, so a resting engine is never read.
  const glances = useGlances(rows, saverKnown ? null : (rows.find((r) => r.inUse && !r.remote)?.key ?? null));
  const { query, setQuery } = useListState<"name">({ sort: "name" });
  const search = useDeferredValue(query);
  const [since] = useState(() => Date.now());
  const trends = useTrends(glances, since);
  const [checking, setChecking] = useState(false);
  const pausedAt = useLiveUpdatesPausedAt();
  const inUse = rows.find((r) => r.inUse);

  const onMove = useCallback(
    (from: EngineRow, moving: Moving) => {
      if (inUse) navigate(moveHref(from, inUse, moving));
    },
    [inUse, navigate],
  );
  const accepts = useCallback((target: string, dragged: Dragged) => target === inUse?.key && dragged.from !== target, [inUse]);
  const onDrop = useCallback(
    (_: string, dragged: Dragged) => {
      const from = rows.find((r) => r.key === dragged.from);
      if (from) onMove(from, dragged.cargo);
    },
    [rows, onMove],
  );
  const { drag, start } = useDragToMove(accepts, onDrop);
  const move: MoveContext = { inUse, onMove, startDrag: start };

  const checkAgain = async () => {
    setChecking(true);
    try {
      await Promise.all([refresh(), remotes.length ? checkRemotes(queryClient, true) : null]);
      await queryClient.refetchQueries({ queryKey: ["overview"], type: "active" });
    } catch (e) {
      notify({ tone: "danger", title: t("engines.overview.checkFailed", "Couldn't check the engines"), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setChecking(false);
    }
  };

  const running = rows.filter((r) => r.running).length;
  const latest = [...glances.values()].map((g) => g.data).filter((g): g is Glance => !!g && g.reach === "answered");
  const slowest = latest.length ? Math.max(...latest.map((g) => g.tookMs)) : null;
  const elsewhere = enginesElsewhere(engines, detecting);

  return (
    <div className="page engines-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="engines">{t("nav.engines", "Engines")}</PageHeading>
          {rows.length > 0 && (
            <span className="page-meta">
              {t("engines.overview.meta", { one: "{{running}} of 1 engine running", other: "{{running}} of {{count}} engines running" }, { count: rows.length, running })}
            </span>
          )}
        </div>
        <div className="header-actions">
          <RefreshButton also={checkAgain} busy={checking || checkingRemotes} />
          <DocsButton />
          <AddRemoteButton variant="default" size="md" />
        </div>
      </header>
      <div className="toolbar" role="search">
        <SearchFilter
          label={t("engines.search.label", "Find on every engine")}
          value={query}
          onChange={setQuery}
          placeholder={t("engines.search.placeholder", "Find containers and images…")}
        />
      </div>
      {search.trim() ? (
        <SearchResults rows={rows} glances={glances} query={search} loading={phase === "loading"} onClear={() => setQuery("")} move={move} />
      ) : (
        <ul className="engine-tiles" aria-label={t("engines.overview.tiles", "Engines")}>
          {rows.map((row) => (
            <EngineTile key={row.key} row={row} glance={glances.get(row.key)} trend={trends.get(row.key) ?? NO_TREND} move={move} drag={drag} />
          ))}
        </ul>
      )}
      {!search.trim() && elsewhere.length > 0 && (
        <section className="engines-elsewhere" aria-labelledby="engines-elsewhere-title">
          <h2 id="engines-elsewhere-title" className="field-label">
            {t("engines.overview.elsewhere", "Not on this computer")}
          </h2>
          <ul>
            {elsewhere.map((e) => (
              <li key={e.kind}>
                <Lamp spec={{ tone: "idle", label: t("engines.overview.notAvailable", "Not available"), icon: Ban }} hideLabel />
                <span>
                  <strong translate="no">{e.displayName}</strong> <span className="subtle">{e.reason}</span>
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}
      <div className="stats-live">
        <p className="engines-foot subtle">
          {pausedAt !== null
            ? t("liveUpdates.enginesPaused", "Paused at {{time}}. Quayside reads no engine on its own until you resume.", { time: pausedTime(pausedAt) })
            : slowest != null
              ? t("engines.overview.foot", "Quayside reads each running engine every {{seconds}} seconds while this page is open, and starts none. The slowest read took {{ms}} ms.", {
                  seconds: GLANCE_INTERVAL / 1000,
                  ms: slowest,
                })
              : t("engines.overview.footIdle", "Quayside reads each running engine every {{seconds}} seconds while this page is open, and starts none.", { seconds: GLANCE_INTERVAL / 1000 })}
        </p>
        <LiveUpdatesButton />
      </div>
      {drag && <DragGhost drag={drag} />}
    </div>
  );
}
