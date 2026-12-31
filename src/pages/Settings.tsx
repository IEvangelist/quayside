import { NoResults } from "../components/NoResults";
import { useQueryClient } from "@tanstack/react-query";
import { ChevronDown, RotateCcw } from "lucide-react";
import { memo, useCallback, useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { Button as AriaButton, Switch } from "react-aria-components";
import { LockTag } from "../components/LockTag";
import { Button, IconButton, SearchFilter } from "../components/ui";
import { usePreferences, type Preferences } from "../lib/preferences";
import { SettingLocked } from "../lib/policyView";
import { Section } from "../components/Section";
import { useNavigate, useSearchParams } from "react-router";
import { PageHeading } from "../components/PageHeading";
import { FEATURES_KEY, isOn, useFeatures, type FeaturesView } from "../lib/features";
import { T, useT } from "../lib/i18n";
import { groupOf, moduleOf, sectionModules } from "../settings/registry";
import { GROUP_IDS, useSettingsGroups } from "../settings/groups";
import type { SettingRow, SettingsGroupId, SettingsSection, SettingsSectionModule } from "../settings/types";
import { DocsButton } from "../components/DocsButton";

/** Marks each case-insensitive occurrence of the search in a label or hint. */
function Highlight({ text, query }: { text: string; query: string }) {
  const needle = query.trim().toLowerCase();
  if (!needle) return <>{text}</>;
  const parts: ReactNode[] = [];
  const lower = text.toLowerCase();
  let at = 0;
  for (let i = lower.indexOf(needle); i >= 0; i = lower.indexOf(needle, i + needle.length)) {
    if (i > at) parts.push(text.slice(at, i));
    parts.push(
      <mark key={i} className="search-hit">
        {text.slice(i, i + needle.length)}
      </mark>,
    );
    at = i + needle.length;
  }
  if (at < text.length) parts.push(text.slice(at));
  return <>{parts}</>;
}

/** How much of the scroll pane the pinned page header covers. */
const stickyHead = (main: HTMLElement) => main.querySelector<HTMLElement>(".page > .page-header")?.offsetHeight ?? 0;

/** Scrolls the content pane, not the window as scrollIntoView would, so an element sits under the pinned header. */
function scrollToElement(elementId: string, behavior: ScrollBehavior) {
  const main = document.getElementById("main");
  const target = document.getElementById(elementId);
  if (!main || !target) return;
  const top = target.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - stickyHead(main) - 16;
  main.scrollTo({ top, behavior });
}

/** Scrolls the side list, and nothing around it, so its current group's name and current section show. */
function keepInView(nav: HTMLElement) {
  if (nav.scrollHeight <= nav.clientHeight) return;
  const section = nav.querySelector<HTMLElement>(".settings-subnav [aria-current]");
  const group = (section ?? nav.querySelector<HTMLElement>("[aria-current]"))?.closest<HTMLElement>(".settings-group");
  const head = group?.querySelector<HTMLElement>(".settings-group-row");
  const target = section ?? head;
  if (!head || !target) return;
  const box = nav.getBoundingClientRect();
  const offset = (el: HTMLElement) => el.getBoundingClientRect().top - box.top + nav.scrollTop;
  const bottom = offset(target) + target.offsetHeight;
  // The group's name comes along when both fit; otherwise the section alone.
  const top = bottom - offset(head) <= nav.clientHeight ? offset(head) : offset(target);
  const next = top < nav.scrollTop ? top : bottom > nav.scrollTop + nav.clientHeight ? bottom - nav.clientHeight : nav.scrollTop;
  if (next !== nav.scrollTop) nav.scrollTo({ top: next });
}

/**
 * Where Settings is, kept out of React state: the section the side list marks as current, the
 * element a picked section pins in place, and which sections have rows on the page. A change renders
 * the side list alone, never the sections.
 */
function createPlace() {
  let current = "";
  let pinned: string | null = null;
  let shown: ReadonlySet<string> = new Set();
  const listeners = new Set<() => void>();
  const emit = () => listeners.forEach((listener) => listener());
  return {
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    current: () => current,
    shown: () => shown,
    pinned: () => pinned,
    pin(elementId: string | null) {
      pinned = elementId;
    },
    setCurrent(id: string) {
      if (id === current) return;
      current = id;
      emit();
    },
    show(id: string, on: boolean) {
      if (shown.has(id) === on) return;
      const next = new Set(shown);
      if (on) next.add(id);
      else next.delete(id);
      shown = next;
      emit();
    },
  };
}
type Place = ReturnType<typeof createPlace>;

/** What the page has built: the open group's sections, or every section a search looks through. */
interface Built {
  group: SettingsGroupId | null;
  query: string;
  /** The search as typed, for the no-results line. */
  typed: string;
}
/** Before the first build, which comes right after the page first shows: no sections. */
const NOTHING_BUILT: Built = { group: null, query: "", typed: "" };

/** A stable function that always calls the latest `fn`, so memoized children keep their props. */
function useStable<A extends unknown[]>(fn: (...args: A) => void): (...args: A) => void {
  const latest = useRef(fn);
  useLayoutEffect(() => {
    latest.current = fn;
  });
  return useCallback((...args: A) => latest.current(...args), []);
}

/**
 * A section's rows that match the search, or all of them without one. A row in `found` stays: the
 * search found it already, before its words changed, as they do when it switches the language.
 */
const matching = (section: SettingsSection, query: string, found?: Set<string>) =>
  query
    ? section.rows.filter((r) => {
        if (found?.has(r.id)) return true;
        const hit = `${section.title} ${r.label} ${r.hint ?? ""} ${r.keywords ?? ""}`.toLowerCase().includes(query);
        if (hit) found?.add(r.id);
        return hit;
      })
    : section.rows;

/** One section's title, Reset button and rows. */
function SectionView({ section, rows, query }: { section: SettingsSection; rows: SettingRow[]; query: string }) {
  const t = useT();
  const { preferences, update, reset, defaults, managed } = usePreferences();
  // A locked setting can't be reset, and doesn't count as changed.
  const resettable = section.resetKeys?.filter((k) => !(k in managed.locked));
  const modified = resettable?.some((k) => JSON.stringify(preferences[k]) !== JSON.stringify(defaults[k])) ?? false;
  const lockOf = (row: SettingRow) => {
    const key = (row.keys ?? []).find((k) => k in managed.locked);
    return key ? (managed.sources[key] ?? t("settings.lockedBy", "your organization's policy")) : null;
  };
  const text = (row: SettingRow, lock: string | null) => (
    <span className="setting-text">
      <span className="setting-label">
        <span>
          <Highlight text={row.label} query={query} />
        </span>
        {row.tag && <span className="setting-tag">{row.tag}</span>}
        {lock && <LockTag source={lock} />}
      </span>
      {row.hint && (
        <span className="setting-hint">
          <Highlight text={row.hint} query={query} />
        </span>
      )}
      {row.preview?.()}
    </span>
  );
  return (
    <Section
      id={section.id}
      elementId={`settings-${section.id}`}
      titleId={`settings-${section.id}-title`}
      title={section.title}
      className="settings-section"
      headClassName="settings-head"
      titleClassName=""
      actions={
        modified && (
          <Button size="sm" variant="quiet" icon={RotateCcw} onPress={() => reset(resettable)}>
            {t("settings.reset", "Reset {{section}}", { section: section.title })}
          </Button>
        )
      }
    >
      <div className="settings-rows" data-layout={section.grid ? "grid" : undefined}>
        {rows.map((row) => {
          const lock = lockOf(row);
          return row.isSwitch ? (
            <Switch
              key={row.id}
              className="setting switch"
              data-span={row.wide ? "" : undefined}
              isSelected={Boolean(preferences[row.isSwitch.key])}
              isDisabled={!!lock}
              data-locked={lock ? "" : undefined}
              onChange={(v) => update({ [row.isSwitch!.key]: v } as Partial<Preferences>)}
            >
              {text(row, lock)}
              <span className="switch-track" aria-hidden="true">
                <span className="switch-thumb" />
              </span>
            </Switch>
          ) : row.bare ? (
            <div key={row.id} className="setting setting-wide setting-bare">
              {row.render()}
            </div>
          ) : row.note ? (
            <p key={row.id} className="setting setting-note">
              <Highlight text={row.hint ?? row.label} query={query} />
            </p>
          ) : (
            <div key={row.id} className={row.wide ? "setting setting-wide" : "setting"} data-locked={lock ? "" : undefined}>
              {text(row, lock)}
              <SettingLocked.Provider value={!!lock}>{row.render()}</SettingLocked.Provider>
            </div>
          );
        })}
      </div>
    </Section>
  );
}

/**
 * One section as a component of its own: its hook runs here, so new data for it renders this
 * section alone. It's mounted only while its group is open, or while a search looks through every
 * group, and tells the side list whether it has rows on the page.
 */
const SectionHost = memo(function SectionHost({ module, query, place }: { module: SettingsSectionModule; query: string; place: Place }) {
  const section = module.useSection();
  const found = useMemo(() => new Set<string>(), [query]);
  const rows = section ? matching(section, query, found) : [];
  const shown = rows.length > 0;
  useLayoutEffect(() => {
    place.show(module.id, shown);
  }, [place, module.id, shown]);
  useLayoutEffect(() => () => place.show(module.id, false), [place, module.id]);
  return section && shown ? <SectionView section={section} rows={rows} query={query} /> : null;
});

/** The yard for a search that matches nothing. */
function NoMatches({ query, place, onClear }: { query: string; place: Place; onClear: () => void }) {
  const t = useT();
  const shown = useSyncExternalStore(place.subscribe, place.shown);
  if (!query.trim() || shown.size > 0) return null;
  return (
    <NoResults
      what="settings"
      fact={<T id="settings.noResults.query" message="No settings match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} />}
      query={query}
      onClear={onClear}
      clearLabel={t("settings.noResults.clear", "Clear Search")}
    >
      {t("settings.noResults.hint", "Try a different word, like “theme”, “font” or “notifications”.")}
    </NoResults>
  );
}

/**
 * The side list: every group, and the sections of each one that's expanded. It names the sections
 * of a closed group from their modules, without building them, and those of the open group (or,
 * while searching, every group) from what's on the page. It follows the scroll to mark the current
 * section, and scrolls itself to keep that and its group in view.
 */
const SettingsNav = memo(function SettingsNav({
  group,
  searching,
  place,
  onOpenGroup,
  onGoToSection,
  onOpenSection,
}: {
  group: SettingsGroupId;
  searching: boolean;
  place: Place;
  onOpenGroup: (id: SettingsGroupId) => void;
  onGoToSection: (id: string) => void;
  onOpenSection: (id: string) => void;
}) {
  const t = useT();
  const groups = useSettingsGroups();
  const { data: features } = useFeatures();
  const shown = useSyncExternalStore(place.subscribe, place.shown);
  const current = useSyncExternalStore(place.subscribe, place.current);
  const nav = useRef<HTMLElement>(null);

  const onPage = (id: SettingsGroupId) => searching || id === group;
  // The open group lists what its sections put on the page once they have, and until then, like a
  // closed group, what its modules say: a section that waits for a Labs flag only while it's on.
  const reported = sectionModules.some((m) => m.group === group && shown.has(m.id));
  const listedHere = (m: SettingsSectionModule) => (searching || (m.group === group && reported) ? shown.has(m.id) : !m.flag || isOn(features, m.flag));
  const listed = groups
    .map((g) => ({
      ...g,
      sections: sectionModules.filter((m) => m.group === g.id && listedHere(m)).map((m) => ({ id: m.id, title: m.heading(t) })),
    }))
    .filter((g) => g.sections.length > 0 || (!searching && g.id === group));
  const pageKey = listed.flatMap((g) => (onPage(g.id) ? g.sections.map((s) => s.id) : [])).join(",");

  // Any group can be expanded; the open one expands when it's opened.
  const [expanded, setExpanded] = useState<Set<SettingsGroupId>>(() => new Set([group]));
  useEffect(() => setExpanded((was) => (was.has(group) ? was : new Set(was).add(group))), [group]);
  const toggleGroup = (id: SettingsGroupId) =>
    setExpanded((was) => {
      const next = new Set(was);
      if (!next.delete(id)) next.add(id);
      return next;
    });

  // Track the section at the top of the scroll area. A section picked from the list stays current
  // even when it's too short to reach the top, until the user scrolls on their own or opens another
  // group. It runs before paint, so the list marks a section from the first frame.
  const shownGroup = useRef(group);
  useLayoutEffect(() => {
    if (shownGroup.current !== group) {
      shownGroup.current = group;
      place.pin(null);
    }
    const main = document.getElementById("main");
    if (!main) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      if (place.pinned()) return;
      const sections = [...main.querySelectorAll<HTMLElement>(".settings-section")];
      if (sections.length === 0) return;
      const atBottom = main.scrollTop + main.clientHeight >= main.scrollHeight - 2;
      const line = main.getBoundingClientRect().top + stickyHead(main) + 48;
      let top = sections[0];
      for (const section of sections) if (section.getBoundingClientRect().top <= line) top = section;
      if (atBottom) top = sections[sections.length - 1];
      place.setCurrent(top.id.replace("settings-", ""));
    };
    const onScroll = () => (frame ||= requestAnimationFrame(update));
    const release = () => place.pin(null);
    main.addEventListener("scroll", onScroll, { passive: true });
    main.addEventListener("wheel", release, { passive: true });
    main.addEventListener("touchmove", release, { passive: true });
    main.addEventListener("keydown", release);
    main.addEventListener("pointerdown", release);
    update();
    return () => {
      cancelAnimationFrame(frame);
      main.removeEventListener("scroll", onScroll);
      main.removeEventListener("wheel", release);
      main.removeEventListener("touchmove", release);
      main.removeEventListener("keydown", release);
      main.removeEventListener("pointerdown", release);
    };
  }, [pageKey, place, group]);

  // A deep link, a group opened from far down the list, or a section scrolled past: the list follows.
  useLayoutEffect(() => {
    if (nav.current) keepInView(nav.current);
  }, [current, group, searching, pageKey]);

  return (
    <nav className="settings-nav" aria-label={t("settings.sections", "Settings sections")} ref={nav}>
      {listed.map((g) => {
        const open = searching || expanded.has(g.id);
        const nested = g.sections.length > 1;
        const Icon = g.icon;
        const subnavId = `settings-subnav-${g.id}`;
        return (
          <div key={g.id} className="settings-group" data-open={(nested && open) || undefined}>
            <div className="settings-group-row">
              <AriaButton
                className="nav-link settings-link settings-group-link"
                data-group={g.id}
                aria-current={!searching && g.id === group ? "page" : undefined}
                onPress={() => (searching ? onGoToSection(g.sections[0].id) : onOpenGroup(g.id))}
              >
                <Icon size={16} aria-hidden="true" />
                <span>{g.title}</span>
              </AriaButton>
              {nested && !searching && (
                <IconButton
                  size="sm"
                  icon={ChevronDown}
                  label={open ? t("settings.groups.collapse", "Collapse {{group}}", { group: g.title }) : t("settings.groups.expand", "Expand {{group}}", { group: g.title })}
                  aria-expanded={open}
                  aria-controls={open ? subnavId : undefined}
                  onPress={() => toggleGroup(g.id)}
                />
              )}
            </div>
            {open && nested && (
              <div className="settings-subnav" id={subnavId}>
                {g.sections.map((s) => (
                  <AriaButton
                    key={s.id}
                    className="nav-link settings-link"
                    aria-current={onPage(g.id) && current === s.id ? "location" : undefined}
                    onPress={() => (onPage(g.id) ? onGoToSection(s.id) : onOpenSection(s.id))}
                  >
                    {s.title}
                  </AriaButton>
                ))}
              </div>
            )}
          </div>
        );
      })}
    </nav>
  );
});

export function SettingsPage() {
  const t = useT();
  const navigate = useNavigate();
  const client = useQueryClient();
  const [query, setQuery] = useState("");
  const [place] = useState(createPlace);
  const q = query.trim().toLowerCase();

  // Settings shows one group at a time, and builds only that group's sections; a search looks
  // through all of them.
  const [params, setParams] = useSearchParams();
  const wanted = params.get("section");
  const flag = params.get("flag");
  const asked = params.get("group") ?? (wanted ? groupOf(wanted) : undefined);
  const group = GROUP_IDS.find((g) => g === asked) ?? GROUP_IDS[0];
  // The heading, the search and the side list show first; the sections build right after, in the
  // background, so neither opening Settings nor typing in its search waits for them.
  const view = useMemo<Built>(() => ({ group, query: q, typed: query.trim() }), [group, q, query]);
  const built = useDeferredValue(view, NOTHING_BUILT);
  const modules = built.group === null ? [] : built.query ? sectionModules : sectionModules.filter((m) => m.group === built.group);
  const settled = built === view;

  const goToSection = useStable((id: string, elementId: string = `settings-${id}`) => {
    place.pin(elementId);
    place.setCurrent(id);
    scrollToElement(elementId, window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth");
  });
  const openGroup = useStable((id: SettingsGroupId) => {
    place.pin(null);
    setParams({ group: id }, { replace: true });
    document.getElementById("main")?.scrollTo?.({ top: 0 });
  });
  const openSection = useStable((id: string) => setParams({ section: id }, { replace: true }));

  // The page header (title and search) pins to the top while scrolling; CSS reads its height too.
  const header = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const el = header.current;
    if (!el) return;
    const sync = () => el.parentElement?.style.setProperty("--sticky-head", `${el.offsetHeight}px`);
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // A picked section stays put while sections above it finish loading (About's update history,
  // palette previews, fonts) until the user scrolls, types or clicks; on a busy machine a deep link
  // used to stop short.
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = list.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      const pinned = place.pinned();
      if (pinned) scrollToElement(pinned, "auto");
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [place]);

  // Deep links such as /settings?section=about open that section's group, scrolled to it, once its
  // sections are built.
  useEffect(() => {
    // AI and MCP Server used to be sections here; they're on the AI page now.
    if (wanted === "ai" || wanted === "mcp") {
      navigate(wanted === "mcp" ? "/ai?section=agents" : "/ai", { replace: true });
      return;
    }
    if (!wanted || !settled) return;
    // Wait for the page to finish laying out (palette previews, fonts), or the scroll lands short.
    const id = window.setTimeout(() => {
      // A section that waits for a Labs flag that's off isn't there, unless it still has something
      // to do: Labs is, with the flag.
      const waitsFor = moduleOf(wanted)?.flag;
      if (waitsFor && !document.getElementById(`settings-${wanted}`) && !isOn(client.getQueryData<FeaturesView>(FEATURES_KEY), waitsFor)) {
        setParams({ section: "labs", flag: waitsFor }, { replace: true });
        return;
      }
      const target = wanted === "labs" && flag ? `labs-flag-${flag}` : `settings-${wanted}`;
      goToSection(wanted, document.getElementById(target) ? target : undefined);
    }, 300);
    return () => window.clearTimeout(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wanted, flag, settled]);

  return (
    <div className="page">
      <header className="page-header" ref={header}>
        <div className="page-title">
          <PageHeading icon="settings">{t("settings.title", "Settings")}</PageHeading>
        </div>
        <SearchFilter label={t("settings.search.label", "Search settings")} value={query} onChange={setQuery} placeholder={t("settings.search.placeholder", "Search settings…")} />
        <div className="header-actions">
          <DocsButton />
        </div>
      </header>
      <div className="settings">
        <SettingsNav group={group} searching={built.query !== ""} place={place} onOpenGroup={openGroup} onGoToSection={goToSection} onOpenSection={openSection} />
        <div className="settings-sections" ref={list}>
          <NoMatches query={built.typed} place={place} onClear={() => setQuery("")} />
          {modules.map((m) => (
            <SectionHost key={m.id} module={m} query={built.query} place={place} />
          ))}
        </div>
      </div>
    </div>
  );
}
