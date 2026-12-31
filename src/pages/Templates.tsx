import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowDownUp, Ban, Check, CircleArrowUp, CircleCheck, Cpu, ExternalLink, ListFilter, MoreHorizontal, Play, Plug, Trash2, TriangleExclamationPoint, X } from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Checkbox } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { ChoiceMenu, FilterChips, type FilterChip } from "../components/FilterMenus";
import { NoResults } from "../components/NoResults";
import { PageHeading } from "../components/PageHeading";
import { Section } from "../components/Section";
import { Lamp, type LampSpec } from "../components/status";
import { ConnectionPanel, launchLamp, TemplateIconWell } from "../components/TemplateParts";
import { LaunchDialog } from "../components/TemplateLaunch";
import { ActionMenu, Banner, Button, ConfirmDialog, EmptyState, IconButton, SearchFilter, Segmented, SkeletonRows } from "../components/ui";
import { useActivity } from "../lib/activity";
import { engineNames, type EngineErrorPayload, type EngineKind } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { formatAge } from "../lib/formatAge";
import { T, useLanguage, useT, type Translate } from "../lib/i18n";
import { credentialStore } from "../lib/platform";
import { useContainers } from "../lib/queries";
import { formatList } from "../lib/lists";
import { useParamWriter } from "../lib/searchParams";
import {
  flightStore,
  launchState,
  readFilters,
  runsHere,
  templatesApi,
  TRAITS,
  useFlights,
  useLaunches,
  useNewerTags,
  useTemplateCatalog,
  viewTemplates,
  writeFilters,
  type Catalog,
  type Flight,
  type KindFilter,
  type Launch,
  type NewerTag,
  type NewerTags,
  type Template,
  type TemplateFilters,
  type TemplateSort,
  type Trait,
} from "../lib/templates";
import { DocsButton } from "../components/DocsButton";

interface DialogState {
  template: string;
  /** The launch it follows, once started. */
  flight: string | null;
}

/** Where a template runs, and whether it runs on this computer. */
function platformLamp(template: Template, arch: string, t: Translate): LampSpec {
  return runsHere(template, arch)
    ? { tone: "idle", label: template.platformsText, icon: Cpu }
    : { tone: "warn", label: t("templates.page.platform.only", "{{platforms}} only", { platforms: template.platformsText }), icon: Cpu };
}

function engineLamp(template: Template, engine: EngineKind, t: Translate): LampSpec {
  return template.support === "available"
    ? { tone: "ok", label: t("templates.page.engine.runsOn", "Runs on {{engine}}", { engine: engineNames[engine] }), icon: CircleCheck }
    : { tone: "idle", label: t("templates.page.engine.cantRun", "Can't run here"), icon: Ban };
}

