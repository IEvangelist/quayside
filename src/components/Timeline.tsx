/**
 * The Timeline tab of an app or a container (Labs flag `change-timeline`, docs: app-details#timeline):
 * what happened, grouped by day and newest first. Each entry has a lamp, a title, who did it and
 * what it changed; failures say what changed just before them. Loaded on demand, so the startup
 * bundle pays nothing for it.
 */
import { useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ArrowRight,
  Bot,
  ChevronRight,
  Copy,
  Ellipsis,
  Eye,
  FileQuestionMark,
  FlaskConical,
  GitCompareArrows,
  Logs,
  Repeat,
  Server,
  Sparkles,
  Timeline as TimelineIcon,
  Trash,
  TriangleExclamationPoint,
  User,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { Button as AriaButton, Dialog, Heading, Link, Modal, ModalOverlay } from "react-aria-components";
import { useNavigate } from "react-router";
import { useActivity } from "../lib/activity";
import { openAssist, useAiOn, type AssistInput } from "../lib/ai";
import type { EngineErrorPayload, EngineKind } from "../lib/api";
import { compareHref } from "../lib/compare";
import { useActiveKind, useEngine } from "../lib/engine";
import { useFeatures, type Feature } from "../lib/features";
import { formatBytes } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import {
  actorHint,
  actorLabel,
  byDay,
  changedBefore,
  clock,
  entryLamp,
  gapLabel,
  isProblem,
  kindLabel,
  matches,
  shape,
  shortDigest,
  STATUS_KEY,
  timelineApi,
  timelineKey,
  took,
  useTimeline,
  useTimelineStatus,
  type LogWindow,
  type LoopRow,
  type TimelineActor,
  type TimelineEntry,
  type TimelineFilter,
  type TimelineRow,
  type TimelineSubject,
} from "../lib/timeline";
import { useUi } from "../lib/ui";
import { DiffView } from "./ai/DiffView";
import { NoResults } from "./NoResults";
import { Lamp } from "./status";
import { ActionMenu, Banner, Button, DialogBody, EmptyState, type MenuAction, SearchFilter, Segmented, SkeletonRows } from "./ui";

/** A container that's here now, so Logs Around This can read its logs. */
export interface LiveContainer {
  name: string;
  id: string;
}

export interface TimelineProps {
  subject: TimelineSubject;
  /** How the subject reads in sentences, when its name is an id (a dev container's). */
  label?: string;
  /** The app's compose file, so an edit to it since Quayside last read it shows. */
  file?: string | null;
  /** The containers here now, by name. */
  live: LiveContainer[];
  /** What Diagnose From Here sends for an entry, or null where it can't. */
  diagnose: (entry: TimelineEntry) => AssistInput | null;
}

/** Rows shown before the list virtualizes. */
const VIRTUAL_AT = 200;

/** The tab's body: the timeline while the flag is on, and what turning it on does while it's off. */
export function TimelinePanel(props: TimelineProps) {
  const t = useT();
  const { data } = useFeatures();
  const feature = data?.features.find((f) => f.id === "change-timeline");
  if (!data) return <SkeletonRows rows={4} label={t("timelinePanel.loading", "Loading the timeline")} />;
  if (!feature?.active) return <TimelineOff feature={feature} name={props.label ?? props.subject.name} />;
  return <TimelineOn {...props} />;
}

/** What the tab says while the flag is off, locked off, or can't run here. */
function TimelineOff({ feature, name }: { feature: Feature | undefined; name: string }) {
  const t = useT();
  const navigate = useNavigate();
  const locked = feature?.lock?.by === "policy" && feature.lock.rule !== "on";
  const unavailable = feature && !feature.available ? feature.reason : null;
  const title = locked ? t("timelinePanel.off.lockedTitle", "Your organization turned off the change timeline") : unavailable ? t("timelinePanel.off.unavailableTitle", "The change timeline can't run here") : t("timelinePanel.off.title", "The change timeline is off");
  return (
    <div className="summary timeline-off">
      <EmptyState
        art={<TimelineIcon size={22} aria-hidden="true" />}
        title={title}
        actions={
          !locked &&
          !unavailable && (
            <Button variant="primary" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=change-timeline")}>
              {t("timelinePanel.off.turnOn", "Turn On in Labs")}
            </Button>
          )
        }
      >
        {locked
          ? t("timelinePanel.off.locked", "Your organization's policy manages it, so it can't be turned on here.")
          : unavailable
            ? t("timelinePanel.off.unavailable", "{{reason}}.", { reason: unavailable })
            : t("timelinePanel.off.body", "Turned on, Quayside records what happens to {{name}} from then on: crashes and restarts, Apply Changes and what it recreated, image changes, Watch rebuilds and what agents do, each with who did it.", { name })}
      </EmptyState>
      <KeptNote />
    </div>
  );
}

/** While the flag is off: what Quayside still keeps from when it was on, with a way to delete it. */
function KeptNote() {
  const t = useT();
  const status = useTimelineStatus();
  const kept = status.data && status.data.bytes > 0 ? status.data : null;
  const remove = useDeleteAll();
  if (!kept) return null;
  return (
    <p className="timeline-kept">
      {t("timelinePanel.kept.body", { one: "Quayside still keeps {{size}} it recorded for {{count}} app or container while the timeline was on.", other: "Quayside still keeps {{size}} it recorded for {{count}} apps and containers while the timeline was on." }, { count: kept.files, size: formatBytes(kept.bytes) })}{" "}
      <Button size="sm" variant="quiet" icon={Trash} onPress={() => void remove()}>
        {t("timelinePanel.kept.delete", "Delete Recorded Changes…")}
      </Button>
    </p>
  );
}

/** Deletes everything the timeline kept, after asking. */
export function useDeleteAll() {
  const t = useT();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const client = useQueryClient();
  return async () => {
    const status = await timelineApi.status().catch(() => null);
    const size = status && status.bytes > 0 ? formatBytes(status.bytes) : null;
    const ok = await confirm({
      title: t("timelinePanel.deleteAll.title", "Delete recorded changes?"),
      body: size
        ? t("timelinePanel.deleteAll.bodySize", "Quayside deletes the {{size}} the change timeline recorded for every app and container. The apps and containers stay as they are.", { size })
        : t("timelinePanel.deleteAll.body", "Quayside deletes everything the change timeline recorded for every app and container. The apps and containers stay as they are."),
      confirmLabel: t("timelinePanel.deleteAll.confirm", "Delete Recorded Changes"),
    });
    if (!ok) return false;
    try {
      await timelineApi.clear();
      void client.invalidateQueries({ queryKey: STATUS_KEY });
      void client.invalidateQueries({ predicate: (q) => q.queryKey[1] === "timeline" });
      notify({ tone: "ok", title: t("timelinePanel.deleteAll.done", "Deleted the recorded changes") }, "info");
      return true;
    } catch (e) {
      notify({ tone: "danger", title: t("timelinePanel.deleteAll.failed", "Couldn't delete the recorded changes"), description: (e as EngineErrorPayload).message }, "failure");
      return false;
    }
  };
}

const filters = (t: Translate): { id: TimelineFilter; label: string }[] => [
  { id: "all", label: t("timelinePanel.filter.all", "All") },
  { id: "changes", label: t("timelinePanel.filter.changes", "Changes") },
  { id: "problems", label: t("timelinePanel.filter.problems", "Problems") },
];

function TimelineOn({ subject, label, file, live, diagnose }: TimelineProps) {
  const t = useT();
  const name = label ?? subject.name;
  const engine = useActiveKind();
  const query = useTimeline(engine, subject, file ?? null, true);
  const [filter, setFilter] = useState<TimelineFilter>("all");
  const [search, setSearch] = useState("");
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [logsFor, setLogsFor] = useState<{ entry: TimelineEntry; id: string } | null>(null);
  const [flash, setFlash] = useState<string | null>(null);
  const scroll = useRef<HTMLDivElement>(null);
  const { confirm } = useUi();
  const { notify } = useActivity();
  const client = useQueryClient();
  const { engines, active } = useEngine();
  const engineName = engines.find((e) => e.kind === active?.kind)?.displayName ?? t("timelinePanel.engineFallback", "The engine");

  const entries = useMemo(() => query.data?.pages.flatMap((p) => p.entries) ?? [], [query.data]);
  const periods = query.data?.pages[0]?.periods ?? [];
  const filtered = filter !== "all" || search.trim() !== "";
  // t: the search reads who and what in the window's language, and each day's heading is in it.
  const rows = useMemo(() => shape(entries.filter((e) => matches(e, filter, search)), filtered ? [] : periods), [entries, filter, search, filtered, periods, t]);
  const days = useMemo(() => byDay(rows), [rows, t]);
  const recording = periods.find((p) => p.to == null);

  // New entries arriving while the tab shows are announced once, politely, by count.
  const seen = useRef<number | null>(null);
  const [arrived, setArrived] = useState("");
  const newest = entries[0]?.at ?? 0;
  useEffect(() => {
    if (!query.data) return;
    if (seen.current !== null && newest > seen.current) {
      const count = entries.filter((e) => e.at > (seen.current ?? 0)).length;
      setArrived(t("timelinePanel.arrived", { one: "{{count}} new entry on the timeline", other: "{{count}} new entries on the timeline" }, { count }));
    }
    seen.current = Math.max(seen.current ?? 0, newest);
  }, [newest, query.data, t]); // eslint-disable-line react-hooks/exhaustive-deps

  const toggle = (key: string) =>
    setOpen((o) => {
      const next = new Set(o);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });

  const clearThis = async () => {
    const ok = await confirm({
      title: t("timelinePanel.clear.title", "Clear {{name}}'s timeline?", { name }),
      body: t("timelinePanel.clear.body", "Quayside deletes what it recorded for {{name}} so far. It keeps recording from now on.", { name }),
      confirmLabel: t("timelinePanel.clear.confirm", "Clear Timeline"),
    });
    if (!ok) return;
    try {
      await timelineApi.clear({ engine, subject });
      void client.invalidateQueries({ queryKey: timelineKey(engine, subject) });
    } catch (e) {
      notify({ tone: "danger", title: t("timelinePanel.clear.failed", "Couldn't clear {{name}}'s timeline", { name }), description: (e as EngineErrorPayload).message }, "failure");
    }
  };

  const target = (e: TimelineEntry) => logsTarget(e, live, t);

  const flat = useMemo(() => days.flatMap((d) => [{ key: `day-${d.key}`, day: d.day, row: null as TimelineRow | null }, ...d.rows.map((r) => ({ key: r.key, day: null as string | null, row: r }))]), [days]);
  const virtual = rows.length > VIRTUAL_AT;
  const virtualizer = useVirtualizer({
    count: virtual ? flat.length : 0,
    getScrollElement: () => scroll.current,
    estimateSize: (i) => (flat[i]?.day ? 40 : 52),
    overscan: 12,
    getItemKey: (i) => flat[i]?.key ?? i,
  });
  /** Opens a row and brings it into view, clearing the filters first if they hide it. */
  const [revealing, setRevealing] = useState<string | null>(null);
  const reveal = (key: string) => {
    setOpen((o) => new Set(o).add(key));
    setFlash(key);
    if (!flat.some((f) => f.key === key)) {
      setFilter("all");
      setSearch("");
    }
    setRevealing(key);
  };
  // Runs once the row is in the list, which is a render later when the filters had to clear.
  useEffect(() => {
    if (!revealing) return;
    const index = flat.findIndex((f) => f.key === revealing);
    if (index < 0) return;
    if (virtual) virtualizer.scrollToIndex(index, { align: "center" });
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        const el = document.getElementById(rowId(revealing));
        el?.scrollIntoView({ block: "center" });
        el?.querySelector<HTMLElement>(".timeline-title")?.focus();
        setRevealing(null);
      });
    });
    return () => cancelAnimationFrame(frame);
  }, [revealing, flat]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!flash) return;
    const t = window.setTimeout(() => setFlash(null), 2400);
    return () => window.clearTimeout(t);
  }, [flash]);
  // Each entry's row, once per load, so a problem can point at the change before it.
  const keyFor = useMemo(() => {
    const keys = new Map<TimelineEntry, string>();
    for (const r of shape(entries)) {
      if (r.kind === "entry") [r.entry, ...r.children].forEach((x) => keys.set(x, r.key));
      else if (r.kind === "loop") r.entries.forEach((x) => keys.set(x, r.key));
    }
    return (e: TimelineEntry) => keys.get(e) ?? null;
  }, [entries]);

  const row = (r: TimelineRow) => (
    <RowView
      row={r}
      subject={subject}
      engine={engine}
      engineName={engineName}
      entries={entries}
      keyFor={keyFor}
      open={open}
      flash={flash}
      onToggle={toggle}
      onLogs={(entry) => {
        const t = target(entry);
        if (t.id) setLogsFor({ entry, id: t.id });
      }}
      target={target}
      diagnose={diagnose}
      onReveal={reveal}
    />
  );

  if (query.isPending) return <SkeletonRows rows={5} label={t("timelinePanel.loading", "Loading the timeline")} />;
  if (query.isError) {
    return (
      <div className="summary">
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("timelinePanel.error.title", "Quayside couldn't read this timeline")}
          actions={
            <Button size="sm" onPress={() => void query.refetch()}>
              {t("timelinePanel.error.retry", "Try Again")}
            </Button>
          }
        >
          {(query.error as unknown as EngineErrorPayload).message}
        </Banner>
      </div>
    );
  }

  return (
    <div className="timeline">
      <div className="timeline-bar">
        <Segmented label={t("timelinePanel.filter.label", "Show")} value={filter} options={filters(t)} onChange={setFilter} />
        <SearchFilter label={t("timelinePanel.search.label", "Filter the timeline")} value={search} onChange={setSearch} placeholder={t("timelinePanel.search.placeholder", "Filter")} />
        <span className="toolbar-spacer" />
        {recording && (
          <span className="timeline-since">
            {t("timelinePanel.recordingSince", "Recording since {{date}}", { date: new Date(recording.from).toLocaleString(formatLocale(), { dateStyle: "medium", timeStyle: "short" }) })}
          </span>
        )}
        <Button size="sm" variant="quiet" icon={Trash} isDisabled={entries.length === 0} onPress={() => void clearThis()}>
          {t("timelinePanel.clear.button", "Clear…")}
        </Button>
      </div>
      <span className="visually-hidden" role="status" aria-live="polite">
        {arrived}
      </span>
      <div className="timeline-scroll" ref={scroll}>
        {entries.length === 0 ? (
          <EmptyState art={<TimelineIcon size={22} aria-hidden="true" />} title={t("timelinePanel.empty.title", "Nothing recorded yet")}>
            {recording
              ? t("timelinePanel.empty.since", "Quayside has recorded since {{date}}. When {{name}}'s containers start, stop or change, or someone applies changes, it shows here.", { date: new Date(recording.from).toLocaleString(formatLocale(), { dateStyle: "medium", timeStyle: "short" }), name })
              : t("timelinePanel.empty.body", "When {{name}}'s containers start, stop or change, or someone applies changes, it shows here.", { name })}
          </EmptyState>
        ) : rows.length === 0 ? (
          <NoResults
            query={search}
            what="entries"
            fact={search.trim() ? <T id="timelinePanel.noResults.query" message="No entries match “{{query}}”." values={{ query: <span className="no-results-query">{search.trim()}</span> }} /> : t("timelinePanel.noResults.filters", "No entries match these filters.")}
            onClear={() => {
              setSearch("");
              setFilter("all");
            }}
          >
            {filter === "changes" ? t("timelinePanel.noResults.changes", "Showing changes only.") : filter === "problems" ? t("timelinePanel.noResults.problems", "Showing problems only.") : undefined}
          </NoResults>
        ) : virtual ? (
          <div className="timeline-virtual" role="list" aria-label={t("timelinePanel.list.label", "What happened to {{name}}, newest first", { name })} style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((v) => {
              const item = flat[v.index];
              return (
                <div key={v.key} role="listitem" data-index={v.index} ref={virtualizer.measureElement} className="timeline-virtual-item" style={{ transform: `translateY(${v.start}px)` }}>
                  {item.day ? <h3 className="timeline-day">{item.day}</h3> : item.row && row(item.row)}
                </div>
              );
            })}
          </div>
        ) : (
          days.map((d) => (
            <section key={d.key} className="timeline-group" aria-labelledby={`timeline-day-${d.key}`}>
              <h3 className="timeline-day" id={`timeline-day-${d.key}`}>
                {d.day}
              </h3>
              <ol className="timeline-list" aria-labelledby={`timeline-day-${d.key}`}>
                {d.rows.map((r) => (
                  <li key={r.key} className="timeline-item">
                    {row(r)}
                  </li>
                ))}
              </ol>
            </section>
          ))
        )}
        {query.hasNextPage ? (
          <div className="timeline-more">
            <Button size="sm" isPending={query.isFetchingNextPage} onPress={() => void query.fetchNextPage()}>
              {t("timelinePanel.showOlder", "Show Older")}
            </Button>
          </div>
        ) : (
          entries.length > 0 && <p className="timeline-start">{startLine(periods, t)}</p>
        )}
      </div>
      {logsFor && <LogsAround engine={engine} entry={logsFor.entry} id={logsFor.id} onClose={() => setLogsFor(null)} />}
    </div>
  );
}

