import { useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { AppWindow, ArrowDownWideNarrow, BadgeCheck, CloudOff, Download, ExternalLink, LoaderCircle, Package, Plug, Puzzle, RotateCw, Trash, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { Breadcrumb, Breadcrumbs, Form, Input, Link, Tab, TabList, TabPanel, Tabs, TextField, type Key } from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { PageHeading } from "../components/PageHeading";
import { Lamp, type LampSpec } from "../components/status";
import { Banner, Button, EmptyState, SearchFilter, Segmented } from "../components/ui";
import { api, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { DOCKER_API_KEY, useDockerApi } from "../lib/dockerApi";
import { useActiveKind } from "../lib/engine";
import {
  dialogOptions,
  EXTENSIONS_KEY,
  extApi,
  navigateTarget,
  permissionLines,
  useExtensionCatalog,
  useExtensionIcon,
  useExtensions,
  type CatalogEntry,
  type ExecCall,
  type ExecTarget,
  type Extension,
  type RoundedPulls,
} from "../lib/extensions";
import { formatCount } from "../lib/format";
import { matches } from "../lib/list";
import { exactPulls, useExactPulls, useMarketplaceOrder, type MarketplaceSort, type PullsState } from "../lib/marketplacePulls";
import { useUi } from "../lib/ui";
import { useQuaysideExtensions } from "../lib/quaysideExtensions";
import { T, t, useT } from "../lib/i18n";
import { useTitleSubject } from "../lib/titles";
import { formatLocale } from "../lib/locale";
import { FolderButton, QuaysideCard, useQuaysideActions, useQuaysideInstall } from "../components/extensions/Installed";
import { useReviewDialog } from "../components/extensions/Review";

/** Extensions (docs/extensions.md): Docker Desktop extensions, installed from Docker Hub's catalog or any image, each shown in its own frame. With Quayside extensions on in Labs, Quayside's own (docs/extension-api.md) list beside them. */

/** "12.4K", "2.5M", in the window's language. */
const compact = (n: number) => new Intl.NumberFormat(formatLocale(), { notation: "compact", maximumFractionDigits: 1 }).format(n);

function ExtensionIcon({ ext, size = 20 }: { ext: Extension; size?: number }) {
  const icon = useExtensionIcon(ext.id, !!ext.icon);
  return icon.data ? <img src={icon.data} alt="" width={size} height={size} className="extension-icon" /> : <Puzzle size={size} className="extension-icon" aria-hidden="true" />;
}

/** The engine's Docker API, which extensions reach the engine through, with a way to turn it on. */
function ApiBanner() {
  const t = useT();
  const status = useDockerApi().data;
  const client = useQueryClient();
  const { notify } = useActivity();
  if (!status || status.endpoints[0]?.state === "listening") return null;
  const off = !status.enabled;
  return (
    <Banner
      tone="warn"
      icon={Plug}
      title={off ? t("extensions.apiBanner.extensionsNeedQuaysidesDocker", "Extensions need Quayside's Docker API") : t("extensions.apiBanner.quaysidesDockerApiIsnt", "Quayside's Docker API isn't listening")}
      actions={
        off && (
          <Button
            size="sm"
            variant="primary"
            onPress={async () => {
              try {
                client.setQueryData(DOCKER_API_KEY, await api.dockerApiSet(true, status.claimDefault));
              } catch (e) {
                notify({ tone: "danger", title: t("extensions.apiBanner.couldntTurnDockerApi", "Couldn't turn on the Docker API"), description: (e as EngineErrorPayload).message }, "failure");
              }
            }}
          >
            {t("extensions.apiBanner.turnOn", "Turn On")}
          </Button>
        )
      }
    >
      {off ? t("extensions.apiBanner.theirBackendsDockerCommands", "Their backends and docker commands reach the engine through it, as they reach Docker Desktop's.") : (status.endpoints[0]?.reason ?? t("extensions.apiBanner.checkSettings", "Check Settings > Docker API."))}
    </Banner>
  );
}

/** Install: pull and unpack, show what it gets, then keep it and start its backend. */
function useInstall() {
  const t = useT();
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const { confirm } = useUi();
  const client = useQueryClient();
  return (image: string) => {
    const kind = engine ?? "wslc";
    runTask(
      kind,
      t("extensions.install.task", "Install {{image}}", { image }),
      async (jobId, onOutput) => {
        const prepared = await extApi.prepare(kind, image, jobId, onOutput);
        const ext = prepared.extension;
        const from = <span className="mono">{ext.image}</span>;
        const ok = await confirm({
          title: prepared.replaces ? t("extensions.install.updateTitle", "Update {{title}}?", { title: ext.title }) : t("extensions.install.installTitle", "Install {{title}}?", { title: ext.title }),
          body: (
            <>
              <p>
                {ext.vendor ? (
                  prepared.replaces ? (
                    <T id="extensions.install.fromVendorReplacing" message="{{vendor}}'s extension, from {{image}}, replacing {{replaces}}." values={{ vendor: ext.vendor, image: from, replaces: prepared.replaces }} />
                  ) : (
                    <T id="extensions.install.fromVendor" message="{{vendor}}'s extension, from {{image}}." values={{ vendor: ext.vendor, image: from }} />
                  )
                ) : prepared.replaces ? (
                  <T id="extensions.install.fromImageReplacing" message="This extension, from {{image}}, replacing {{replaces}}." values={{ image: from, replaces: prepared.replaces }} />
                ) : (
                  <T id="extensions.install.fromImage" message="This extension, from {{image}}." values={{ image: from }} />
                )}
              </p>
              <ul className="extension-permissions">
                {permissionLines(prepared.permissions, ext).map((line) => (
                  <li key={line}>{line}</li>
                ))}
              </ul>
            </>
          ),
          confirmLabel: prepared.replaces ? t("extensions.install.update", "Update") : t("extensions.install.install", "Install"),
          tone: "primary",
        });
        if (!ok) {
          await extApi.discard(ext.id);
          throw { code: "cancelled", message: t("extensions.install.notInstalled", "Not installed"), detail: null } satisfies EngineErrorPayload;
        }
        await extApi.install(ext.id, jobId, onOutput);
        await client.invalidateQueries({ queryKey: EXTENSIONS_KEY });
      },
      { title: t("extensions.install.installed", "Installed {{image}}", { image }), action: { label: t("extensions.install.viewExtensions", "View Extensions"), href: "/extensions" }, invalidate: ["images"] },
    );
  };
}

function useRemove() {
  const t = useT();
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const { confirm } = useUi();
  const client = useQueryClient();
  return async (ext: Extension) => {
    const ok = await confirm({
      title: t("extensions.remove.confirmTitle", "Remove {{title}}?", { title: ext.title }),
      body: ext.backend
        ? t("extensions.remove.bodyBackend", "Quayside stops its backend, deletes its volumes, deletes its files and removes {{image}}.", { image: ext.image })
        : t("extensions.remove.body", "Quayside deletes its files and removes {{image}}.", { image: ext.image }),
      confirmLabel: t("extensions.remove.remove", "Remove"),
    });
    if (!ok) return;
    runTask(
      engine ?? "wslc",
      t("extensions.remove.task", "Remove {{title}}", { title: ext.title }),
      (jobId, onOutput) => extApi.remove(engine ?? "wslc", ext.id, jobId, onOutput).finally(() => void client.invalidateQueries({ queryKey: EXTENSIONS_KEY })),
      { title: t("extensions.remove.removed", "Removed {{title}}", { title: ext.title }), invalidate: ["images", "containers", "volumes"] },
    );
  };
}

function useRestart() {
  const t = useT();
  const engine = useActiveKind();
  const { runTask } = useActivity();
  return (ext: Extension) => runTask(engine ?? "wslc", t("extensions.restart.restartBackend", "Restart {{title}}'s backend", { title: ext.title }), (jobId, onOutput) => extApi.restart(ext.id, jobId, onOutput), { title: t("extensions.restart.backendRunning", "{{title}}'s backend is running", { title: ext.title }), invalidate: ["containers"] });
}

function InstalledCard({ ext, kind }: { ext: Extension; kind?: boolean }) {
  const t = useT();
  const navigate = useNavigate();
  const remove = useRemove();
  const restart = useRestart();
  return (
    <article className="repo-card extension-card" aria-label={ext.title}>
      <span className="repo-card-head">
        <ExtensionIcon ext={ext} />
        <span className="repo-card-name">{ext.title}</span>
        {kind && (
          <span className="qext-chips">
            <span className="labs-chip stencil qext-chip" data-tone="kind">
              {t("extensions.card.kindDocker", "Docker")}
            </span>
          </span>
        )}
      </span>
      {ext.vendor && <span className="subtle extension-vendor">{ext.vendor}</span>}
      <span className="repo-card-desc">{ext.description || <span className="subtle">{t("extensions.installedCard.noDescription", "No description")}</span>}</span>
      <span className="mono subtle truncate extension-image" translate="no">
        {ext.image}
      </span>
      <span className="extension-actions">
        {ext.ui && (
          <Button size="sm" variant="primary" onPress={() => navigate(`/extensions/${ext.id}`)}>
            {t("extensions.installedCard.open", "Open")}
          </Button>
        )}
        {ext.backend && (
          <Button size="sm" icon={RotateCw} onPress={() => restart(ext)}>
            {t("extensions.installedCard.restart", "Restart")}
          </Button>
        )}
        <Button size="sm" variant="quiet" icon={Trash} onPress={() => void remove(ext)}>
          {t("extensions.installedCard.remove", "Remove")}
        </Button>
      </span>
    </article>
  );
}

/** An extension's pulls: the exact count in the window's compact form, with the whole number in its tooltip and for screen readers, or the catalog's rounded figure as Docker Hub wrote it until then. Nothing when neither is known. */
function Pulls({ exact, rounded }: { exact: number | null; rounded: RoundedPulls | null }) {
  const t = useT();
  if (exact == null && !rounded) return null;
  const words = (pulls: string, count: number) => t("extensions.catalogCard.pullCount", { "=1": "{{pulls}} pull", other: "{{pulls}} pulls" }, { pulls, count });
  if (exact == null) {
    return (
      <span className="repo-card-stats num">
        <span className="extension-pulls" title={t("extensions.catalogCard.roundedTitle", "Docker Hub's catalog rounds this count")}>
          <Download size={12} aria-hidden="true" /> {words(rounded!.text, rounded!.about)}
        </span>
      </span>
    );
  }
  const whole = words(formatCount(exact), exact);
  return (
    <span className="repo-card-stats num">
      <span className="extension-pulls" title={whole} data-exact="">
        <Download size={12} aria-hidden="true" /> <span aria-hidden="true">{words(compact(exact), exact)}</span>
        <span className="visually-hidden">{whole}</span>
      </span>
    </span>
  );
}

function CatalogCard({ entry, exact, installed, onInstall }: { entry: CatalogEntry; exact: number | null; installed: Extension | undefined; onInstall: () => void }) {
  const t = useT();
  const navigate = useNavigate();
  return (
    <article className="repo-card extension-card" aria-label={entry.title}>
      <span className="repo-card-head">
        {entry.logo ? <img src={entry.logo} alt="" width={20} height={20} className="extension-icon" loading="lazy" /> : <Puzzle size={20} className="extension-icon" aria-hidden="true" />}
        <span className="repo-card-name">{entry.title}</span>
        {entry.reviewed && <BadgeCheck size={14} className="repo-official" aria-label={t("extensions.catalogCard.reviewedDocker", "Reviewed by Docker")} />}
      </span>
      {entry.publisher && <span className="subtle extension-vendor">{entry.publisher}</span>}
      <span className="repo-card-desc">{entry.description || <span className="subtle">{t("extensions.catalogCard.noDescription", "No description")}</span>}</span>
      <span className="extension-actions">
        {installed ? (
          <Button size="sm" onPress={() => navigate(installed.ui ? `/extensions/${installed.id}` : "/extensions")}>
            {installed.ui ? t("extensions.catalogCard.open", "Open") : t("extensions.catalogCard.installed", "Installed")}
          </Button>
        ) : (
          <Button size="sm" icon={Download} onPress={onInstall}>
            {t("extensions.catalogCard.install", "Install")}
          </Button>
        )}
        <Pulls exact={exact} rounded={entry.roundedPulls} />
      </span>
    </article>
  );
}

function InstallFromImage({ onInstall, quayside }: { onInstall: (image: string) => void; quayside?: boolean }) {
  const t = useT();
  const [image, setImage] = useState("");
  return (
    <Form
      className="extension-from-image"
      onSubmit={(e) => {
        e.preventDefault();
        if (image.trim()) onInstall(image.trim());
        setImage("");
      }}
    >
      <TextField className="field" aria-label={t("extensions.installFromImage.extensionImage", "Extension image")} value={image} onChange={setImage}>
        <Input
          className="input mono"
          placeholder={
            quayside
              ? t("extensions.image.placeholderQuayside", "Install from an image, a Quayside or Docker Desktop extension")
              : t("extensions.image.placeholder", "Install from an image, like docker/disk-usage-extension:0.2.9")
          }
          spellCheck={false}
          autoComplete="off"
        />
      </TextField>
      <Button type="submit" icon={Package} isDisabled={!image.trim()}>
        {t("extensions.installFromImage.install", "Install")}
      </Button>
    </Form>
  );
}

/** What's happening to the exact counts, beside the sort: read in the background, so only a wait or a failure stays on screen. */
function PullsStatus({ state }: { state: PullsState }) {
  const t = useT();
  const spec: LampSpec | null =
    state.phase === "reading"
      ? { tone: "idle", label: t("extensions.marketplace.readingPulls", "Reading exact pull counts from Docker Hub…"), icon: LoaderCircle, spin: true }
      : state.phase === "limited"
        ? { tone: "warn", label: t("extensions.marketplace.pullsLimited", "Docker Hub is limiting requests, so some counts stay rounded for now."), icon: TriangleExclamationPoint }
        : state.phase === "unreachable"
          ? { tone: "warn", label: t("extensions.marketplace.pullsUnreachable", "Couldn't reach Docker Hub for exact counts, so they stay rounded."), icon: CloudOff }
          : null;
  return (
    <span role="status" className="marketplace-pulls-status">
      {spec && <Lamp spec={spec} size={12} />}
    </span>
  );
}

function Marketplace({ installed, onInstallImage, quayside }: { installed: Extension[]; onInstallImage?: (image: string) => void; quayside?: boolean }) {
  const t = useT();
  const catalog = useExtensionCatalog();
  const install = useInstall();
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<MarketplaceSort>("pulls");
  const pulls = useExactPulls(catalog.data);
  const { ordered, outOfOrder, sortAgain } = useMarketplaceOrder(catalog.data, sort, pulls);
  const shown = ordered.filter((e) => matches(query, e.title, e.image, e.publisher, e.description, ...e.categories));
  const byRepo = useMemo(() => new Map(installed.map((x) => [x.image.replace(/:[^:/@]+$/, "").replace(/@.*$/, ""), x])), [installed]);
  return (
    <>
      <div className="explore-search" role="search">
        <SearchFilter label={t("extensions.marketplace.searchMarketplace", "Search the Marketplace")} value={query} onChange={setQuery} placeholder={t("extensions.marketplace.searchExtensions", "Search extensions…")} />
        <span className="subtle explore-status" aria-live="polite">
          {catalog.data ? t("extensions.marketplace.count", { "=1": "{{count}} extension", other: "{{count}} extensions" }, { count: shown.length }) : ""}
        </span>
      </div>
      <InstallFromImage onInstall={onInstallImage ?? install} quayside={quayside} />
      {catalog.data && catalog.data.length > 0 && (
        <div className="marketplace-bar">
          <Segmented<MarketplaceSort>
            label={t("extensions.marketplace.sort", "Sort")}
            value={sort}
            onChange={setSort}
            options={[
              { id: "pulls", label: t("extensions.marketplace.sortPulls", "Most Pulled") },
              { id: "name", label: t("extensions.marketplace.sortName", "Name") },
            ]}
          />
          {outOfOrder && pulls.phase !== "reading" && (
            <Button size="sm" variant="quiet" icon={ArrowDownWideNarrow} onPress={sortAgain}>
              {t("extensions.marketplace.sortAgain", "Sort Again")}
            </Button>
          )}
          <PullsStatus state={pulls} />
        </div>
      )}
      {catalog.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("extensions.marketplace.couldntLoadMarketplace", "Couldn't load the Marketplace")}>
          {(catalog.error as unknown as EngineErrorPayload).message}
        </Banner>
      ) : !catalog.data ? (
        <div className="repo-grid" aria-hidden="true">
          {Array.from({ length: 6 }, (_, i) => (
            <span key={i} className="repo-card skeleton" />
          ))}
        </div>
      ) : shown.length === 0 ? (
        <EmptyState title={t("extensions.marketplace.noExtensionsMatch", "No extensions match")}>{t("extensions.marketplace.tryAnotherWordInstall", "Try another word, or install one by its image above.")}</EmptyState>
      ) : (
        <div className="repo-grid">
          {shown.map((entry) => (
            <CatalogCard key={entry.image} entry={entry} exact={exactPulls(entry, pulls)} installed={byRepo.get(entry.image)} onInstall={() => install(entry.image)} />
          ))}
        </div>
      )}
    </>
  );
}

export function ExtensionsPage() {
  const t = useT();
  const [params, setParams] = useSearchParams();
  const extensions = useExtensions();
  const installed = extensions.data ?? [];
  const quayside = useQuaysideExtensions();
  const own = quayside.data ?? [];
  const [reviewDialog, ask] = useReviewDialog();
  const actions = useQuaysideActions(ask);
  const install = useQuaysideInstall(ask);
  const count = installed.length + own.length;
  const loaded = !!extensions.data && (!quayside.on || !!quayside.data);
  const tab = params.get("tab") ?? (loaded && count === 0 ? "marketplace" : "installed");
  return (
    <div className="page extensions-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="extensions">{t("extensions.title", "Extensions")}</PageHeading>
          <span className="page-meta">
            {quayside.on ? t("extensions.subtitleQuayside", "Quayside and Docker Desktop extensions") : t("extensions.subtitle", "Docker Desktop extensions, on every engine")}
          </span>
        </div>
        {quayside.on && count > 0 && (
          <div className="header-actions">
            <FolderButton onPress={() => void install.fromFolder()} />
          </div>
        )}
      </header>
      <ApiBanner />
      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams({ tab: String(k) }, { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("extensions.extensions", "Extensions")}>
            <Tab id="installed" className="tab">
              {count ? t("extensions.tab.installedCount", "Installed ({{count}})", { count }) : t("extensions.tab.installed", "Installed")}
            </Tab>
            <Tab id="marketplace" className="tab">
              {t("extensions.tab.marketplace", "Marketplace")}
            </Tab>
          </TabList>
        </div>
        <TabPanel id="installed" className="tab-panel explore-panel">
          {count === 0 ? (
            <EmptyState
              title={t("extensions.noExtensionsYet", "No extensions yet")}
              art={<Puzzle size={40} aria-hidden="true" />}
              actions={
                <>
                  <Button variant="primary" onPress={() => setParams({ tab: "marketplace" }, { replace: true })}>
                    {t("extensions.browseMarketplace", "Browse the Marketplace")}
                  </Button>
                  {quayside.on && <FolderButton onPress={() => void install.fromFolder()} />}
                </>
              }
            >
              {quayside.on
                ? t(
                    "extensions.empty.bodyQuayside",
                    "Extensions add pages, tabs, commands and agent tools to Quayside. Install one from an image, or build your own in a folder and install it in dev mode.",
                  )
                : t("extensions.empty.body", "Extensions add tools to Quayside: disk usage, log explorers, security scanners, and more.")}
            </EmptyState>
          ) : (
            <div className="repo-grid">
              {own.map((ext) => (
                <QuaysideCard key={`q-${ext.manifest.id}`} ext={ext} actions={actions} />
              ))}
              {installed.map((ext) => (
                <InstalledCard key={ext.id} ext={ext} kind={quayside.on} />
              ))}
            </div>
          )}
        </TabPanel>
        <TabPanel id="marketplace" className="tab-panel explore-panel">
          <Marketplace installed={installed} onInstallImage={quayside.on ? install.fromImage : undefined} quayside={quayside.on} />
        </TabPanel>
      </Tabs>
      {reviewDialog}
    </div>
  );
}

// ───────────── One extension ─────────────

type DdMessage = { quayside?: string; id: number; method: string; params?: Record<string, unknown> };

function sdkError(e: unknown) {
  const error = e as Partial<EngineErrorPayload> | null;
  return { message: error?.message ?? String(e), detail: error?.detail ?? null };
}

/** Answers the extension's `ddClient` calls (src-tauri/src/extensions/ddclient.js), for this frame and origin only. */
function useBridge(frame: RefObject<HTMLIFrameElement | null>, ext: Extension | undefined, src: string | null | undefined) {
  // Answers come outside a render, so their text is the module's `t`, in the language at the time.
  const navigate = useNavigate();
  const { notify } = useActivity();
  useEffect(() => {
    if (!ext || !src || ext.ui?.external) return;
    const origin = new URL(src).origin;
    const streams = new Map<number, string>();
    const onMessage = (event: MessageEvent) => {
      const win = frame.current?.contentWindow;
      const m = event.data as DdMessage | null;
      if (!win || event.source !== win || event.origin !== origin || m?.quayside !== "dd") return;
      const post = (body: object) => win.postMessage({ quayside: "dd-reply", id: m.id, ...body }, origin);
      const answer = (work: Promise<unknown>) => work.then((result) => post({ result: result ?? null }), (error) => post({ error: sdkError(error) }));
      const p = m.params ?? {};
      switch (m.method) {
        case "exec": {
          const request: ExecCall = { target: p.target as ExecTarget, cmd: String(p.cmd ?? ""), args: Array.isArray(p.args) ? p.args.map(String) : [] };
          if (!p.stream) {
            void answer(extApi.exec(ext.id, request));
            break;
          }
          const jobId = crypto.randomUUID();
          streams.set(m.id, jobId);
          extApi
            .execStream(ext.id, request, jobId, (e) => post({ stream: true, event: e.event, data: e.data }))
            .catch((error) => {
              post({ stream: true, event: "error", data: sdkError(error) });
              post({ stream: true, event: "close", data: -1 });
            })
            .finally(() => streams.delete(m.id));
          break;
        }
        case "close": {
          const jobId = streams.get(m.id);
          if (jobId) void api.cancelJob(jobId);
          break;
        }
        case "list":
          void answer(extApi.listObjects(ext.id, p.what === "images" ? "images" : "containers", p.options ?? {}));
          break;
        case "service":
          void answer(extApi.service(ext.id, { method: String(p.method ?? "GET"), url: String(p.url ?? ""), data: p.data, headers: p.headers as Record<string, string> | undefined }));
          break;
        case "toast": {
          const tone = p.tone === "danger" ? "danger" : p.tone === "warn" ? "warn" : "ok";
          notify({ tone, title: String(p.message ?? ""), description: ext.title }, tone === "danger" ? "failure" : "info");
          post({ result: null });
          break;
        }
        case "navigate": {
          const to = navigateTarget(String(p.route ?? ""), p as { id?: string; tag?: string; tab?: string });
          if (to) navigate(to);
          post(to ? { result: null } : { error: { message: t("extensions.bridge.quaysideHasNoPage", "Quayside has no page for {{route}}.", { route: String(p.route) }) } });
          break;
        }
        case "openDialog":
          void answer(
            openDialog(dialogOptions(p as Parameters<typeof dialogOptions>[0])).then((picked) => {
              const filePaths = picked === null ? [] : Array.isArray(picked) ? picked : [picked];
              return { canceled: filePaths.length === 0, filePaths };
            }),
          );
          break;
        case "openExternal": {
          const url = String(p.url ?? "");
          if (/^https?:\/\//i.test(url)) void openUrl(url);
          post({ result: null });
          break;
        }
        default:
          post({ error: { message: t("extensions.bridge.quaysideDoesntSupportYet", "Quayside doesn't support {{method}} yet.", { method: m.method }) } });
      }
    };
    window.addEventListener("message", onMessage);
    return () => {
      window.removeEventListener("message", onMessage);
      for (const jobId of streams.values()) void api.cancelJob(jobId);
    };
  }, [ext, src, frame, navigate, notify]);
}

export function ExtensionViewPage() {
  const t = useT();
  const { id = "" } = useParams();
  const extensions = useExtensions();
  const ext = extensions.data?.find((e) => e.id === id);
  useTitleSubject(ext?.title);
  const [src, setSrc] = useState<string | null | undefined>(undefined);
  const [failure, setFailure] = useState<string | null>(null);
  const frame = useRef<HTMLIFrameElement>(null);
  const restart = useRestart();
  const { notify } = useActivity();
  useBridge(frame, ext, src);
  // Chromium doesn't match :focus on a frame whose page has focus, so the frame is marked here.
  useEffect(() => {
    const mark = () => window.setTimeout(() => frame.current?.toggleAttribute("data-focused", document.activeElement === frame.current), 0);
    window.addEventListener("blur", mark);
    window.addEventListener("focus", mark);
    document.addEventListener("focusin", mark);
    return () => {
      window.removeEventListener("blur", mark);
      window.removeEventListener("focus", mark);
      document.removeEventListener("focusin", mark);
    };
  }, []);
  const external = !!ext?.ui?.external;
  const openWindow = () =>
    ext &&
    extApi.openWindow(ext.id).catch((e) => notify({ tone: "danger", title: t("extensions.view.couldntOpen", "Couldn't open {{title}}", { title: ext.title }), description: (e as EngineErrorPayload).message }, "failure"));

  useEffect(() => {
    if (!ext) return;
    let live = true;
    extApi.ui(ext.id).then(
      (url) => live && setSrc(url),
      (e) => live && setFailure((e as EngineErrorPayload).message),
    );
    return () => {
      live = false;
    };
  }, [ext]);

  // A UI served by the backend opens in its own window, as Docker Desktop shows it.
  const opened = useRef<string | null>(null);
  useEffect(() => {
    if (!ext || !external || opened.current === ext.id) return;
    opened.current = ext.id;
    void openWindow();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ext, external]);

  return (
    <div className="page extension-view">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/extensions">{t("extensions.view.extensions", "Extensions")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{ext?.title ?? id}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <header className="page-header">
        <div className="page-title">
          {ext && <ExtensionIcon ext={ext} size={22} />}
          <PageHeading icon="extensions">{ext?.title ?? t("extensions.view.extension", "Extension")}</PageHeading>
          {ext?.ui && ext.ui.title !== ext.title && <span className="page-meta">{ext.ui.title}</span>}
        </div>
        <div className="header-actions">
          {ext?.backend && (
            <Button size="sm" icon={RotateCw} onPress={() => restart(ext)}>
              {t("extensions.view.restartBackend", "Restart Backend")}
            </Button>
          )}
          {src && external && (
            <Button size="sm" icon={ExternalLink} onPress={() => void openUrl(src)}>
              {t("extensions.view.openBrowser", "Open in Browser")}
            </Button>
          )}
        </div>
      </header>
      {extensions.data && !ext ? (
        <EmptyState title={t("extensions.view.extensionIsntInstalled", "That extension isn't installed")}>{t("extensions.view.installMarketplace", "Install it from the Marketplace.")}</EmptyState>
      ) : failure ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("extensions.view.couldntOpenExtension", "Couldn't open the extension")}>
          {failure}
        </Banner>
      ) : src === null ? (
        <EmptyState title={ext ? t("extensions.view.hasNoUi", "{{title}} has no UI", { title: ext.title }) : t("extensions.view.itHasNoUi", "It has no UI")}>{t("extensions.view.runsBackground", "It runs in the background.")}</EmptyState>
      ) : src && external ? (
        <EmptyState
          title={t("extensions.view.opensOwnWindow", "{{title}} opens in its own window", { title: ext?.title ?? "" })}
          art={ext && <ExtensionIcon ext={ext} size={40} />}
          actions={
            <Button variant="primary" icon={AppWindow} onPress={() => void openWindow()}>
              {t("extensions.view.openWindow", "Open Window")}
            </Button>
          }
        >
          <T id="extensions.view.uiWebServerBackend" message="Its UI is a web server in its backend, at {{src}}, which doesn't allow being shown inside another page." values={{ src: <span className="mono">{src}</span> }} />
        </EmptyState>
      ) : src ? (
        <iframe
          ref={frame}
          className="extension-frame"
          title={ext?.title ?? t("extensions.view.extension", "Extension")}
          src={src}
          sandbox="allow-scripts allow-same-origin allow-forms allow-modals allow-downloads"
          allow="clipboard-read; clipboard-write"
          referrerPolicy="no-referrer"
        />
      ) : null}
    </div>
  );
}
