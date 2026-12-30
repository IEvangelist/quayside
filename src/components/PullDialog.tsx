import { NoResults } from "./NoResults";
import { keepPreviousData, useQuery, type UseQueryResult } from "@tanstack/react-query";
import { BadgeCheck, Download, LoaderCircle, Search, Star, TriangleExclamationPoint, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Dialog, FieldError, Heading, Input, Label, ListBox, ListBoxItem, Modal, ModalOverlay, Radio, RadioGroup, SearchField, Text, TextField } from "react-aria-components";
import { api, type EngineInfo, type GhcrListing, type HubTag, type SearchHit, type SearchSource } from "../lib/api";
import { formatAge, formatBytes, formatRelative } from "../lib/format";
import { T, useT } from "../lib/i18n";
import { findLocal, localImages, matchLocal, type LocalImage } from "../lib/localImages";
import { useRefusal } from "../lib/org";
import { registryOf } from "../lib/registry";
import { readString, writeString } from "../lib/storage";
import { validateReference } from "../lib/ui";
import { CopyButton } from "./DetailLayout";
import { Button, DialogBody, IconButton, PlayIcon } from "./ui";

const compact = new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 });

// i18n-ignore-start: registry names
const SOURCES: { id: SearchSource; label: string; host: string }[] = [
  { id: "hub", label: "Docker Hub", host: "docker.io" },
  { id: "quay", label: "Quay", host: "quay.io" },
  { id: "mcr", label: "Microsoft", host: "mcr.microsoft.com" },
];
// i18n-ignore-end

type Filter = SearchSource | "all";
const FILTER_KEY = "quayside.pullSource.v1";
/** In "All", each registry shows its best few; choosing the registry shows the rest. */
const PREVIEW = 4;
/** Run…'s images already here, before Show all. */
const LOCAL_PREVIEW = 6;
const DEBOUNCE_MS = 300;

function useDebounced<T>(value: T, ms: number) {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const id = window.setTimeout(() => setDebounced(value), ms);
    return () => window.clearTimeout(id);
  }, [value, ms]);
  return debounced;
}

/** The repository part of a reference, without tag or digest. */
function repositoryOf(reference: string) {
  const at = reference.indexOf("@");
  const base = at === -1 ? reference : reference.slice(0, at);
  const colon = base.lastIndexOf(":");
  return colon > base.lastIndexOf("/") ? base.slice(0, colon) : base;
}

/** A typed name that already says which registry it's on, like `ghcr.io/org/app`. */
function isQualified(reference: string) {
  return registryOf(reference) !== "docker.io" && /\/[^/]+$/.test(repositoryOf(reference)) && !reference.endsWith("/");
}

function splitHost(name: string) {
  const host = registryOf(name);
  return host === "docker.io" ? { host: "", path: name } : { host: `${host}/`, path: name.slice(host.length + 1) };
}

function readFilter(): Filter {
  const saved = readString(FILTER_KEY);
  return saved === "hub" || saved === "quay" || saved === "mcr" ? saved : "all";
}

/**
 * Pulls an image, searching Docker Hub, Quay and Microsoft's registry as you type. Opened by Run…
 * (`intent: "run"`) it picks the image to run: images already on the engine come first, and the
 * main button runs one, or pulls and runs one that isn't here. Pull and Run does the same from Pull.
 */