function startLine(periods: { from: number }[], t: Translate): string {
  const first = [...periods].sort((a, b) => a.from - b.from)[0];
  return first
    ? t("timelinePanel.start.since", "The timeline starts here: Quayside began recording {{date}}, and keeps 30 days.", { date: new Date(first.from).toLocaleString(formatLocale(), { dateStyle: "medium", timeStyle: "short" }) })
    : t("timelinePanel.start.body", "The timeline starts here. Quayside keeps 30 days.");
}

const rowId = (key: string) => `timeline-${key.replace(/[^\w-]/g, "_")}`;

/** Which container's logs Logs Around This reads, or why it can't. */
function logsTarget(e: TimelineEntry, live: LiveContainer[], t: Translate): { id: string | null; reason: string | null } {
  if (!e.container) return { id: null, reason: null };
  const now = live.find((c) => c.name === e.container);
  if (!now) return { id: null, reason: t("timelinePanel.logs.gone", "{{container}} isn't here now, so its logs went with it.", { container: e.container }) };
  if (e.containerId && !now.id.startsWith(e.containerId)) return { id: null, reason: t("timelinePanel.logs.replaced", "{{container}} was recreated since, so these logs went with the container it replaced.", { container: e.container }) };
  return { id: now.id, reason: null };
}

