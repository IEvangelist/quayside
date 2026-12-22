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
import { matches } from "../lib/list";

const STATUS: Record<CompatStatus, { tone: Tone; icon: LucideIcon; word: string; meaning: string }> = {
  yes: { tone: "ok", icon: CircleCheck, word: "Verified", meaning: "Passed on a real engine" },
  built: { tone: "info", icon: FlaskConical, word: "Built", meaning: "Implemented and unit-tested, not yet run on this engine" },
  unverified: { tone: "warn", icon: TriangleExclamationPoint, word: "Unverified", meaning: "Built, but this engine's behavior hasn't been checked" },
  no: { tone: "danger", icon: Ban, word: "Not supported", meaning: "The engine can't do it; Quayside turns it off and says why" },
  planned: { tone: "idle", icon: Clock, word: "Planned", meaning: "Not built yet" },
};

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
  const { engines, active } = useEngine();
  const [query, setQuery] = useState("");
  const [show, setShow] = useState<Show>("all");
  const [open, setOpen] = useState<Set<string>>(new Set());

  const rows = useMemo(
    () =>
      compatibility.filter(
        (r) =>
          (show === "all" || (show === "differ" ? differs(r) : hasGap(r))) &&
          matches(query, r.workflow, r.evidence, ...ENGINE_ORDER.map((k) => `${r.cells[k].label} ${r.cells[k].note}`)),
      ),
    [query, show],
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
          <PageHeading>Compatibility</PageHeading>
          <span className="page-meta">{compatibility.length} workflows on {ENGINE_ORDER.length} engines</span>
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={ExternalLink} onPress={() => void openUrl(COMPAT_DOC_URL)}>
            Open in Docs
          </Button>
        </div>
      </header>

      <section className="compat-engines" aria-label="Engines">
        {ENGINE_ORDER.map((kind) => (
          <EngineSummary
            key={kind}
            kind={kind}
            state={engines.find((e) => e.kind === kind)?.state}
            elsewhere={enginesElsewhere(engines).find((e) => e.kind === kind)?.reason}
            inUse={active?.kind === kind}
          />
        ))}
      </section>

      <ul className="compat-legend" aria-label="What each status means">
        {(Object.keys(STATUS) as CompatStatus[]).map((s) => (
          <li key={s} title={STATUS[s].meaning}>
            <Lamp spec={{ tone: STATUS[s].tone, label: STATUS[s].word, icon: STATUS[s].icon }} size={13} />
            <span className="subtle">{STATUS[s].meaning}</span>
          </li>
        ))}
      </ul>

      <div className="toolbar">
        <SearchFilter label="Filter workflows" value={query} onChange={setQuery} placeholder="Filter workflows…" />
        <Segmented<Show>
          label="Show"
          value={show}
          onChange={setShow}
          options={[
            { id: "all", label: "All" },
            { id: "differ", label: "Differences" },
            { id: "gaps", label: "Not Verified Everywhere" },
          ]}
        />
      </div>

      {rows.length === 0 ? (
        <NoResults query={query} what="workflows" onClear={() => (setQuery(""), setShow("all"))} />
      ) : (
        <table className="compat-table">
          <thead>
            <tr>
              <th scope="col">Workflow</th>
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
  const counts = useMemo(() => {
    const c: Record<CompatStatus, number> = { yes: 0, built: 0, unverified: 0, no: 0, planned: 0 };
    for (const r of compatibility) c[r.cells[kind].status]++;
    return c;
  }, [kind]);
  const total = compatibility.length;
  const summary = (Object.keys(STATUS) as CompatStatus[])
    .filter((s) => counts[s])
    .map((s) => `${counts[s]} ${STATUS[s].word.toLowerCase()}`)
    .join(", ");
  return (
    <article className="compat-engine" data-active={inUse || undefined}>
      <header className="compat-engine-head">
        <EngineMark kind={kind} tone="ok" size={22} />
        <h2>{engineNames[kind]}</h2>
        {inUse ? (
          <span className="tag">In use</span>
        ) : elsewhere ? (
          <span title={elsewhere}>
            <Lamp spec={elsewhereLamp} size={12} />
          </span>
        ) : (
          <Lamp spec={engineLamp(state)} size={12} />
        )}
      </header>
      <p className="compat-engine-count">
        <span className="num">{counts.yes}</span> of {total} verified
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