/** A catalog row. Memoized, so changing a filter renders only the rows that come and go. */
const TemplateRow = memo(function TemplateRow({
  template,
  arch,
  engine,
  launched,
  category,
  newer,
  onLaunch,
}: {
  template: Template;
  arch: string;
  engine: EngineKind;
  launched: number;
  /** Its category's name, in a list without sections. */
  category?: string;
  /** A newer tag of its image, once a check found one. */
  newer?: NewerTag;
  onLaunch: (id: string) => void;
}) {
  const t = useT();
  const unsupported = template.support === "unsupported" ? template.reason : null;
  return (
    <li className="storage-row tpl-row" data-unsupported={unsupported ? "" : undefined}>
      <TemplateIconWell icon={template.icon} />
      <div className="storage-row-text">
        <span className="storage-row-title tpl-row-title">
          {template.name}
          {template.kind === "stack" && <span className="tag">{t("templates.page.row.app", "App")}</span>}
          {launched > 0 && <span className="tag">{t("templates.page.row.launched", "{{count}} launched", { count: launched })}</span>}
          {newer && (
            <span
              className="tag tpl-row-newer"
              title={t("templates.page.row.newerHint", "Quayside tested {{current}}. Choose {{newer}} when you launch it.", { current: newer.current, newer: newer.newer })}
            >
              <CircleArrowUp size={12} aria-hidden="true" />
              <span translate="no">{t("templates.page.row.newer", "{{tag}} available", { tag: newer.newer })}</span>
            </span>
          )}
        </span>
        <span>{category ? `${category} · ${template.summary}` : template.summary}</span>
        <span className="tpl-row-images mono truncate" translate="no" title={template.images.join("\n")}>
          {template.images.join(" + ")}
        </span>
        {unsupported && <span className="tpl-row-reason">{unsupported}</span>}
      </div>
      <div className="tpl-row-lamps">
        <Lamp spec={platformLamp(template, arch, t)} />
        <Lamp spec={engineLamp(template, engine, t)} />
      </div>
      <span className="tpl-row-size num" title={template.size ? t("templates.page.row.sizeHint", "What it downloads on this computer, before anything it already has") : undefined}>
        {template.size ? formatBytes(template.size) : ""}
      </span>
      <Button icon={Play} isDisabled={!!unsupported} onPress={() => onLaunch(template.id)} aria-label={t("templates.page.row.launchLabel", "Launch {{name}}…", { name: template.name })}>
        {t("templates.page.row.launch", "Launch…")}
      </Button>
    </li>
  );
});

function FlightRow({ flight, catalog, onShow }: { flight: Flight; catalog: Catalog; onShow: () => void }) {
  const t = useT();
  const template = catalog.templates.find((x) => x.id === flight.template);
  const running = flight.status === "running";
  const step = flight.steps.find((s) => s.status === "running");
  return (
    <li className="storage-row tpl-launch">
      <div className="tpl-launch-line">
        <TemplateIconWell icon={template?.icon ?? "layers"} />
        <div className="storage-row-text">
          <span className="storage-row-title mono" translate="no">
            {flight.name}
          </span>
          <span className="subtle">
            {running
              ? step
                ? `${template?.name ?? flight.template} · ${step.title}`
                : (template?.name ?? flight.template)
              : (flight.error?.message ?? t("templates.page.flight.cancelled", "Cancelled"))}
          </span>
        </div>
        <Lamp spec={launchLamp(running ? "launching" : "failed")} />
        <div className="tpl-launch-actions">
          <Button size="sm" onPress={onShow}>
            {running ? t("templates.page.flight.showProgress", "Show Progress") : t("templates.page.flight.showWhatHappened", "Show What Happened")}
          </Button>
          {!running && (
            <IconButton
              size="sm"
              icon={X}
              label={t("templates.page.flight.dismissLabel", "Dismiss {{name}}", { name: flight.name })}
              tooltip={t("templates.page.flight.dismiss", "Dismiss")}
              onPress={() => flightStore.dismiss(flight.key)}
            />
          )}
        </div>
      </div>
    </li>
  );
}

