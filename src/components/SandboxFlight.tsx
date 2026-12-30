import { save } from "@tauri-apps/plugin-dialog";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Ban, Braces, ChevronRight, CircleCheck, CircleDashed, CircleDot, CircleX, FileDown, FileText, Gauge, Globe, SquareTerminal, TriangleExclamationPoint, Wrench } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { Button as AriaButton } from "react-aria-components";
import type { Sandbox } from "../lib/api";
import { useActivity } from "../lib/activity";
import { formatBytes } from "../lib/format";
import { t, useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { eventText, laneMarks, LANES, laneOf, sandboxApi, useSandboxFlight, type FlightEvent, type FlightSummary, type Lane } from "../lib/sandboxes";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, EmptyState, SearchFilter, Segmented, SkeletonRows } from "./ui";

const VIRTUAL_PAST = 200;
/** The most events the backend sends (FLIGHT_PAGE in src-tauri/src/sandbox/mod.rs); the exports have every one. */
const SHOWN_EVENTS = 2000;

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

/** The record on four lanes, one mark per event across its time; refused requests and failed commands stand as bars. */
function Swimlanes({ events, summary }: { events: FlightEvent[]; summary: FlightSummary }) {
  const t = useT();
  const from = events[0]?.atMs ?? 0;
  const to = events.at(-1)?.atMs ?? from;
  const marks = useMemo(() => laneMarks(events, from, to), [events, from, to]);
  const samples = events.filter((e): e is Extract<FlightEvent, { kind: "sample" }> => e.kind === "sample");
  const peak = Math.max(100, ...samples.map((s) => s.cpuPct));
  const span = Math.max(1, to - from);
  const cpu = samples.map((s) => `${(((s.atMs - from) / span) * 1000).toFixed(1)},${(30 - (s.cpuPct / peak) * 28).toFixed(1)}`).join(" ");
  const label = t("sandboxFlight.lanes.label", "From {{from}} to {{to}}: {{summary}}.", { from: shortTime(from), to: shortTime(to), summary: summaryLine(summary) });
  return (
    <figure className="flight-lanes" aria-label={label}>
      {LANES.map((lane) => (
        <div key={lane.id} className="flight-lane" data-lane={lane.id}>
          <span className="flight-lane-label">{lane.label}</span>
          <svg className="flight-lane-track" aria-hidden="true" preserveAspectRatio="none" viewBox="0 0 1000 32">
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
          </svg>
        </div>
      ))}
      <figcaption className="flight-lanes-axis">
        <span>{shortTime(from)}</span>
        <span>{shortTime(to)}</span>
      </figcaption>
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

function EventRow({ e, open, onToggle }: { e: FlightEvent; open: boolean; onToggle: () => void }) {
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
    <div className="flight-row" data-kind={e.kind} data-open={(open && !!detail) || undefined}>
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

function Events({ events, label }: { events: FlightEvent[]; label: string }) {
  const [open, setOpen] = useState<Set<string>>(new Set());
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = events.length > VIRTUAL_PAST;
  const virtualizer = useVirtualizer({ count: virtual ? events.length : 0, getScrollElement: () => scroll.current, estimateSize: () => 34, overscan: 12 });
  const toggle = (key: string) => setOpen((s) => (s.has(key) ? (s.delete(key), new Set(s)) : new Set(s).add(key)));
  if (!virtual) {
    return (
      <ol className="flight-events" aria-label={label}>
        {events.map((e, i) => {
          const key = keyOf(e);
          return (
            <li key={`${key}|${i}`}>
              <EventRow e={e} open={open.has(key)} onToggle={() => toggle(key)} />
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
            <div key={v.key} role="listitem" data-index={v.index} ref={virtualizer.measureElement} className="flight-events-item" style={{ transform: `translateY(${v.start}px)` }}>
              <EventRow e={e} open={open.has(key)} onToggle={() => toggle(key)} />
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** A sandbox's flight record: what ran, what it reached, what changed and what it used, live while it runs. */
export function FlightRecorder({ sandbox }: { sandbox: Pick<Sandbox, "id" | "name" | "status"> }) {
  const t = useT();
  const flight = useSandboxFlight(sandbox.id);
  const { notify } = useActivity();
  const [filter, setFilter] = useState<"all" | Lane>("all");
  const [query, setQuery] = useState("");
  const record = flight.data;
  const events = record?.events ?? [];
  // The search reads each row as it shows, so it follows a change of language.
  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return events
      .filter((e) => (filter === "all" ? e.kind !== "sample" : laneOf(e) === filter))
      .filter((e) => {
        if (!q) return true;
        const { who, what } = eventText(e);
        return `${who} ${what}`.toLowerCase().includes(q);
      })
      .reverse();
  }, [events, filter, query, t]);
  const filters: { id: "all" | Lane; label: string }[] = [
    { id: "all", label: t("sandboxFlight.filter.all", "All") },
    ...LANES.map((l) => ({ id: l.id, label: l.id === "use" ? t("sandboxFlight.filter.use", "Use") : l.label })),
  ];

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
        <Button size="sm" icon={FileDown} isDisabled={!events.length} onPress={() => void exportAs("markdown")}>
          {t("sandboxFlight.export.markdown", "Export Markdown…")}
        </Button>
        <Button size="sm" icon={Braces} isDisabled={!events.length} onPress={() => void exportAs("json")}>
          {t("sandboxFlight.export.json", "Export JSON…")}
        </Button>
      </div>
      {!events.length ? (
        <EmptyState title={t("sandboxFlight.empty.title", "Nothing recorded yet")}>
          {t(
            "sandboxFlight.empty.body",
            "While {{name}} runs, its flight recorder keeps the commands run in it, every request through its egress gateway, files changed in its writable folders, and its CPU and memory.",
            { name: sandbox.name },
          )}
        </EmptyState>
      ) : (
        <>
          <Swimlanes events={events} summary={summary} />
          <Hosts summary={summary} />
          {record!.truncated && <p className="setting-hint">{t("sandboxFlight.truncated", "Only the newest {{limit}} events show here. The exports have them all.", { limit: SHOWN_EVENTS })}</p>}
          <div className="flight-list-bar">
            <Segmented<"all" | Lane> label={t("sandboxFlight.filter.label", "Show")} value={filter} onChange={setFilter} options={filters} />
            <SearchFilter value={query} onChange={setQuery} label={t("sandboxFlight.search.label", "Filter events")} placeholder={t("sandboxFlight.search.placeholder", "Filter events…")} />
          </div>
          {shown.length ? (
            <Events events={shown} label={t("sandboxFlight.events.label", "What happened in {{name}}, newest first", { name: sandbox.name })} />
          ) : (
            <p className="summary-empty">{t("sandboxFlight.events.none", "No events match.")}</p>
          )}
        </>
      )}
    </div>
  );
}
