import { useQueryClient } from "@tanstack/react-query";
import {
  Activity,
  Box,
  CalendarClock,
  Copy,
  Ellipsis,
  Eraser,
  ExternalLink,
  FlaskConical,
  FolderOpen,
  Hand,
  LockKeyhole,
  Pause,
  Pin,
  ScrollText,
  Server,
  TestTubeDiagonal,
  Timer,
  Trash,
  TriangleExclamationPoint,
  Unplug,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Cell, Link, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { CopyButton, DetailHeader, Fact, Facts, MetaItem } from "../components/DetailLayout";
import { ClientHostList } from "../components/DockerClients";
import { ListStates } from "../components/ListStates";
import { Logs } from "../components/LogViewer";
import { PageHeading } from "../components/PageHeading";
import { RefreshButton } from "../components/RefreshButton";
import { Lamp, type LampSpec } from "../components/status";
import { StablePortDialog, type StablePortTarget } from "../components/StablePortDialog";
import { LangMark, Swimlane } from "../components/TestSwimlane";
import { ActionMenu, Banner, Button, EmptyState, IconButton, SearchFilter, SkeletonRows } from "../components/ui";
import { SwitchControl } from "../components/pageControls";
import { useActivity } from "../lib/activity";
import { api, engineNames, type EngineErrorPayload } from "../lib/api";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { useDockerApi } from "../lib/dockerApi";
import { clientHosts } from "../lib/dockerClients";
import { useActiveKind } from "../lib/engine";
import { useFeatures } from "../lib/features";
import { formatDateTime } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { matches, SortableColumn, sortBy, TableFrame, useListState } from "../lib/list";
import { useOtelStatus } from "../lib/otel";
import { useCanOpenTrace } from "../lib/otelTrace";
import { useContainers } from "../lib/queries";
import {
  countsText,
  duration,
  FLAG,
  formatSpan,
  heldText,
  imageMatches,
  language,
  library,
  outcomeText,
  readyIn,
  sessionLamp,
  sessionTitle,
  TESTS_KEY,
  testsApi,
  useTests,
  useTestSession,
  type Binding,
  type SessionDetail,
  type SessionView,
  type TestContainer,
  type TestsView,
} from "../lib/tests";
import { useUi } from "../lib/ui";
import { DocsButton } from "../components/DocsButton";

function sessionColumns(t: Translate): (ColumnSpec & { id: string; label: string; className: string })[] {
  return [
    { id: "session", label: t("tests.page.list.columns.session", "Session"), className: "", min: 200, max: 420, grow: 1 },
    { id: "status", label: t("tests.page.list.columns.outcome", "Outcome"), className: "col-status", min: 110, max: 220, keep: true },
    { id: "containers", label: t("tests.page.list.columns.containers", "Containers"), className: "col-count", min: 96, hide: 2 },
    { id: "duration", label: t("tests.page.list.columns.duration", "Duration"), className: "col-duration", min: 80, hide: 1, keep: true },
    { id: "started", label: t("tests.page.list.columns.started", "Started"), className: "col-created", min: 96, hide: 3, keep: true },
    { id: "actions", label: t("tests.page.list.columns.actions", "Actions"), className: "col-actions", fixed: true },
  ];
}

function relative(ms: number, now: number, t: Translate) {
  const s = Math.round((now - ms) / 1000);
  if (s < 45) return t("tests.page.ago.justNow", "just now");
  if (s < 3600) return t("tests.page.ago.minutes", "{{count}} min ago", { count: Math.round(s / 60) });
  if (s < 86_400) return t("tests.page.ago.hours", { one: "{{count}} hour ago", other: "{{count}} hours ago" }, { count: Math.round(s / 3600) });
  return t("tests.page.ago.days", { one: "{{count}} day ago", other: "{{count}} days ago" }, { count: Math.round(s / 86_400) });
}

const absolute = (ms: number) => formatDateTime(ms / 1000);

/** Ticks every second while a session runs, so its duration counts up. */
function useNow(live: boolean) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!live) return;
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, [live]);
  return live ? now : Date.now();
}