function LaunchRow({ launch, engine, open, highlight, onToggle, onRemove }: { launch: Launch; engine: EngineKind; open: boolean; highlight: boolean; onToggle: () => void; onRemove: () => void }) {
  const t = useT();
  const containers = useContainers();
  const navigate = useNavigate();
  const { notify } = useActivity();
  const ref = useRef<HTMLLIElement>(null);
  const state = containers.data ? launchState(launch, containers.data) : null;
  const panelId = `tpl-connection-${launch.id}`;
  useEffect(() => {
    if (highlight) ref.current?.scrollIntoView({ block: "nearest" });
  }, [highlight]);
  const browse = () =>
    void (launch.open!.secret ? templatesApi.reveal(engine, launch.id).then((r) => (r.open ? openUrl(r.open) : undefined)) : openUrl(launch.open!.url)).catch((e: EngineErrorPayload | string) =>
      notify({ tone: "danger", title: t("templates.page.launch.browserFailed", "Couldn't open the browser"), description: typeof e === "string" ? e : e.message }, "failure"),
    );
  const where = launch.kind === "app" ? `/apps/${encodeURIComponent(launch.name)}` : `/containers/${encodeURIComponent(launch.containerId ?? launch.name)}`;
  const ports = launch.ports.map((p) => `localhost:${p.host}`).join(", ");
  return (
    <li ref={ref} className="storage-row tpl-launch" data-open={open || undefined} data-highlight={highlight || undefined}>
      <div className="tpl-launch-line">
        <TemplateIconWell icon={launch.icon} />
        <div className="storage-row-text">
          <span className="storage-row-title mono" translate="no">
            {launch.name}
          </span>
          <span className="subtle">
            {launch.templateName} · <span className="mono">{ports}</span> · {t("templates.page.launch.age", "launched {{age}}", { age: formatAge(Math.round(launch.createdMs / 1000)) })}
          </span>
        </div>
        {state ? <Lamp spec={launchLamp(state)} /> : <span className="tpl-lamp-wait" />}
        <div className="tpl-launch-actions">
          <Button size="sm" icon={Plug} aria-expanded={open} aria-controls={open ? panelId : undefined} onPress={onToggle}>
            {open ? t("templates.page.launch.hideConnection", "Hide Connection") : t("templates.page.launch.connect", "Connect")}
          </Button>
          {launch.open && state !== "gone" && (
            <Button size="sm" icon={ExternalLink} onPress={browse}>
              {t("templates.page.launch.open", "Open")}
            </Button>
          )}
          <ActionMenu
            label={t("templates.page.launch.actions", "Actions for {{name}}", { name: launch.name })}
            actions={[
              { id: "connect", label: open ? t("templates.page.launch.hideConnection", "Hide Connection") : t("templates.page.launch.showConnection", "Show Connection"), icon: Plug },
              ...(launch.open ? [{ id: "browse", label: t("templates.page.launch.openInBrowser", "Open in Browser"), icon: ExternalLink, disabled: state === "gone" }] : []),
              { id: "open", label: launch.kind === "app" ? t("templates.page.launch.openApp", "Open App") : t("templates.page.launch.openContainer", "Open Container"), disabled: state === "gone" },
              { id: "remove", label: t("templates.page.launch.remove", "Remove…"), icon: Trash2, danger: true, separatorBefore: true },
            ]}
            onAction={(id) => {
              if (id === "connect") onToggle();
              else if (id === "browse") browse();
              else if (id === "open") navigate(where);
              else if (id === "remove") onRemove();
            }}
            trigger={<IconButton size="sm" icon={MoreHorizontal} label={t("templates.page.launch.more", "More actions for {{name}}", { name: launch.name })} />}
          />
        </div>
      </div>
      {open && (
        <div id={panelId} className="tpl-launch-panel">
          {state === "gone" && (
            <Banner
              tone="warn"
              icon={TriangleExclamationPoint}
              title={t("templates.page.launch.gone.title", "{{name}} isn't on {{engine}} any more", { name: launch.name, engine: engineNames[engine] })}
              quiet
            >
              {t("templates.page.launch.gone.body", "Something removed it outside Quayside. Remove it here to forget its passwords too.")}
            </Banner>
          )}
          <ConnectionPanel launch={launch} engine={engine} />
        </div>
      )}
    </li>
  );
}

