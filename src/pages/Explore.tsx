import { NoResults } from "../components/NoResults";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowRight, BadgeCheck, Braces, Copy, Download, Ellipsis, ExternalLink, FolderTree, KeyRound, Play, Plus, ShieldBan, Star, Telescope, TriangleExclamationPoint, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Cell, Input, Label, Link, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, Text, TextField, FieldError, type Key } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { DetailHeader, MetaItem } from "../components/DetailLayout";
import { MarkdownView } from "../components/FilePreview";
import { RunDialog } from "../components/RunDialog";
import { RunDoctorButton } from "../components/DoctorButton";
import { RefusalBanner } from "../components/RefusalBanner";
import { registryTarget } from "../lib/doctorLinks";
import { ProviderPicker, REGISTRY_PROVIDERS, RegistryAccount, registryHost, useRegistries, type RegistryProviderId } from "../components/Registries";
import { ActionMenu, Banner, Button, EmptyState, IconButton, SearchFilter, SkeletonRows } from "../components/ui";
import { FormDialog } from "../components/pageControls";
import { api, type EngineErrorPayload, type HubTag, type SearchHit, type SearchSource } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useActiveKindOrNull } from "../lib/engine";
import { focusIfStill } from "../lib/focus";
import { formatBytes, formatCompact as compact, formatDate } from "../lib/format";
import { SortableColumn, TableFrame } from "../lib/list";
import { useLatestMethods } from "../lib/latestMethods";
import { registryRefusal, useAllowlist, useRefusal, type Refusal } from "../lib/org";
import { useImages } from "../lib/queries";
import { isAuthError, registryOf as hostOf, requestSignIn } from "../lib/registry";
import { EXPLORE_TABS, exploreHref, githubOwner, saveExploreRegistries, savedExploreRegistries } from "../lib/exploreRegistries";
import { useUi } from "../lib/ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";
import { Lamp } from "../components/status";
import { T, useT, type Translate } from "../lib/i18n";
import { fitLamp, fitWord, tagFit, useWindowsHost, useWindowsOn, type HostFit } from "../lib/windowsContainers";
import { DocsButton } from "../components/DocsButton";

const TAG_COLUMNS: (ColumnSpec & { id: string; className: string })[] = [
  { id: "tag", className: "", min: 120, max: 360, grow: 1 },
  { id: "updated", className: "col-created", min: 96, hide: 2, keep: true },
  { id: "size", className: "col-size", min: 72, hide: 1, keep: true },
  { id: "platforms", className: "", min: 120, max: 420, grow: 1, hide: 3 },
  { id: "actions", className: "col-actions", fixed: true },
];
/** With Windows containers on, whether each tag runs on this PC joins after Tag. */
const FIT_COLUMNS: (ColumnSpec & { id: string; className: string })[] = [TAG_COLUMNS[0], { id: "fit", className: "col-update", min: 112, max: 200, hide: 2, keep: true }, ...TAG_COLUMNS.slice(1)];

/** The tags table's headers. */
const tagColumnLabels = (t: Translate, fit: string): Record<string, string> => ({
  tag: t("explore.tags.column.tag", "Tag"),
  fit,
  updated: t("explore.tags.column.updated", "Updated"),
  size: t("explore.tags.column.size", "Size"),
  platforms: t("explore.tags.column.platforms", "Platforms"),
  actions: t("explore.tags.column.actions", "Actions"),
});

/** The Runs Here column's words, in the window's language. */
function useFitWords() {
  const t = useT();
  return useMemo(() => ({ column: t("explore.tags.runsHere", "Runs Here"), unknown: t("explore.tags.fitUnknown", "Unknown") }), [t]);
}

type Registry = SearchSource | "ghcr";

// Registries by their names.
// i18n-ignore-start
const REGISTRIES: { id: Registry; label: string; host: string }[] = [
  { id: "hub", label: "Docker Hub", host: "docker.io" },
  { id: "quay", label: "Quay", host: "quay.io" },
  { id: "mcr", label: "Microsoft", host: "mcr.microsoft.com" },
  { id: "ghcr", label: "GitHub", host: "ghcr.io" },
];
// i18n-ignore-end

/** What each registry's search box suggests. */
function searchPlaceholder(t: Translate, id: Registry): string {
  switch (id) {
    case "hub":
      return t("explore.search.placeholder.hub", "Search Docker Hub, like redis or node…");
    case "quay":
      return t("explore.search.placeholder.quay", "Search Quay, like prometheus or keycloak…");
    case "mcr":
      return t("explore.search.placeholder.mcr", "Search Microsoft's registry, like dotnet or mssql…");
    case "ghcr":
      return t("explore.search.placeholder.ghcr", "A GitHub user or organization, like dotnet…");
  }
}

/** Where each registry's search goes, for Network Doctor when it can't be reached. */
const SEARCH_HOSTS: Record<Registry, string> = { hub: "hub.docker.com", quay: "quay.io", mcr: "mcr.microsoft.com", ghcr: "api.github.com" };