const ACTOR_ICONS: Record<TimelineActor["kind"], LucideIcon> = {
  you: User,
  watch: Eye,
  agent: Bot,
  assistant: Sparkles,
  engine: Server,
  outside: FileQuestionMark,
  unknown: FileQuestionMark,
};

function ActorChip({ by, engineName }: { by: TimelineActor; engineName: string }) {
  const Icon = ACTOR_ICONS[by.kind] ?? FileQuestionMark;
  return (
    <span className="timeline-by" data-actor={by.kind} title={actorHint(by, engineName)}>
      <Icon size={12} aria-hidden="true" />
      <T id="timelinePanel.by" message="{{#hidden}}By {{/hidden}}{{actor}}" values={{ hidden: (text) => <span className="visually-hidden">{text}</span>, actor: actorLabel(by) }} />
    </span>
  );
}

interface RowProps {
  row: TimelineRow;
  subject: TimelineSubject;
  engine: EngineKind;
  engineName: string;
  entries: TimelineEntry[];
  keyFor: (entry: TimelineEntry) => string | null;
  open: ReadonlySet<string>;
  flash: string | null;
  onToggle: (key: string) => void;
  onLogs: (entry: TimelineEntry) => void;
  target: (entry: TimelineEntry) => { id: string | null; reason: string | null };
  diagnose: (entry: TimelineEntry) => AssistInput | null;
  onReveal: (key: string) => void;
}