/** Release, Remove Leftovers and Clear History, shared by the list and a session's page. */
function useTestActions() {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const settle = (view: TestsView) => {
    client.setQueryData(TESTS_KEY, view);
    void client.invalidateQueries({ queryKey: TESTS_KEY });
  };
  const failed = (title: string) => (e: EngineErrorPayload) => notify({ tone: "danger", title, description: e.message }, "failure");
  return {
    release: (s: SessionView | null) =>
      void testsApi.release(s?.id ?? null).then((view) => {
        settle(view);
        notify(
          {
            tone: "ok",
            title: s ? t("tests.page.release.done", "Released {{session}}", { session: sessionTitle(s) }) : t("tests.page.release.doneAll", "Released every test session"),
            description: t("tests.page.release.doneBody", "Held removals went on to the engine, and Ryuk cleans up the rest."),
          },
          "info",
        );
      }, failed(t("tests.page.release.failed", "Couldn't release the session"))),
    removeLeftovers: async (s: SessionView) => {
      const ok = await confirm({
        title: t("tests.page.leftovers.confirmTitle", "Remove what {{session}} left behind?", { session: sessionTitle(s) }),
        body: t(
          "tests.page.leftovers.confirmBody",
          {
            one: "{{count}} container from this test run is removed, with its anonymous volumes. The session stays in the history.",
            other: "{{count}} containers from this test run are removed, with their anonymous volumes. The session stays in the history.",
          },
          { count: s.left },
        ),
        confirmLabel: t("tests.page.leftovers.confirmLabel", "Remove Leftovers"),
      });
      if (!ok) return;
      await testsApi.removeLeftovers(s.id).then((view) => {
        settle(view);
        notify({ tone: "ok", title: t("tests.page.leftovers.done", { one: "Removed {{count}} container", other: "Removed {{count}} containers" }, { count: s.left }) }, "info");
      }, failed(t("tests.page.leftovers.failed", "Couldn't remove the leftovers")));
    },
    clear: async () => {
      const ok = await confirm({
        title: t("tests.page.clear.confirmTitle", "Clear the test session history?"),
        body: t("tests.page.clear.confirmBody", "Every session that ended is forgotten. Running sessions stay, and no container is touched."),
        confirmLabel: t("tests.page.clear.label", "Clear History"),
      });
      if (ok) await testsApi.clear().then(settle, failed(t("tests.page.clear.failed", "Couldn't clear the history")));
    },
    settings: (change: { record?: boolean; keep?: boolean }) => void testsApi.settings(change).then(settle, failed(t("tests.page.settings.failed", "Couldn't change test sessions"))),
  };
}

/** Keep Containers' switch and what it holds, or where to turn it on. */
function KeepBar({ view }: { view: TestsView }) {
  const t = useT();
  const { data } = useFeatures();
  const navigate = useNavigate();
  const actions = useTestActions();
  const flag = data?.features.find((f) => f.id === FLAG);
  if (!flag || flag.hidden || !view.record) return null;
  if (!flag.active) {
    const locked = flag.lock?.by === "policy" && flag.lock.rule !== "on";
    return (
      <div className="tests-keep" data-state="off">
        <FlaskConical className="tests-keep-icon" size={18} aria-hidden="true" />
        <div className="tests-keep-text">
          <span className="tests-keep-title">{t("tests.page.keep.offTitle", "Keep containers after a run")}</span>
          <span className="muted">
            {locked
              ? t("tests.page.keep.locked", "Your organization keeps this off.")
              : t("tests.page.keep.inLabs", "Keep Containers holds back removals so you can look inside, and Stable Ports gives containers fixed ports. Both are in Labs.")}
          </span>
        </div>
        {!locked && (
          <Button size="sm" icon={FlaskConical} onPress={() => navigate(`/settings?section=labs&confirm=${FLAG}`)}>
            {t("tests.page.keep.turnOn", "Turn On in Labs")}
          </Button>
        )}
      </div>
    );
  }
  return (
    <div className="tests-keep" data-state={view.keep ? "on" : "idle"} data-held={view.held > 0 || undefined}>
      <SwitchControl label={t("tests.page.keep.label", "Keep containers")} isSelected={view.keep} onChange={(keep) => actions.settings({ keep })} />
      <div className="tests-keep-text">
        <span className="tests-keep-title">{t("tests.page.keep.label", "Keep containers")}</span>
        <span className="muted">
          {view.keep
            ? view.held > 0
              ? t("tests.page.keep.held", { one: "{{count}} removal held. The tests wait until you release them.", other: "{{count}} removals held. The tests wait until you release them." }, { count: view.held })
              : t("tests.page.keep.on", "On. A test run stops at its first removal and waits, so its containers stay for you to look inside.")
            : t("tests.page.keep.off", "Off. Turn it on before a run to stop its containers being removed.")}
        </span>
      </div>
      {view.held > 0 && (
        <Button size="sm" variant="primary" icon={Hand} onPress={() => actions.release(null)}>
          {t("tests.page.release.all", "Release All")}
        </Button>
      )}
    </div>
  );
}

/** How to point Testcontainers at Quayside, with the address each library reads to copy. */
function Connect() {
  const t = useT();
  const status = useDockerApi();
  const own = status.data?.endpoints.find((e) => e.state === "listening");
  return (
    <div className="tests-connect">
      {!own ? (
        <span className="muted">{t("tests.page.connect.off", "Turn on the Docker API in Settings to give Testcontainers an address.")}</span>
      ) : clientHosts(own) ? (
        <ClientHostList endpoint={own} status={status.data} />
      ) : (
        <span className="tests-connect-line">
          {/* i18n-ignore: an environment variable's name */}
          <span className="muted">DOCKER_HOST</span>
          <code className="mono" translate="no">
            {own.dockerHost}
          </code>
          <CopyButton value={own.dockerHost} label={t("tests.page.connect.copy", "Copy DOCKER_HOST")} />
        </span>
      )}
    </div>
  );
}