/** A few well-known repositories per registry, so the page is useful before you type anything. */
const popular = (t: Translate): Record<Registry, { name: string; description: string }[]> => ({
  hub: [
    { name: "nginx", description: t("explore.popular.nginx", "Web server and reverse proxy") },
    { name: "redis", description: t("explore.popular.redis", "In-memory data store and cache") },
    { name: "postgres", description: t("explore.popular.postgres", "The PostgreSQL database") },
    { name: "node", description: t("explore.popular.node", "Node.js runtime") },
    { name: "python", description: t("explore.popular.python", "Python runtime") },
    { name: "alpine", description: t("explore.popular.alpine", "A tiny Linux base image") },
    { name: "mongo", description: t("explore.popular.mongo", "MongoDB document database") },
    { name: "rabbitmq", description: t("explore.popular.rabbitmq", "Message broker") },
  ],
  quay: [
    { name: "quay.io/prometheus/prometheus", description: t("explore.popular.prometheus", "Metrics and alerting") },
    { name: "quay.io/keycloak/keycloak", description: t("explore.popular.keycloak", "Identity and access management") },
    { name: "quay.io/coreos/etcd", description: t("explore.popular.etcd", "Distributed key-value store") },
    { name: "quay.io/minio/minio", description: t("explore.popular.minio", "S3-compatible object storage") },
    { name: "quay.io/podman/stable", description: t("explore.popular.podman", "Podman in a container") },
    { name: "quay.io/argoproj/argocd", description: t("explore.popular.argocd", "GitOps for Kubernetes") },
  ],
  mcr: [
    { name: "mcr.microsoft.com/dotnet/sdk", description: t("explore.popular.dotnetSdk", ".NET SDK for building apps") },
    { name: "mcr.microsoft.com/dotnet/aspnet", description: t("explore.popular.aspnet", "ASP.NET Core runtime") },
    { name: "mcr.microsoft.com/mssql/server", description: t("explore.popular.mssql", "SQL Server on Linux") },
    { name: "mcr.microsoft.com/azure-cli", description: t("explore.popular.azureCli", "The Azure command line") },
    { name: "mcr.microsoft.com/playwright", description: t("explore.popular.playwright", "Browsers for end-to-end tests") },
    { name: "mcr.microsoft.com/devcontainers/base", description: t("explore.popular.devcontainers", "Dev container base images") },
  ],
  ghcr: [],
});

const GHCR_EXAMPLES = ["dotnet", "linuxserver", "home-assistant", "github"];

/** A registry's ISO time as a date in the window's language. */
const day = (iso: string) => formatDate(Date.parse(iso) / 1000);

/** Names as people write them: Docker Hub's official images drop "library/". */
const display = (name: string) => name.replace(/^library\//, "");

/** A repository without its registry host, for cards and titles. */
const withoutHost = (name: string) => {
  const host = hostOf(name);
  return display(host === "docker.io" ? name : name.slice(host.length + 1));
};

const BUILT_IN_HOSTS = new Set(REGISTRIES.map((r) => r.host));

/**
 * The extra tabs: registries you added, every registry the engine is signed in to, and one opened
 * from a link. Signed-in ones stay until you sign out.
 */
function useCustomRegistries(current: string) {
  const [saved, setSaved] = useState<string[]>(savedExploreRegistries);
  const signedIn = useRegistries();
  const signedInHosts = (signedIn.data ?? []).map((r) => r.server);
  const linked = /[.:]/.test(current) ? [current] : [];
  const tabs = [...new Set([...saved, ...signedInHosts, ...linked])].filter((h) => !BUILT_IN_HOSTS.has(h));
  const update = (next: string[]) => {
    setSaved(next);
    saveExploreRegistries(next);
  };
  return {
    tabs,
    signedInHosts,
    add: (host: string) => !saved.includes(host) && !BUILT_IN_HOSTS.has(host) && update([...saved, host]),
    /** Only tabs that aren't kept by a sign-in can go. */
    removable: (host: string) => !signedInHosts.includes(host),
    remove: (host: string) => update(saved.filter((h) => h !== host)),
  };
}

function useDebounced<T>(value: T, ms: number) {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(timer);
  }, [value, ms]);
  return settled;
}