function RowView(props: RowProps) {
  const t = useT();
  const { row } = props;
  if (row.kind === "gap") {
    const when = (ms: number) => new Date(ms).toLocaleString(formatLocale(), { dateStyle: "medium", timeStyle: "short" });
    return (
      <p className="timeline-gap">
        {t("timelinePanel.gap", "Not recording from {{from}} to {{to}}", { from: when(row.from), to: when(row.to) })}
      </p>
    );
  }
  if (row.kind === "loop") return <LoopView {...props} row={row} />;
  return <EntryView {...props} entry={row.entry} rowKey={row.key} caused={row.children} />;
}

/** "4 min after Applied changes": the change that came just before a problem, as a way to it. */
function BeforeLink({ at, entries, keyFor, onReveal }: { at: number; entries: TimelineEntry[]; keyFor: (entry: TimelineEntry) => string | null; onReveal: (key: string) => void }) {
  const t = useT();
  const before = changedBefore({ at }, entries);
  if (!before) return null;
  const key = keyFor(before);
  return (
    <AriaButton className="timeline-before" onPress={() => key && onReveal(key)}>
      <span>
        {t("timelinePanel.before", "{{gap}} after {{change}}", { gap: gapLabel(at - before.at), change: before.title })}
      </span>
      <span className="subtle"> · {actorLabel(before.by)}</span>
    </AriaButton>
  );
}

