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
import { ActionMenu, Banner, Button, EmptyState, FormDialog, IconButton, SearchFilter, SkeletonRows } from "../components/ui";
import { api, type EngineErrorPayload, type HubTag, type SearchHit, type SearchSource } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useActiveKindOrNull } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { SortableColumn, TableFrame } from "../lib/list";
import { registryRefusal, useAllowlist, useRefusal, type Refusal } from "../lib/org";
import { useImages } from "../lib/queries";
import { EXPLORE_TABS, exploreHref, githubOwner, isAuthError, registryOf as hostOf, requestSignIn, saveExploreRegistries, savedExploreRegistries } from "../lib/registry";
import { useUi } from "../lib/ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";
import { Lamp } from "../components/status";
import { useT } from "../lib/i18n";
import { fitLamp, fitWord, tagFit, useWindowsHost, useWindowsOn, type HostFit } from "../lib/windowsContainers";

const TAG_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "tag", label: "Tag", className: "", min: 120, max: 360, grow: 1 },
  { id: "updated", label: "Updated", className: "col-created", min: 96, hide: 2, keep: true },
  { id: "size", label: "Size", className: "col-size", min: 72, hide: 1, keep: true },
  { id: "platforms", label: "Platforms", className: "", min: 120, max: 420, grow: 1, hide: 3 },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
];
/** With Windows containers on, whether each tag runs on this PC joins after Tag. */
const withFitColumn = (label: string): (ColumnSpec & { id: string; label: string; className: string })[] => [
  TAG_COLUMNS[0],
  { id: "fit", label, className: "col-update", min: 112, max: 200, hide: 2, keep: true },
  ...TAG_COLUMNS.slice(1),
];

/** The Runs Here column's words, in the window's language. */
function useFitWords() {
  const t = useT();
  return useMemo(() => ({ column: t("explore.tags.runsHere", "Runs Here"), unknown: t("explore.tags.fitUnknown", "Unknown") }), [t]);
}

type Registry = SearchSource | "ghcr";

const REGISTRIES: { id: Registry; label: string; host: string; placeholder: string }[] = [
  { id: "hub", label: "Docker Hub", host: "docker.io", placeholder: "Search Docker Hub, like redis or node…" },
  { id: "quay", label: "Quay", host: "quay.io", placeholder: "Search Quay, like prometheus or keycloak…" },
  { id: "mcr", label: "Microsoft", host: "mcr.microsoft.com", placeholder: "Search Microsoft's registry, like dotnet or mssql…" },
  { id: "ghcr", label: "GitHub", host: "ghcr.io", placeholder: "A GitHub user or organization, like dotnet…" },
];

/** Where each registry's search goes, for Network Doctor when it can't be reached. */
const SEARCH_HOSTS: Record<Registry, string> = { hub: "hub.docker.com", quay: "quay.io", mcr: "mcr.microsoft.com", ghcr: "api.github.com" };

/** A few well-known repositories per registry, so the page is useful before you type anything. */
const POPULAR: Record<Registry, { name: string; description: string }[]> = {
  hub: [
    { name: "nginx", description: "Web server and reverse proxy" },
    { name: "redis", description: "In-memory data store and cache" },
    { name: "postgres", description: "The PostgreSQL database" },
    { name: "node", description: "Node.js runtime" },
    { name: "python", description: "Python runtime" },
    { name: "alpine", description: "A tiny Linux base image" },
    { name: "mongo", description: "MongoDB document database" },
    { name: "rabbitmq", description: "Message broker" },
  ],
  quay: [
    { name: "quay.io/prometheus/prometheus", description: "Metrics and alerting" },
    { name: "quay.io/keycloak/keycloak", description: "Identity and access management" },
    { name: "quay.io/coreos/etcd", description: "Distributed key-value store" },
    { name: "quay.io/minio/minio", description: "S3-compatible object storage" },
    { name: "quay.io/podman/stable", description: "Podman in a container" },
    { name: "quay.io/argoproj/argocd", description: "GitOps for Kubernetes" },
  ],
  mcr: [
    { name: "mcr.microsoft.com/dotnet/sdk", description: ".NET SDK for building apps" },
    { name: "mcr.microsoft.com/dotnet/aspnet", description: "ASP.NET Core runtime" },
    { name: "mcr.microsoft.com/mssql/server", description: "SQL Server on Linux" },
    { name: "mcr.microsoft.com/azure-cli", description: "The Azure command line" },
    { name: "mcr.microsoft.com/playwright", description: "Browsers for end-to-end tests" },
    { name: "mcr.microsoft.com/devcontainers/base", description: "Dev container base images" },
  ],
  ghcr: [],
};