export function PullDialog({
  isOpen,
  initial,
  intent = "pull",
  engine,
  onClose,
  onPull,
  onRun,
}: {
  isOpen: boolean;
  initial: string;
  intent?: "pull" | "run";
  /** The engine in use, whose images Run… offers first. */
  engine?: Pick<EngineInfo, "kind" | "displayName">;
  onClose: () => void;
  onPull: (reference: string) => void;
  /** Opens the Run dialog for the image, pulling it first when it isn't here. Without it there's no Pull and Run. */
  onRun?: (reference: string, pullFirst: boolean) => void;
}) {
  const t = useT();
  const [reference, setReference] = useState("");
  const [repository, setRepository] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilterState] = useState<Filter>(readFilter);
  const results = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const form = useRef<HTMLFormElement>(null);
  const picking = intent === "run" && !!onRun && !!engine;
  // The list the sidebar keeps; read here only while Run… is open, so a closed dialog never reaches the engine.
  const images = useQuery({ queryKey: [engine?.kind, "images"], queryFn: () => api.images(engine!.kind), staleTime: 5_000, enabled: isOpen && picking });
  const here = useMemo(() => localImages(images.data ?? []), [images.data]);

  useEffect(() => {
    if (!isOpen) return;
    setReference(initial);
    setRepository(initial ? repositoryOf(initial) : null);
    setError(null);
  }, [isOpen, initial]);

  const setFilter = (next: Filter) => {
    setFilterState(next);
    writeString(FILTER_KEY, next);
  };

  const term = reference.trim();
  const searchable = term.length >= 2 && !term.includes(":") && !term.includes("@") && registryOf(term) === "docker.io" && term !== repository;
  const wanted = searchable ? term : "";
  const searchTerm = useDebounced(wanted, DEBOUNCE_MS);
  const debouncing = wanted !== searchTerm;

  const hub = useSourceSearch("hub", searchTerm, isOpen && (filter === "all" || filter === "hub"));
  const quay = useSourceSearch("quay", searchTerm, isOpen && (filter === "all" || filter === "quay"));
  const mcr = useSourceSearch("mcr", searchTerm, isOpen && (filter === "all" || filter === "mcr"));
  const searches: Record<SearchSource, UseQueryResult<SearchHit[]>> = { hub, quay, mcr };
  const fetching = Object.values(searches).some((s) => s.isFetching);
  const showResults = searchable && searchTerm.length >= 2;

  // GHCR can't be searched, but `ghcr.io/<owner>/` lists that owner's packages, narrowed by what follows.
  const ghcrMatch = /^ghcr\.io\/([a-z0-9-]+)\/([^:@]*)$/i.exec(term);
  const browsing = !!ghcrMatch && term !== repository;
  const typedOwner = browsing ? ghcrMatch[1].toLowerCase() : "";
  const ghcrOwner = useDebounced(typedOwner, DEBOUNCE_MS);
  const ghcr = useQuery({ queryKey: ["registry", "ghcr", ghcrOwner], queryFn: () => api.ghcrBrowse(ghcrOwner), enabled: isOpen && !!ghcrOwner, staleTime: 5 * 60_000, retry: false });
  const ghcrPackages = ghcr.data && !ghcr.data.unavailable ? ghcr.data.packages : null;

  // A fully qualified name (any registry) lists its tags as soon as typing settles; while browsing
  // an owner's packages, only once the name matches one of them.
  const typedRepository = useDebounced(isQualified(term) ? repositoryOf(term) : null, DEBOUNCE_MS);
  const typedKnown = !browsing || !ghcrPackages || ghcrPackages.some((p) => p.name === typedRepository?.toLowerCase());
  const tagRepository = repository ?? (typedKnown ? typedRepository : null);
  const busy = (searchable && (debouncing || fetching)) || (browsing && (ghcrOwner !== typedOwner || ghcr.isFetching));
  const tags = useQuery({ queryKey: ["registry", "tags", tagRepository], queryFn: () => api.imageTags(tagRepository!), enabled: isOpen && !!tagRepository, staleTime: 60_000 });
  const selectedTag = tagRepository && term.startsWith(`${tagRepository}:`) ? term.slice(tagRepository.length + 1) : null;
  // Some repositories (most of MCR) don't publish `latest`; default to the newest tag instead of a pull that fails.
  const untagged = !!term && !term.includes("@") && repositoryOf(term) === term;
  const fallbackTag = untagged && tagRepository === term && tags.data?.length && !tags.data.some((t) => t.name === "latest") ? tags.data[0].name : null;
  const target = !term || validateReference(term) ? "" : !untagged ? term : `${term}:${fallbackTag ?? "latest"}`;
  // Run…: the images already here that match what's typed, and the one the name typed is, if any.
  const found = picking ? matchLocal(here, term) : [];
  const local = picking && target ? findLocal(here, target) : undefined;
  const targetHere = !!local;
  // A registry the organization's policy leaves out says so as soon as the name is whole; running an image that's here pulls nothing.
  const refusal = useRefusal(target || null);
  const blocked = !!refusal && !targetHere;
  const problem = error ?? (blocked ? refusal.message : null);

  const visible = SOURCES.filter((s) => filter === "all" || filter === s.id);
  const total = visible.reduce((n, s) => n + (searches[s.id].data?.length ?? 0), 0);
  const settled = showResults && !busy;

  const choose = (name: string) => {
    setRepository(name);
    setReference(name);
    setError(null);
    input.current?.focus();
  };

  const submit = (then: "pull" | "run" = picking ? "run" : "pull") => {
    const problem = validateReference(reference);
    setError(problem);
    if (problem) return;
    if (then === "run" && local) onRun?.(local.reference, false);
    else if (blocked) return;
    else if (then === "run") onRun?.(target, true);
    else onPull(target);
    onClose();
  };

  /** Arrow keys move through the engine's images and every registry's list as if they were one. */
  const onResultsKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const options = Array.from(form.current?.querySelectorAll<HTMLElement>(".pull-picks [role=option]") ?? []);
    const at = options.indexOf(document.activeElement as HTMLElement);
    if (at === -1) return;
    const next = e.key === "ArrowDown" ? at + 1 : at - 1;
    if (next < 0) {
      e.preventDefault();
      input.current?.focus();
    } else if (next < options.length && options[next].closest("[role=listbox]") !== options[at].closest("[role=listbox]")) {
      e.preventDefault();
      options[next].focus();
    }
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form
            ref={form}
            className="run-form pull-form"
            onSubmit={(e) => {
              e.preventDefault();
              submit();
            }}
          >
            <Heading slot="title" className="dialog-title">
              {picking ? t("pullDialog.runTitle", "Run a Container") : t("pullDialog.title", "Pull an Image")}
            </Heading>

            <DialogBody>
            <TextField
              className="field"
              value={reference}
              onChange={(v) => {
                setReference(v);
                setError(null);
                if (repository && repositoryOf(v.trim()) !== repository) setRepository(null);
              }}
              isInvalid={!!problem}
              autoFocus
              name="image-reference"
              onKeyDown={(e) => {
                const first = e.key === "ArrowDown" ? form.current?.querySelector<HTMLElement>(".pull-picks [role=option]") : null;
                if (first) {
                  e.preventDefault();
                  first.focus();
                } else {
                  // React Aria stops every key here unless told otherwise; Escape has to reach the dialog.
                  e.continuePropagation();
                }
              }}
            >
              <Label className="field-label">{t("pullDialog.image.label", "Image")}</Label>
              <div className="pull-search" data-busy={busy || undefined}>
                <Search className="pull-search-icon" size={16} aria-hidden="true" />
                <Input ref={input} className="input mono" placeholder={t("pullDialog.image.placeholder", "Search, or type a full name like ghcr.io/org/app:1.2")} spellCheck={false} autoComplete="off" />
                <span className="pull-search-end">
                  {busy && <LoaderCircle className="pull-spinner" size={16} aria-hidden="true" />}
                  {term && (
                    <IconButton
                      label={t("pullDialog.image.clear", "Clear")}
                      icon={X}
                      size="sm"
                      onPress={() => {
                        setReference("");
                        setRepository(null);
                        input.current?.focus();
                      }}
                    />
                  )}
                </span>
              </div>
              <Text slot="description" className="field-description">
                {/* i18n-ignore: what to type */}
                <T id="pullDialog.image.hint" message="Searches Docker Hub, Quay and Microsoft; type {{prefix}} to browse GitHub packages. Other registries pull by full name." values={{ prefix: <span className="mono">ghcr.io/owner/</span> }} />
              </Text>
              <FieldError className="field-error">{problem}</FieldError>
            </TextField>

            {picking && (found.length > 0 || !term) && (
              <div className="pull-results pull-picks" onKeyDown={onResultsKeyDown}>
                <LocalImages key={term} images={found} engine={engine?.displayName ?? ""} loading={images.isPending} onChoose={(name) => {
                  onRun?.(name, false);
                  onClose();
                }} />
              </div>
            )}

            {!browsing && (!picking || showResults) && (
              <RadioGroup className="pull-sources" aria-label={t("pullDialog.sources.label", "Search in")} orientation="horizontal" value={filter} onChange={(v) => setFilter(v as Filter)}>
                <Radio value="all" className="radio-chip pull-source">
                  {t("pullDialog.sources.all", "All")}
                  {showResults && <SourceStatus busy={debouncing || fetching} count={SOURCES.reduce((n, s) => n + (searches[s.id].data?.length ?? 0), 0)} />}
                </Radio>
                {SOURCES.map((s) => (
                  <Radio key={s.id} value={s.id} className="radio-chip pull-source">
                    {s.label}
                    {showResults && (filter === "all" || filter === s.id) && (
                      <SourceStatus busy={debouncing || searches[s.id].isFetching} count={searches[s.id].data?.length} failed={!!searches[s.id].error} />
                    )}
                  </Radio>
                ))}
              </RadioGroup>
            )}

            {browsing && ghcrOwner && (
              <div ref={results} className="pull-results pull-picks" onKeyDown={onResultsKeyDown}>
                <GhcrResults owner={ghcrOwner} listing={ghcr} narrow={ghcrMatch[2]} stale={ghcrOwner !== typedOwner} onChoose={choose} />
              </div>
            )}

            <p className="visually-hidden" aria-live="polite">
              {settled ? t("pullDialog.results", { one: "{{count}} result for {{term}}", other: "{{count}} results for {{term}}" }, { count: total, term: searchTerm }) : ""}
            </p>

            {showResults && (
              <div ref={results} className="pull-results pull-picks" onKeyDown={onResultsKeyDown} data-filter={filter}>
                {visible.map((s) => (
                  <SourceResults
                    key={s.id}
                    source={s}
                    search={searches[s.id]}
                    term={searchTerm}
                    stale={debouncing}
                    limit={filter === "all" ? PREVIEW : undefined}
                    onChoose={choose}
                    onShowAll={() => setFilter(s.id)}
                  />
                ))}
              </div>
            )}

            {tagRepository && (
              <TagPicker
                key={tagRepository}
                repository={tagRepository}
                tags={tags}
                selected={selectedTag}
                fallbackTag={fallbackTag}
                onSelect={(tag) => setReference(`${tagRepository}:${tag}`)}
              />
            )}
            </DialogBody>
            <div className="dialog-actions">
              <Button onPress={onClose}>{t("pullDialog.cancel", "Cancel")}</Button>
              {picking ? (
                <Button type="submit" variant="primary" icon={targetHere ? PlayIcon : Download} isDisabled={!target || blocked}>
                  {local
                    ? t("pullDialog.runTarget", "Run {{target}}…", { target: local.reference })
                    : target
                      ? t("pullDialog.pullAndRunTarget", "Pull and Run {{target}}", { target })
                      : t("pullDialog.pullAndRun", "Pull and Run")}
                </Button>
              ) : (
                <>
                  {onRun && (
                    <Button icon={PlayIcon} isDisabled={!target || blocked} onPress={() => submit("run")}>
                      {t("pullDialog.pullAndRun", "Pull and Run")}
                    </Button>
                  )}
                  <Button type="submit" variant="primary" icon={Download} isDisabled={!target || blocked}>
                    {target ? t("pullDialog.pullTarget", "Pull {{target}}", { target }) : t("pullDialog.pull", "Pull")}
                  </Button>
                </>
              )}
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function useSourceSearch(source: SearchSource, term: string, enabled: boolean) {
  return useQuery({
    queryKey: ["registry", "search", source, term],
    queryFn: () => api.imageSearch(source, term),
    enabled: enabled && term.length >= 2,
    staleTime: 5 * 60_000,
    // Keep the last results on screen while the next search runs, instead of flashing empty.
    placeholderData: keepPreviousData,
    retry: 1,
  });
}