function EntryView({ entry: e, rowKey, caused, subject, engineName, entries, keyFor, open, flash, onToggle, onLogs, target, diagnose, onReveal }: RowProps & { entry: TimelineEntry; rowKey: string; caused: TimelineEntry[] }) {
  const t = useT();
  const lamp = entryLamp(e);
  const detailId = useId();
  const isOpen = open.has(rowKey);
  const aiOn = useAiOn();
  const { notify } = useActivity();
  const logs = target(e);
  const assist = aiOn ? diagnose(e) : null;
  const navigate = useNavigate();
  const showService = subject.kind === "app" && (e.service || e.container);
  const actions: MenuAction[] = [
    ...(e.container ? [{ id: "logs", label: t("timelinePanel.entry.logs", "Logs Around This"), icon: Logs, disabled: !logs.id }] : []),
    ...(assist ? [{ id: "diagnose", label: t("timelinePanel.entry.diagnose", "Diagnose From Here"), icon: Sparkles }] : []),
    ...(e.detail?.images?.length ? [{ id: "compare", label: t("timelinePanel.entry.compareImages", "Compare Images"), icon: GitCompareArrows }] : []),
    { id: "copy", label: t("timelinePanel.entry.copy", "Copy Entry"), icon: Copy, separatorBefore: true },
  ];
  const run = (id: string) => {
    if (id === "logs") onLogs(e);
    if (id === "diagnose" && assist) openAssist({ label: t("timelinePanel.entry.diagnose", "Diagnose From Here"), subject: e.container ?? subject.name, input: () => assist });
    if (id === "compare" && e.detail?.images?.[0]) navigate(compareLink(e.detail.images[0].from, e.detail.images[0].to));
    if (id === "copy") void navigator.clipboard.writeText(copyText(t, e)).then(() => notify({ tone: "ok", title: t("timelinePanel.entry.copied", "Copied the entry") }, "info"));
  };
  return (
    <div className="timeline-entry" id={rowId(rowKey)} data-tone={lamp.tone} data-open={isOpen || undefined} data-flash={flash === rowKey || undefined}>
      <time className="timeline-time mono" dateTime={new Date(e.at).toISOString()} title={new Date(e.at).toLocaleString(formatLocale())}>
        {clock(e.at)}
      </time>
      <span className="timeline-lamp">
        <Lamp spec={lamp} hideLabel />
      </span>
      <div className="timeline-main">
        <AriaButton className="timeline-title" aria-expanded={isOpen} aria-controls={isOpen ? detailId : undefined} onPress={() => onToggle(rowKey)}>
          <ChevronRight size={14} className="timeline-chevron" aria-hidden="true" />
          {showService ? (
            <T
              id="timelinePanel.titleOn"
              message="{{#title}}{{text}}{{/title}}{{#service}}{{#hidden}} on {{/hidden}}{{name}}{{/service}}"
              values={{ title: (text) => <span className="timeline-title-text">{text}</span>, text: e.title, service: (text) => <span className="timeline-service mono" translate="no">{text}</span>, hidden: (text) => <span className="visually-hidden">{text}</span>, name: e.service ?? e.container ?? "" }}
            />
          ) : (
            <span className="timeline-title-text">{e.title}</span>
          )}
        </AriaButton>
        <p className="timeline-meta">
          <ActorChip by={e.by} engineName={engineName} />
          <span className="timeline-kind">{kindLabel(e)}</span>
          {e.tookMs != null && e.tookMs >= 1000 && <span className="timeline-took">{took(e.tookMs)}</span>}
          {caused.length > 0 && <span className="timeline-took">{t("timelinePanel.entry.engineEvents", { one: "{{count}} engine event", other: "{{count}} engine events" }, { count: caused.length })}</span>}
          {isProblem(e) && <BeforeLink at={e.at} entries={entries} keyFor={keyFor} onReveal={onReveal} />}
        </p>
        {isOpen && (
          <div className="timeline-detail" id={detailId}>
            <EntryDetail entry={e} caused={caused} engineName={engineName} />
            <div className="timeline-actions">
              {e.container && (
                <Button size="sm" icon={Logs} isDisabled={!logs.id} onPress={() => onLogs(e)}>
                  {t("timelinePanel.entry.logs", "Logs Around This")}
                </Button>
              )}
              {assist && (
                <Button size="sm" variant="quiet" icon={Sparkles} onPress={() => run("diagnose")}>
                  {t("timelinePanel.entry.diagnose", "Diagnose From Here")}
                </Button>
              )}
              {logs.reason && <span className="timeline-reason">{logs.reason}</span>}
            </div>
          </div>
        )}
      </div>
      <ActionMenu label={t("timelinePanel.entry.actions", "Actions for {{title}} at {{time}}", { title: e.title, time: clock(e.at) })} actions={actions} onAction={run} trigger={<AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("timelinePanel.entry.moreActions", "More actions for {{title}} at {{time}}", { title: e.title, time: clock(e.at) })}><Ellipsis size={16} aria-hidden="true" /></AriaButton>} />
    </div>
  );
}

