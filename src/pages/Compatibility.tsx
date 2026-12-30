import { openUrl } from "@tauri-apps/plugin-opener";
import { Ban, ChevronRight, CircleCheck, Clock, ExternalLink, FlaskConical, TriangleExclamationPoint, type LucideIcon } from "lucide-react";
import { Fragment, useMemo, useState, type ReactNode } from "react";
import { Button as AriaButton, Link } from "react-aria-components";
import { EngineMark } from "../components/EngineSwitcher";
import { NoResults } from "../components/NoResults";
import { PageHeading } from "../components/PageHeading";
import { elsewhereLamp, engineLamp, Lamp, type Tone } from "../components/status";
import { Button, SearchFilter, Segmented } from "../components/ui";
import { engineNames, type EngineKind } from "../lib/api";
import { COMPAT_DOC_URL, compatibility, ENGINE_ORDER, type CompatRow, type CompatStatus } from "../lib/compatibility";
import { enginesElsewhere, useEngine } from "../lib/engine";
import { T, useLanguage, useT, type Translate } from "../lib/i18n";
import { matches } from "../lib/list";

const STATUS: Record<CompatStatus, { tone: Tone; icon: LucideIcon }> = {
  yes: { tone: "ok", icon: CircleCheck },
  built: { tone: "info", icon: FlaskConical },
  unverified: { tone: "warn", icon: TriangleExclamationPoint },
  no: { tone: "danger", icon: Ban },
  planned: { tone: "idle", icon: Clock },
};

/** Each status's word, and what it means. */
function statusText(t: Translate): Record<CompatStatus, { word: string; meaning: string }> {
  return {
    yes: { word: t("compatibility.status.yes.word", "Verified"), meaning: t("compatibility.status.yes.meaning", "Passed on a real engine") },
    built: { word: t("compatibility.status.built.word", "Built"), meaning: t("compatibility.status.built.meaning", "Implemented and unit-tested, not yet run on this engine") },
    unverified: { word: t("compatibility.status.unverified.word", "Unverified"), meaning: t("compatibility.status.unverified.meaning", "Built, but this engine's behavior hasn't been checked") },
    no: { word: t("compatibility.status.no.word", "Not supported"), meaning: t("compatibility.status.no.meaning", "The engine can't do it; Quayside turns it off and says why") },
    planned: { word: t("compatibility.status.planned.word", "Planned"), meaning: t("compatibility.status.planned.meaning", "Not built yet") },
  };
}

/** How many of an engine's workflows have a status: "12 verified". */
function statusCount(t: Translate, status: CompatStatus, count: number): string {
  switch (status) {
    case "yes":
      return t("compatibility.status.yes.count", "{{count}} verified", { count });
    case "built":
      return t("compatibility.status.built.count", "{{count}} built", { count });
    case "unverified":
      return t("compatibility.status.unverified.count", "{{count}} unverified", { count });
    case "no":
      return t("compatibility.status.no.count", "{{count}} not supported", { count });
    case "planned":
      return t("compatibility.status.planned.count", "{{count}} planned", { count });
  }
}

type Show = "all" | "differ" | "gaps";

