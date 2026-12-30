import { save } from "@tauri-apps/plugin-dialog";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Ban, Braces, ChevronRight, CircleCheck, CircleDashed, CircleDot, CircleX, FileDown, FileText, Gauge, Globe, Radio, SquareTerminal, TriangleExclamationPoint, Wrench, X } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent, type RefObject } from "react";
import { Button as AriaButton } from "react-aria-components";
import { useSearchParams } from "react-router";
import type { Sandbox } from "../lib/api";
import { useActivity } from "../lib/activity";
import { formatBytes } from "../lib/format";
import { t, useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { usePreferences } from "../lib/preferences";
import {
  eventText,
  laneMarks,
  LANES,
  laneOf,
  nearestEvent,
  sampleAt,
  sandboxApi,
  stepPlayhead,
  useSandboxFlight,
  withinPick,
  type FlightEvent,
  type FlightPick,
  type FlightSummary,
  type Lane,
} from "../lib/sandboxes";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, EmptyState, IconButton, SearchFilter, Segmented, SkeletonRows } from "./ui";

const VIRTUAL_PAST = 200;
/** How far the pointer moves before a press on the lanes becomes a drag across a stretch of time. */
const DRAG_PX = 4;

const time = (ms: number) => new Date(ms).toLocaleTimeString(formatLocale(), { hour: "numeric", minute: "2-digit", second: "2-digit" });
const shortTime = (ms: number) => new Date(ms).toLocaleTimeString(formatLocale(), { hour: "numeric", minute: "2-digit" });
const tenths = (n: number) => new Intl.NumberFormat(formatLocale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(n);

function kindIcon(e: FlightEvent) {
  switch (e.kind) {
    case "command":
      return SquareTerminal;
    case "tool":
      return Wrench;
    case "egress":
      return e.allowed ? Globe : Ban;
    case "files":
      return FileText;
    case "sample":
      return Gauge;
    case "note":
      return CircleDot;
  }
}

/** A lamp for the rows that went wrong; the rest need none. */
function eventLamp(e: FlightEvent): LampSpec | null {
  if (e.kind === "command") {
    if (e.exitCode === 0) return { tone: "ok", label: t("sandboxFlight.lamp.exit", "Exit {{code}}", { code: "0" }), icon: CircleCheck };
    return { tone: "danger", label: e.exitCode === null ? t("sandboxFlight.lamp.unfinished", "Didn't finish") : t("sandboxFlight.lamp.exit", "Exit {{code}}", { code: String(e.exitCode) }), icon: CircleX };
  }
  if (e.kind === "egress" && !e.allowed) return { tone: "warn", label: t("sandboxFlight.lamp.refused", "Refused"), icon: TriangleExclamationPoint };
  if (e.kind === "tool" && !e.ok) return { tone: "danger", label: t("sandboxFlight.lamp.failed", "Failed"), icon: CircleX };
  return null;
}

/** "12 commands (1 failed) · 40 requests, 2 refused · 3 file changes · peak CPU 38%", each part a message of its own. */
function summaryLine(s: FlightSummary): string {
  const parts = [
    s.failedCommands
      ? t("sandboxFlight.summary.commandsFailed", { one: "{{count}} command ({{failed}} failed)", other: "{{count}} commands ({{failed}} failed)" }, { count: s.commands, failed: s.failedCommands })
      : t("sandboxFlight.summary.commands", { one: "{{count}} command", other: "{{count}} commands" }, { count: s.commands }),
    s.denied
      ? t("sandboxFlight.summary.requestsRefused", { one: "{{count}} request, {{refused}} refused", other: "{{count}} requests, {{refused}} refused" }, { count: s.requests, refused: s.denied })
      : t("sandboxFlight.summary.requests", { one: "{{count}} request", other: "{{count}} requests" }, { count: s.requests }),
    t("sandboxFlight.summary.fileChanges", { one: "{{count}} file change", other: "{{count}} file changes" }, { count: s.filesChanged }),
  ];
  if (s.peakCpuPct != null) parts.push(t("sandboxFlight.summary.peakCpu", "peak CPU {{percent}}%", { percent: Math.round(s.peakCpuPct) }));
  return parts.join(" · ");
}

/** What the lanes show of a pick: the playhead, or the stretch picked or being dragged, as fractions of the lanes. */
interface Scrub {
  pick: FlightPick | null;
  hoverAt: number | null;
  slider: {
    label: string;
    valueText: string;
    hint: string;
    onKeyDown: (e: KeyboardEvent<HTMLDivElement>) => void;
    onPointerDown: (e: PointerEvent<HTMLDivElement>) => void;
    onPointerMove: (e: PointerEvent<HTMLDivElement>) => void;
    onPointerUp: (e: PointerEvent<HTMLDivElement>) => void;
    onPointerLeave: () => void;
  };
  readout: string | null;
}

/** The record on four lanes, one mark per event across its time; refused requests and failed commands stand as bars. Pressing or dragging on them picks a moment or a stretch. */
function Swimlanes({ events, summary, from, to, scrub, lanesRef }: { events: FlightEvent[]; summary: FlightSummary; from: number; to: number; scrub: Scrub; lanesRef: RefObject<HTMLDivElement | null> }) {
  const t = useT();
  const hintId = useId();
  const marks = useMemo(() => laneMarks(events, from, to), [events, from, to]);
  const samples = events.filter((e): e is Extract<FlightEvent, { kind: "sample" }> => e.kind === "sample");
  const peak = Math.max(100, ...samples.map((s) => s.cpuPct));
  const span = Math.max(1, to - from);
  const x = (ms: number) => Math.min(1000, Math.max(0, ((ms - from) / span) * 1000));
  const cpu = samples.map((s) => `${x(s.atMs).toFixed(1)},${(30 - (s.cpuPct / peak) * 28).toFixed(1)}`).join(" ");
  const label = t("sandboxFlight.lanes.label", "From {{from}} to {{to}}: {{summary}}.", { from: shortTime(from), to: shortTime(to), summary: summaryLine(summary) });
  const { pick, hoverAt, slider } = scrub;
  const now = pick ? ("at" in pick ? pick.at : pick.to) : to;
  return (
    <figure className="flight-lanes" aria-label={label}>
      <div
        ref={lanesRef}
        className="flight-scrub"
        role="slider"
        tabIndex={0}
        aria-label={slider.label}
        aria-valuemin={from}
        aria-valuemax={to}
        aria-valuenow={Math.round(now)}
        aria-valuetext={slider.valueText}
        aria-describedby={hintId}
        data-picked={pick ? "" : undefined}
        onKeyDown={slider.onKeyDown}
        onPointerDown={slider.onPointerDown}
        onPointerMove={slider.onPointerMove}
        onPointerUp={slider.onPointerUp}
        onPointerLeave={slider.onPointerLeave}
      >
        {LANES.map((lane) => (
          <div key={lane.id} className="flight-lane" data-lane={lane.id}>
            <span className="flight-lane-label">{lane.label}</span>
            <svg className="flight-lane-track" aria-hidden="true" preserveAspectRatio="none" viewBox="0 0 1000 32">
              {pick && "from" in pick && <rect x={x(pick.from)} y="0" width={Math.max(1, x(pick.to) - x(pick.from))} height="32" className="flight-pick-range" vectorEffect="non-scaling-stroke" />}
              <line x1="0" x2="1000" y1="16" y2="16" className="flight-lane-rule" vectorEffect="non-scaling-stroke" />
              {lane.id === "use" && cpu && <polyline points={cpu} className="flight-lane-cpu" vectorEffect="non-scaling-stroke" />}
              {marks
                .filter((m) => m.lane === lane.id && lane.id !== "use")
                .map((m) =>
                  m.flag ? (
                    <rect key={m.i} x={m.at * 1000 - 1.5} y="4" width="3" height="24" className="flight-mark" data-flag="" />
                  ) : (
                    <rect key={m.i} x={m.at * 1000 - 1} y="11" width="2" height="10" className="flight-mark" />
                  ),
                )}
              {hoverAt !== null && <line x1={x(hoverAt)} x2={x(hoverAt)} y1="0" y2="32" className="flight-hover-line" vectorEffect="non-scaling-stroke" />}
              {pick && "at" in pick && <line x1={x(pick.at)} x2={x(pick.at)} y1="0" y2="32" className="flight-playhead" vectorEffect="non-scaling-stroke" />}
            </svg>
          </div>
        ))}
      </div>
      <figcaption className="flight-lanes-axis">
        <span>{shortTime(from)}</span>
        <span className="flight-readout" aria-hidden="true">
          {scrub.readout}
        </span>
        <span>{shortTime(to)}</span>
      </figcaption>
      <p id={hintId} className="visually-hidden">
        {slider.hint}
      </p>
    </figure>
  );
}

function Hosts({ summary }: { summary: FlightSummary }) {
  const t = useT();
  if (!summary.hosts.length) return null;
  return (
    <div className="flight-hosts">
      <table className="kv flight-hosts-table" aria-label={t("sandboxFlight.hosts.label", "Hosts it reached through its gateway")}>
        <thead>
          <tr>
            <th scope="col">{t("sandboxFlight.hosts.host", "Host")}</th>
            <th scope="col" className="num">
              {t("sandboxFlight.hosts.requests", "Requests")}
            </th>
            <th scope="col" className="num">
              {t("sandboxFlight.hosts.refused", "Refused")}
            </th>
            <th scope="col" className="num">
              {t("sandboxFlight.hosts.data", "Data")}
            </th>
          </tr>
        </thead>
        <tbody>
          {summary.hosts.map((h) => (
            <tr key={h.host}>
              <td className="mono" translate="no">
                {h.host}
              </td>
              <td className="num">{h.requests}</td>
              <td className="num">{h.denied ? <Lamp spec={{ tone: "warn", label: String(h.denied), icon: TriangleExclamationPoint }} /> : 0}</td>
              <td className="num">{formatBytes(h.bytes)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function EventRow({ e, open, current, onToggle }: { e: FlightEvent; open: boolean; current: boolean; onToggle: () => void }) {
  useT();
  const Icon = kindIcon(e);
  const { who, what } = eventText(e);
  const lamp = eventLamp(e);
  const detail = e.kind === "command" ? e.output : e.kind === "files" ? e.paths.join("\n") : undefined;
  const body = (
    <>
      <span className="flight-row-time num">{time(e.atMs)}</span>
      <Icon size={14} aria-hidden="true" className="subtle" />
      <span className="flight-row-who">{who}</span>
      <span className={e.kind === "command" ? "flight-row-what mono" : "flight-row-what"} translate={e.kind === "command" ? "no" : undefined}>
        {what}
      </span>
      {lamp && <Lamp spec={lamp} />}
      {e.kind === "command" && <span className="subtle num">{e.durationMs < 1000 ? `${e.durationMs} ms` : `${tenths(e.durationMs / 1000)} s`}</span>}
      {detail && <ChevronRight size={14} className="step-chevron" aria-hidden="true" />}
    </>
  );
  return (
    <div className="flight-row" data-kind={e.kind} data-open={(open && !!detail) || undefined} data-current={current || undefined}>
      {detail ? (
        <AriaButton className="flight-row-head" aria-expanded={open} onPress={onToggle}>
          {body}
        </AriaButton>
      ) : (
        <div className="flight-row-head">{body}</div>
      )}
      {open && detail && (
        <pre className="detail-block flight-row-detail" translate="no">
          {detail}
        </pre>
      )}
    </div>
  );
}

/** A row's identity that survives new events arriving above it, and a change of language. */
function keyOf(e: FlightEvent): string {
  switch (e.kind) {
    case "command":
      return `${e.atMs}|command|${e.command}`;
    case "tool":
      return `${e.atMs}|tool|${e.by}|${e.tool}`;
    case "egress":
      return `${e.atMs}|egress|${e.host}:${e.port ?? ""}|${e.allowed}|${e.bytes}`;
    case "files":
      return `${e.atMs}|files|${e.folder}|${e.created}|${e.changed}|${e.removed}`;
    case "sample":
      return `${e.atMs}|sample`;
    case "note":
      return `${e.atMs}|note|${e.text}`;
  }
}

function Events({ events, label, open, onToggle, current }: { events: FlightEvent[]; label: string; open: Set<string>; onToggle: (key: string) => void; current: string | null }) {
  const scroll = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLOListElement>(null);
  const virtual = events.length > VIRTUAL_PAST;
  const virtualizer = useVirtualizer({ count: virtual ? events.length : 0, getScrollElement: () => scroll.current, estimateSize: () => 34, overscan: 12 });
  const currentIndex = current === null ? -1 : events.findIndex((e) => keyOf(e) === current);
  // The row picked on the lanes comes into view; nothing moves while the list follows the recorder.
  useEffect(() => {
    if (currentIndex < 0) return;
    if (virtual) virtualizer.scrollToIndex(currentIndex, { align: "center" });
    else {
      // The list's own box scrolls, not the page, so the lanes stay under the pointer.
      const box = list.current;
      const row = box?.querySelector<HTMLElement>(`[data-index="${currentIndex}"]`);
      if (box && row) box.scrollTop += row.getBoundingClientRect().top - box.getBoundingClientRect().top - (box.clientHeight - row.offsetHeight) / 2;
    }
  }, [current, virtual]);
  if (!virtual) {
    return (
      <ol className="flight-events" aria-label={label} ref={list}>
        {events.map((e, i) => {
          const key = keyOf(e);
          return (
            <li key={`${key}|${i}`} data-index={i} aria-current={i === currentIndex || undefined}>
              <EventRow e={e} open={open.has(key)} current={i === currentIndex} onToggle={() => onToggle(key)} />
            </li>
          );
        })}
      </ol>
    );
  }
  return (
    <div className="flight-events-scroll" ref={scroll}>
      <div className="flight-events-virtual" role="list" aria-label={label} style={{ height: virtualizer.getTotalSize() }}>
        {virtualizer.getVirtualItems().map((v) => {
          const e = events[v.index];
          const key = keyOf(e);
          return (
            <div
              key={v.key}
              role="listitem"
              data-index={v.index}
              aria-current={v.index === currentIndex || undefined}
              ref={virtualizer.measureElement}
              className="flight-events-item"
              style={{ transform: `translateY(${v.start}px)` }}
            >
              <EventRow e={e} open={open.has(key)} current={v.index === currentIndex} onToggle={() => onToggle(key)} />
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** A pick from the page's address, so a moment in a record can be linked: `?at=<ms>`, or `?from=<ms>&to=<ms>`. */
function pickFrom(params: URLSearchParams): FlightPick | null {
  const n = (key: string) => {
    const v = params.get(key);
    return v !== null && /^\d+$/.test(v) ? Number(v) : null;
  };
  const [at, from, to] = [n("at"), n("from"), n("to")];
  if (from !== null && to !== null) return { from: Math.min(from, to), to: Math.max(from, to) };
  return at === null ? null : { at };
}

/** A refused request or a failed command, which a press on the lanes opens. */
const flagged = (e: FlightEvent) => (e.kind === "egress" && !e.allowed) || (e.kind === "command" && e.exitCode !== 0) || (e.kind === "tool" && !e.ok);

/** A sandbox's flight record: what ran, what it reached, what changed and what it used, live while it runs. */
export function FlightRecorder({ sandbox }: { sandbox: Pick<Sandbox, "id" | "name" | "status"> }) {
  const t = useT();
  const { preferences } = usePreferences();
  const limit = preferences.flightEventsShown;
  const stepMs = preferences.flightStepSeconds * 1000;
  const flight = useSandboxFlight(sandbox.id, limit);
  const { notify } = useActivity();
  const [filter, setFilter] = useState<"all" | Lane>("all");
  const [query, setQuery] = useState("");
  const [params, setParams] = useSearchParams();
  const pick = useMemo(() => pickFrom(params), [params]);
  /** The newest event's time when something was picked: the record holds still there until Jump to Live. */
  const [frozenAt, setFrozenAt] = useState<number | null>(null);
  /** The stretch being dragged, before the pointer lets go. */
  const [draft, setDraft] = useState<FlightPick | null>(null);
  const [hoverAt, setHoverAt] = useState<number | null>(null);
  /** Where Enter started a stretch from the keyboard; moving then sets its other end. */
  const [anchor, setAnchor] = useState<number | null>(null);
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [said, setSaid] = useState("");
  const press = useRef<{ x: number; at: number; dragging: boolean } | null>(null);
  const lanes = useRef<HTMLDivElement>(null);
  const record = flight.data;
  const all = useMemo(() => record?.events ?? [], [record]);
  const lastMs = all.at(-1)?.atMs ?? null;

  useEffect(() => {
    // A pick that came with the address holds the record still too; one taken away lets it go.
    if (pick && frozenAt === null && lastMs !== null) setFrozenAt(lastMs);
    else if (!pick && !draft && anchor === null && !press.current && frozenAt !== null) setFrozenAt(null);
  }, [pick, draft, anchor, frozenAt, lastMs]);

  const events = useMemo(() => (frozenAt === null ? all : all.filter((e) => e.atMs <= frozenAt)), [all, frozenAt]);
  const fresh = all.length - events.length;
  // The search reads each row as it shows, so it follows a change of language.
  const matching = useMemo(() => {
    const q = query.trim().toLowerCase();
    return events
      .filter((e) => (filter === "all" ? e.kind !== "sample" : laneOf(e) === filter))
      .filter((e) => {
        if (!q) return true;
        const { who, what } = eventText(e);
        return `${who} ${what}`.toLowerCase().includes(q);
      });
  }, [events, filter, query, t]);
  const showing = draft ?? pick;
  const shown = useMemo(() => [...withinPick(matching, showing)].reverse(), [matching, showing]);
  const from = events[0]?.atMs ?? 0;
  const to = events.at(-1)?.atMs ?? from;
  const nearest = pick && "at" in pick ? (matching[nearestEvent(matching, pick.at)] ?? null) : null;
  const filters: { id: "all" | Lane; label: string }[] = [
    { id: "all", label: t("sandboxFlight.filter.all", "All") },
    ...LANES.map((l) => ({ id: l.id, label: l.id === "use" ? t("sandboxFlight.filter.use", "Use") : l.label })),
  ];

  const freeze = () => {
    if (frozenAt === null && lastMs !== null) setFrozenAt(lastMs);
  };
  const commit = (next: FlightPick | null) =>
    setParams(
      (current) => {
        const q = new URLSearchParams(current);
        for (const key of ["at", "from", "to"]) q.delete(key);
        if (next && "at" in next) q.set("at", String(Math.round(next.at)));
        else if (next) {
          q.set("from", String(Math.round(next.from)));
          q.set("to", String(Math.round(next.to)));
        }
        return q;
      },
      { replace: true },
    );
  const rangeText = (r: { from: number; to: number }) =>
    t("sandboxFlight.scrub.range", { one: "{{from}} to {{to}}, {{count}} event", other: "{{from}} to {{to}}, {{count}} events" }, { from: time(r.from), to: time(r.to), count: withinPick(matching, r).length });
  const goLive = () => {
    setAnchor(null);
    setDraft(null);
    commit(null);
    setSaid(t("sandboxFlight.scrub.saidLive", "Following the recorder again."));
  };
  /** The time under the pointer, across the lanes' tracks. */
  const msAt = (clientX: number) => {
    const track = lanes.current?.querySelector(".flight-lane-track")?.getBoundingClientRect();
    if (!track || track.width <= 0) return to;
    return from + Math.min(1, Math.max(0, (clientX - track.left) / track.width)) * (to - from);
  };
  /** The end of the pick that the keys move: the playhead, or the end of a stretch away from where it started. */
  const head = !pick ? to : "at" in pick ? pick.at : anchor === pick.to ? pick.from : pick.to;

  const scrub: Scrub = {
    pick: showing,
    hoverAt,
    readout: (() => {
      if (hoverAt === null) return null;
      const sample = sampleAt(events, hoverAt);
      return sample ? t("sandboxFlight.scrub.readout", "{{time}} · {{use}}", { time: time(hoverAt), use: eventText(sample).what }) : time(hoverAt);
    })(),
    slider: {
      label: t("sandboxFlight.scrub.label", "Moment in the record"),
      hint: t(
        "sandboxFlight.scrub.hint",
        "Left and Right move to the event before or after, Shift with them moves {{seconds}} seconds, and Home and End go to the first and newest event. Enter starts a stretch of time; move, then press Enter again to end it. Escape follows the recorder again.",
        { seconds: preferences.flightStepSeconds },
      ),
      valueText: !pick
        ? t("sandboxFlight.scrub.live", "Following the recorder, newest at {{time}}", { time: time(to) })
        : "from" in pick
          ? rangeText(pick)
          : nearest
            ? t("sandboxFlight.scrub.at", "{{time}}, {{who}}: {{what}}", { time: time(pick.at), ...eventText(nearest) })
            : time(pick.at),
      onKeyDown: (e) => {
        if (e.key === "Escape") {
          if (!pick && anchor === null) return;
          e.preventDefault();
          e.stopPropagation();
          goLive();
          return;
        }
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          if (anchor === null) {
            freeze();
            setAnchor(head);
            commit({ at: head });
            setSaid(t("sandboxFlight.scrub.saidStart", "A stretch starts at {{time}}. Move, then press Enter to end it.", { time: time(head) }));
          } else {
            setAnchor(null);
            if (pick && "from" in pick) setSaid(rangeText(pick));
          }
          return;
        }
        const next = stepPlayhead(matching.length ? matching : events, head, e.key, e.shiftKey, stepMs);
        if (next === null) return;
        e.preventDefault();
        freeze();
        commit(anchor === null ? { at: next } : { from: Math.min(anchor, next), to: Math.max(anchor, next) });
      },
      onPointerDown: (e) => {
        if (e.button !== 0) return;
        e.currentTarget.setPointerCapture?.(e.pointerId);
        freeze();
        setAnchor(null);
        press.current = { x: e.clientX, at: msAt(e.clientX), dragging: false };
      },
      onPointerMove: (e) => {
        const at = msAt(e.clientX);
        setHoverAt(at);
        const p = press.current;
        if (!p || (!p.dragging && Math.abs(e.clientX - p.x) < DRAG_PX)) return;
        p.dragging = true;
        setDraft({ from: Math.min(p.at, at), to: Math.max(p.at, at) });
      },
      onPointerUp: (e) => {
        const p = press.current;
        press.current = null;
        if (!p) return;
        setDraft(null);
        if (p.dragging) {
          const at = msAt(e.clientX);
          const range = { from: Math.min(p.at, at), to: Math.max(p.at, at) };
          commit(range);
          setSaid(rangeText(range));
          return;
        }
        const pool = matching.length ? matching : events;
        const hit = pool[nearestEvent(pool, p.at)];
        if (!hit) return commit(null);
        commit({ at: hit.atMs });
        if (flagged(hit)) setOpen((s) => new Set(s).add(keyOf(hit)));
      },
      onPointerLeave: () => setHoverAt(null),
    },
  };

  const exportAs = async (format: "json" | "markdown") => {
    const ext = format === "json" ? "json" : "md";
    const path = await save({
      title: t("sandboxFlight.export.title", "Export {{name}}'s flight record", { name: sandbox.name }),
      defaultPath: `${sandbox.name}-flight-record.${ext}`,
      // i18n-ignore: the formats' names
      filters: [{ name: format === "json" ? "JSON" : "Markdown", extensions: [ext] }],
    });
    if (!path) return;
    try {
      await sandboxApi.flightExport(sandbox.id, format, path);
      notify({ tone: "ok", title: t("sandboxFlight.export.saved", "Saved {{name}}'s flight record", { name: sandbox.name }), description: path }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxFlight.export.failed", "The flight record wasn't saved"), description: (e as { message: string }).message }, "failure");
    }
  };

  if (flight.isPending) return <SkeletonRows rows={4} label={t("sandboxFlight.loading", "Reading the flight record")} />;
  if (flight.error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("sandboxFlight.error.title", "Couldn't read the flight record")}
        actions={
          <Button size="sm" isPending={flight.isRefetching} onPress={() => void flight.refetch()}>
            {t("sandboxFlight.error.retry", "Try Again")}
          </Button>
        }
      >
        {flight.error.message}
      </Banner>
    );
  }
  const recording: LampSpec = record?.recording
    ? { tone: "ok", label: t("sandboxFlight.recording.on", "Recording"), icon: CircleDot }
    : {
        tone: "idle",
        label: sandbox.status === "running" ? t("sandboxFlight.recording.starting", "Starting to record") : t("sandboxFlight.recording.off", "Not recording: it isn't running"),
        icon: CircleDashed,
      };
  const summary = record!.summary;
  return (
    <div className="flight">
      <div className="flight-bar">
        {record?.recording ? (
          <span className="recording-lamp">
            <Lamp spec={recording} />
          </span>
        ) : (
          <Lamp spec={recording} />
        )}
        <span className="flight-summary">{summaryLine(summary)}</span>
        <span className="toolbar-spacer" />
        <Button size="sm" icon={FileDown} isDisabled={!all.length} onPress={() => void exportAs("markdown")}>
          {t("sandboxFlight.export.markdown", "Export Markdown…")}
        </Button>
        <Button size="sm" icon={Braces} isDisabled={!all.length} onPress={() => void exportAs("json")}>
          {t("sandboxFlight.export.json", "Export JSON…")}
        </Button>
      </div>
      {!all.length ? (
        <EmptyState title={t("sandboxFlight.empty.title", "Nothing recorded yet")}>
          {t(
            "sandboxFlight.empty.body",
            "While {{name}} runs, its flight recorder keeps the commands run in it, every request through its egress gateway, files changed in its writable folders, and its CPU and memory.",
            { name: sandbox.name },
          )}
        </EmptyState>
      ) : (
        <>
          <Swimlanes events={events} summary={summary} from={from} to={to} scrub={scrub} lanesRef={lanes} />
          <Hosts summary={summary} />
          {record!.truncated && (
            <p className="setting-hint">
              {t("sandboxFlight.truncatedSettings", "Only the newest {{limit}} events show here. Show more in Settings > Developer tools > Sandboxes, or export the record for all of them.", { limit })}
            </p>
          )}
          {(pick || fresh > 0) && (
            <div className="flight-pick-bar">
              {pick && (
                <span className="flight-pick-chip">
                  {"at" in pick ? t("sandboxFlight.pick.at", "At {{time}}", { time: time(pick.at) }) : t("sandboxFlight.pick.range", "{{from}} to {{to}}", { from: time(pick.from), to: time(pick.to) })}
                  <IconButton size="sm" icon={X} label={t("sandboxFlight.pick.clear", "Clear the time picked")} onPress={goLive} />
                </span>
              )}
              <Button size="sm" icon={Radio} onPress={goLive}>
                {fresh > 0
                  ? t("sandboxFlight.pick.liveNew", { one: "Jump to Live ({{count}} new event)", other: "Jump to Live ({{count}} new events)" }, { count: fresh })
                  : t("sandboxFlight.pick.live", "Jump to Live")}
              </Button>
            </div>
          )}
          <div className="flight-list-bar">
            <Segmented<"all" | Lane> label={t("sandboxFlight.filter.label", "Show")} value={filter} onChange={setFilter} options={filters} />
            <SearchFilter value={query} onChange={setQuery} label={t("sandboxFlight.search.label", "Filter events")} placeholder={t("sandboxFlight.search.placeholder", "Filter events…")} />
          </div>
          {shown.length ? (
            <Events
              events={shown}
              label={t("sandboxFlight.events.label", "What happened in {{name}}, newest first", { name: sandbox.name })}
              open={open}
              onToggle={(key) => setOpen((s) => (s.has(key) ? (s.delete(key), new Set(s)) : new Set(s).add(key)))}
              current={nearest ? keyOf(nearest) : null}
            />
          ) : (
            <p className="summary-empty">{showing && "from" in showing ? t("sandboxFlight.events.noneInRange", "No events match in the time picked.") : t("sandboxFlight.events.none", "No events match.")}</p>
          )}
        </>
      )}
      <p role="status" className="visually-hidden">
        {said}
      </p>
    </div>
  );
}