function RemoveDialog({ launch, onClose }: { launch: Launch | null; onClose: () => void }) {
  const t = useT();
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const [deleteData, setDeleteData] = useState(false);
  useEffect(() => setDeleteData(false), [launch?.id]);
  return (
    <ConfirmDialog
      isOpen={!!launch}
      onOpenChange={(open) => !open && onClose()}
      options={
        launch && {
          title: t("templates.page.remove.title", "Remove {{name}}?", { name: launch.name }),
          confirmLabel: deleteData ? t("templates.page.remove.confirmData", "Remove with Data") : t("templates.page.remove.confirm", "Remove"),
          body: (
            <div className="tpl-remove">
              <p>
                {t(
                  "templates.page.remove.body",
                  {
                    app: "Quayside removes the app {{name}} and forgets its passwords in {{store}}. Its image stays.",
                    other: "Quayside removes the container {{name}} and forgets its passwords in {{store}}. Its image stays.",
                  },
                  { select: launch.kind, name: launch.name, store: credentialStore },
                )}
              </p>
              {launch.volumes.length > 0 && (
                <Checkbox className="checkbox" isSelected={deleteData} onChange={setDeleteData}>
                  {({ isSelected }) => (
                    <>
                      <span className="checkbox-box" aria-hidden="true">
                        {isSelected && <Check size={12} strokeWidth={3} />}
                      </span>
                      <span>
                        <T id="templates.page.remove.deleteData" message="Also delete its data in {{volumes}}" values={{ volumes: <span className="mono">{launch.volumes.join(", ")}</span> }} />
                      </span>
                    </>
                  )}
                </Checkbox>
              )}
            </div>
          ),
        }
      }
      onConfirm={() => {
        if (!launch) return;
        const keep = deleteData;
        runTask(engine, t("templates.page.remove.job", "Remove {{name}}", { name: launch.name }), () => templatesApi.remove(engine, launch.id, keep), {
          title: t("templates.page.remove.done", "Removed {{name}}", { name: launch.name }),
          invalidate: ["containers", "volumes", "apps", "templates-launches"],
        });
      }}
    />
  );
}

/** What the last check for newer versions found, said once in a polite status line. */
function NewerStatus({ data, error, checking, catalog }: { data: NewerTags | undefined; error: EngineErrorPayload | null; checking: boolean; catalog: Catalog | undefined }) {
  const t = useT();
  const nameOf = (id: string) => catalog?.templates.find((x) => x.id === id)?.name ?? id;
  let text: string | null = null;
  if (!checking && error) text = t("templates.page.newer.error", "Quayside couldn't check for newer versions: {{message}}", { message: error.message });
  else if (!checking && data) {
    const found = data.templates.length;
    const everyFailed = data.failed.length > 0 && !!catalog && data.failed.length >= catalog.templates.filter((x) => x.kind === "container").length;
    const lead =
      found > 0
        ? t("templates.page.newer.found", { one: "{{count}} template has a newer version.", other: "{{count}} templates have a newer version." }, { count: found })
        : everyFailed
          ? null
          : t("templates.page.newer.none", "Every template uses its newest version.");
    const failed = everyFailed
      ? t("templates.page.newer.offline", "Quayside couldn't reach the registries. Check this computer's connection, then try again.")
      : data.failed.length
        ? t("templates.page.newer.failed", "Quayside couldn't reach the registry for {{templates}}.", { templates: formatList(data.failed.map(nameOf)) })
        : null;
    text = [lead, failed].filter(Boolean).join(" ") || null;
  }
  // The region stays in the page, so the line is announced when it appears. Empty, it's taken out
  // of the page's flow, so it adds no gap.
  return (
    <p className="muted tpl-newer-status" role="status">
      {text}
    </p>
  );
}

/** The Category menu's All Categories, which no category's id can be. */
const EVERY_CATEGORY = "*";
const KINDS = ["all", "container", "stack"] as const;
const SORTS = ["category", "name", "size"] as const;

type Write = ReturnType<typeof useParamWriter>;

/** How long the filter box waits after the last key before it writes `?q=`. */
const QUERY_WRITE_MS = 300;

/**
 * The filter box's text, kept here and sent to the URL once typing pauses, so a keystroke renders the
 * page once instead of again when the URL catches up. A navigation lands after the keystroke that
 * caused it, so a field read straight from the URL would lose keys typed meanwhile. The URL wins when
 * it changes on its own (Back, a link), and the write still waiting is dropped.
 */
