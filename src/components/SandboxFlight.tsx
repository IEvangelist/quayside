import { save } from "@tauri-apps/plugin-dialog";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Ban, Braces, ChevronRight, CircleCheck, CircleDashed, CircleDot, CircleX, FileDown, FileText, Gauge, Globe, SquareTerminal, TriangleExclamationPoint, Wrench } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { Button as AriaButton } from "react-aria-components";
import type { Sandbox } from "../lib/api";
import { useActivity } from "../lib/activity";
import { formatBytes, pluralize } from "../lib/format";
import { eventText, laneMarks, LANES, laneOf, sandboxApi, useSandboxFlight, type FlightEvent, type FlightSummary, type Lane } from "../lib/sandboxes";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, EmptyState, SearchFilter, Segmented, SkeletonRows } from "./ui";

const VIRTUAL_PAST = 200;

const time = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit", second: "2-digit" });
const shortTime = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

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
  if (e.kind === "command") return e.exitCode === 0 ? { tone: "ok", label: "Exit 0", icon: CircleCheck } : { tone: "danger", label: e.exitCode === null ? "Didn't finish" : `Exit ${e.exitCode}`, icon: CircleX };
  if (e.kind === "egress" && !e.allowed) return { tone: "warn", label: "Refused", icon: TriangleExclamationPoint };
  if (e.kind === "tool" && !e.ok) return { tone: "danger", label: "Failed", icon: CircleX };
  return null;
}

function summaryLine(s: FlightSummary): string {
  const parts = [
    `${pluralize(s.commands, "command")}${s.failedCommands ? ` (${s.failedCommands} failed)` : ""}`,
    `${pluralize(s.requests, "request")}${s.denied ? `, ${s.denied} refused` : ""}`,
    `${pluralize(s.filesChanged, "file change")}`,
  ];
  if (s.peakCpuPct != null) parts.push(`peak CPU ${Math.round(s.peakCpuPct)}%`);
  return parts.join(" · ");
}

/** The record on four lanes, one mark per event across its time; refused requests and failed commands stand as bars. */
function Swimlanes({ events, summary }: { events: FlightEvent[]; summary: FlightSummary }) {
  const from = events[0]?.atMs ?? 0;
  const to = events.at(-1)?.atMs ?? from;
  const marks = useMemo(() => laneMarks(events, from, to), [events, from, to]);
  const samples = events.filter((e): e is Extract<FlightEvent, { kind: "sample" }> => e.kind === "sample");
  const peak = Math.max(100, ...samples.map((s) => s.cpuPct));
  const span = Math.max(1, to - from);
  const cpu = samples.map((s) => `${(((s.atMs - from) / span) * 1000).toFixed(1)},${(30 - (s.cpuPct / peak) * 28).toFixed(1)}`).join(" ");
  const label = `From ${shortTime(from)} to ${shortTime(to)}: ${summaryLine(summary)}.`;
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
  if (!summary.hosts.length) return null;
  return (
    <div className="flight-hosts">
      <table className="kv flight-hosts-table" aria-label="Hosts it reached through its gateway">
        <thead>
          <tr>
            <th scope="col">Host</th>
            <th scope="col" className="num">
              Requests
            </th>
            <th scope="col" className="num">
              Refused
            </th>
            <th scope="col" className="num">
              Data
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
      {e.kind === "command" && <span className="subtle num">{e.durationMs < 1000 ? `${e.durationMs} ms` : `${(e.durationMs / 1000).toFixed(1)} s`}</span>}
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

/** A row's identity that survives new events arriving above it. */
const keyOf = (e: FlightEvent) => `${e.atMs}|${e.kind}|${eventText(e).what}`;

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

const FILTERS: { id: "all" | Lane; label: string }[] = [{ id: "all", label: "All" }, ...LANES.map((l) => ({ id: l.id, label: l.id === "use" ? "Use" : l.label }))];

/** A sandbox's flight record: what ran, what it reached, what changed and what it used, live while it runs. */
export function FlightRecorder({ sandbox }: { sandbox: Pick<Sandbox, "id" | "name" | "status"> }) {
  const flight = useSandboxFlight(sandbox.id);
  const { notify } = useActivity();
  const [filter, setFilter] = useState<"all" | Lane>("all");
  const [query, setQuery] = useState("");
  const record = flight.data;
  const events = record?.events ?? [];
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
  }, [events, filter, query]);

  const exportAs = async (format: "json" | "markdown") => {
    const ext = format === "json" ? "json" : "md";
    const path = await save({ title: `Export ${sandbox.name}'s flight record`, defaultPath: `${sandbox.name}-flight-record.${ext}`, filters: [{ name: format === "json" ? "JSON" : "Markdown", extensions: [ext] }] });
    if (!path) return;
    try {
      await sandboxApi.flightExport(sandbox.id, format, path);
      notify({ tone: "ok", title: `Saved ${sandbox.name}'s flight record`, description: path }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "The flight record wasn't saved", description: (e as { message: string }).message }, "failure");
    }
  };

  if (flight.isPending) return <SkeletonRows rows={4} label="Reading the flight record" />;
  if (flight.error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title="Couldn't read the flight record"
        actions={
          <Button size="sm" isPending={flight.isRefetching} onPress={() => void flight.refetch()}>
            Try Again
          </Button>
        }
      >
        {flight.error.message}
      </Banner>
    );
  }
  const recording: LampSpec = record?.recording
    ? { tone: "ok", label: "Recording", icon: CircleDot }
    : { tone: "idle", label: sandbox.status === "running" ? "Starting to record" : "Not recording: it isn't running", icon: CircleDashed };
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
          Export Markdown…
        </Button>
        <Button size="sm" icon={Braces} isDisabled={!events.length} onPress={() => void exportAs("json")}>
          Export JSON…
        </Button>
      </div>
      {!events.length ? (
        <EmptyState title="Nothing recorded yet">
          While {sandbox.name} runs, its flight recorder keeps the commands run in it, every request through its egress gateway, files changed in its writable folders, and its CPU and memory.
        </EmptyState>
      ) : (
        <>
          <Swimlanes events={events} summary={summary} />
          <Hosts summary={summary} />
          {record!.truncated && <p className="setting-hint">Only the newest 2,000 events show here. The exports have them all.</p>}
          <div className="flight-list-bar">
            <Segmented<"all" | Lane> label="Show" value={filter} onChange={setFilter} options={FILTERS} />
            <SearchFilter value={query} onChange={setQuery} label="Filter events" placeholder="Filter events…" />
          </div>
          {shown.length ? (
            <Events events={shown} label={`What happened in ${sandbox.name}, newest first`} />
          ) : (
            <p className="summary-empty">No events match.</p>
          )}
        </>
      )}
    </div>
  );
}
