import { NoResults } from "./NoResults";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, Clock, Copy, Eraser, WrapText } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Switch, ToggleButton } from "react-aria-components";
import { api, type ContainerState, type LogLine } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useMenuResolver } from "../lib/contextMenu";
import { useActiveKind } from "../lib/engine";
import { formatCount } from "../lib/format";
import { usePreferences } from "../lib/preferences";
import { Button, SearchFilter } from "./ui";

const INITIAL_TAIL = 1_000;

const timeFormat = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit", fractionalSecondDigits: 3, hour12: false });

function formatLogTime(ts: string | null) {
  if (!ts) return "";
  const d = new Date(ts);
  return Number.isNaN(d.getTime()) ? ts : timeFormat.format(d);
}

type StreamState = "connecting" | "live" | "ended" | "error";

/** Sortable key for RFC 3339 timestamps whose fractional seconds vary in length. */
function timeKey(ts: string | null): string {
  if (!ts) return "";
  const fraction = /\.(\d+)/.exec(ts)?.[1] ?? "";
  return `${ts.slice(0, 19)}.${fraction.padEnd(9, "0")}`;
}

/**
 * stdout and stderr arrive on separate pipes, so a batch can interleave out of order.
 * Re-sort only the recent window by the engine's timestamps; older lines are already settled.
 */
export function mergeLogLines(existing: LogLine[], batch: LogLine[], max: number): LogLine[] {
  const merged = existing.concat(batch);
  const window = Math.min(merged.length, batch.length + 2_000);
  const settled = merged.slice(0, merged.length - window);
  const recent = merged.slice(merged.length - window).sort((a, b) => {
    const x = timeKey(a.timestamp);
    const y = timeKey(b.timestamp);
    return x < y ? -1 : x > y ? 1 : 0;
  });
  const out = settled.concat(recent);
  return out.length > max ? out.slice(out.length - max) : out;
}

function Highlight({ text, query }: { text: string; query: string }) {
  if (!query) return <>{text}</>;
  const lower = text.toLowerCase();
  const q = query.toLowerCase();
  const parts: React.ReactNode[] = [];
  let from = 0;
  let index = lower.indexOf(q);
  while (index !== -1 && parts.length < 50) {
    parts.push(text.slice(from, index));
    parts.push(
      <mark key={index} className="log-match">
        {text.slice(index, index + q.length)}
      </mark>,
    );
    from = index + q.length;
    index = lower.indexOf(q, from);
  }
  parts.push(text.slice(from));
  return <>{parts}</>;
}

function InlineSwitch({ label, isSelected, onChange }: { label: string; isSelected: boolean; onChange: (v: boolean) => void }) {
  return (
    <Switch className="switch" isSelected={isSelected} onChange={onChange} style={{ minHeight: 0, gap: "var(--s2)" }}>
      <span className="switch-track" aria-hidden="true">
        <span className="switch-thumb" />
      </span>
      <span style={{ fontSize: "var(--text-sm)" }}>{label}</span>
    </Switch>
  );
}