function SourceStatus({ busy, count, failed }: { busy: boolean; count?: number; failed?: boolean }) {
  const t = useT();
  if (busy) return <LoaderCircle className="pull-spinner" size={13} aria-label={t("pullDialog.sources.searching", "Searching")} />;
  if (failed) return <TriangleExclamationPoint className="pull-source-warn" size={13} aria-label={t("pullDialog.sources.unavailable", "Unavailable")} />;
  return count === undefined ? null : <span className="pull-source-count num">{count}</span>;
}

/** Run…'s images already on the engine, newest first: choosing one opens the Run dialog with no pull. */
function LocalImages({ images, engine, loading, onChoose }: { images: LocalImage[]; engine: string; loading: boolean; onChoose: (reference: string) => void }) {
  const t = useT();
  const [all, setAll] = useState(false);
  const shown = all ? images : images.slice(0, LOCAL_PREVIEW);
  return (
    <section className="pull-group" aria-labelledby="pull-results-local">
      <header className="pull-group-head">
        <h3 id="pull-results-local" className="pull-group-title">
          {t("pullDialog.local.title", "On {{engine}}", { engine })}
        </h3>
        <span className="toolbar-spacer" />
        {loading ? (
          <LoaderCircle className="pull-spinner" size={13} aria-hidden="true" />
        ) : (
          !all &&
          images.length > LOCAL_PREVIEW && (
            <Button size="sm" variant="quiet" onPress={() => setAll(true)}>
              {t("pullDialog.showAll", "Show all {{count}}", { count: images.length })}
            </Button>
          )
        )}
      </header>
      {loading ? null : images.length === 0 ? (
        <p className="pull-group-note">{t("pullDialog.local.none", "No images here yet. Search for one to pull and run.")}</p>
      ) : (
        <ListBox aria-labelledby="pull-results-local" className="hub-list" onAction={(key) => onChoose(String(key))} selectionMode="none">
          {shown.map((i) => (
            <ListBoxItem key={i.reference} id={i.reference} className="hub-item" textValue={i.reference}>
              <span className="hub-item-head">
                <span className="mono hub-item-name" translate="no">
                  {i.reference}
                </span>
                <span className="toolbar-spacer" />
                <span className="subtle num hub-item-stats">
                  {[i.sizeBytes != null ? formatBytes(i.sizeBytes) : null, i.createdAt ? formatRelative(i.createdAt) : null].filter(Boolean).join(" · ")}
                </span>
              </span>
            </ListBoxItem>
          ))}
        </ListBox>
      )}
    </section>
  );
}

