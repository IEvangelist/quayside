import { openUrl } from "@tauri-apps/plugin-opener";
import { Ban, Check, CircleCheck, Cpu, ExternalLink, MoreHorizontal, Play, Plug, Trash2, TriangleExclamationPoint, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Checkbox } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { NoResults } from "../components/NoResults";
import { PageHeading } from "../components/PageHeading";
import { Section } from "../components/Section";
import { Lamp, type LampSpec } from "../components/status";
import { ConnectionPanel, launchLamp, TemplateIconWell } from "../components/TemplateParts";
import { LaunchDialog } from "../components/TemplateLaunch";
import { ActionMenu, Banner, Button, ConfirmDialog, EmptyState, IconButton, SearchFilter, SkeletonRows } from "../components/ui";
import { useActivity } from "../lib/activity";
import { engineNames, type EngineErrorPayload, type EngineKind } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatAge, formatBytes } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { credentialStore } from "../lib/platform";
import { useContainers } from "../lib/queries";
import {
  flightStore,
  groupTemplates,
  launchState,
  runsHere,
  templatesApi,
  useFlights,
  useLaunches,
  useTemplateCatalog,
  type Catalog,
  type Flight,
  type Launch,
  type Template,
} from "../lib/templates";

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

function TemplateRow({ template, arch, engine, launched, onLaunch }: { template: Template; arch: string; engine: EngineKind; launched: number; onLaunch: () => void }) {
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
        </span>
        <span>{template.summary}</span>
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
      <Button icon={Play} isDisabled={!!unsupported} onPress={onLaunch} aria-label={t("templates.page.row.launchLabel", "Launch {{name}}…", { name: template.name })}>
        {t("templates.page.row.launch", "Launch…")}
      </Button>
    </li>
  );
}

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

export function TemplatesPage() {
  const t = useT();
  const engine = useActiveKind();
  const catalog = useTemplateCatalog();
  const launches = useLaunches();
  const flights = useFlights();
  const [params, setParams] = useSearchParams();
  const query = params.get("q") ?? "";
  const [dialog, setDialog] = useState<DialogState | null>(null);
  const [openLaunch, setOpenLaunch] = useState<string | null>(null);
  const [highlight, setHighlight] = useState<string | null>(null);
  const [removing, setRemoving] = useState<Launch | null>(null);

  const setQuery = (q: string) =>
    setParams(
      (p) => {
        if (q) p.set("q", q);
        else p.delete("q");
        return p;
      },
      { replace: true },
    );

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
    setParams(
      (p) => {
        p.delete("launch");
        p.delete("template");
        return p;
      },
      { replace: true },
    );
  }, [wantLaunch, wantTemplate, catalog.data, launches.data, setParams]);

  const groups = useMemo(() => (catalog.data ? groupTemplates(catalog.data, query) : []), [catalog.data, query]);
  const mine = flights.filter((f) => f.engine === engine && f.status !== "succeeded");
  const list = launches.data ?? [];
  const launchedCount = (id: string) => list.filter((l) => l.template === id).length;
  const dialogTemplate = dialog && catalog.data?.templates.find((t) => t.id === dialog.template);
  const total = catalog.data?.templates.length ?? 0;

  // A finished launch shows its connection without another click.
  useEffect(() => {
    const done = flights.find((f) => f.status === "succeeded" && f.launch && f.engine === engine && f.key === dialog?.flight);
    if (done?.launch) setOpenLaunch(done.launch.id);
  }, [flights, dialog?.flight, engine]);

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>{t("templates.page.title", "Templates")}</PageHeading>
          {catalog.data && <span className="page-meta">{t("templates.page.count", { one: "{{count}} template", other: "{{count}} templates" }, { count: total })}</span>}
        </div>
      </header>
      <p className="muted page-lede">
        {t(
          "templates.page.lede",
          "Databases, message brokers, cloud emulators and dashboards, each pinned to an image Quayside has tested. Launch one and Quayside downloads it, makes its passwords and hands you the connection string once it's ready.",
        )}
      </p>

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

      {catalog.data && (
        <div className="toolbar" role="search">
          <SearchFilter
            label={t("templates.page.filter.label", "Filter templates")}
            value={query}
            onChange={setQuery}
            placeholder={t("templates.page.filter.placeholder", "Filter templates…")}
          />
        </div>
      )}

      {catalog.isPending ? (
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
      ) : groups.length === 0 ? (
        <NoResults
          query={query}
          what="templates"
          fact={query.trim() ? <T id="templates.page.noResults.query" message="No templates match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("templates.page.noResults.filters", "No templates match these filters.")}
          onClear={() => setQuery("")}
        />
      ) : (
        groups.map((g) => (
          <Section key={g.id} id={`category-${g.id}`} title={g.name} count={g.templates.length}>
            <ul className="storage-rows tpl-rows" aria-label={g.name}>
              {g.templates.map((template) => (
                <TemplateRow
                  key={template.id}
                  template={template}
                  arch={catalog.data!.arch}
                  engine={engine}
                  launched={launchedCount(template.id)}
                  onLaunch={() => setDialog({ template: template.id, flight: null })}
                />
              ))}
            </ul>
          </Section>
        ))
      )}

      {dialog && dialogTemplate && (
        <LaunchDialog
          template={dialogTemplate}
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