const GHCR_EXAMPLES = ["dotnet", "linuxserver", "home-assistant", "github"];

const compact = new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 });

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
    const t = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(t);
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
  const refusal = useImageRefusal(name);
  return (
    <Link className="repo-card" href={`/explore/repo?name=${encodeURIComponent(name)}`} data-blocked={refusal ? true : undefined}>
      <span className="repo-card-head">
        <span className="repo-card-name mono" translate="no">
          {withoutHost(name)}
        </span>
        {official && <BadgeCheck size={14} className="repo-official" aria-label="Official image" />}
        {refusal && (
          <span className="repo-blocked" title={refusal.message}>
            <ShieldBan size={12} aria-hidden="true" />
            Not allowed
          </span>
        )}
      </span>
      {description !== undefined && <span className="repo-card-desc">{description || <span className="subtle">No description</span>}</span>}
      {(stars != null || pulls != null) && (
        <span className="repo-card-stats num">
          {stars != null && (
            <span>
              <Star size={12} aria-hidden="true" /> {compact.format(stars)}
            </span>
          )}
          {pulls != null && (
            <span>
              <Download size={12} aria-hidden="true" /> {compact.format(pulls)}
            </span>
          )}
          <span className="visually-hidden">stars and pulls</span>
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
const blockedName = (blocked: boolean, name: string) => (blocked ? `${name} (not allowed by your organization)` : undefined);

function BlockedRegistry({ refusal }: { refusal: Refusal }) {
  return <RefusalBanner refusal={refusal}>You can search here and read about each image. Pulling and running them stay off on this engine.</RefusalBanner>;
}

export function ExplorePage() {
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
  useEffect(() => {
    const t = window.setTimeout(() => document.querySelector<HTMLInputElement>(".explore-search input")?.focus(), 60);
    return () => window.clearTimeout(t);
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
          <PageHeading>Explore</PageHeading>
          <span className="page-meta">Images on public registries and your own</span>
        </div>
      </header>

      <Tabs className="tabs" selectedKey={builtIn || custom.tabs.includes(registry) ? registry : "hub"} onSelectionChange={(k: Key) => setParams({ registry: String(k) }, { replace: true })}>
        <div className="tabs-bar explore-tabs-bar">
          <TabList className="tab-list" aria-label="Registries">
            {REGISTRIES.map((r) => (
              <Tab key={r.id} id={r.id} className="tab" aria-label={blockedName(!!blocked(r.host), r.label)}>
                <TabLabel blocked={!!blocked(r.host)}>{r.label}</TabLabel>
              </Tab>
            ))}
            {custom.tabs.map((host) => (
              <Tab key={host} id={host} className="tab" aria-label={blockedName(!!blocked(host), host)}>
                <TabLabel blocked={!!blocked(host)}>
                  <span className="mono" translate="no">
                    {host}
                  </span>
                </TabLabel>
              </Tab>
            ))}
          </TabList>
          <IconButton label="Add a Registry" tooltip="Add a registry" icon={Plus} size="sm" onPress={() => setAdding(true)} />
          <div className="explore-account">{builtIn?.id !== "mcr" && <RegistryAccount server={builtIn?.host ?? registry} />}</div>
        </div>
        {REGISTRIES.map((r) => (
          <TabPanel key={r.id} id={r.id} className="tab-panel explore-panel">
            {blocked(r.host) && <BlockedRegistry refusal={blocked(r.host)!} />}
            <div className="explore-search" role="search">
              <SearchFilter label={r.id === "ghcr" ? "GitHub user or organization" : `Search ${r.label}`} value={draft} onChange={setDraft} placeholder={r.placeholder} autoFocus />
              <span className="subtle explore-status" aria-live="polite">
                {pending ? "Searching…" : settled && !failure && !notOwner ? `${results.length} ${results.length === 1 ? "result" : "results"}` : ""}
              </span>
            </div>

            {failure ? (
              <Banner tone="danger" icon={TriangleExclamationPoint} title={`Couldn't reach ${r.label}`} actions={<RunDoctorButton target={SEARCH_HOSTS[r.id]} message={failure.message} />}>
                {failure.message}
              </Banner>
            ) : r.id === "ghcr" && ghcr.data?.unavailable ? (
              <Banner tone="warn" icon={TriangleExclamationPoint} title="GitHub packages aren't available yet">
                {ghcr.data.unavailable}
                {ghcr.data.fix && (
                  <>
                    {" "}
                    Run <code className="mono">{ghcr.data.fix}</code> in a terminal.
                  </>
                )}
              </Banner>
            ) : !settled || notOwner || (r.id !== "ghcr" && settled.length < 2) ? (
              r.id === "ghcr" ? (
                <div className="explore-start">
                  <p className="muted">
                    {notOwner ? `${settled} isn't a GitHub user or organization name. Try one of these:` : "GitHub has no search for packages, so start with a user or organization."}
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
                <section aria-label={`Popular on ${r.label}`}>
                  <h2 className="stencil explore-heading">Popular on {r.label}</h2>
                  <div className="repo-grid">
                    {POPULAR[r.id].map((p) => (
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
                what={`repositories on ${r.label}`}
                query={settled}
                onClear={() => setDraft("")}
                clearLabel="Clear Search"
                actions={REGISTRIES.filter((o) => o.id !== r.id && o.id !== "ghcr").map((o) => (
                  <Button key={o.id} size="sm" variant="quiet" onPress={() => setParams({ registry: o.id, q: settled }, { replace: true })}>
                    Try {o.label}
                  </Button>
                ))}
              >
                Check the spelling, or look on another registry.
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
        <SearchFilter label={`Filter or open a repository on ${server}`} value={draft} onChange={setDraft} placeholder="Filter, or type a repository like team/app…" autoFocus />
        <Button size="sm" icon={ArrowRight} isDisabled={!openable} onPress={open}>
          Open
        </Button>
        <span className="subtle explore-status" aria-live="polite">
          {catalog.isFetching ? "Loading…" : catalog.data && settled ? `${repos.length} ${repos.length === 1 ? "repository" : "repositories"}` : ""}
        </span>
        {onRemove && (
          <Button size="sm" variant="quiet" icon={X} onPress={onRemove}>
            Remove Tab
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
          title={`Sign in to browse ${server}`}
          actions={
            <Button size="sm" variant="primary" icon={KeyRound} onPress={() => requestSignIn(server)}>
              Sign In…
            </Button>
          }
        >
          This registry only lists its repositories for signed-in accounts. You can still open a public repository by name.
        </Banner>
      ) : error?.code === "unsupported" ? (
        <Banner tone="info" icon={Telescope} title={`${server} doesn't list its repositories`}>
          Type a repository above, like team/app, then choose Open.
        </Banner>
      ) : error ? (
        <Banner
          tone="danger"
          icon={TriangleExclamationPoint}
          title={isAuthError(error.message) ? "Your sign-in can't list repositories here" : `Couldn't reach ${server}`}
          actions={<RunDoctorButton target={registryTarget(server)} message={error.message} />}
        >
          {error.message}
        </Banner>
      ) : !catalog.data?.length ? (
        <EmptyState art={<Telescope size={36} className="subtle" />} title="No repositories yet">
          Push an image to {server}, or type a repository above to open it.
        </EmptyState>
      ) : repos.length === 0 ? (
        <NoResults what={`repositories on ${server}`} query={settled} onClear={() => setDraft("")} clearLabel="Clear Filter">
          {openable ? `Choose Open to look for ${path} anyway.` : "Check the spelling."}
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
      title="Add a Registry"
      submitLabel={signIn ? "Add and Sign In" : "Add Registry"}
      onSubmit={() => {
        setSubmitted(true);
        if (!valid) return false;
        onAdd(host, signIn);
        onClose();
        return true;
      }}
    >
      <p className="field-description" style={{ margin: 0 }}>
        It gets its own tab here, with its sign-in and the repositories it holds. Quayside remembers the tab; the engine keeps the sign-in.
      </p>
      <ProviderPicker
        value={provider}
        onChange={(p) => {
          setProvider(p.id);
          setServer(p.server);
        }}
      />
      <TextField className="field" value={server} onChange={setServer} name="registry" isInvalid={submitted && !valid} autoFocus>
        <Label className="field-label">Registry</Label>
        <Input className="input mono" placeholder={example || "registry.example.com"} spellCheck={false} autoComplete="off" />
        {example && (
          <Text slot="description" className="field-description">
            Like {example}.
          </Text>
        )}
        <FieldError className="field-error">Enter a registry host{example ? `, like ${example}` : ""}.</FieldError>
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
  const [ref, near] = useNearView<HTMLSpanElement>();
  const details = useQuery({ queryKey: ["explore", "tagDetails", reference], queryFn: () => api.registryTagDetails(reference), enabled: near, staleTime: 30 * 60_000, retry: false });
  const d = details.data;
  const value = field === "size" ? (d?.size != null ? formatBytes(d.size) : null) : d?.created ? new Date(d.created).toLocaleDateString() : d?.reproducible ? "Not recorded" : null;
  const title = details.error
    ? details.error.message
    : d
      ? field === "size"
        ? `Layers of the ${d.platform ?? "default"} image, as downloaded`
        : d.reproducible
          ? "Not recorded: a reproducible build stamps 1970-01-01 on purpose, so the image doesn't change when nothing in it does"
          : (d.created ?? undefined)
      : undefined;
  return (
    <span ref={ref} className="muted num" title={title} aria-busy={details.isFetching || undefined}>
      {details.isFetching ? <span className="skeleton tag-detail-skeleton"><span className="visually-hidden">Loading</span></span> : (value ?? "—")}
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
  const engine = useActiveKind();
  const navigate = useNavigate();
  const { pull, notify } = useActivity();
  const { setActivityOpen } = useUi();
  const tags = useQuery({ queryKey: ["explore", "tags", name], queryFn: () => api.imageTags(name), staleTime: 60_000, retry: false });
  const [filter, setFilter] = useState("");
  const windowsHost = useWindowsHost(useWindowsOn()).data;
  const fitWords = useFitWords();
  const fitColumns = useMemo(() => withFitColumn(fitWords.column), [fitWords.column]);
  const shown = (tags.data ?? []).filter((t) => !filter || t.name.toLowerCase().includes(filter.toLowerCase()));
  const layout = useColumnLayout("explore-tags", windowsHost ? fitColumns : TAG_COLUMNS, shown);
  const columns = layout.columns;
  const ref = (t: HubTag) => `${display(name)}:${t.name}`;

  if (tags.isPending) return <SkeletonRows rows={6} label="Loading tags" />;
  if (tags.error)
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title="Couldn't load tags"
        actions={
          isAuthError(tags.error.message) ? (
            <Button size="sm" variant="primary" icon={KeyRound} onPress={() => requestSignIn(hostOf(name))}>
              Sign In…
            </Button>
          ) : (
            <RunDoctorButton target={hostOf(name) === "docker.io" ? "hub.docker.com" : registryTarget(hostOf(name))} message={tags.error.message} />
          )
        }
      >
        {tags.error.message}
      </Banner>
    );
  if (!tags.data?.length) return <EmptyState title="No tags to show">This registry didn't list any tags for the repository.</EmptyState>;
  return (
    <div className="explore-tags">
      <div className="toolbar" role="search">
        <SearchFilter label="Filter tags" value={filter} onChange={setFilter} placeholder="Filter tags…" />
      </div>
      {shown.length === 0 ? (
        <NoResults what="tags" query={filter} onClear={() => setFilter("")} />
      ) : (
      <TableFrame ref={layout.ref} {...layout.containerProps}>
        <Table
          aria-label={`Tags for ${display(name)}`}
          className="table"
          onRowAction={refusal ? undefined : (key) => (pull(engine, `${display(name)}:${key}`), setActivityOpen(true))}
        >
          <TableHeader columns={columns} dependencies={[layout.columnProps]}>
            {(col) => (
              <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "tag"}>
                {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
              </SortableColumn>
            )}
          </TableHeader>
          <TableBody items={shown.map((t) => ({ ...t, id: t.name }))} dependencies={[columns, windowsHost]}>
            {(t) => (
              <Row id={t.name} columns={columns} className="react-aria-Row" dependencies={[windowsHost]}>
                {(col) => {
                  switch (col.id) {
                    case "tag":
                      return (
                        <Cell textValue={t.name}>
                          <span className="cell-title mono" translate="no">
                            {t.name}
                          </span>
                        </Cell>
                      );
                    case "fit": {
                      const listed = windowsHost ? tagFit(windowsHost.host, t.name, t.platforms, t.osVersions) : null;
                      return (
                        <Cell textValue={listed && windowsHost ? `${fitWord(listed.fit, windowsHost.hyperv)}. ${listed.reason}` : fitWords.unknown}>
                          {windowsHost && <TagFit reference={ref(t)} tag={t} host={windowsHost} />}
                        </Cell>
                      );
                    }
                    case "updated":
                      return (
                        <Cell>
                          {t.updated ? (
                            <span className="muted num" title={t.updated}>
                              {new Date(t.updated).toLocaleDateString()}
                            </span>
                          ) : (
                            <TagDetail reference={ref(t)} field="created" />
                          )}
                        </Cell>
                      );
                    case "size":
                      return <Cell>{t.sizeBytes ? <span className="muted num">{formatBytes(t.sizeBytes)}</span> : <TagDetail reference={ref(t)} field="size" />}</Cell>;
                    case "platforms":
                      return (
                        <Cell textValue={t.platforms.join(", ")}>
                          <span className="muted truncate" title={t.platforms.join(", ")}>
                            {t.platforms.join(", ") || "—"}
                          </span>
                        </Cell>
                      );
                    default:
                      return (
                        <Cell>
                          <span className="cell-actions">
                            <ActionMenu
                              label={`Actions for ${t.name}`}
                              actions={[
                                { id: "pull", label: "Pull", icon: Download, disabled: !!refusal },
                                { id: "run", label: "Run…", icon: Play, disabled: !!refusal },
                                { id: "files", label: "Browse Files", icon: FolderTree },
                                { id: "manifest", label: "View Manifest", icon: Braces },
                                { id: "copy", label: "Copy Reference", icon: Copy },
                              ]}
                              onAction={(id) => {
                                if (id === "pull") (pull(engine, ref(t)), setActivityOpen(true));
                                else if (id === "run") onRun(ref(t));
                                else if (id === "files") navigate(`/explore/files?ref=${encodeURIComponent(ref(t))}`);
                                else if (id === "manifest") navigate(`/explore/manifest?ref=${encodeURIComponent(ref(t))}`);
                                else void navigator.clipboard.writeText(ref(t)).then(() => notify({ tone: "ok", title: `Copied ${ref(t)}` }, "info"));
                              }}
                              trigger={
                                <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for ${t.name}`}>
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
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const name = params.get("name") ?? "";
  const engine = useActiveKind();
  const { pull } = useActivity();
  const { setActivityOpen } = useUi();
  const focus = useDetailFocus();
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
            <Link href="/explore">Explore</Link>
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
          title={
            <span className="repo-title">
              <span translate="no">{shortName}</span>
              {r?.official && <BadgeCheck size={20} className="repo-official" aria-label="Official image" />}
            </span>
          }
          status={
            <>
              {r?.publisher && <span>{r.publisher}</span>}
              {r?.stars != null && (
                <MetaItem>
                  <Star size={12} aria-hidden="true" /> {compact.format(r.stars)} stars
                </MetaItem>
              )}
              {r?.pulls != null && <MetaItem>{compact.format(r.pulls)} pulls</MetaItem>}
              {r?.updated && <MetaItem title={r.updated}>Updated {new Date(r.updated).toLocaleDateString()}</MetaItem>}
              {local.length > 0 && (
                <MetaItem>
                  <Link className="cell-link" href={`/images/${encodeURIComponent(`${local[0].repository}:${local[0].tag}`)}`}>
                    {local.length === 1 ? `Pulled (${local[0].tag})` : `${local.length} tags pulled`}
                  </Link>
                </MetaItem>
              )}
            </>
          }
          actions={
            <>
              {r?.url && /^https?:\/\//.test(r.url) && (
                <Button variant="quiet" icon={ExternalLink} onPress={() => void openUrl(r.url!)}>
                  View on {registry.label}
                </Button>
              )}
              <Button icon={FolderTree} onPress={() => navigate(`/explore/files?ref=${encodeURIComponent(`${display(name)}:latest`)}`)}>
                Browse Files
              </Button>
              <Button icon={Play} isDisabled={!!refusal} onPress={() => setRunning(`${display(name)}:latest`)}>
                Run…
              </Button>
              <Button variant="primary" icon={Download} isDisabled={!!refusal} onPress={() => (pull(engine, display(name)), setActivityOpen(true))}>
                Pull
              </Button>
            </>
          }
        />
        {r?.description && <p className="repo-lede">{r.description}</p>}
        {refusal && <RefusalBanner refusal={refusal}>You can read about this image here. Pulling and running it stay off on this engine.</RefusalBanner>}
      </Collapsible>

      <Tabs className="tabs" selectedKey={tab} onSelectionChange={(k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="Repository views">
            <Tab id="overview" className="tab">
              Overview
            </Tab>
            <Tab id="tags" className="tab">
              Tags
            </Tab>
          </TabList>
          <FocusToggle expanded={focus.expanded} onToggle={focus.toggle} />
        </div>
        <TabPanel id="overview" className="tab-panel">
          {info.isPending ? (
            <SkeletonRows rows={8} label="Loading the overview" />
          ) : r?.readme ? (
            <div className="repo-readme">
              <MarkdownView text={r.readme} />
            </div>
          ) : (
            <EmptyState art={<Telescope size={36} className="subtle" />} title="No overview from the registry">
              {r?.url ? `${registry.label} doesn't share a README for this repository here. Its page on ${registry.label} may have more.` : "This registry doesn't publish repository details."}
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
