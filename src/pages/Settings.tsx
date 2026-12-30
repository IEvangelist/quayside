import { NoResults } from "../components/NoResults";
import { RotateCcw } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Button as AriaButton, Switch } from "react-aria-components";
import { LockTag } from "../components/LockTag";
import { Button, SearchFilter } from "../components/ui";
import { usePreferences, type Preferences } from "../lib/preferences";
import { SettingLocked } from "../lib/policy";
import { Section } from "../components/Section";
import { useNavigate, useSearchParams } from "react-router";
import { PageHeading } from "../components/PageHeading";
import { T, useT } from "../lib/i18n";
import { useSettingsSections } from "../settings/registry";
import type { SettingRow } from "../settings/types";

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

/** Scrolls the content pane, not the window as scrollIntoView would, so a section sits under the pinned header. */
function scrollToSection(id: string, behavior: ScrollBehavior) {
  const main = document.getElementById("main");
  const section = document.getElementById(`settings-${id}`);
  if (!main || !section) return;
  const top = section.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - stickyHead(main) - 16;
  main.scrollTo({ top, behavior });
}

export function SettingsPage() {
  const t = useT();
  const { preferences, update, reset, defaults, managed } = usePreferences();
  const navigate = useNavigate();
  const [query, setQuery] = useState("");
  const [currentSection, setCurrentSection] = useState("about");
  // Each section is a file in src/settings/sections, in the order they set.
  const sections = useSettingsSections();

  const q = query.trim().toLowerCase();
  const filtered = sections
    .map((s) => ({
      ...s,
      rows: q ? s.rows.filter((r) => `${s.title} ${r.label} ${r.hint ?? ""} ${r.keywords ?? ""}`.toLowerCase().includes(q)) : s.rows,
    }))
    .filter((s) => s.rows.length > 0);
  const sectionKey = filtered.map((s) => s.id).join(",");
  const pinned = useRef<string | null>(null);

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

  // Track the section at the top of the scroll area. A section picked from the index stays
  // current even when it's too short to reach the top, until the user scrolls on their own.
  useEffect(() => {
    const main = document.getElementById("main");
    if (!main) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      if (pinned.current) return;
      const sections = [...main.querySelectorAll<HTMLElement>(".settings-section")];
      if (sections.length === 0) return;
      const atBottom = main.scrollTop + main.clientHeight >= main.scrollHeight - 2;
      const line = main.getBoundingClientRect().top + stickyHead(main) + 48;
      let current = sections[0];
      for (const section of sections) if (section.getBoundingClientRect().top <= line) current = section;
      if (atBottom) current = sections[sections.length - 1];
      setCurrentSection(current.id.replace("settings-", ""));
    };
    const onScroll = () => (frame ||= requestAnimationFrame(update));
    const release = () => {
      pinned.current = null;
    };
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
  }, [sectionKey]);

  // A picked section stays put while sections above it finish loading (About's update history,
  // palette previews, fonts) until the user scrolls, types or clicks; on a busy machine a deep link
  // used to stop short.
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = list.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      if (pinned.current) scrollToSection(pinned.current, "auto");
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Deep links such as /settings?section=about open on that section.
  const [params] = useSearchParams();
  const wanted = params.get("section");
  useEffect(() => {
    // AI and MCP Server used to be sections here; they're on the AI page now.
    if (wanted === "ai" || wanted === "mcp") {
      navigate(wanted === "mcp" ? "/ai?section=agents" : "/ai", { replace: true });
      return;
    }
    // Wait for the page to finish laying out (palette previews, fonts), or the scroll lands short.
    if (!wanted) return;
    const id = window.setTimeout(() => goToSection(wanted), 300);
    return () => window.clearTimeout(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wanted]);

  const goToSection = (id: string) => {
    pinned.current = id;
    setCurrentSection(id);
    scrollToSection(id, window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth");
  };

  return (
    <div className="page">
      <header className="page-header" ref={header}>
        <div className="page-title">
          <PageHeading>{t("settings.title", "Settings")}</PageHeading>
        </div>
        <SearchFilter label={t("settings.search.label", "Search settings")} value={query} onChange={setQuery} placeholder={t("settings.search.placeholder", "Search settings…")} />
      </header>
      <div className="settings">
        <nav className="settings-nav" aria-label={t("settings.sections", "Settings sections")}>
          {filtered.map((s) => (
            <AriaButton
              key={s.id}
              className="nav-link settings-link"
              aria-current={currentSection === s.id ? "location" : undefined}
              onPress={() => goToSection(s.id)}
            >
              {s.title}
            </AriaButton>
          ))}
        </nav>
        <div className="settings-sections" ref={list}>
          {filtered.length === 0 && (
            <NoResults
              what="settings"
              fact={query.trim() ? <T id="settings.noResults.query" message="No settings match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("settings.noResults.filters", "No settings match these filters.")}
              query={query}
              onClear={() => setQuery("")}
              clearLabel={t("settings.noResults.clear", "Clear Search")}
            >
              {t("settings.noResults.hint", "Try a different word, like “theme”, “font” or “notifications”.")}
            </NoResults>
          )}
          {filtered.map((section) => {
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
                key={section.id}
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
                  {section.rows.map((row) => {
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
          })}
        </div>
      </div>
    </div>
  );
}