function useQueryText(urlQuery: string, write: Write) {
  const [query, setQuery] = useState(urlQuery);
  const sent = useRef<{ q: string; at: number }[]>([]);
  const waiting = useRef(0);
  useEffect(() => () => window.clearTimeout(waiting.current), []);
  useEffect(() => {
    const now = Date.now();
    const pending = sent.current.filter((s) => now - s.at < 2000);
    const at = pending.findIndex((s) => s.q === urlQuery);
    if (at >= 0) sent.current = pending.slice(at + 1);
    else {
      sent.current = [];
      window.clearTimeout(waiting.current);
      setQuery(urlQuery);
    }
  }, [urlQuery]);
  /** Sets the text. Another change to the URL comes with it, written at once in the same write. */
  const set = (q: string, also?: (params: URLSearchParams) => void) => {
    setQuery(q);
    window.clearTimeout(waiting.current);
    const send = () => {
      sent.current.push({ q, at: Date.now() });
      write((p) => {
        if (q) p.set("q", q);
        else p.delete("q");
        also?.(p);
      });
    };
    if (also) send();
    else waiting.current = window.setTimeout(send, QUERY_WRITE_MS);
  };
  return [query, set] as const;
}

export function TemplatesPage() {
  const t = useT();
  const { tag } = useLanguage();
  const engine = useActiveKind();
  const catalog = useTemplateCatalog();
  const launches = useLaunches();
  const newer = useNewerTags();
  const flights = useFlights();
  const [params] = useSearchParams();
  // Typing, picking, clearing and following a link write to the URL one after another, each on top of the last.
  const write = useParamWriter();
  const toolbar = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useQueryText(params.get("q") ?? "", write);
  const [dialog, setDialog] = useState<DialogState | null>(null);
  const [openLaunch, setOpenLaunch] = useState<string | null>(null);
  const [highlight, setHighlight] = useState<string | null>(null);
  const [removing, setRemoving] = useState<Launch | null>(null);

  // ?launch=<name> opens that launch's connection; when nothing has that name, a template with that
  // id opens its Launch dialog (an agent sends people here to accept a license). ?template=<id> opens it too.
  const wantLaunch = params.get("launch");
  const wantTemplate = params.get("template");
  useEffect(() => {
    if ((!wantLaunch && !wantTemplate) || !catalog.data || !launches.data) return;
    const found = wantLaunch ? launches.data.find((l) => l.name === wantLaunch) : undefined;
    const template = catalog.data.templates.find((t) => t.id === (wantTemplate ?? (found ? null : wantLaunch)));
    if (found) {
      setOpenLaunch(found.id);
      setHighlight(found.id);
    } else if (template && template.support === "available") {
      setDialog({ template: template.id, flight: null });
    }
    write((p) => {
      p.delete("launch");
      p.delete("template");
    });
  }, [wantLaunch, wantTemplate, catalog.data, launches.data, write]);

  const mine = flights.filter((f) => f.engine === engine && f.status !== "succeeded");
  const list = launches.data ?? [];
  const launchedIds = useMemo(() => new Set((launches.data ?? []).map((l) => l.template)), [launches.data]);
  const launchedCount = useMemo(() => {
    const counts = new Map<string, number>();
    for (const l of launches.data ?? []) counts.set(l.template, (counts.get(l.template) ?? 0) + 1);
    return counts;
  }, [launches.data]);
  // The URL's other choices: `q` catching up with the filter box doesn't filter the list again.
  const choices = useMemo(() => {
    const rest = new URLSearchParams(params);
    rest.delete("q");
    return rest.toString();
  }, [params]);
  const filters = useMemo(() => (catalog.data ? { ...readFilters(new URLSearchParams(choices), catalog.data), query } : null), [choices, catalog.data, query]);
  const view = useMemo(() => (catalog.data && filters ? viewTemplates(catalog.data, filters, launchedIds) : null), [catalog.data, filters, launchedIds]);
  const dialogTemplate = dialog && catalog.data?.templates.find((t) => t.id === dialog.template);
  const total = catalog.data?.templates.length ?? 0;
  const launchTemplate = useCallback((id: string) => setDialog({ template: id, flight: null }), []);

  const change = (next: Partial<Omit<TemplateFilters, "query">>) => write((p) => catalog.data && writeFilters(p, next, catalog.data));
  const focusSearch = () => toolbar.current?.querySelector<HTMLInputElement>("input")?.focus();
  const categoryName = (id: string) => catalog.data?.categories.find((c) => c.id === id)?.name ?? id;
  const kindLabels: Record<KindFilter, string> = {
    all: t("templates.page.kind.all", "All"),
    container: t("templates.page.kind.containers", "Containers"),
    // A Compose template, tagged App on its row; "Stacks" is a category of some of them.
    stack: t("templates.page.kind.apps", "Apps"),
  };
  const traitLabels: Record<Trait, string> = {
    "runs-here": t("templates.page.filters.runsHere", "Runs on This Computer"),
    web: t("templates.page.filters.web", "Has a Web Page"),
    "no-sign-in": t("templates.page.filters.noSignIn", "No Sign-In"),
    "no-license": t("templates.page.filters.noLicense", "No License to Accept"),
    launched: t("templates.page.filters.launched", "Launched"),
  };
  const sortLabels: Record<TemplateSort, string> = {
    category: t("templates.page.sort.category", "By Category"),
    name: t("templates.page.sort.name", "By Name"),
    size: t("templates.page.sort.size", "By Download Size"),
  };
  const counted = (label: string, count: number) => t("templates.page.menu.count", { one: "{{label}}, {{count}} template", other: "{{label}}, {{count}} templates" }, { label, count });
  const chips: FilterChip[] = filters
    ? [
        ...(filters.kind !== "all" ? [{ id: "kind", label: kindLabels[filters.kind], onRemove: () => change({ kind: "all" }) }] : []),
        ...(filters.category ? [{ id: "category", label: categoryName(filters.category), onRemove: () => change({ category: null }) }] : []),
        ...filters.traits.map((x) => ({ id: x, label: traitLabels[x], onRemove: () => change({ traits: filters.traits.filter((y) => y !== x) }) })),
      ]
    : [];
  const clearFilters = () => change({ kind: "all", category: null, traits: [] });
  // From an empty result: the text goes too, so the next thing on screen is the whole catalog.
  const clearAll = () => {
    setQuery("", (p) => catalog.data && writeFilters(p, { kind: "all", category: null, traits: [] }, catalog.data));
    focusSearch();
  };
  const searched = query.trim();
  // After a colon, so English lists them with commas alone, as the docs write lists.
  const listed = new Intl.ListFormat(tag, { type: "conjunction", style: "narrow" }).format(chips.map((c) => c.label));
  const noResultsFact = !chips.length ? (
    <T id="templates.page.noResults.query" message="No templates match “{{query}}”." values={{ query: <span className="no-results-query">{searched}</span> }} />
  ) : searched ? (
    <T id="templates.page.noResults.queryFilters" message="No templates match “{{query}}” with these filters on: {{filters}}." values={{ query: <span className="no-results-query">{searched}</span>, filters: listed }} />
  ) : (
    t("templates.page.noResults.filters", "No templates match these filters: {{filters}}.", { filters: listed })
  );
  // Launched needs the launches before it can say what matches.
  const waiting = catalog.isPending || (!!filters?.traits.includes("launched") && launches.isPending);

  // A finished launch shows its connection without another click.
  useEffect(() => {
    const done = flights.find((f) => f.status === "succeeded" && f.launch && f.engine === engine && f.key === dialog?.flight);
    if (done?.launch) setOpenLaunch(done.launch.id);
  }, [flights, dialog?.flight, engine]);

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="templates">{t("templates.page.title", "Templates")}</PageHeading>
          {catalog.data && <span className="page-meta">{t("templates.page.count", { one: "{{count}} template", other: "{{count}} templates" }, { count: total })}</span>}
        </div>
        <div className="header-actions">
          <DocsButton />
          {catalog.data && (
            <Button icon={CircleArrowUp} isPending={newer.checking} onPress={() => newer.check.mutate()}>
              {newer.checking ? t("templates.page.newer.checking", "Checking…") : t("templates.page.newer.check", "Check for Newer Versions")}
            </Button>
          )}
        </div>
      </header>
      <p className="muted page-lede">
        {t(
          "templates.page.lede",
          "Databases, message brokers, cloud emulators and dashboards, each pinned to an image Quayside has tested. Launch one and Quayside downloads it, makes its passwords and hands you the connection string once it's ready.",
        )}
      </p>
      <NewerStatus data={newer.data} error={newer.error} checking={newer.checking} catalog={catalog.data} />

      {(list.length > 0 || mine.length > 0) && catalog.data && (
        // The id keeps the folded state the same in every language.
        <Section id="launched" title={t("templates.page.launched.title", "Launched")} count={list.length + mine.length}>
          <ul className="storage-rows tpl-launches" aria-label={t("templates.page.launched.label", "Launched from templates")}>
            {mine.map((f) => (
              <FlightRow key={f.key} flight={f} catalog={catalog.data!} onShow={() => setDialog({ template: f.template, flight: f.key })} />
            ))}
            {list.map((l) => (
              <LaunchRow
                key={l.id}
                launch={l}
                engine={engine}
                open={openLaunch === l.id}
                highlight={highlight === l.id}
                onToggle={() => setOpenLaunch((id) => (id === l.id ? null : l.id))}
                onRemove={() => setRemoving(l)}
              />
            ))}
          </ul>
        </Section>
      )}

      {catalog.data && filters && view && (
        <div ref={toolbar} className="toolbar tpl-toolbar" role="search">
          <SearchFilter
            label={t("templates.page.filter.label", "Filter templates")}
            value={query}
            onChange={setQuery}
            placeholder={t("templates.page.filter.placeholder", "Filter templates…")}
          />
          <Segmented<KindFilter>
            label={t("templates.page.kind.label", "Kind of template")}
            value={filters.kind}
            onChange={(kind) => change({ kind })}
            options={KINDS.map((id) => ({ id, label: kindLabels[id] }))}
          />
          <ChoiceMenu
            text={filters.category ? categoryName(filters.category) : t("templates.page.category.all", "All Categories")}
            triggerLabel={t("templates.page.category.trigger", "Category: {{category}}", {
              category: filters.category ? categoryName(filters.category) : t("templates.page.category.all", "All Categories"),
            })}
            mode="single"
            choices={[
              {
                id: EVERY_CATEGORY,
                label: t("templates.page.category.all", "All Categories"),
                count: view.counts.everyCategory,
                name: counted(t("templates.page.category.all", "All Categories"), view.counts.everyCategory),
                separatorAfter: true,
              },
              ...catalog.data.categories.map((c) => ({ id: c.id, label: c.name, count: view.counts.categories[c.id] ?? 0, name: counted(c.name, view.counts.categories[c.id] ?? 0) })),
            ]}
            selected={[filters.category ?? EVERY_CATEGORY]}
            onChange={([id]) => change({ category: !id || id === EVERY_CATEGORY ? null : id })}
          />
          <ChoiceMenu<Trait>
            text={t("templates.page.filters.label", "Filters")}
            triggerLabel={t("templates.page.filters.trigger", { "=0": "Filters", other: "Filters, {{count}} on" }, { count: filters.traits.length })}
            icon={ListFilter}
            badge={filters.traits.length}
            mode="multiple"
            choices={TRAITS.map((x) => ({ id: x, label: traitLabels[x], count: view.counts.traits[x], name: counted(traitLabels[x], view.counts.traits[x]) }))}
            selected={filters.traits}
            onChange={(traits) => change({ traits })}
          />
          <span className="toolbar-spacer" />
          <ChoiceMenu<TemplateSort>
            text={sortLabels[filters.sort]}
            triggerLabel={t("templates.page.sort.trigger", "Sort: {{sort}}", { sort: sortLabels[filters.sort] })}
            icon={ArrowDownUp}
            mode="single"
            choices={SORTS.map((id) => ({ id, label: sortLabels[id] }))}
            selected={[filters.sort]}
            onChange={([sort]) => sort && change({ sort })}
          />
        </div>
      )}
      {filters && (
        <FilterChips
          label={t("templates.page.chips.label", "Filters that are on")}
          chips={chips}
          removeLabel={(chip) => t("templates.page.chips.remove", "Remove filter: {{filter}}", { filter: chip.label })}
          clearLabel={t("templates.page.chips.clear", "Clear Filters")}
          onClear={clearFilters}
          onEmpty={focusSearch}
        />
      )}

      {waiting ? (
        <SkeletonRows rows={6} label={t("templates.page.loading", "Loading templates")} />
      ) : catalog.error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={t("templates.page.error.title", "Couldn't read the templates")}
          actions={
            <Button size="sm" onPress={() => void catalog.refetch()}>
              {t("templates.page.error.retry", "Try Again")}
            </Button>
          }
        >
          {catalog.error.message}
        </Banner>
      ) : total === 0 ? (
        <EmptyState title={t("templates.page.empty.title", "No templates")}>{t("templates.page.empty.body", "This build of Quayside has no templates.")}</EmptyState>
      ) : !view || view.shown.length === 0 ? (
        <NoResults query={query} what={t("templates.page.filter.what", "templates")} fact={noResultsFact} onClear={clearAll} clearLabel={chips.length ? t("templates.page.chips.clear", "Clear Filters") : undefined} />
      ) : view.groups ? (
        view.groups.map((g) => (
          <Section key={g.id} id={`category-${g.id}`} title={g.name} count={g.templates.length}>
            <ul className="storage-rows tpl-rows" aria-label={g.name}>
              {g.templates.map((template) => (
                <TemplateRow key={template.id} template={template} arch={catalog.data!.arch} engine={engine} launched={launchedCount.get(template.id) ?? 0} newer={newer.byTemplate.get(template.id)} onLaunch={launchTemplate} />
              ))}
            </ul>
          </Section>
        ))
      ) : (
        <ul
          className="storage-rows tpl-rows"
          aria-label={filters?.sort === "size" ? t("templates.page.list.bySize", "Templates by download size, smallest first") : t("templates.page.list.byName", "Templates by name")}
        >
          {view.shown.map((template) => (
            <TemplateRow
              key={template.id}
              template={template}
              arch={catalog.data!.arch}
              engine={engine}
              launched={launchedCount.get(template.id) ?? 0}
              category={categoryName(template.category)}
              newer={newer.byTemplate.get(template.id)}
              onLaunch={launchTemplate}
            />
          ))}
        </ul>
      )}

      {dialog && dialogTemplate && (
        <LaunchDialog
          template={dialogTemplate}
          newer={newer.byTemplate.get(dialogTemplate.id)}
          flightKey={dialog.flight}
          onFlight={(flight) => setDialog({ ...dialog, flight: flight || null })}
          onClose={() => {
            const f = dialog.flight ? flightStore.get(dialog.flight) : undefined;
            if (f?.status === "succeeded" && f.launch) setHighlight(f.launch.id);
            setDialog(null);
          }}
        />
      )}
      <RemoveDialog launch={removing} onClose={() => setRemoving(null)} />
    </div>
  );
}