/** Whether an image from this repository is already on the engine. */
function useLocal(name: string) {
  const images = useImages();
  const norm = (r: string) => r.replace(/^docker\.io\//, "").replace(/^library\//, "");
  const target = norm(display(name));
  return (images.data ?? []).filter((i) => i.repository && norm(i.repository) === target);
}

/** Why the organization's policy keeps an image or a registry out of reach on the engine in use, or null. */
function useImageRefusal(reference: string | null): Refusal | null {
  return useRefusal(reference ? display(reference) : null);
}

function RepoCard({ name, description, stars, pulls, official }: { name: string; description?: string; stars?: number | null; pulls?: number | null; official?: boolean }) {
  const t = useT();
  const refusal = useImageRefusal(name);
  return (
    <Link className="repo-card" href={`/explore/repo?name=${encodeURIComponent(name)}`} data-blocked={refusal ? true : undefined}>
      <span className="repo-card-head">
        <span className="repo-card-name mono" translate="no">
          {withoutHost(name)}
        </span>
        {official && <BadgeCheck size={14} className="repo-official" aria-label={t("explore.repoCard.officialImage", "Official image")} />}
        {refusal && (
          <span className="repo-blocked" title={refusal.message}>
            <ShieldBan size={12} aria-hidden="true" />
            {t("explore.repoCard.notAllowed", "Not allowed")}
          </span>
        )}
      </span>
      {description !== undefined && <span className="repo-card-desc">{description || <span className="subtle">{t("explore.repoCard.noDescription", "No description")}</span>}</span>}
      {(stars != null || pulls != null) && (
        <span className="repo-card-stats num">
          {stars != null && (
            <span>
              <Star size={12} aria-hidden="true" /> {compact(stars)}
            </span>
          )}
          {pulls != null && (
            <span>
              <Download size={12} aria-hidden="true" /> {compact(pulls)}
            </span>
          )}
          <span className="visually-hidden">{t("explore.repoCard.starsPulls", "stars and pulls")}</span>
        </span>
      )}
    </Link>
  );
}

/** A tab's name, with a ban mark when the organization's policy leaves its registry out. */
function TabLabel({ blocked, children }: { blocked: boolean; children: ReactNode }) {
  if (!blocked) return <>{children}</>;
  return (
    <span className="tab-blocked">
      {children}
      <ShieldBan size={12} className="tab-blocked-icon" aria-hidden="true" />
    </span>
  );
}

/** A blocked tab's accessible name. Set whole, since browsers join a flex row's text differently. */
const blockedName = (t: Translate, blocked: boolean, name: string) => (blocked ? t("explore.blockedName", "{{name}} (not allowed by your organization)", { name }) : undefined);

function BlockedRegistry({ refusal }: { refusal: Refusal }) {
  const t = useT();
  return <RefusalBanner refusal={refusal}>{t("explore.blockedRegistry.canSearchHereRead", "You can search here and read about each image. Pulling and running them stay off on this engine.")}</RefusalBanner>;
}

export function ExplorePage() {
  const t = useT();
  const [params, setParams] = useSearchParams();
  const registry = params.get("registry") || "hub";
  const builtIn = REGISTRIES.find((r) => r.id === registry);
  const custom = useCustomRegistries(registry);
  const { openSignIn } = useUi();
  const [adding, setAdding] = useState(false);
  const query = params.get("q") ?? "";
  const [draft, setDraft] = useState(query);
  useEffect(() => setDraft(query), [query, registry]);
  const settled = useDebounced(draft.trim(), 300);
  useEffect(() => {
    if (settled !== query) setParams((p) => (settled ? p.set("q", settled) : p.delete("q"), p), { replace: true });
  }, [settled, query, setParams]);

  const searchable = builtIn !== undefined && builtIn.id !== "ghcr";
  const search = useQuery({
    queryKey: ["explore", registry, settled],
    queryFn: () => api.imageSearch(registry as SearchSource, settled),
    enabled: searchable && settled.length >= 2,
    staleTime: 60_000,
    retry: false,
  });
  // Only ask GitHub about something that could be an owner, so a pasted link or a leftover search doesn't fail.
  const owner = githubOwner(settled);
  const notOwner = registry === "ghcr" && !!settled && !owner;
  const ghcr = useQuery({ queryKey: ["explore", "ghcr", owner], queryFn: () => api.ghcrBrowse(owner!), enabled: registry === "ghcr" && !!owner, staleTime: 60_000, retry: false });
  // The app moves focus to the page after navigating; on a search page, the search box should have it.
  // Someone who has moved focus meanwhile, to another registry's tab say, keeps their place.
  useEffect(() => {
    const timer = window.setTimeout(() => {
      const field = document.querySelector<HTMLInputElement>(".explore-search input");
      focusIfStill(field, { within: [field] });
    }, 60);
    return () => window.clearTimeout(timer);
  }, [registry]);
  const results: SearchHit[] = registry === "ghcr" ? (ghcr.data?.packages ?? []) : (search.data ?? []);
  const pending = (registry === "ghcr" ? ghcr.isFetching : search.isFetching) || draft.trim() !== settled;
  const failure = registry === "ghcr" ? ghcr.error : search.error;
  // A registry the organization's policy leaves out keeps its tab, marked, and says why above its results.
  const allow = useAllowlist();
  const engineKind = useActiveKindOrNull();
  const blocked = (host: string) => registryRefusal(allow, engineKind, host);

  return (
    <div className="page explore-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="explore">{t("explore.title", "Explore")}</PageHeading>
          <span className="page-meta">{t("explore.imagesOnPublicRegistries", "Images on public registries and your own")}</span>
        </div>
        <div className="header-actions">
          <DocsButton />
        </div>
      </header>

      <Tabs className="tabs" selectedKey={builtIn || custom.tabs.includes(registry) ? registry : "hub"} onSelectionChange={(k: Key) => setParams({ registry: String(k) }, { replace: true })}>
        <div className="tabs-bar explore-tabs-bar">
          <TabList className="tab-list" aria-label={t("explore.registries", "Registries")}>
            {REGISTRIES.map((r) => (
              <Tab key={r.id} id={r.id} className="tab" aria-label={blockedName(t, !!blocked(r.host), r.label)}>
                <TabLabel blocked={!!blocked(r.host)}>{r.label}</TabLabel>
              </Tab>
            ))}
            {custom.tabs.map((host) => (
              <Tab key={host} id={host} className="tab" aria-label={blockedName(t, !!blocked(host), host)}>
                <TabLabel blocked={!!blocked(host)}>
                  <span className="mono" translate="no">
                    {host}
                  </span>
                </TabLabel>
              </Tab>
            ))}
          </TabList>
          <IconButton label={t("explore.addRegistry", "Add a Registry")} tooltip={t("explore.addRegistryTooltip", "Add a registry")} icon={Plus} size="sm" onPress={() => setAdding(true)} />
          <div className="explore-account">{builtIn?.id !== "mcr" && <RegistryAccount server={builtIn?.host ?? registry} />}</div>
        </div>
        {REGISTRIES.map((r) => (
          <TabPanel key={r.id} id={r.id} className="tab-panel explore-panel">
            {blocked(r.host) && <BlockedRegistry refusal={blocked(r.host)!} />}
            <div className="explore-search" role="search">
              <SearchFilter label={r.id === "ghcr" ? t("explore.githubUserOrganization", "GitHub user or organization") : t("explore.searchRegistry", "Search {{registry}}", { registry: r.label })} value={draft} onChange={setDraft} placeholder={searchPlaceholder(t, r.id)} autoFocus />
              <span className="subtle explore-status" aria-live="polite">
                {pending ? t("explore.searching", "Searching…") : settled && !failure && !notOwner ? t("explore.resultCount", { one: "{{count}} result", other: "{{count}} results" }, { count: results.length }) : ""}
              </span>
            </div>

            {failure ? (
              <Banner tone="danger" icon={TriangleExclamationPoint} title={t("explore.couldntReach", "Couldn't reach {{registry}}", { registry: r.label })} actions={<RunDoctorButton target={SEARCH_HOSTS[r.id]} message={failure.message} />}>
                {failure.message}
              </Banner>
            ) : r.id === "ghcr" && ghcr.data?.unavailable ? (
              <Banner tone="warn" icon={TriangleExclamationPoint} title={t("explore.githubPackagesArentAvailable", "GitHub packages aren't available yet")}>
                {ghcr.data.unavailable}
                {ghcr.data.fix && (
                  <>
                    {" "}
                    <T id="explore.runTerminal" message="Run {{fix}} in a terminal." values={{ fix: <code className="mono">{ghcr.data.fix}</code> }} />
                  </>
                )}
              </Banner>
            ) : !settled || notOwner || (r.id !== "ghcr" && settled.length < 2) ? (
              r.id === "ghcr" ? (
                <div className="explore-start">
                  <p className="muted">
                    {notOwner ? t("explore.notGithubOwner", "{{name}} isn't a GitHub user or organization name. Try one of these:", { name: settled }) : t("explore.githubHasNoSearch", "GitHub has no search for packages, so start with a user or organization.")}
                  </p>
                  <div className="suggest-row">
                    {GHCR_EXAMPLES.map((o) => (
                      <AriaButton key={o} className="suggest-chip mono" onPress={() => setDraft(o)}>
                        {o}
                      </AriaButton>
                    ))}
                  </div>
                </div>
              ) : (
                <section aria-label={t("explore.popularOn", "Popular on {{registry}}", { registry: r.label })}>
                  <h2 className="stencil explore-heading">{t("explore.popularOn", "Popular on {{registry}}", { registry: r.label })}</h2>
                  <div className="repo-grid">
                    {popular(t)[r.id].map((p) => (
                      <RepoCard key={p.name} name={p.name} description={p.description} official={r.id === "hub" || r.id === "mcr"} />
                    ))}
                  </div>
                </section>
              )
            ) : pending && results.length === 0 ? (
              <div className="repo-grid" aria-hidden="true">
                {Array.from({ length: 6 }, (_, i) => (
                  <span key={i} className="repo-card skeleton" />
                ))}
              </div>
            ) : results.length === 0 ? (
              <NoResults
                // i18n-ignore: the quip's seed, in English
                what={`repositories on ${r.label}`}
                fact={
                  settled.trim() ? (
                    <T id="explore.noResults.query" message="No repositories on {{registry}} match “{{query}}”." values={{ registry: r.label, query: <span className="no-results-query">{settled.trim()}</span> }} />
                  ) : (
                    t("explore.noResults.filters", "No repositories on {{registry}} match these filters.", { registry: r.label })
                  )
                }
                query={settled}
                onClear={() => setDraft("")}
                clearLabel={t("explore.clearSearch", "Clear Search")}
                actions={REGISTRIES.filter((o) => o.id !== r.id && o.id !== "ghcr").map((o) => (
                  <Button key={o.id} size="sm" variant="quiet" onPress={() => setParams({ registry: o.id, q: settled }, { replace: true })}>
                    {t("explore.tryRegistry", "Try {{registry}}", { registry: o.label })}
                  </Button>
                ))}
              >
                {t("explore.checkSpellingLookOn", "Check the spelling, or look on another registry.")}
              </NoResults>
            ) : (
              <div className="repo-grid" data-stale={pending || undefined}>
                {results.map((hit) => (
                  <RepoCard key={hit.name} {...hit} />
                ))}
              </div>
            )}
          </TabPanel>
        ))}
        {custom.tabs.map((host) => (
          <TabPanel key={host} id={host} className="tab-panel explore-panel">
            {blocked(host) && <BlockedRegistry refusal={blocked(host)!} />}
            <CustomRegistryPanel
              server={host}
              draft={draft}
              setDraft={setDraft}
              settled={settled}
              onRemove={custom.removable(host) ? () => (custom.remove(host), setParams({ registry: "hub" }, { replace: true })) : undefined}
            />
          </TabPanel>
        ))}
      </Tabs>
      <AddRegistryDialog
        isOpen={adding}
        onClose={() => setAdding(false)}
        onAdd={(host, signIn) => {
          custom.add(host);
          setParams({ registry: EXPLORE_TABS[host] ?? host }, { replace: true });
          // After this dialog has closed, so the two don't fight over focus.
          if (signIn && !custom.signedInHosts.includes(host)) window.setTimeout(() => openSignIn(host), 0);
        }}
      />
    </div>
  );
}

/** A registry Explore can't search: its `/v2/_catalog` when it shares one, and any repository by name. */
function CustomRegistryPanel({
  server,
  draft,
  setDraft,
  settled,
  onRemove,
}: {
  server: string;
  draft: string;
  setDraft: (v: string) => void;
  settled: string;
  onRemove?: () => void;
}) {
  const t = useT();
  const navigate = useNavigate();
  const signedIn = (useRegistries().data ?? []).some((r) => r.server === server);
  const catalog = useQuery({ queryKey: ["explore", "catalog", server, signedIn], queryFn: () => api.registryCatalog(server), staleTime: 60_000, retry: false });
  const error = catalog.error as EngineErrorPayload | null;
  const path = draft.trim().toLowerCase().replace(/^https?:\/\//, "").replace(`${server}/`, "").replace(/:[^/]*$/, "");
  const openable = /^[a-z0-9]+([._\-/][a-z0-9]+)*$/.test(path);
  const repos = (catalog.data ?? []).filter((r) => !settled || r.includes(settled.toLowerCase()));
  const open = () => navigate(`/explore/repo?name=${encodeURIComponent(`${server}/${path}`)}`);

  return (
    <>
      <div className="explore-search" role="search">
        <SearchFilter label={t("explore.customRegistryPanel.filterOpenRepositoryOn", "Filter or open a repository on {{server}}", { server })} value={draft} onChange={setDraft} placeholder={t("explore.customRegistryPanel.filterTypeRepositoryLike", "Filter, or type a repository like team/app…")} autoFocus />
        <Button size="sm" icon={ArrowRight} isDisabled={!openable} onPress={open}>
          {t("explore.customRegistryPanel.open", "Open")}
        </Button>
        <span className="subtle explore-status" aria-live="polite">
          {catalog.isFetching ? t("explore.customRegistryPanel.loading", "Loading…") : catalog.data && settled ? t("explore.customRegistryPanel.repositoryCount", { one: "{{count}} repository", other: "{{count}} repositories" }, { count: repos.length }) : ""}
        </span>
        {onRemove && (
          <Button size="sm" variant="quiet" icon={X} onPress={onRemove}>
            {t("explore.customRegistryPanel.removeTab", "Remove Tab")}
          </Button>
        )}
      </div>

      {catalog.isPending ? (
        <div className="repo-grid" aria-hidden="true">
          {Array.from({ length: 6 }, (_, i) => (
            <span key={i} className="repo-card skeleton" />
          ))}
        </div>
      ) : error && isAuthError(error.message) && !signedIn ? (
        <Banner
          tone="info"
          icon={KeyRound}
          title={t("explore.customRegistryPanel.signBrowse", "Sign in to browse {{server}}", { server })}
          actions={
            <Button size="sm" variant="primary" icon={KeyRound} onPress={() => requestSignIn(server)}>
              {t("explore.customRegistryPanel.signIn", "Sign In…")}
            </Button>
          }
        >
          {t("explore.customRegistryPanel.registryOnlyListsRepositories", "This registry only lists its repositories for signed-in accounts. You can still open a public repository by name.")}
        </Banner>
      ) : error?.code === "unsupported" ? (
        <Banner tone="info" icon={Telescope} title={t("explore.customRegistryPanel.doesntListRepositories", "{{server}} doesn't list its repositories", { server })}>
          {t("explore.customRegistryPanel.typeRepositoryAboveLike", "Type a repository above, like team/app, then choose Open.")}
        </Banner>
      ) : error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={isAuthError(error.message) ? t("explore.customRegistryPanel.signCantListRepositories", "Your sign-in can't list repositories here") : t("explore.customRegistryPanel.couldntReach", "Couldn't reach {{server}}", { server })}
          actions={<RunDoctorButton target={registryTarget(server)} message={error.message} />}
        >
          {error.message}
        </Banner>
      ) : !catalog.data?.length ? (
        <EmptyState art={<Telescope size={36} className="subtle" />} title={t("explore.customRegistryPanel.noRepositoriesYet", "No repositories yet")}>
          {t("explore.customRegistryPanel.pushImageTypeRepository", "Push an image to {{server}}, or type a repository above to open it.", { server })}
        </EmptyState>
      ) : repos.length === 0 ? (
        <NoResults
          // i18n-ignore: the quip's seed, in English
          what={`repositories on ${server}`}
          fact={
            settled.trim() ? (
              <T id="explore.customRegistryPanel.noResults.query" message="No repositories on {{registry}} match “{{query}}”." values={{ registry: server, query: <span className="no-results-query">{settled.trim()}</span> }} />
            ) : (
              t("explore.customRegistryPanel.noResults.filters", "No repositories on {{registry}} match these filters.", { registry: server })
            )
          }
          query={settled} onClear={() => setDraft("")} clearLabel={t("explore.customRegistryPanel.clearFilter", "Clear Filter")}>
          {openable ? t("explore.customRegistryPanel.chooseOpenLookAnyway", "Choose Open to look for {{path}} anyway.", { path }) : t("explore.customRegistryPanel.checkSpelling", "Check the spelling.")}
        </NoResults>
      ) : (
        <div className="repo-grid">
          {repos.slice(0, 300).map((r) => (
            <RepoCard key={r} name={`${server}/${r}`} />
          ))}
        </div>
      )}
    </>
  );
}

function AddRegistryDialog({ isOpen, onClose, onAdd }: { isOpen: boolean; onClose: () => void; onAdd: (host: string, signIn: boolean) => void }) {
  const t = useT();
  const [provider, setProvider] = useState<RegistryProviderId>("azure");
  const [server, setServer] = useState("");
  const [submitted, setSubmitted] = useState(false);
  useEffect(() => {
    if (!isOpen) return;
    setProvider("azure");
    setServer("");
    setSubmitted(false);
  }, [isOpen]);
  const host = registryHost(server);
  const valid = /^[a-z0-9.\-:[\]]+$/.test(host) && (/[.:]/.test(host) || host === "localhost");
  const example = REGISTRY_PROVIDERS.find((p) => p.id === provider)?.example;
  const signIn = provider !== "other";

  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(open) => !open && onClose()}
      title={t("explore.addRegistryDialog.addRegistryTitle", "Add a Registry")}
      submitLabel={signIn ? t("explore.addRegistryDialog.addSign", "Add and Sign In") : t("explore.addRegistryDialog.addRegistry", "Add Registry")}
      onSubmit={() => {
        setSubmitted(true);
        if (!valid) return false;
        onAdd(host, signIn);
        onClose();
        return true;
      }}
    >
      <p className="field-description" style={{ margin: 0 }}>
        {t("explore.addRegistryDialog.getsOwnTabHere", "It gets its own tab here, with its sign-in and the repositories it holds. Quayside remembers the tab; the engine keeps the sign-in.")}
      </p>
      <ProviderPicker
        value={provider}
        onChange={(p) => {
          setProvider(p.id);
          setServer(p.server);
        }}
      />
      <TextField className="field" value={server} onChange={setServer} name="registry" isInvalid={submitted && !valid} autoFocus>
        <Label className="field-label">{t("explore.addRegistryDialog.registry", "Registry")}</Label>
        <Input className="input mono" placeholder={example || "registry.example.com"} spellCheck={false} autoComplete="off" />
        {example && (
          <Text slot="description" className="field-description">
            {t("explore.addRegistryDialog.like", "Like {{example}}.", { example })}
          </Text>
        )}
        <FieldError className="field-error">
          {example ? t("explore.addRegistryDialog.enterHostLike", "Enter a registry host, like {{example}}.", { example }) : t("explore.addRegistryDialog.enterHost", "Enter a registry host.")}
        </FieldError>
      </TextField>
    </FormDialog>
  );
}