function SourceResults({
  source,
  search,
  term,
  stale,
  limit,
  onChoose,
  onShowAll,
}: {
  source: (typeof SOURCES)[number];
  search: UseQueryResult<SearchHit[]>;
  term: string;
  stale: boolean;
  limit?: number;
  onChoose: (name: string) => void;
  onShowAll: () => void;
}) {
  const t = useT();
  const headingId = `pull-results-${source.id}`;
  const hits = (search.data ?? []).filter((h, i, all) => all.findIndex((o) => o.name === h.name) === i);
  const shown = limit ? hits.slice(0, limit) : hits;
  const refreshing = stale || search.isPlaceholderData || (search.isFetching && !!search.data);
  const empty = !search.isFetching && !stale && !search.error && hits.length === 0;

  return (
    <section className="pull-group" aria-labelledby={headingId} data-stale={refreshing || undefined} data-empty={empty || undefined}>
      <header className="pull-group-head">
        <h3 id={headingId} className="pull-group-title">
          {source.label}
        </h3>
        <span className="pull-group-host mono">{source.host}</span>
        <span className="toolbar-spacer" />
        {refreshing || (search.isFetching && !search.data) ? (
          <LoaderCircle className="pull-spinner" size={13} aria-hidden="true" />
        ) : limit && hits.length > limit ? (
          <Button size="sm" variant="quiet" onPress={onShowAll}>
            {t("pullDialog.showAll", "Show all {{count}}", { count: hits.length })}
          </Button>
        ) : null}
      </header>
      {search.isFetching && !search.data ? (
        <div className="pull-skeleton" aria-hidden="true">
          {[0, 1].map((i) => (
            <span key={i} className="pull-skeleton-row">
              <span className="skeleton" style={{ width: `${38 - i * 10}%` }} />
              <span className="skeleton" style={{ width: `${70 - i * 15}%` }} />
            </span>
          ))}
        </div>
      ) : search.error ? (
        <p className="pull-group-note">
          <TriangleExclamationPoint size={13} aria-hidden="true" /> {search.error.message}
        </p>
      ) : empty ? (
        <NoResults what="images" fact={term.trim() ? <T id="pullDialog.noResults.imagesQuery" message="No images match “{{query}}”." values={{ query: <span className="no-results-query">{term.trim()}</span> }} /> : t("pullDialog.noResults.imagesFilters", "No images match these filters.")} query={term} compact />
      ) : (
        <ListBox aria-labelledby={headingId} className="hub-list" onAction={(key) => onChoose(String(key))} selectionMode="none">
          {shown.map((r) => (
            <ResultItem key={r.name} hit={r} source={source.id} />
          ))}
        </ListBox>
      )}
    </section>
  );
}