/** A crash loop, folded: how many times, over how long, and the runs inside it when opened. */
function LoopView({ row, subject, engineName, entries, keyFor, open, flash, onToggle, onReveal, onLogs, target }: RowProps & { row: LoopRow }) {
  const t = useT();
  const detailId = useId();
  const isOpen = open.has(row.key);
  const newest = row.entries.find((x) => x.kind === "die") ?? row.entries[0];
  const logs = target(newest);
  return (
    <div className="timeline-entry" id={rowId(row.key)} data-tone="danger" data-open={isOpen || undefined} data-flash={flash === row.key || undefined}>
      <time className="timeline-time mono" dateTime={new Date(row.at).toISOString()} title={new Date(row.at).toLocaleString(formatLocale())}>
        {clock(row.at)}
      </time>
      <span className="timeline-lamp">
        <Lamp spec={{ tone: "danger", label: t("timelinePanel.loop.lamp", "Crash loop"), icon: Repeat }} hideLabel />
      </span>
      <div className="timeline-main">
        <AriaButton className="timeline-title" aria-expanded={isOpen} aria-controls={isOpen ? detailId : undefined} onPress={() => onToggle(row.key)}>
          <ChevronRight size={14} className="timeline-chevron" aria-hidden="true" />
          {subject.kind === "app" ? (
            <T
              id="timelinePanel.loop.titleOn"
              message={{
                one: "{{#title}}Crashed and restarted {{count}} time{{/title}}{{#service}}{{#hidden}} on {{/hidden}}{{name}}{{/service}}",
                other: "{{#title}}Crashed and restarted {{count}} times{{/title}}{{#service}}{{#hidden}} on {{/hidden}}{{name}}{{/service}}",
              }}
              values={{ title: (text) => <span className="timeline-title-text">{text}</span>, count: row.crashes, service: (text) => <span className="timeline-service mono" translate="no">{text}</span>, hidden: (text) => <span className="visually-hidden">{text}</span>, name: row.service ?? row.container }}
            />
          ) : (
            <span className="timeline-title-text">{t("timelinePanel.loop.title", { one: "Crashed and restarted {{count}} time", other: "Crashed and restarted {{count}} times" }, { count: row.crashes })}</span>
          )}
        </AriaButton>
        <p className="timeline-meta">
          <ActorChip by={{ kind: "engine" }} engineName={engineName} />
          <span className="timeline-kind">
            {t("timelinePanel.loop.since", "Since {{time}}, over {{duration}}", { time: clock(row.from), duration: gapLabel(row.at - row.from) })}
          </span>
          <BeforeLink at={row.from} entries={entries} keyFor={keyFor} onReveal={onReveal} />
        </p>
        {isOpen && (
          <div className="timeline-detail" id={detailId}>
            <Caused entries={row.entries} label={t("timelinePanel.loop.runs", "Each crash and restart, newest first")} />
            <div className="timeline-actions">
              <Button size="sm" icon={Logs} isDisabled={!logs.id} onPress={() => onLogs(newest)}>
                {t("timelinePanel.loop.logs", "Logs Around the Last Crash")}
              </Button>
              {logs.reason && <span className="timeline-reason">{logs.reason}</span>}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

/** Engine events an action set off, or a loop's runs: one compact line each. */
function Caused({ entries, label }: { entries: TimelineEntry[]; label: string }) {
  return (
    <div className="timeline-caused">
      <p className="timeline-detail-label">{label}</p>
      <ul className="timeline-caused-list">
        {entries.map((c, i) => (
          <li key={`${c.at}-${i}`}>
            <time className="mono subtle" dateTime={new Date(c.at).toISOString()}>
              {clock(c.at)}
            </time>
            <Lamp spec={entryLamp(c)} hideLabel size={12} />
            {c.container && (
              <span className="mono" translate="no">
                {c.container}
              </span>
            )}
            <span>{c.title}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </>
  );
}

const compareLink = (from: string, to: string) => compareHref({ kind: "local", ref: from }, { kind: "local", ref: to });

/** Everything an entry recorded, in the order someone reads it. */
function EntryDetail({ entry: e, caused, engineName }: { entry: TimelineEntry; caused: TimelineEntry[]; engineName: string }) {
  const t = useT();
  const d = e.detail ?? {};
  const changed = (d.services ?? []).filter((s) => s.change !== "other");
  return (
    <>
      <dl className="timeline-facts">
        <Fact label={t("timelinePanel.detail.when", "When")}>{new Date(e.at).toLocaleString(formatLocale(), { dateStyle: "full", timeStyle: "medium" })}</Fact>
        <Fact label={t("timelinePanel.detail.who", "Who")}>{actorHint(e.by, engineName)}</Fact>
        {e.container && (
          <Fact label={t("timelinePanel.detail.container", "Container")}>
            <span className="mono" translate="no">
              {e.container}
              {e.containerId && <span className="subtle"> {e.containerId}</span>}
            </span>
          </Fact>
        )}
        {d.exitCode != null && <Fact label={t("timelinePanel.detail.exitCode", "Exit code")}>{d.exitCode}</Fact>}
        {d.oldName && (
          <Fact label={t("timelinePanel.detail.oldName", "Was named")}>
            <span className="mono">{d.oldName}</span>
          </Fact>
        )}
        {d.image && (
          <Fact label={t("timelinePanel.detail.image", "Image")}>
            <span className="mono">{d.image}</span>
          </Fact>
        )}
        {e.tookMs != null && <Fact label={t("timelinePanel.detail.took", "Took")}>{took(e.tookMs)}</Fact>}
        {d.tool && (
          <Fact label={t("timelinePanel.detail.tool", "Through")}>
            <span className="mono">{d.tool}</span>
          </Fact>
        )}
        {d.files && d.files.length > 0 && (
          <Fact label={t("timelinePanel.detail.files", "Because of")}>
            <span className="mono">{d.files.join(", ")}</span>
          </Fact>
        )}
        {d.kept != null && d.kept > 0 && <Fact label={t("timelinePanel.detail.unchanged", "Unchanged")}>{t("timelinePanel.detail.unchangedCount", { one: "{{count}} container", other: "{{count}} containers" }, { count: d.kept })}</Fact>}
      </dl>
      {d.error && <pre className="timeline-error mono">{d.error}</pre>}
      {changed.length > 0 && (
        <div>
          <p className="timeline-detail-label">{t("timelinePanel.detail.changes", "What it did")}</p>
          <ul className="timeline-changes">
            {changed.map((s, i) => (
              <li key={`${s.container}-${i}`}>
                <span className="mono" translate="no">
                  {s.container}
                </span>{" "}
                {s.change}
                {s.why && <span className="subtle"> {t("timelinePanel.detail.because", "because {{why}}", { why: s.why })}</span>}
              </li>
            ))}
            {(d.scaled ?? []).map((s) => (
              <li key={`scale-${s.service}`}>
                <T id="timelinePanel.detail.scaled" message="{{service}} scaled from {{from}} to {{to}}" values={{ service: <span className="mono" translate="no">{s.service}</span>, from: s.from, to: s.to }} />
              </li>
            ))}
          </ul>
        </div>
      )}
      {(d.images ?? []).map((img, i) => (
        <div key={`${img.from}-${i}`} className="timeline-image">
          <p className="timeline-detail-label">
            {img.container ? (
              <T id="timelinePanel.detail.imageMoved" message="{{container}} moved to a new {{reference}}" values={{ container: <span className="mono" translate="no">{img.container}</span>, reference: <span className="mono">{img.reference}</span> }} />
            ) : (
              <T id="timelinePanel.detail.imageNew" message="New {{reference}}" values={{ reference: <span className="mono">{img.reference}</span> }} />
            )}
          </p>
          <p className="timeline-digests mono">
            <span title={img.from}>{shortDigest(img.from)}</span>
            <ArrowRight size={12} aria-label={t("timelinePanel.detail.to", "to")} className="timeline-arrow" />
            <span title={img.to}>{shortDigest(img.to)}</span>
            <Link className="link timeline-compare" href={compareLink(img.from, img.to)}>
              <GitCompareArrows size={14} aria-hidden="true" />
              <T id="timelinePanel.detail.compareLabel" message="Compare {{#more}}the old and new {{reference}}{{/more}}" values={{ more: (rest) => <span className="visually-hidden">{rest}</span>, reference: img.reference }} />
            </Link>
          </p>
        </div>
      ))}
      {d.settings && d.settings.length > 0 && (
        <table className="timeline-settings">
          <caption className="timeline-detail-label">{t("timelinePanel.settings.caption", "Settings it changed")}</caption>
          <thead>
            <tr>
              <th scope="col">{t("timelinePanel.settings.setting", "Setting")}</th>
              <th scope="col">{t("timelinePanel.settings.before", "Before")}</th>
              <th scope="col">{t("timelinePanel.settings.after", "After")}</th>
            </tr>
          </thead>
          <tbody>
            {d.settings.map((s) => (
              <tr key={s.setting}>
                <th scope="row">{s.setting}</th>
                <td className="mono">{s.from ?? <span className="subtle">{t("timelinePanel.settings.none", "None")}</span>}</td>
                <td className="mono">{s.to ?? <span className="subtle">{t("timelinePanel.settings.none", "None")}</span>}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {d.diff && d.diff.length > 0 && (
        <div className="timeline-diff">
          <DiffView file={d.file ?? "compose.yaml"} diff={d.diff} />
          {d.diffCut ? <p className="subtle">{t("timelinePanel.detail.diffCut", { one: "{{count}} more line left out.", other: "{{count}} more lines left out." }, { count: d.diffCut })}</p> : null}
        </div>
      )}
      {d.masked && <p className="subtle">{t("timelinePanel.detail.masked", "Only values Quayside masks changed, such as environment values, so there's nothing to show.")}</p>}
      {d.hash && !d.diff?.length && !d.masked && d.hash.from && (
        <p className="subtle mono">
          {d.hash.from}
          <ArrowRight size={12} aria-label={t("timelinePanel.detail.to", "to")} className="timeline-arrow" />
          {d.hash.to}
        </p>
      )}
      {caused.length > 0 && <Caused entries={caused} label={t("timelinePanel.detail.reported", "What the engine reported")} />}
    </>
  );
}

function copyText(t: Translate, e: TimelineEntry): string {
  const place = e.service ?? e.container;
  const line = t(
    "timelinePanel.copy.line",
    { place: "{{time}}  {{place}}: {{title}} ({{who}})", other: "{{time}}  {{title}} ({{who}})" },
    { select: place ? "place" : "other", time: new Date(e.at).toLocaleString(formatLocale()), place: place ?? "", title: e.title, who: actorLabel(e.by) },
  );
  return e.detail?.error ? `${line}\n${e.detail.error}` : line;
}

/** Logs Around This: the container's lines a minute either side of the entry, with the moment marked. */
function LogsAround({ engine, entry, id, onClose }: { engine: EngineKind; entry: TimelineEntry; id: string; onClose: () => void }) {
  const t = useT();
  const [state, setState] = useState<{ window?: LogWindow; error?: string }>({});
  const navigate = useNavigate();
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let live = true;
    timelineApi.logs(engine, id, entry.at).then(
      (window) => live && setState({ window }),
      (e: EngineErrorPayload) => live && setState({ error: e.message }),
    );
    return () => {
      live = false;
    };
  }, [engine, id, entry.at]);
  const lines = state.window?.lines ?? [];
  const moment = lines.findIndex((l) => (l.at ?? 0) >= entry.at);
  const items = useMemo(() => {
    const out: ({ kind: "line"; text: string; at: number | null; stderr: boolean } | { kind: "moment" })[] = lines.map((l) => ({ kind: "line" as const, ...l }));
    out.splice(moment < 0 ? out.length : moment, 0, { kind: "moment" });
    return out;
  }, [lines, moment]);
  const virtualizer = useVirtualizer({ count: items.length, getScrollElement: () => list.current, estimateSize: () => 20, overscan: 20 });
  useEffect(() => {
    if (state.window) virtualizer.scrollToIndex(moment < 0 ? items.length - 1 : moment, { align: "center" });
  }, [state.window]); // eslint-disable-line react-hooks/exhaustive-deps
  const { notify } = useActivity();
  const copy = () =>
    void navigator.clipboard.writeText(lines.map((l) => `${l.at ? clock(l.at) : ""} ${l.text}`.trim()).join("\n")).then(() => notify({ tone: "ok", title: t("timelinePanel.logs.copied", { one: "Copied {{count}} log line", other: "Copied {{count}} log lines" }, { count: lines.length }) }, "info"));
  return (
    <ModalOverlay className="modal-overlay" isOpen isDismissable onOpenChange={(o) => !o && onClose()}>
      <Modal className="modal modal-full">
        <Dialog className="dialog timeline-logs-dialog">
          {({ close }) => (
            <>
              <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {t("timelinePanel.logs.title", "Logs around {{time}}", { time: clock(entry.at) })}
              </Heading>
              <p className="timeline-logs-what subtle">
                <T id="timelinePanel.logs.what" message="{{container}}, from a minute before this entry to a minute after it" values={{ container: <span className="mono" translate="no">{entry.container}</span> }} />
              </p>
              </div>
              <DialogBody className="timeline-logs-body">
                {state.error ? (
                  <Banner tone="danger" icon={TriangleExclamationPoint} title={t("timelinePanel.logs.error", "Quayside couldn't read those logs")}>
                    {state.error}
                  </Banner>
                ) : !state.window ? (
                  <SkeletonRows rows={6} label={t("timelinePanel.logs.loading", "Reading the logs")} />
                ) : lines.length === 0 ? (
                  <p className="summary-empty" role="status">
                    {t("timelinePanel.logs.empty", "{{container}} wrote nothing in those two minutes.", { container: entry.container ?? "" })}
                  </p>
                ) : (
                  <div className="timeline-logs" ref={list} tabIndex={0} role="log" aria-label={t("timelinePanel.logs.label", "Logs of {{container}} around {{time}}", { container: entry.container ?? "", time: clock(entry.at) })}>
                    <div className="timeline-logs-inner" style={{ height: virtualizer.getTotalSize() }}>
                      {virtualizer.getVirtualItems().map((v) => {
                        const item = items[v.index];
                        return (
                          <div key={v.key} ref={virtualizer.measureElement} className="timeline-log-line mono" data-index={v.index} data-moment={item.kind === "moment" || undefined} data-stderr={(item.kind === "line" && item.stderr) || undefined} style={{ transform: `translateY(${v.start}px)` }}>
                            {item.kind === "moment" ? (
                              <span>
                                {clock(entry.at)} · {entry.title}
                              </span>
                            ) : (
                              <>
                                <span className="timeline-log-time">{item.at ? clock(item.at) : ""}</span> <span translate="no">{item.text}</span>
                              </>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  </div>
                )}
                {state.window && state.window.cut > 0 && <p className="subtle">{t("timelinePanel.logs.cut", { one: "{{count}} line further from the moment left out.", other: "{{count}} lines further from the moment left out." }, { count: state.window.cut })}</p>}
              </DialogBody>
              <div className="dialog-actions">
                <Button icon={Copy} isDisabled={lines.length === 0} onPress={copy}>
                  {t("timelinePanel.logs.copy", "Copy")}
                </Button>
                <Button
                  icon={Logs}
                  onPress={() => {
                    close();
                    navigate(`/containers/${encodeURIComponent(id)}?tab=logs`);
                  }}
                >
                  {t("timelinePanel.logs.open", "Open Logs Tab")}
                </Button>
                <Button variant="primary" autoFocus onPress={close}>
                  {t("timelinePanel.logs.close", "Close")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