// ───────────── Repository ─────────────

/** Turns true once the element scrolls near the view, so only rows someone can see do any work. */
function useNearView<T extends Element>() {
  const ref = useRef<T>(null);
  const [near, setNear] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (!el || near) return;
    const observer = new IntersectionObserver((entries) => entries.some((e) => e.isIntersecting) && setNear(true), { rootMargin: "160px 0px" });
    observer.observe(el);
    return () => observer.disconnect();
  }, [near]);
  return [ref, near] as const;
}

/**
 * A tag's size or date read from the registry when its own API doesn't say (GHCR, MCR's sizes, any
 * other registry). Only visible rows ask; Quayside reads four tags at a time and remembers each by
 * digest, so scrolling back costs nothing.
 */
function TagDetail({ reference, field }: { reference: string; field: "size" | "created" }) {
  const t = useT();
  const [ref, near] = useNearView<HTMLSpanElement>();
  const details = useQuery({ queryKey: ["explore", "tagDetails", reference], queryFn: () => api.registryTagDetails(reference), enabled: near, staleTime: 30 * 60_000, retry: false });
  const d = details.data;
  const value = field === "size" ? (d?.size != null ? formatBytes(d.size) : null) : d?.created ? day(d.created) : d?.reproducible ? t("explore.tagDetail.notRecorded", "Not recorded") : null;
  const title = details.error
    ? details.error.message
    : d
      ? field === "size"
        ? d.platform
          ? t("explore.tagDetail.layersOf", "Layers of the {{platform}} image, as downloaded", { platform: d.platform })
          : t("explore.tagDetail.layersOfDefault", "Layers of the default image, as downloaded")
        : d.reproducible
          ? t("explore.tagDetail.notRecordedReproducibleBuild", "Not recorded: a reproducible build stamps 1970-01-01 on purpose, so the image doesn't change when nothing in it does")
          : (d.created ?? undefined)
      : undefined;
  return (
    <span ref={ref} className="muted num" title={title} aria-busy={details.isFetching || undefined}>
      {details.isFetching ? <span className="skeleton tag-detail-skeleton"><span className="visually-hidden">{t("explore.tagDetail.loading", "Loading")}</span></span> : (value ?? "—")}
    </span>
  );
}