function ResultItem({ hit, source }: { hit: SearchHit; source: SearchSource | "ghcr" }) {
  const t = useT();
  const { host, path } = splitHost(hit.name);
  const slash = path.lastIndexOf("/");
  return (
    <ListBoxItem id={hit.name} className="hub-item" textValue={hit.name}>
      <span className="hub-item-head">
        <span className="mono hub-item-name">
          {host && <span className="hub-item-host">{host}</span>}
          {slash > -1 && <span className="hub-item-owner">{path.slice(0, slash + 1)}</span>}
          {path.slice(slash + 1)}
        </span>
        {source === "hub" && hit.official && (
          <span className="tag hub-official">
            <BadgeCheck size={12} aria-hidden="true" />
            {t("pullDialog.result.official", "Official")}
          </span>
        )}
        <span className="toolbar-spacer" />
        {hit.stars !== null && hit.pulls !== null && (
          <span className="subtle num hub-item-stats">
            <Star size={12} aria-hidden="true" /> {compact.format(hit.stars)}
            <span aria-hidden="true"> · </span>
            <Download size={12} aria-hidden="true" /> {compact.format(hit.pulls)}
            <span className="visually-hidden"> {t("pullDialog.result.stats", "stars and pulls")}</span>
          </span>
        )}
      </span>
      {hit.description && <span className="hub-item-desc">{hit.description}</span>}
    </ListBoxItem>
  );
}