export function LogViewer({ containerId, containerName, state }: { containerId: string; containerName: string; state: ContainerState }) {
  const engine = useActiveKind();
  const { preferences, update } = usePreferences();
  const { notify } = useActivity();
  const [lines, setLines] = useState<LogLine[]>([]);
  const [stream, setStream] = useState<StreamState>("connecting");
  const [streamError, setStreamError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [follow, setFollow] = useState(true);
  const [session, setSession] = useState(0);
  const buffer = useRef<LogLine[]>([]);
  /** Lines that rolled out of the window since the view started or was cleared. */
  const [trimmed, setTrimmed] = useState(0);
  const maxLines = preferences.logMaxLines;
  const maxRef = useRef(maxLines);
  maxRef.current = maxLines;
  const scroller = useRef<HTMLDivElement>(null);
  const isRunning = state === "running" || state === "restarting";

  useEffect(() => {
    const jobId = crypto.randomUUID();
    let disposed = false;
    setStream("connecting");
    setStreamError(null);
    const tail = session === 0 ? INITIAL_TAIL : 0;
    // Streams only deliver batches when there's output, so a quiet container would look stuck.
    const settle = window.setTimeout(() => !disposed && setStream((s) => (s === "connecting" ? "live" : s)), 1500);
    api
      .followLogs(engine, containerId, tail, jobId, (batch) => {
        if (disposed) return;
        setStream("live");
        const before = buffer.current.length + batch.length;
        buffer.current = mergeLogLines(buffer.current, batch, maxRef.current);
        if (before > buffer.current.length) setTrimmed((n) => n + before - buffer.current.length);
        setLines(buffer.current);
      })
      .then(() => !disposed && setStream("ended"))
      .catch((e: { message: string }) => {
        if (disposed) return;
        setStream("error");
        setStreamError(e.message);
      });
    return () => {
      disposed = true;
      window.clearTimeout(settle);
      void api.cancelJob(jobId);
    };
  }, [engine, containerId, session]);

  // When a stopped container starts again, pick the stream back up without duplicating history.
  useEffect(() => {
    if (isRunning && (stream === "ended" || stream === "error")) setSession((n) => n + 1);
  }, [isRunning, stream]);

  const filtered = useMemo(() => (query ? lines.filter((l) => l.text.toLowerCase().includes(query.toLowerCase())) : lines), [lines, query]);

  const virtualizer = useVirtualizer({
    count: filtered.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 20,
    overscan: 24,
    measureElement: preferences.logWrap ? (el) => el.getBoundingClientRect().height : undefined,
  });

  useEffect(() => {
    if (follow && filtered.length > 0) virtualizer.scrollToIndex(filtered.length - 1, { align: "end" });
  }, [filtered.length, follow, virtualizer]);

  // Lowering the cap applies to what's already on screen, not just to new lines.
  useEffect(() => {
    if (buffer.current.length <= maxLines) return;
    const extra = buffer.current.length - maxLines;
    buffer.current = buffer.current.slice(extra);
    setTrimmed((n) => n + extra);
    setLines(buffer.current);
  }, [maxLines]);

  const [atTop, setAtTop] = useState(false);
  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
    if (atBottom !== follow) setFollow(atBottom);
    setAtTop(el.scrollTop < 8 && el.scrollHeight > el.clientHeight);
  };

  const copyLines = async (list: LogLine[], what: string) => {
    await navigator.clipboard.writeText(list.map((l) => (preferences.logTimestamps && l.timestamp ? `${l.timestamp} ${l.text}` : l.text)).join("\n"));
    notify({ tone: "ok", title: `Copied ${what}` }, "info");
  };
  const logMenu = useMenuResolver((target) => {
    const index = Number(target.closest(".log-line")?.getAttribute("data-index"));
    const line = Number.isNaN(index) ? undefined : filtered[index];
    return {
      label: "Logs",
      actions: [
        ...(line ? [{ id: "line", label: "Copy Line", icon: Copy }] : []),
        { id: "all", label: query ? `Copy ${formatCount(filtered.length)} Matching Lines` : "Copy All Lines", icon: Copy, disabled: filtered.length === 0 },
        { id: "follow", label: follow ? "Stop Following" : "Follow Latest", icon: ArrowDown, separatorBefore: true },
        { id: "time", label: preferences.logTimestamps ? "Hide Timestamps" : "Show Timestamps", icon: Clock },
        { id: "wrap", label: preferences.logWrap ? "Don't Wrap Lines" : "Wrap Lines", icon: WrapText },
        { id: "clear", label: "Clear", icon: Eraser, separatorBefore: true, disabled: lines.length === 0 },
      ],
      onAction: (id) => {
        if (id === "line" && line) void copyLines([line], "log line");
        else if (id === "all") void copyLines(filtered, `${formatCount(filtered.length)} log lines`);
        else if (id === "follow") setFollow(!follow);
        else if (id === "time") update({ logTimestamps: !preferences.logTimestamps });
        else if (id === "wrap") update({ logWrap: !preferences.logWrap });
        else if (id === "clear") {
          buffer.current = [];
          setTrimmed(0);
          setLines([]);
        }
      },
    };
  });

  const status =
    stream === "connecting"
      ? "Connecting…"
      : stream === "live"
        ? follow
          ? "Following"
          : "Paused while you scroll"
        : stream === "ended"
          ? isRunning
            ? "Reconnecting…"
            : "Stream ended. Logs resume when the container starts."
          : `Logs unavailable: ${streamError}`;

  return (
    <div className="logs" data-wrap={preferences.logWrap} ref={logMenu}>
      <div className="logs-toolbar">
        <SearchFilter label={`Search logs for ${containerName}`} value={query} onChange={setQuery} placeholder="Search logs…" />
        <InlineSwitch label="Timestamps" isSelected={preferences.logTimestamps} onChange={(v) => update({ logTimestamps: v })} />
        <InlineSwitch label="Wrap Lines" isSelected={preferences.logWrap} onChange={(v) => update({ logWrap: v })} />
        <span className="toolbar-spacer" />
        <ToggleButton className="btn btn-sm" isSelected={follow} onChange={setFollow}>
          Follow
        </ToggleButton>
        <Button
          size="sm"
          variant="quiet"
          icon={Copy}
          isDisabled={filtered.length === 0}
          onPress={() => copyLines(filtered, `${formatCount(filtered.length)} log lines`)}
        >
          Copy
        </Button>
        <Button
          size="sm"
          variant="quiet"
          icon={Eraser}
          isDisabled={lines.length === 0}
          onPress={() => {
            buffer.current = [];
            setTrimmed(0);
            setLines([]);
          }}
        >
          Clear
        </Button>
      </div>
      <div className="logs-body">
      <div
        ref={scroller}
        className="logs-scroller"
        onScroll={onScroll}
        tabIndex={0}
        role="log"
        aria-label={`Logs for ${containerName}`}
        aria-live="off"
      >
        {filtered.length === 0 ? (
          query ? (
            <div className="logs-no-results">
              <NoResults what="lines" query={query} onClear={() => setQuery("")} clearLabel="Clear Search" />
            </div>
          ) : (
            <p className="palette-empty" style={{ fontFamily: "var(--font-ui)" }}>
              {stream === "connecting" ? "Loading logs…" : "This container hasn't written any logs yet."}
            </p>
          )
        ) : (
          <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
            {virtualizer.getVirtualItems().map((item) => {
              const line = filtered[item.index];
              return (
                <div
                  key={item.key}
                  ref={preferences.logWrap ? virtualizer.measureElement : undefined}
                  data-index={item.index}
                  className="log-line"
                  data-stream={line.stream}
                  style={{ position: "absolute", top: 0, left: 0, right: preferences.logWrap ? 0 : undefined, transform: `translateY(${item.start}px)` }}
                >
                  {preferences.logTimestamps && <span className="log-time">{formatLogTime(line.timestamp)}</span>}
                  <span className="log-text">
                    <Highlight text={line.text} query={query} />
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </div>
        {trimmed > 0 && atTop && !query && (
          <p className="logs-trimmed" role="status">
            {formatCount(trimmed)} earlier {trimmed === 1 ? "line" : "lines"} trimmed · keeping the newest {formatCount(maxLines)}
          </p>
        )}
        {!follow && filtered.length > 0 && (
          <Button className="logs-jump" size="sm" variant="primary" icon={ArrowDown} onPress={() => setFollow(true)}>
            Jump to Latest
          </Button>
        )}
      </div>
      <div className="logs-foot" role="status">
        <span className="num">
          {query ? `${formatCount(filtered.length)} of ${formatCount(lines.length)} lines` : `${formatCount(lines.length)} lines`}
          {trimmed > 0 && ` · ${formatCount(trimmed)} earlier trimmed`}
        </span>
        <span>{status}</span>
      </div>
    </div>
  );
}