/**
 * Whether a tag's Windows image runs on this PC. Docker Hub's list says each tag's platforms and
 * Windows builds; for the other registries a visible row reads the tag's details, the same read
 * (and cache) its size and date use, and failing that its name (`ltsc2022`).
 */
function TagFit({ reference, tag, host }: { reference: string; tag: HubTag; host: HostFit }) {
  const t = useT();
  const listed = tag.platforms.length > 0 || (tag.osVersions?.length ?? 0) > 0;
  const [ref, near] = useNearView<HTMLSpanElement>();
  const details = useQuery({ queryKey: ["explore", "tagDetails", reference], queryFn: () => api.registryTagDetails(reference), enabled: near && !listed, staleTime: 30 * 60_000, retry: false });
  const d = details.data;
  const read = listed || !d ? tagFit(host.host, tag.name, tag.platforms, tag.osVersions) : tagFit(host.host, tag.name, d.platforms, d.osVersions);
  return (
    <span ref={ref} className="update-cell" title={read?.reason ?? t("explore.tags.fitNotWindows", "Not a Windows image, as far as the registry says")} aria-busy={details.isFetching || undefined}>
      {details.isFetching ? (
        <span className="skeleton tag-detail-skeleton">
          <span className="visually-hidden">{t("explore.tags.fitLoading", "Loading")}</span>
        </span>
      ) : read ? (
        <Lamp spec={fitLamp(read.fit, host.hyperv)} />
      ) : (
        <span className="subtle">—</span>
      )}
    </span>
  );
}