/** Past this many tags, a filter beats scrolling. */
const TAG_FILTER_AT = 12;

function TagPicker({
  repository,
  tags,
  selected,
  fallbackTag,
  onSelect,
}: {
  repository: string;
  tags: UseQueryResult<HubTag[]>;
  selected: string | null;
  fallbackTag: string | null;
  onSelect: (tag: string) => void;
}) {
  const t = useT();
  const [filter, setFilter] = useState("");
  const all = tags.data ?? [];
  const needle = filter.trim().toLowerCase();
  const shown = needle ? all.filter((t) => t.name.toLowerCase().includes(needle)) : all;
  const effective = selected ?? fallbackTag ?? (all.some((t) => t.name === "latest") ? "latest" : null);
  const detail = all.find((t) => t.name === effective);
  const updated = (t: HubTag) => (t.updated ? Date.parse(t.updated) / 1000 : null);

  return (
    <div className="field tag-field">
      <div className="tag-field-head">
        <span className="field-label" id="pull-tags-label">
          <T id="pullDialog.tags.label" message="Tags {{repository}}" values={{ repository: <span className="tag-field-repo mono">{repository}</span> }} />
        </span>
        {tags.data && <span className="pull-source-count num">{all.length}</span>}
        <span className="toolbar-spacer" />
        {all.length > TAG_FILTER_AT && (
          <SearchField className="search tag-filter" aria-label={t("pullDialog.tags.filter", "Filter tags")} value={filter} onChange={setFilter} data-empty={filter === "" || undefined}>
            <Search className="search-icon" size={14} aria-hidden="true" />
            <Input
              className="input mono"
              placeholder={t("pullDialog.tags.filter", "Filter tags")}
              spellCheck={false}
              autoComplete="off"
              onKeyDown={(e) => {
                // Enter picks the best match instead of submitting the pull.
                if (e.key === "Enter") {
                  e.preventDefault();
                  if (shown[0]) onSelect(shown[0].name);
                }
              }}
            />
          </SearchField>
        )}
      </div>

      {tags.isPending ? (
        <div className="tag-picker" aria-busy="true" aria-label={t("pullDialog.tags.loading", "Loading tags")}>
          {[3.5, 5, 4, 6, 3.5, 4.5].map((w, i) => (
            <span key={i} className="skeleton tag-skeleton" style={{ width: `${w}rem` }} />
          ))}
        </div>
      ) : tags.error ? (
        <p className="summary-empty">{tags.error.message}</p>
      ) : all.length === 0 ? (
        <p className="summary-empty">{t("pullDialog.tags.none", "No tags found. The repository may be private, or need you to sign in.")}</p>
      ) : shown.length === 0 ? (
        <NoResults what="tags" fact={filter.trim() ? <T id="pullDialog.noResults.tagsQuery" message="No tags match “{{query}}”." values={{ query: <span className="no-results-query">{filter.trim()}</span> }} /> : t("pullDialog.noResults.tagsFilters", "No tags match these filters.")} query={filter} onClear={() => setFilter("")} compact />
      ) : (
        <RadioGroup className="tag-picker" aria-labelledby="pull-tags-label" orientation="horizontal" value={selected ?? ""} onChange={onSelect}>
          {shown.map((tag) => (
            <Radio
              key={tag.name}
              value={tag.name}
              className="radio-chip tag-pick"
              aria-label={tag.updated ? t("pullDialog.tags.pick", "{{tag}}, updated {{when}}", { tag: tag.name, when: formatRelative(updated(tag)) }) : tag.name}
            >
              <span className="mono tag-pick-name">{tag.name}</span>
              {tag.updated && <span className="tag-pick-age num">{formatAge(updated(tag))}</span>}
            </Radio>
          ))}
        </RadioGroup>
      )}

      {fallbackTag && !selected ? (
        <p className="tag-detail">
          {/* One child in every language: the row's separators and first-item color are for its facts, not this sentence. */}
          <span>
            {/* i18n-ignore: a tag's name */}
            <T id="pullDialog.tags.fallback" message="There's no {{latest}} tag, so Quayside will pull the newest, {{tag}}." values={{ latest: <span className="mono">latest</span>, tag: <span className="mono">{fallbackTag}</span> }} />
          </span>
        </p>
      ) : (
        detail &&
        (detail.sizeBytes || detail.platforms.length > 0 || detail.updated) && (
          <p className="tag-detail">
            <span className="mono">{detail.name}</span>
            {[
              detail.sizeBytes ? formatBytes(detail.sizeBytes) : null,
              detail.platforms.length ? detail.platforms.join(", ") : null,
              detail.updated ? t("pullDialog.tags.updated", "updated {{when}}", { when: formatRelative(updated(detail)) }) : null,
            ]
              .filter(Boolean)
              .map((part) => (
                <span key={part}>{part}</span>
              ))}
          </p>
        )
      )}
    </div>
  );
}
function GhcrResults({
  owner,
  listing,
  narrow,
  stale,
  onChoose,
}: {
  owner: string;
  listing: UseQueryResult<GhcrListing>;
  narrow: string;
  stale: boolean;
  onChoose: (name: string) => void;
}) {
  const t = useT();
  const needle = narrow.trim().toLowerCase();
  const all = listing.data?.packages ?? [];
  const shown = needle ? all.filter((p) => p.name.slice(`ghcr.io/${owner}/`.length).includes(needle)) : all;
  const problem = listing.error?.message ?? listing.data?.unavailable;
  const fix = listing.data?.fix;

  return (
    <section className="pull-group" aria-labelledby="pull-results-ghcr" data-stale={stale || (listing.isFetching && !!listing.data) || undefined}>
      <header className="pull-group-head">
        <h3 id="pull-results-ghcr" className="pull-group-title">
          {t("pullDialog.ghcr.title", "GitHub packages")}
        </h3>
        {/* i18n-ignore: a registry path */}
        <span className="pull-group-host mono">ghcr.io/{owner}</span>
        <span className="toolbar-spacer" />
        {listing.isFetching ? (
          <LoaderCircle className="pull-spinner" size={13} aria-hidden="true" />
        ) : (
          listing.data && !problem && <span className="pull-source-count num">{shown.length}</span>
        )}
      </header>
      {listing.isFetching && !listing.data ? (
        <div className="pull-skeleton" aria-hidden="true">
          {[0, 1].map((i) => (
            <span key={i} className="pull-skeleton-row">
              <span className="skeleton" style={{ width: `${45 - i * 12}%` }} />
            </span>
          ))}
        </div>
      ) : problem ? (
        <div className="pull-group-note pull-group-fix">
          <TriangleExclamationPoint size={13} aria-hidden="true" />
          <span>{problem}</span>
          {fix && (
            <span className="pull-fix">
              <code className="mono">{fix}</code>
              <CopyButton value={fix} label={t("pullDialog.ghcr.copy", "Copy command")} />
            </span>
          )}
        </div>
      ) : shown.length === 0 ? (
        all.length === 0 ? (
          <p className="pull-group-note">{t("pullDialog.ghcr.none", "{{owner}} has no container packages you can see.", { owner })}</p>
        ) : (
          <NoResults what="packages" fact={narrow.trim() ? <T id="pullDialog.noResults.packagesQuery" message="No packages match “{{query}}”." values={{ query: <span className="no-results-query">{narrow.trim()}</span> }} /> : t("pullDialog.noResults.packagesFilters", "No packages match these filters.")} query={narrow} compact />
        )
      ) : (
        <ListBox aria-labelledby="pull-results-ghcr" className="hub-list" onAction={(key) => onChoose(String(key))} selectionMode="none">
          {shown.map((r) => (
            <ResultItem key={r.name} hit={r} source="ghcr" />
          ))}
        </ListBox>
      )}
    </section>
  );
}