/** Backticks, **bold** and [links](url), which is all the matrix's evidence column uses. */
function inline(text: string): ReactNode[] {
  const out: ReactNode[] = [];
  const re = /`([^`]+)`|\*\*([^*]+)\*\*|\[([^\]]+)\]\(([^)\s]+)\)/g;
  let last = 0;
  for (const m of text.matchAll(re)) {
    if (m.index > last) out.push(text.slice(last, m.index));
    const key = m.index;
    if (m[1] != null) out.push(<code key={key}>{m[1]}</code>);
    else if (m[2] != null) out.push(<strong key={key}>{m[2]}</strong>);
    else if (/^https?:\/\//.test(m[4]))
      out.push(
        <Link key={key} className="link" onPress={() => void openUrl(m[4])}>
          {m[3]}
        </Link>,
      );
    else out.push(m[3]);
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

const differs = (r: CompatRow) => new Set(ENGINE_ORDER.map((k) => r.cells[k].status)).size > 1;
const hasGap = (r: CompatRow) => ENGINE_ORDER.some((k) => r.cells[k].status !== "yes");

export function CompatibilityPage() {
  const t = useT();
  const text = useMemo(() => statusText(t), [t]);
  const { engines, detecting, active } = useEngine();
  const [query, setQuery] = useState("");
  const [show, setShow] = useState<Show>("all");
  const [open, setOpen] = useState<Set<string>>(new Set());

  // t: rows match a filter on each cell's label, which is in the window's language.
  const rows = useMemo(
    () =>
      compatibility.filter(
        (r) =>
          (show === "all" || (show === "differ" ? differs(r) : hasGap(r))) &&
          matches(query, r.workflow, r.evidence, ...ENGINE_ORDER.map((k) => `${r.cells[k].label} ${r.cells[k].note}`)),
      ),
    [query, show, t],
  );

  const toggle = (key: string) =>
    setOpen((s) => {
      const next = new Set(s);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading icon="compatibility">{t("compatibility.title", "Compatibility")}</PageHeading>
          <span className="page-meta">{t("compatibility.workflowsOnEngines", "{{workflows}} workflows on {{engines}} engines", { workflows: compatibility.length, engines: ENGINE_ORDER.length })}</span>
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={ExternalLink} onPress={() => void openUrl(COMPAT_DOC_URL)}>
            {t("compatibility.openDocs", "Open in Docs")}
          </Button>
        </div>
      </header>

      <section className="compat-engines" aria-label={t("compatibility.engines", "Engines")}>
        {ENGINE_ORDER.map((kind) => (
          <EngineSummary
            key={kind}
            kind={kind}
            state={engines.find((e) => e.kind === kind)?.state}
            elsewhere={enginesElsewhere(engines, detecting).find((e) => e.kind === kind)?.reason}
            inUse={active?.kind === kind}
          />
        ))}
      </section>

      <ul className="compat-legend" aria-label={t("compatibility.whatEachStatusMeans", "What each status means")}>
        {(Object.keys(STATUS) as CompatStatus[]).map((s) => (
          <li key={s} title={text[s].meaning}>
            <Lamp spec={{ tone: STATUS[s].tone, label: text[s].word, icon: STATUS[s].icon }} size={13} />
            <span className="subtle">{text[s].meaning}</span>
          </li>
        ))}
      </ul>

      <div className="toolbar">
        <SearchFilter label={t("compatibility.filterWorkflows", "Filter workflows")} value={query} onChange={setQuery} placeholder={t("compatibility.filterWorkflowsPlaceholder", "Filter workflows…")} />
        <Segmented<Show>
          label={t("compatibility.show", "Show")}
          value={show}
          onChange={setShow}
          options={[
            { id: "all", label: t("compatibility.all", "All") },
            { id: "differ", label: t("compatibility.differences", "Differences") },
            { id: "gaps", label: t("compatibility.notVerifiedEverywhere", "Not Verified Everywhere") },
          ]}
        />
      </div>

      {rows.length === 0 ? (
        <NoResults
          query={query}
          what="workflows"
          fact={query.trim() ? <T id="compatibility.noResults.query" message="No workflows match “{{query}}”." values={{ query: <span className="no-results-query">{query.trim()}</span> }} /> : t("compatibility.noResults.filters", "No workflows match these filters.")}
          onClear={() => (setQuery(""), setShow("all"))}
        />
      ) : (
        <table className="compat-table">
          <thead>
            <tr>
              <th scope="col">{t("compatibility.workflow", "Workflow")}</th>
              {ENGINE_ORDER.map((k) => (
                <th key={k} scope="col" data-active={active?.kind === k || undefined}>
                  {engineNames[k]}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => {
              const expanded = open.has(r.workflow);
              const id = `compat-evidence-${compatibility.indexOf(r)}`;
              return (
                <Fragment key={r.workflow}>
                  <tr data-expanded={expanded || undefined}>
                    <th scope="row">
                      <AriaButton className="compat-workflow" aria-expanded={expanded} aria-controls={expanded ? id : undefined} isDisabled={!r.evidence} onPress={() => toggle(r.workflow)}>
                        <ChevronRight size={14} aria-hidden="true" className="compat-chevron" />
                        {r.workflow}
                      </AriaButton>
                    </th>
                    {ENGINE_ORDER.map((k) => {
                      const c = r.cells[k];
                      return (
                        <td key={k} data-active={active?.kind === k || undefined}>
                          <Lamp spec={{ tone: STATUS[c.status].tone, label: c.label, icon: STATUS[c.status].icon }} size={13} />
                          {c.note && <span className="compat-note">{c.note}</span>}
                        </td>
                      );
                    })}
                  </tr>
                  {expanded && (
                    <tr className="compat-evidence-row">
                      <td colSpan={ENGINE_ORDER.length + 1} id={id}>
                        <p className="compat-evidence">{inline(r.evidence)}</p>
                      </td>
                    </tr>
                  )}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      )}
    </div>
  );
}

function EngineSummary({ kind, state, elsewhere, inUse }: { kind: EngineKind; state: Parameters<typeof engineLamp>[0]; elsewhere?: string; inUse: boolean }) {
  const t = useT();
  const { tag } = useLanguage();
  const counts = useMemo(() => {
    const c: Record<CompatStatus, number> = { yes: 0, built: 0, unverified: 0, no: 0, planned: 0 };
    for (const r of compatibility) c[r.cells[kind].status]++;
    return c;
  }, [kind]);
  const total = compatibility.length;
  const summary = new Intl.ListFormat(tag, { style: "short", type: "unit" }).format(
    (Object.keys(STATUS) as CompatStatus[]).filter((s) => counts[s]).map((s) => statusCount(t, s, counts[s])),
  );
  return (
    <article className="compat-engine" data-active={inUse || undefined}>
      <header className="compat-engine-head">
        <EngineMark kind={kind} tone="ok" size={22} />
        <h2>{engineNames[kind]}</h2>
        {inUse ? (
          <span className="tag">{t("compatibility.engineSummary.inUse", "In use")}</span>
        ) : elsewhere ? (
          <span title={elsewhere}>
            <Lamp spec={elsewhereLamp} size={12} />
          </span>
        ) : (
          <Lamp spec={engineLamp(state)} size={12} />
        )}
      </header>
      <p className="compat-engine-count">
        <T id="compatibility.engineSummary.verified" message="{{verified}} of {{total}} verified" values={{ verified: <span className="num">{counts.yes}</span>, total }} />
      </p>
      <div className="compat-bar" role="img" aria-label={summary}>
        {(Object.keys(STATUS) as CompatStatus[]).map((s) =>
          counts[s] ? <i key={s} data-tone={STATUS[s].tone} style={{ width: `${(counts[s] / total) * 100}%` }} /> : null,
        )}
      </div>
      <p className="compat-engine-rest subtle">{summary}</p>
    </article>
  );
}