function TagsTable({ name, onRun, refusal }: { name: string; onRun: (reference: string) => void; refusal: Refusal | null }) {
  const t = useT();
  const engine = useActiveKind();
  const navigate = useNavigate();
  const { pull, notify } = useActivity();
  const { setActivityOpen } = useUi();
  const tags = useQuery({ queryKey: ["explore", "tags", name], queryFn: () => api.imageTags(name), staleTime: 60_000, retry: false });
  const [filter, setFilter] = useState("");
  const windowsHost = useWindowsHost(useWindowsOn()).data;
  const fitWords = useFitWords();
  const labels = useMemo(() => tagColumnLabels(t, fitWords.column), [t, fitWords.column]);
  const shown = useMemo(() => (tags.data ?? []).filter((tag) => !filter || tag.name.toLowerCase().includes(filter.toLowerCase())), [tags.data, filter]);
  const layout = useColumnLayout("explore-tags", windowsHost ? FIT_COLUMNS : TAG_COLUMNS, shown);
  const columns = layout.columns;
  const ref = (tag: HubTag) => `${display(name)}:${tag.name}`;
  // The same objects from render to render, so React Aria keeps the rows it has, and the rows it
  // keeps call the latest handlers (docs/performance.md).
  const items = useMemo(() => shown.map((tag) => ({ ...tag, id: tag.name })), [shown]);
  const rowActions = useLatestMethods({ pull, notify, onRun, setActivityOpen });
  const refused = !!refusal;

  if (tags.isPending) return <SkeletonRows rows={6} label={t("explore.tagsTable.loadingTags", "Loading tags")} />;
  if (tags.error)
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("explore.tagsTable.couldntLoadTags", "Couldn't load tags")}
        actions={
          isAuthError(tags.error.message) ? (
            <Button size="sm" variant="primary" icon={KeyRound} onPress={() => requestSignIn(hostOf(name))}>
              {t("explore.tagsTable.signIn", "Sign In…")}
            </Button>
          ) : (
            <RunDoctorButton target={hostOf(name) === "docker.io" ? "hub.docker.com" : registryTarget(hostOf(name))} message={tags.error.message} />
          )
        }
      >
        {tags.error.message}
      </Banner>
    );
  if (!tags.data?.length) return <EmptyState title={t("explore.tagsTable.noTagsShow", "No tags to show")}>{t("explore.tagsTable.registryDidntListAny", "This registry didn't list any tags for the repository.")}</EmptyState>;
  return (
    <div className="explore-tags">
      <div className="toolbar" role="search">
        <SearchFilter label={t("explore.tagsTable.filterTags", "Filter tags")} value={filter} onChange={setFilter} placeholder={t("explore.tagsTable.filterTagsPlaceholder", "Filter tags…")} />
      </div>
      {shown.length === 0 ? (
        <NoResults
          what="tags"
          fact={filter.trim() ? <T id="explore.tagsTable.noResults.query" message="No tags match “{{query}}”." values={{ query: <span className="no-results-query">{filter.trim()}</span> }} /> : t("explore.tagsTable.noResults.filters", "No tags match these filters.")}
          query={filter}
          onClear={() => setFilter("")}
        />
      ) : (
      <TableFrame ref={layout.ref} {...layout.containerProps} rows={items.length}>
        <Table
          aria-label={t("explore.tagsTable.tagsFor", "Tags for {{repository}}", { repository: display(name) })}
          className="table"
          onRowAction={refusal ? undefined : (key) => (pull(engine, `${display(name)}:${key}`), setActivityOpen(true))}
        >
          <TableHeader columns={columns} dependencies={[layout.columnProps, labels]}>
            {(col) => (
              <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "tag"}>
                {col.id === "actions" ? <span className="visually-hidden">{labels.actions}</span> : labels[col.id]}
              </SortableColumn>
            )}
          </TableHeader>
          <TableBody items={items} dependencies={[columns, windowsHost, fitWords.unknown, refused, t]}>
            {(tag) => (
              <Row id={tag.name} columns={columns} className="react-aria-Row" dependencies={[windowsHost, fitWords.unknown, refused, t]}>
                {(col) => {
                  switch (col.id) {
                    case "tag":
                      return (
                        <Cell textValue={tag.name}>
                          <span className="cell-title mono" translate="no">
                            {tag.name}
                          </span>
                        </Cell>
                      );
                    case "fit": {
                      const listed = windowsHost ? tagFit(windowsHost.host, tag.name, tag.platforms, tag.osVersions) : null;
                      return (
                        <Cell textValue={listed && windowsHost ? `${fitWord(listed.fit, windowsHost.hyperv)}. ${listed.reason}` : fitWords.unknown}>
                          {windowsHost && <TagFit reference={ref(tag)} tag={tag} host={windowsHost} />}
                        </Cell>
                      );
                    }
                    case "updated":
                      return (
                        <Cell>
                          {tag.updated ? (
                            <span className="muted num" title={tag.updated}>
                              {day(tag.updated)}
                            </span>
                          ) : (
                            <TagDetail reference={ref(tag)} field="created" />
                          )}
                        </Cell>
                      );
                    case "size":
                      return <Cell>{tag.sizeBytes ? <span className="muted num">{formatBytes(tag.sizeBytes)}</span> : <TagDetail reference={ref(tag)} field="size" />}</Cell>;
                    case "platforms":
                      return (
                        <Cell textValue={tag.platforms.join(", ")}>
                          <span className="muted truncate" title={tag.platforms.join(", ")}>
                            {tag.platforms.join(", ") || "—"}
                          </span>
                        </Cell>
                      );
                    default:
                      return (
                        <Cell>
                          <span className="cell-actions">
                            <ActionMenu
                              label={t("explore.tagsTable.actions", "Actions for {{name}}", { name: tag.name })}
                              actions={[
                                { id: "pull", label: t("explore.tagsTable.pull", "Pull"), icon: Download, disabled: refused },
                                { id: "run", label: t("explore.tagsTable.run", "Run…"), icon: Play, disabled: refused },
                                { id: "files", label: t("explore.tagsTable.browseFiles", "Browse Files"), icon: FolderTree },
                                { id: "manifest", label: t("explore.tagsTable.viewManifest", "View Manifest"), icon: Braces },
                                { id: "copy", label: t("explore.tagsTable.copyReference", "Copy Reference"), icon: Copy },
                              ]}
                              onAction={(id) => {
                                if (id === "pull") (rowActions.pull(engine, ref(tag)), rowActions.setActivityOpen(true));
                                else if (id === "run") rowActions.onRun(ref(tag));
                                else if (id === "files") navigate(`/explore/files?ref=${encodeURIComponent(ref(tag))}`);
                                else if (id === "manifest") navigate(`/explore/manifest?ref=${encodeURIComponent(ref(tag))}`);
                                else void navigator.clipboard.writeText(ref(tag)).then(() => rowActions.notify({ tone: "ok", title: t("explore.tagsTable.copied", "Copied {{reference}}", { reference: ref(tag) }) }, "info"));
                              }}
                              trigger={
                                <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={t("explore.tagsTable.moreActions", "More actions for {{name}}", { name: tag.name })}>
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
            )}
          </TableBody>
        </Table>
      </TableFrame>
      )}
    </div>
  );
}

export function ExploreRepoPage() {
  const t = useT();
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const name = params.get("name") ?? "";
  const engine = useActiveKind();
  const { pull } = useActivity();
  const { setActivityOpen } = useUi();
  const focus = useDetailFocus("overview");
  const [running, setRunning] = useState<string | null>(null);
  const info = useQuery({ queryKey: ["explore", "info", name], queryFn: () => api.repositoryInfo(name), enabled: !!name, staleTime: 5 * 60_000, retry: false });
  const local = useLocal(name);
  const tab = params.get("tab") ?? "overview";
  const host = hostOf(name);
  const builtIn = REGISTRIES.find((o) => o.host === host);
  const registry = { label: builtIn?.label ?? host, href: builtIn ? `/explore?registry=${builtIn.id}` : exploreHref(host) };
  const shortName = withoutHost(name);
  const r = info.data;
  const refusal = useImageRefusal(name || null);

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/explore">{t("explore.repo.explore", "Explore")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link href={registry.href}>{registry.label}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{shortName}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <Collapsible collapsed={focus.expanded}>
        <DetailHeader
          subject={shortName}
          title={
            <span className="repo-title">
              <span translate="no">{shortName}</span>
              {r?.official && <BadgeCheck size={20} className="repo-official" aria-label={t("explore.repo.officialImage", "Official image")} />}
            </span>
          }
          status={
            <>
              {r?.publisher && <span>{r.publisher}</span>}
              {r?.stars != null && (
                <MetaItem>
                  <Star size={12} aria-hidden="true" /> {t("explore.repo.stars", "{{stars}} stars", { stars: compact(r.stars) })}
                </MetaItem>
              )}
              {r?.pulls != null && <MetaItem>{t("explore.repo.pulls", "{{pulls}} pulls", { pulls: compact(r.pulls) })}</MetaItem>}
              {r?.updated && <MetaItem title={r.updated}>{t("explore.repo.updated", "Updated {{date}}", { date: day(r.updated) })}</MetaItem>}
              {local.length > 0 && (
                <MetaItem>
                  <Link className="cell-link" href={`/images/${encodeURIComponent(`${local[0].repository}:${local[0].tag}`)}`}>
                    {local.length === 1 ? t("explore.repo.pulledTag", "Pulled ({{tag}})", { tag: local[0].tag ?? "" }) : t("explore.repo.tagsPulled", { one: "{{count}} tag pulled", other: "{{count}} tags pulled" }, { count: local.length })}
                  </Link>
                </MetaItem>
              )}
            </>
          }
          actions={
            <>
              {r?.url && /^https?:\/\//.test(r.url) && (
                <Button variant="quiet" icon={ExternalLink} onPress={() => void openUrl(r.url!)}>
                  {t("explore.repo.viewOn", "View on {{registry}}", { registry: registry.label })}
                </Button>
              )}
              <Button icon={FolderTree} onPress={() => navigate(`/explore/files?ref=${encodeURIComponent(`${display(name)}:latest`)}`)}>
                {t("explore.repo.browseFiles", "Browse Files")}
              </Button>
              <Button icon={Play} isDisabled={!!refusal} onPress={() => setRunning(`${display(name)}:latest`)}>
                {t("explore.repo.run", "Run…")}
              </Button>
              <Button variant="primary" icon={Download} isDisabled={!!refusal} onPress={() => (pull(engine, display(name)), setActivityOpen(true))}>
                {t("explore.repo.pull", "Pull")}
              </Button>
            </>
          }
        />
        {r?.description && <p className="repo-lede">{r.description}</p>}
        {refusal && <RefusalBanner refusal={refusal}>{t("explore.repo.canReadAboutImage", "You can read about this image here. Pulling and running it stay off on this engine.")}</RefusalBanner>}
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label={t("explore.repo.repositoryViews", "Repository views")}>
            <Tab id="overview" className="tab">
              {t("explore.repo.overview", "Overview")}
            </Tab>
            <Tab id="tags" className="tab">
              {t("explore.repo.tags", "Tags")}
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="overview" className="tab-panel">
          {info.isPending ? (
            <SkeletonRows rows={8} label={t("explore.repo.loadingOverview", "Loading the overview")} />
          ) : r?.readme ? (
            <div className="repo-readme">
              <MarkdownView text={r.readme} />
            </div>
          ) : (
            <EmptyState art={<Telescope size={36} className="subtle" />} title={t("explore.repo.noOverviewRegistry", "No overview from the registry")}>
              {r?.url ? t("explore.repo.noReadme", "{{registry}} doesn't share a README for this repository here. Its page on {{registry}} may have more.", { registry: registry.label }) : t("explore.repo.registryDoesntPublishRepository", "This registry doesn't publish repository details.")}
            </EmptyState>
          )}
        </TabPanel>
        <TabPanel id="tags" className="tab-panel">
          <TagsTable name={name} onRun={setRunning} refusal={refusal} />
        </TabPanel>
      </Tabs>
      <RunDialog image={running} onClose={() => setRunning(null)} />
    </div>
  );
}