function SessionCell({ s }: { s: SessionView }) {
  const shown = s.images.slice(0, 2).join(", ") + (s.images.length > 2 ? ` +${s.images.length - 2}` : "");
  const title = sessionTitle(s);
  return (
    <span className="tests-session-cell">
      <LangMark lang={s.lang} />
      <span className="tests-session-text">
        <Link className="cell-title cell-link" href={`/tests/${encodeURIComponent(s.id)}`} translate="no">
          <span title={s.folder ?? title}>{title}</span>
        </Link>
        <span className="tests-session-sub truncate" title={[library(s), ...s.images].join("\n")}>
          {library(s)}
          {shown && <span className="mono"> · {shown}</span>}
        </span>
      </span>
    </span>
  );
}

export function TestsPage() {
  const t = useT();
  const navigate = useNavigate();
  const client = useQueryClient();
  const actions = useTestActions();
  const { notify } = useActivity();
  const engine = useActiveKind();
  const { data, isPending, error, refetch, isRefetching } = useTests();
  const all = useMemo(() => data?.sessions ?? [], [data]);
  const now = useNow(all.some((s) => s.ended == null));
  const list = useListState<"session" | "status" | "containers" | "duration" | "started">({ sort: "started", direction: "descending" });
  const [checking, setChecking] = useState(false);

  // Once as the page opens: which running sessions' containers are still there. That check is quiet:
  // while a resting engine holds it, Refresh stays ready rather than spinning.
  const checked = useRef(false);
  const check = (quiet: boolean) => {
    if (!quiet) setChecking(true);
    return testsApi
      .check(engine)
      .then(
        (view) => client.setQueryData(TESTS_KEY, view),
        (e: EngineErrorPayload) => !quiet && notify({ tone: "danger", title: t("tests.page.check.failed", "Couldn't check the sessions"), description: e.message }, "failure"),
      )
      .finally(() => !quiet && setChecking(false));
  };
  useEffect(() => {
    if (checked.current) return;
    checked.current = true;
    void check(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // t: it filters and sorts by each outcome's label, which follows the window's language.
  const visible = useMemo(
    () =>
      sortBy(
        all.filter((s) => matches(list.query, sessionTitle(s), s.folder, language(s.lang).name, s.lang, sessionLamp(s).label, s.distro, ...s.images)),
        list.sort,
        {
          session: (s) => sessionTitle(s).toLowerCase(),
          status: (s) => sessionLamp(s).label,
          containers: (s) => s.containers,
          duration: (s) => duration(s, now),
          started: (s) => s.started,
        },
      ),
    [all, list.query, list.sort, now, t],
  );
  const specs = useMemo(() => sessionColumns(t), [t]);
  const layout = useColumnLayout("tests", specs, visible);
  const columns = layout.columns;
  const running = all.filter((s) => s.ended == null).length;

  return (
    <div className="page tests-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="tests">{t("tests.page.title", "Tests")}</PageHeading>
          {data && (
            <span className="page-meta">
              {t("tests.page.list.count", { one: "{{count}} session", other: "{{count}} sessions" }, { count: all.length })}
              {running > 0 && ` · ${t("tests.page.list.running", "{{count}} running", { count: running })}`}
            </span>
          )}
        </div>
        <div className="header-actions">
          <DocsButton />
          <Button variant="quiet" icon={Eraser} isDisabled={!all.some((s) => s.ended != null)} onPress={() => void actions.clear()}>
            {t("tests.page.clear.label", "Clear History")}
          </Button>
          <RefreshButton watch={TESTS_KEY} also={() => check(false)} busy={checking} />
        </div>
      </header>
      <p className="muted page-lede">
        {t("tests.page.list.lede", "Every run of Testcontainers through Quayside's Docker API: the containers it made, how long each took to be ready, and whether anything was left behind.")}
      </p>

      {data && !data.record && (
        <Banner
          tone="info"
          icon={Pause}
          title={t("tests.page.recording.offTitle", "Quayside isn't recording test sessions")}
          actions={
            <Button size="sm" onPress={() => actions.settings({ record: true })}>
              {t("tests.page.recording.turnOn", "Turn On Recording")}
            </Button>
          }
        >
          {t("tests.page.recording.offBody", "Sessions it recorded before stay here. Settings > Test sessions turns recording on and off.")}
        </Banner>
      )}
      {data && <KeepBar view={data} />}

      {all.length > 0 && (
        <div className="toolbar" role="search">
          <SearchFilter
            label={t("tests.page.list.filter.label", "Filter test sessions")}
            value={list.query}
            onChange={list.setQuery}
            placeholder={t("tests.page.list.filter.placeholder", "Filter by folder, image or outcome…")}
          />
        </div>
      )}

      <div ref={layout.ref} style={{ minWidth: 0 }}>
        {error ? (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={t("tests.page.list.error.title", "Couldn't read the test sessions")}
            actions={
              <Button size="sm" isPending={isRefetching} onPress={() => void refetch()}>
                {t("tests.page.list.error.retry", "Try Again")}
              </Button>
            }
          >
            {(error as EngineErrorPayload).message}
          </Banner>
        ) : (
          <ListStates
            // i18n-ignore: the quip's seed, in English
            what="test sessions"
            loading={t("tests.page.list.loading", "Loading test sessions")}
            // The banner above says when the sessions can't be read.
            failed={null}
            fact={list.query.trim() ? <T id="tests.page.list.noResults.query" message="No test sessions match “{{query}}”." values={{ query: <span className="no-results-query">{list.query.trim()}</span> }} /> : t("tests.page.list.noResults.filters", "No test sessions match these filters.")}
            isPending={isPending}
            error={null}
            refetch={() => void refetch()}
            isRefetching={isRefetching}
            total={all.length}
            shown={visible.length}
            onClearFilters={list.clear}
            query={list.query}
            empty={
              <EmptyState art={<ContainerArt />} title={t("tests.page.list.empty.title", "No test sessions yet")}>
                <p>{t("tests.page.list.empty.body", "Run tests that use Testcontainers with DOCKER_HOST set to Quayside's Docker API, and each run shows up here with every container it made.")}</p>
                <Connect />
              </EmptyState>
            }
          >
            <TableFrame {...layout.containerProps} rows={visible.length}>
              <Table
                aria-label={t("tests.page.list.label", "Test sessions")}
                className="table tests-table"
                sortDescriptor={list.sort}
                onSortChange={list.setSort}
                onRowAction={(key) => navigate(`/tests/${encodeURIComponent(String(key))}`)}
              >
                <TableHeader columns={columns} dependencies={[layout.columnProps, t]}>
                  {(col) => (
                    <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={col.id !== "actions"} isRowHeader={col.id === "session"}>
                      {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
                    </SortableColumn>
                  )}
                </TableHeader>
                <TableBody items={visible} dependencies={[columns, now, t]}>
                  {(s) => {
                    const lamp = sessionLamp(s);
                    const title = sessionTitle(s);
                    return (
                      <Row id={s.id} columns={columns} className="react-aria-Row row-enter" dependencies={[now, t]}>
                        {(col) => {
                          switch (col.id) {
                            case "session":
                              return (
                                <Cell textValue={title}>
                                  <SessionCell s={s} />
                                </Cell>
                              );
                            case "status":
                              return (
                                <Cell textValue={lamp.label}>
                                  <span className="tests-status">
                                    <Lamp spec={lamp} />
                                    {(s.held > 0 || s.ryukHeld) && <span className="subtle tests-status-sub">{heldText(s)}</span>}
                                  </span>
                                </Cell>
                              );
                            case "containers":
                              return (
                                <Cell textValue={t("tests.page.list.row.containers", { one: "{{count}} container", other: "{{count}} containers" }, { count: s.containers })}>
                                  {s.ended != null && s.left > 0 ? (
                                    <span className="num tests-left">{t("tests.page.list.row.left", "{{left}} of {{total}} left", { left: s.left, total: s.containers })}</span>
                                  ) : (
                                    <span className="num">{s.containers}</span>
                                  )}
                                </Cell>
                              );
                            case "duration":
                              return (
                                <Cell>
                                  <span className="num muted">{formatSpan(duration(s, now))}</span>
                                </Cell>
                              );
                            case "started":
                              return (
                                <Cell textValue={absolute(s.started)}>
                                  <span className="num muted" title={absolute(s.started)}>
                                    {relative(s.started, now, t)}
                                  </span>
                                </Cell>
                              );
                            default:
                              return (
                                <Cell>
                                  <span className="cell-actions">
                                    <ActionMenu
                                      label={t("tests.page.list.row.actions", "Actions for {{session}}", { session: title })}
                                      actions={[
                                        { id: "open", label: t("tests.page.list.row.menu.open", "Open"), icon: Activity },
                                        { id: "logs", label: t("tests.page.list.row.menu.logs", "Logs"), icon: ScrollText, disabled: s.left === 0 },
                                        ...(s.held > 0 || s.ryukHeld ? [{ id: "release", label: t("tests.page.release.label", "Release"), icon: Hand }] : []),
                                        ...(s.outcome === "leftBehind" && s.left > 0 ? [{ id: "leftovers", label: t("tests.page.leftovers.action", "Remove Leftovers…"), icon: Trash, danger: true }] : []),
                                        { id: "copy", label: t("tests.page.list.row.menu.copyId", "Copy Session ID"), icon: Copy, separatorBefore: true },
                                        ...(s.folder ? [{ id: "folder", label: t("tests.page.list.row.menu.copyFolder", "Copy Folder Path"), icon: FolderOpen }] : []),
                                      ]}
                                      onAction={(id) => {
                                        if (id === "open") navigate(`/tests/${encodeURIComponent(s.id)}`);
                                        else if (id === "logs") navigate(`/tests/${encodeURIComponent(s.id)}?tab=logs`);
                                        else if (id === "release") actions.release(s);
                                        else if (id === "leftovers") void actions.removeLeftovers(s);
                                        else if (id === "copy") void navigator.clipboard.writeText(s.id).then(() => notify({ tone: "ok", title: t("tests.page.list.row.copiedId", "Copied session ID") }, "info"));
                                        else if (id === "folder" && s.folder)
                                          void navigator.clipboard.writeText(s.folder).then(() => notify({ tone: "ok", title: t("tests.page.list.row.copiedFolder", "Copied folder path") }, "info"));
                                      }}
                                      trigger={
                                        <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("tests.page.list.row.moreActions", "More actions for {{session}}", { session: title })}>
                                          <Ellipsis size={16} aria-hidden="true" />
                                        </AriaButton>
                                      }
                                    />
                                  </span>
                                </Cell>
                              );
                          }
                        }}
                      </Row>
                    );
                  }}
                </TableBody>
              </Table>
            </TableFrame>
          </ListStates>
        )}
      </div>
    </div>
  );
}

// ───────────── A session ─────────────

export function TestSessionPage() {
  const { id = "" } = useParams();
  return <TestSession key={id} id={id} />;
}

/** A port's stable port, as a lamp: listening, waiting for its container, or why it can't. */
function bindingLamp(b: Binding | undefined, t: Translate): LampSpec | null {
  if (!b) return null;
  if (b.state === "listening") return { tone: "ok", label: `localhost:${b.stable}`, icon: Pin };
  if (b.state === "starting") return { tone: "idle", label: t("tests.page.ports.opening", "Opening {{port}}…", { port: String(b.stable) }), icon: Pin };
  return { tone: "warn", label: t("tests.page.ports.cantListen", "{{port}} can't listen", { port: String(b.stable) }), icon: TriangleExclamationPoint };
}

function PortsTab({ s, view }: { s: SessionDetail; view: TestsView | undefined }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [keepAt, setKeepAt] = useState<StablePortTarget | null>(null);
  const labs = !!view?.labs;
  const rows = s.lanes.filter((c) => !c.ryuk).flatMap((c) => (c.ports ?? []).map((p) => ({ c, p, binding: s.bindings.find((b) => b.container === c.id && b.port === p.port) })));
  if (rows.length === 0) return <EmptyState title={t("tests.page.ports.empty.title", "No ports")}>{t("tests.page.ports.empty.body", "The tests didn't publish a port from any container in this session.")}</EmptyState>;
  const rule = (image: string | undefined, port: number) => view?.stablePorts.find((r) => image && imageMatches(r.image, image) && r.containerPort === port);
  return (
    <>
      {!labs && <p className="muted tests-ports-note">{t("tests.page.ports.inLabs", "Stable Ports, in Labs, gives a container port a fixed address on this computer for every run.")}</p>}
      {labs && view && !view.here && <p className="muted tests-ports-note">{t("tests.page.ports.elsewhere", "Stable ports need an engine on this computer; the one in use runs elsewhere.")}</p>}
      <table className="kv tests-grid tests-ports">
        <thead>
          <tr>
            <th scope="col">{t("tests.page.ports.columns.container", "Container")}</th>
            <th scope="col">{t("tests.page.ports.columns.port", "Port")}</th>
            <th scope="col">{t("tests.page.ports.columns.published", "Published")}</th>
            <th scope="col">{t("tests.page.ports.columns.stable", "Stable port")}</th>
          </tr>
        </thead>
        <tbody>
          {rows.map(({ c, p, binding }) => {
            const lamp = bindingLamp(binding, t);
            const kept = rule(c.image, p.port);
            const live = !c.removed && p.hostPort != null;
            return (
              <tr key={`${c.id}-${p.port}-${p.protocol}`}>
                <th scope="row">
                  <span className="mono truncate" translate="no" title={c.image}>
                    {c.name ?? c.id.slice(0, 12)}
                  </span>
                </th>
                <td className="mono num">
                  {p.port}/{p.protocol}
                </td>
                <td className="mono num">
                  {p.hostPort ? (
                    live ? (
                      `localhost:${p.hostPort}`
                    ) : (
                      <span className="subtle">{t("tests.page.ports.removed", "{{port}} · removed", { port: String(p.hostPort) })}</span>
                    )
                  ) : (
                    <span className="subtle">{t("tests.page.ports.notPublished", "not published")}</span>
                  )}
                </td>
                <td>
                  <span className="tests-stable">
                    {lamp ? (
                      <span title={binding?.reason ?? undefined}>
                        <Lamp spec={lamp} />
                      </span>
                    ) : kept ? (
                      <span className="subtle">{t("tests.page.ports.whenRuns", "{{port}} when it runs", { port: String(kept.hostPort) })}</span>
                    ) : null}
                    {labs && p.protocol === "tcp" && c.image && !kept && (
                      <Button size="sm" variant="quiet" icon={Pin} onPress={() => setKeepAt({ image: c.image!, port: p.port })}>
                        {t("tests.page.ports.keep", "Keep at a Fixed Port…")}
                      </Button>
                    )}
                    {labs && kept && (
                      <Button
                        size="sm"
                        variant="quiet"
                        onPress={() =>
                          void testsApi.stablePort(kept.image, kept.containerPort, null).then(
                            (v) => (client.setQueryData(TESTS_KEY, v), void client.invalidateQueries({ queryKey: TESTS_KEY })),
                            (e: EngineErrorPayload) => notify({ tone: "danger", title: t("tests.page.ports.removeFailed", "Couldn't remove the stable port"), description: e.message }, "failure"),
                          )
                        }
                      >
                        {t("tests.page.ports.stopKeeping", "Stop Keeping")}
                      </Button>
                    )}
                  </span>
                  {binding?.reason && <span className="tests-stable-reason">{binding.reason}</span>}
                </td>
              </tr>
            );
          })}
        </tbody>
        </table>
      <StablePortDialog target={keepAt} onClose={() => setKeepAt(null)} />
    </>
  );
}

function LogsTab({ s }: { s: SessionDetail }) {
  const t = useT();
  const containers = useContainers();
  // Only what the engine still lists: a container it no longer has can't be followed, and the viewer would keep trying.
  const present = s.lanes.flatMap((c) => {
    const listed = !c.ryuk && !c.removed ? containers.data?.find((x) => x.id === c.id || c.id.startsWith(x.id) || x.id.startsWith(c.id)) : undefined;
    return listed ? [{ c, state: listed.state }] : [];
  });
  const sources = useMemo(
    () => present.map(({ c, state }, i) => ({ id: c.id, name: c.name ?? c.id.slice(0, 12), state, color: i % 8 })),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [present.map(({ c, state }) => `${c.id}:${state}`).join(",")],
  );
  const scope = useMemo(() => ({ kind: "container" as const, name: sources[0]?.name ?? s.id }), [sources, s.id]);
  if (containers.isPending) return <SkeletonRows rows={3} label={t("tests.page.logs.loading", "Loading logs")} />;
  if (sources.length === 0) {
    return (
      <EmptyState title={t("tests.page.logs.gone.title", "The logs went with the containers")}>
        {t(
          "tests.page.logs.gone.body",
          "None of this session's containers is still there, and logs stay only while a container does. Turn on Keep Containers before a run to read them after its tests finish.",
        )}
      </EmptyState>
    );
  }
  return <Logs sources={sources} label={sessionTitle(s)} initialTail={500} emptyText={t("tests.page.logs.waiting", "Waiting for output…")} saved={scope} />;
}

/** The trace a container's tests created it in, to copy or open in the dashboard. */
function TraceCell({ traceId, canOpen }: { traceId: string; canOpen: boolean }) {
  const t = useT();
  const { notify } = useActivity();
  const open = () =>
    api.otelOpen(traceId, null).catch((e: { message?: string }) => notify({ tone: "danger", title: t("tests.trace.openFailed", "Couldn't open the trace"), description: e.message ?? String(e) }, "failure"));
  return (
    <span className="tests-trace">
      <code className="mono truncate" title={traceId} translate="no">
        {traceId}
      </code>
      <CopyButton value={traceId} label={t("tests.trace.copy", "Copy trace ID")} />
      {canOpen && <IconButton size="sm" icon={ExternalLink} label={t("tests.trace.open", "Open trace in the dashboard")} onPress={() => void open()} />}
    </span>
  );
}

function ContainersTable({ lanes }: { lanes: TestContainer[] }) {
  const t = useT();
  // Shown only for a run whose client sent its trace context, so the column is there when it says something.
  const traced = lanes.some((c) => c.traceId);
  const canOpenTrace = useCanOpenTrace(useOtelStatus().data);
  return (
    <table className="kv tests-grid tests-containers">
      <thead>
        <tr>
          <th scope="col">{t("tests.page.containers.columns.container", "Container")}</th>
          <th scope="col">{t("tests.page.containers.columns.image", "Image")}</th>
          <th scope="col">{t("tests.page.containers.columns.readyIn", "Ready in")}</th>
          <th scope="col">{t("tests.page.containers.columns.removed", "Removed")}</th>
          {traced && <th scope="col">{t("tests.containers.trace", "Trace")}</th>}
        </tr>
      </thead>
      <tbody>
        {lanes.map((c) => {
          const ready = readyIn(c);
          return (
            <tr key={c.id}>
              <th scope="row">
                <span className="mono truncate" translate="no">
                  {/* i18n-ignore: a product name */}
                  {c.ryuk ? "Ryuk" : (c.name ?? c.id.slice(0, 12))}
                </span>
              </th>
              <td className="mono" translate="no" title={c.image}>
                <span className="truncate">{c.image ?? "—"}</span>
              </td>
              <td className="num">
                {ready != null ? (
                  t("tests.page.containers.readyAfter", { healthCheck: "{{span}} · healthy", other: "{{span}} · ready" }, { select: c.readyBy ?? "other", span: formatSpan(ready) })
                ) : (
                  <span className="subtle">—</span>
                )}
              </td>
              <td>
                {c.removed ? (
                  <span>
                    {t("tests.page.containers.removedBy", { test: "By the tests", ryuk: "By Ryuk", quayside: "By Quayside", other: "By something else" }, { select: c.removedBy ?? "other" })}
                    {c.approx && <span className="subtle"> · {t("tests.page.containers.approx", "about then")}</span>}
                  </span>
                ) : (
                  <span className="tests-left">{t("tests.page.containers.stillThere", "Still there")}</span>
                )}
              </td>
              {traced && <td>{c.traceId ? <TraceCell traceId={c.traceId} canOpen={canOpenTrace} /> : <span className="subtle">—</span>}</td>}
            </tr>
          );
        })}
      </tbody>
      </table>
  );
}

function TestSession({ id }: { id: string }) {
  const t = useT();
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const actions = useTestActions();
  const list = useTests();
  const detail = useTestSession(id);
  const s = detail.data;
  const now = useNow(!!s && s.ended == null);
  const tab = params.get("tab") ?? "timeline";

  if (detail.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={4} label={t("tests.page.session.loading", "Loading test session")} />
      </div>
    );
  }
  if (!s) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={t("tests.page.session.missing.title", "This session is no longer in the history")}
          actions={
            <Button variant="primary" onPress={() => navigate("/tests")}>
              {t("tests.page.session.missing.back", "Back to Tests")}
            </Button>
          }
        >
          {t("tests.page.session.missing.body", "Quayside keeps the last 50 test sessions. It may have been cleared, or a newer run pushed it out.")}
        </EmptyState>
      </div>
    );
  }

  const title = sessionTitle(s);
  const lamp = sessionLamp(s);
  const kept = s.held > 0 || s.ryukHeld;
  const work = s.lanes.filter((c) => !c.ryuk);
  // The catalog's scanner reads an `action` prop as code and doesn't extract a t() inside one, so these are translated here.
  const copyFolderLabel = t("tests.page.session.facts.copyFolder", "Copy folder path");
  const copyIdLabel = t("tests.page.session.facts.copyId", "Copy session ID");
  return (
    <div className="page page-detail tests-session">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/tests">{t("tests.page.title", "Tests")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{title}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <DetailHeader
        subject={title}
        title={
          <span className="tests-title">
            <LangMark lang={s.lang} />
            {title}
          </span>
        }
        status={
          <>
            <Lamp spec={lamp} />
            <MetaItem>{library(s)}</MetaItem>
            <MetaItem title={absolute(s.started)}>{t("tests.page.session.started", "Started {{when}}", { when: relative(s.started, now, t) })}</MetaItem>
            <MetaItem>
              {s.ended == null
                ? t("tests.page.session.soFar", "{{span}} so far", { span: formatSpan(duration(s, now)) })
                : t("tests.page.session.took", "Took {{span}}", { span: formatSpan(duration(s, now)) })}
            </MetaItem>
          </>
        }
        actions={
          <>
            {s.outcome === "leftBehind" && s.left > 0 && (
              <Button icon={Trash} onPress={() => void actions.removeLeftovers(s)}>
                {t("tests.page.leftovers.action", "Remove Leftovers…")}
              </Button>
            )}
            {kept && (
              <Button variant="primary" icon={Hand} onPress={() => actions.release(s)}>
                {t("tests.page.release.label", "Release")}
              </Button>
            )}
          </>
        }
      />
      {kept ? (
        <Banner tone="info" icon={Pause} title={heldText(s)} quiet>
          <p className="tests-kept-text">
            {s.held > 0
              ? t("tests.page.session.kept.waiting", "The tests wait at their first removal until you release them.")
              : t("tests.page.session.kept.finishing", "The tests can finish; their containers stay until you release them.")}
            {s.ryukHeld && ` ${t("tests.page.session.kept.ryuk", "Quayside holds Ryuk too, so it removes nothing meanwhile.")}`}
          </p>
          {s.holds.length > 0 && (
            <ul className="tests-holds" aria-label={t("tests.page.session.holds.label", "Held removals")}>
              {s.holds.map((h) => (
                <li key={`${h.container}-${h.op}-${h.at}`}>
                  {h.waiting ? <Hand size={14} aria-hidden="true" /> : <Unplug size={14} aria-hidden="true" />}
                  <span>
                    <T
                      id="tests.page.session.holds.op"
                      message={{ remove: "Remove {{name}}", kill: "Kill {{name}}", stop: "Stop {{name}}", other: "Prune {{name}}" }}
                      values={{
                        select: h.op,
                        name: (
                          <span className="mono" translate="no">
                            {h.name ?? h.container.slice(0, 12)}
                          </span>
                        ),
                      }}
                    />
                    {h.waiting
                      ? ` · ${t("tests.page.session.holds.waiting", "the tests wait for it")}`
                      : ` · ${t("tests.page.session.holds.stoppedWaiting", "the tests stopped waiting, so Release removes it")}`}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </Banner>
      ) : s.outcome === "leftBehind" ? (
        <Banner
          tone="warn"
          icon={TriangleExclamationPoint}
          title={t("tests.page.session.leftBehind.title", { one: "{{count}} container left behind", other: "{{count}} containers left behind" }, { count: s.left })}
          quiet
        >
          {s.ryuk
            ? t("tests.page.session.leftBehind.ryuk", "Ryuk finished without removing them.")
            : t("tests.page.session.leftBehind.noRyuk", "The tests ran without Ryuk, Testcontainers' reaper, and ended without removing them.")}{" "}
          {t("tests.page.session.leftBehind.body", "They keep using memory and ports until they're removed.")}
        </Banner>
      ) : null}
      <Facts label={t("tests.page.session.facts.label", "About {{session}}", { session: title })}>
        <Fact icon={TestTubeDiagonal} label={t("tests.page.session.facts.library", "Library")}>
          {library(s)}
        </Fact>
        {s.folder && (
          <Fact icon={FolderOpen} label={t("tests.page.session.facts.folder", "Folder")} wide action={<CopyButton value={s.folder} label={copyFolderLabel} />}>
            <span className="mono truncate fact-line" title={s.folder} translate="no">
              {s.folder}
            </span>
          </Fact>
        )}
        <Fact icon={Server} label={t("tests.page.session.facts.engine", "Engine")}>
          {s.engine ? engineNames[s.engine] : "—"}
          {s.distro && <span className="subtle"> · {t("tests.page.session.facts.fromDistro", "from {{distro}}", { distro: s.distro })}</span>}
        </Fact>
        <Fact icon={CalendarClock} label={t("tests.page.session.facts.started", "Started")}>
          <span title={absolute(s.started)}>{absolute(s.started)}</span>
        </Fact>
        <Fact icon={Timer} label={t("tests.page.session.facts.duration", "Duration")}>
          <span className="num">{formatSpan(duration(s, now))}</span>
        </Fact>
        <Fact icon={Box} label={t("tests.page.session.facts.containers", "Containers")}>
          {countsText(s)}
        </Fact>
        <Fact icon={LockKeyhole} label={t("tests.page.session.facts.session", "Session")} action={<CopyButton value={s.id} label={copyIdLabel} />}>
          <span className="mono truncate fact-line" title={s.id} translate="no">
            {s.id}
          </span>
        </Fact>
      </Facts>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("tests.page.session.tabs.label", "Session views")}>
            <Tab id="timeline" className="tab">
              {t("tests.page.session.tabs.timeline", "Timeline")}
            </Tab>
            <Tab id="logs" className="tab">
              {t("tests.page.session.tabs.logs", "Logs")}
            </Tab>
            <Tab id="ports" className="tab">
              {t("tests.page.session.tabs.ports", "Ports")}
            </Tab>
          </TabList>
        </div>
        <TabPanel id="timeline" className="tab-panel">
          {s.lanes.length === 0 ? (
            <EmptyState title={t("tests.page.session.timeline.empty.title", "No containers yet")}>
              {t("tests.page.session.timeline.empty.body", "The tests haven't made a container. Their containers show up here as they're created.")}
            </EmptyState>
          ) : (
            <>
              <p className="muted tests-outcome">
                <Lamp spec={sessionLamp({ outcome: s.outcome, held: 0, ryukHeld: false })} hideLabel /> {outcomeText(s, false)}
                {work.some((c) => c.readyBy === "wait") && ` ${t("tests.page.session.timeline.readyNote", "Ready marks the last time the tests checked on a container before moving on.")}`}
              </p>
              <Swimlane session={s} containers={s.lanes} now={now} />
              <ContainersTable lanes={s.lanes} />
            </>
          )}
        </TabPanel>
        <TabPanel id="logs" className="tab-panel tab-panel-fill">
          <LogsTab s={s} />
        </TabPanel>
        <TabPanel id="ports" className="tab-panel">
          <PortsTab s={s} view={list.data} />
        </TabPanel>
      </Tabs>
      {list.data && !list.data.here && list.data.keeping && (
        <p className="muted">{t("tests.page.session.ryukElsewhere", "Ryuk runs on another computer with this engine, so Keep Containers holds only the removals the tests ask for.")}</p>
      )}
    </div>
  );
}
