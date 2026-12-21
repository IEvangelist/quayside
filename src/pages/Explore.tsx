import { NoResults } from "../components/NoResults";
import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { BadgeCheck, Braces, Copy, Download, Ellipsis, ExternalLink, FolderTree, Play, Star, Telescope, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Cell, Link, Row, Tab, Table, TableBody, TableHeader, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { Collapsible, FocusToggle, useDetailFocus } from "../components/DetailFocus";
import { DetailHeader, MetaItem } from "../components/DetailLayout";
import { MarkdownView } from "../components/FilePreview";
import { RunDialog } from "../components/RunDialog";
import { ActionMenu, Banner, Button, EmptyState, SearchFilter, SkeletonRows } from "../components/ui";
import { api, type HubTag, type SearchHit, type SearchSource } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { SortableColumn, TableFrame } from "../lib/list";
import { useImages } from "../lib/queries";
import { useUi } from "../lib/ui";
import { useColumnLayout, type ColumnSpec } from "../lib/columns";
import { PageHeading } from "../components/PageHeading";

const TAG_COLUMNS: (ColumnSpec & { id: string; label: string; className: string })[] = [
  { id: "tag", label: "Tag", className: "", min: 120, max: 360, grow: 1 },
  { id: "updated", label: "Updated", className: "col-created", min: 96, hide: 2, keep: true },
  { id: "size", label: "Size", className: "col-size", min: 72, hide: 1, keep: true },
  { id: "platforms", label: "Platforms", className: "", min: 120, max: 420, grow: 1, hide: 3 },
  { id: "actions", label: "Actions", className: "col-actions", fixed: true },
];

type Registry = SearchSource | "ghcr";

const REGISTRIES: { id: Registry; label: string; host: string; placeholder: string }[] = [
  { id: "hub", label: "Docker Hub", host: "docker.io", placeholder: "Search Docker Hub, like redis or node…" },
  { id: "quay", label: "Quay", host: "quay.io", placeholder: "Search Quay, like prometheus or keycloak…" },
  { id: "mcr", label: "Microsoft", host: "mcr.microsoft.com", placeholder: "Search Microsoft's registry, like dotnet or mssql…" },
  { id: "ghcr", label: "GitHub", host: "ghcr.io", placeholder: "A GitHub user or organization, like dotnet…" },
];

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

function registryOf(name: string): Registry {
  if (name.startsWith("quay.io/")) return "quay";
  if (name.startsWith("mcr.microsoft.com/")) return "mcr";
  if (name.startsWith("ghcr.io/")) return "ghcr";
  return "hub";
}

/** Names as people write them: Docker Hub's official images drop "library/". */
const display = (name: string) => name.replace(/^library\//, "");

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

function RepoCard({ name, description, stars, pulls, official }: { name: string; description: string; stars?: number | null; pulls?: number | null; official?: boolean }) {
  return (
    <Link className="repo-card" href={`/explore/repo?name=${encodeURIComponent(name)}`}>
      <span className="repo-card-head">
        <span className="repo-card-name mono" translate="no">
          {display(name).replace(/^(quay\.io|mcr\.microsoft\.com|ghcr\.io)\//, "")}
        </span>
        {official && <BadgeCheck size={14} className="repo-official" aria-label="Official image" />}
      </span>
      <span className="repo-card-desc">{description || <span className="subtle">No description</span>}</span>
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

export function ExplorePage() {
  const [params, setParams] = useSearchParams();
  const registry = (params.get("registry") as Registry) || "hub";
  const query = params.get("q") ?? "";
  const [draft, setDraft] = useState(query);
  useEffect(() => setDraft(query), [query, registry]);
  const settled = useDebounced(draft.trim(), 300);
  useEffect(() => {
    if (settled !== query) setParams((p) => (settled ? p.set("q", settled) : p.delete("q"), p), { replace: true });
  }, [settled, query, setParams]);

  const search = useQuery({
    queryKey: ["explore", registry, settled],
    queryFn: () => api.imageSearch(registry as SearchSource, settled),
    enabled: registry !== "ghcr" && settled.length >= 2,
    staleTime: 60_000,
    retry: false,
  });
  const ghcr = useQuery({ queryKey: ["explore", "ghcr", settled], queryFn: () => api.ghcrBrowse(settled), enabled: registry === "ghcr" && settled.length >= 1, staleTime: 60_000, retry: false });
  // The app moves focus to the page after navigating; on a search page, the search box should have it.
  useEffect(() => {
    const t = window.setTimeout(() => document.querySelector<HTMLInputElement>(".explore-search input")?.focus(), 60);
    return () => window.clearTimeout(t);
  }, [registry]);
  const results: SearchHit[] = registry === "ghcr" ? (ghcr.data?.packages ?? []) : (search.data ?? []);
  const pending = (registry === "ghcr" ? ghcr.isFetching : search.isFetching) || draft.trim() !== settled;
  const failure = registry === "ghcr" ? ghcr.error : search.error;

  return (
    <div className="page explore-page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Explore</PageHeading>
          <span className="page-meta">Images on public registries</span>
        </div>
      </header>

      <Tabs className="tabs" selectedKey={registry} onSelectionChange={(k: Key) => setParams({ registry: String(k) }, { replace: true })}>
        <div className="tabs-bar">
          <TabList className="tab-list" aria-label="Registries">
            {REGISTRIES.map((r) => (
              <Tab key={r.id} id={r.id} className="tab">
                {r.label}
              </Tab>
            ))}
          </TabList>
        </div>
        {REGISTRIES.map((r) => (
          <TabPanel key={r.id} id={r.id} className="tab-panel explore-panel">
            <div className="explore-search" role="search">
              <SearchFilter label={r.id === "ghcr" ? "GitHub user or organization" : `Search ${r.label}`} value={draft} onChange={setDraft} placeholder={r.placeholder} autoFocus />
              <span className="subtle explore-status" aria-live="polite">
                {pending ? "Searching…" : settled && !failure ? `${results.length} ${results.length === 1 ? "result" : "results"}` : ""}
              </span>
            </div>

            {failure ? (
              <Banner tone="danger" icon={TriangleExclamationPoint} title={`Couldn't reach ${r.label}`}>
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
            ) : !settled || (r.id !== "ghcr" && settled.length < 2) ? (
              r.id === "ghcr" ? (
                <div className="explore-start">
                  <p className="muted">GitHub has no search for packages, so start with a user or organization.</p>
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
      </Tabs>
    </div>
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

function TagsTable({ name, onRun }: { name: string; onRun: (reference: string) => void }) {
  const engine = useActiveKind();
  const navigate = useNavigate();
  const { pull, notify } = useActivity();
  const { setActivityOpen } = useUi();
  const tags = useQuery({ queryKey: ["explore", "tags", name], queryFn: () => api.imageTags(name), staleTime: 60_000, retry: false });
  const [filter, setFilter] = useState("");
  const shown = (tags.data ?? []).filter((t) => !filter || t.name.toLowerCase().includes(filter.toLowerCase()));
  const layout = useColumnLayout("explore-tags", TAG_COLUMNS, shown);
  const columns = layout.columns;
  const ref = (t: HubTag) => `${display(name)}:${t.name}`;

  if (tags.isPending) return <SkeletonRows rows={6} label="Loading tags" />;
  if (tags.error) return <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't load tags">{tags.error.message}</Banner>;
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
        <Table aria-label={`Tags for ${display(name)}`} className="table" onRowAction={(key) => (pull(engine, `${display(name)}:${key}`), setActivityOpen(true))}>
          <TableHeader columns={columns} dependencies={[layout.columnProps]}>
            {(col) => (
              <SortableColumn id={col.id} {...layout.columnProps(col.id)} className={col.className} allowsSorting={false} isRowHeader={col.id === "tag"}>
                {col.id === "actions" ? <span className="visually-hidden">{col.label}</span> : col.label}
              </SortableColumn>
            )}
          </TableHeader>
          <TableBody items={shown.map((t) => ({ ...t, id: t.name }))} dependencies={[columns]}>
            {(t) => (
              <Row id={t.name} columns={columns} className="react-aria-Row">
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
                                { id: "pull", label: "Pull", icon: Download },
                                { id: "run", label: "Run…", icon: Play },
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
  const registry = REGISTRIES.find((r) => r.id === registryOf(name)) ?? REGISTRIES[0];
  const shortName = display(name).replace(/^(quay\.io|mcr\.microsoft\.com|ghcr\.io)\//, "");
  const r = info.data;

  return (
    <div className="page page-detail" data-focus={focus.expanded || undefined}>
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/explore">Explore</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link href={`/explore?registry=${registry.id}`}>{registry.label}</Link>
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
              <Button icon={Play} onPress={() => setRunning(`${display(name)}:latest`)}>
                Run…
              </Button>
              <Button variant="primary" icon={Download} onPress={() => (pull(engine, display(name)), setActivityOpen(true))}>
                Pull
              </Button>
            </>
          }
        />
        {r?.description && <p className="repo-lede">{r.description}</p>}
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
          <TagsTable name={name} onRun={setRunning} />
        </TabPanel>
      </Tabs>
      <RunDialog image={running} onClose={() => setRunning(null)} />
    </div>
  );
}
