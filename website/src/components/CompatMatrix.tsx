import { Check, ChevronLeft, ChevronRight, Copy, ExternalLink, FlaskConical, NotebookText, Search, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { createPortal } from "react-dom";
import { useSearchParams } from "react-router";
import { compatibility, REPO_URL, type CompatRow, type MatrixEngine as EngineKind, type SupportStatus } from "../data";
import { matrixEngines as engines, lampTone } from "../lamps.mjs";
import { EngineLogo, LampIcon, SupportLamp } from "./ui";

const KINDS = engines.map((e) => e.kind as EngineKind);
const nameOf = (kind: EngineKind) => engines.find((e) => e.kind === kind)!.name;
const shortOf = (kind: EngineKind) => engines.find((e) => e.kind === kind)!.short;

/** The statuses people filter by, in the legend's order. Unverified and Built read as one step. */
const STATUSES: { id: string; label: string; lamp: SupportStatus; matches: SupportStatus[] }[] = [
  { id: "verified", label: "Verified", lamp: "yes", matches: ["yes"] },
  { id: "built", label: "Built", lamp: "built", matches: ["built", "unverified"] },
  { id: "no", label: "Not supported", lamp: "no", matches: ["no"] },
  { id: "planned", label: "Planned", lamp: "planned", matches: ["planned"] },
];

export const rowSlug = (row: CompatRow) =>
  row.key
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");

/** Copies commands; the icon and label say Copied for a moment, and a screen reader hears it. */
export function CopyButton({ text, label }: { text: string; label: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(t);
  }, [copied]);
  return (
    <button type="button" className="compat-copy" aria-label={copied ? "Copied" : label} title={copied ? "Copied" : "Copy"} onClick={() => void navigator.clipboard.writeText(text).then(() => setCopied(true))}>
      {copied ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
      <span aria-live="polite" className="sr-only">
        {copied ? "Copied" : ""}
      </span>
    </button>
  );
}

interface Filters {
  q: string;
  engine: EngineKind | null;
  statuses: string[];
}

function matches(row: CompatRow, { q, engine, statuses }: Filters, ignoreStatus = false) {
  if (q) {
    const hay = `${row.workflowText} ${row.evidenceText}`.toLowerCase();
    if (!q.toLowerCase().split(/\s+/).every((t) => hay.includes(t))) return false;
  }
  if (ignoreStatus || statuses.length === 0) return true;
  const wanted = STATUSES.filter((s) => statuses.includes(s.id)).flatMap((s) => s.matches);
  return (engine ? [engine] : KINDS).some((k) => wanted.includes(row.engines[k].status));
}

/**
 * The engine compatibility matrix: filter by engine, status and text, and open any workflow for
 * its evidence. Filters and the open workflow live in the URL so a view can be shared.
 */
export function CompatMatrix() {
  const [params, setParams] = useSearchParams();
  // Prerendered HTML has no query string, so the first client render ignores it too.
  const [mounted, setMounted] = useState(false);
  useEffect(() => setMounted(true), []);
  const read = (k: string) => (mounted ? (params.get(k) ?? "") : "");

  const filters: Filters = {
    q: read("q").trim(),
    engine: KINDS.includes(read("engine") as EngineKind) ? (read("engine") as EngineKind) : null,
    statuses: read("status").split(",").filter((s) => STATUSES.some((x) => x.id === s)),
  };
  const rows = compatibility.rows.filter((r) => matches(r, filters));
  const textMatches = compatibility.rows.filter((r) => matches(r, filters, true));
  const filtered = filters.q !== "" || filters.engine !== null || filters.statuses.length > 0;
  const openSlug = read("row");
  const open = compatibility.rows.find((r) => rowSlug(r) === openSlug) ?? null;

  const update = (change: Record<string, string | null>) => {
    const next = new URLSearchParams(params);
    for (const [k, v] of Object.entries(change)) {
      if (v) next.set(k, v);
      else next.delete(k);
    }
    setParams(next, { replace: true, preventScrollReset: true });
  };
  const toggleStatus = (id: string) => {
    const set = new Set(filters.statuses);
    if (set.has(id)) set.delete(id);
    else set.add(id);
    update({ status: STATUSES.filter((s) => set.has(s.id)).map((s) => s.id).join(",") || null });
  };
  const clear = () => update({ q: null, engine: null, status: null });

  const [query, setQuery] = useState("");
  useEffect(() => setQuery(filters.q), [filters.q]);
  const onSearch = (e: FormEvent<HTMLInputElement>) => {
    const value = e.currentTarget.value;
    setQuery(value);
    update({ q: value.trim() || null });
  };

  const openRow = (row: CompatRow) => update({ row: rowSlug(row) });
  // Back to the row the drawer showed last, which may not be the one that opened it.
  const returnFocus = useCallback((slug: string) => document.querySelector<HTMLElement>(`.compat-open[data-row="${slug}"]`)?.focus({ preventScroll: true }), []);

  return (
    <div className="compat">
      <div className="compat-toolbar" role="search" aria-label="Filter the matrix">
        <label className="compat-search">
          <Search size={16} aria-hidden="true" />
          <span className="sr-only">Filter workflows</span>
          <input type="search" placeholder="Filter workflows and evidence" value={query} onInput={onSearch} autoComplete="off" spellCheck={false} />
          {query && (
            <button type="button" className="compat-search-clear" aria-label="Clear the filter" onClick={() => (setQuery(""), update({ q: null }))}>
              <X size={14} aria-hidden="true" />
            </button>
          )}
        </label>
        <div className="compat-engines" role="group" aria-label="Engine">
          <button type="button" aria-pressed={filters.engine === null} onClick={() => update({ engine: null })}>
            <span className="compat-engine-name">All engines</span>
            <span className="compat-engine-short" aria-hidden="true">
              All
            </span>
          </button>
          {KINDS.map((k) => (
            <button key={k} type="button" aria-pressed={filters.engine === k} onClick={() => update({ engine: filters.engine === k ? null : k })}>
              <EngineLogo kind={k} size={16} />
              <span className="compat-engine-name">{nameOf(k)}</span>
              <span className="compat-engine-short" aria-hidden="true">
                {shortOf(k)}
              </span>
            </button>
          ))}
        </div>
        <div className="compat-statuses" role="group" aria-label={filters.engine ? `Status on ${nameOf(filters.engine)}` : "Status on any engine"}>
          {STATUSES.map((s) => {
            const count = textMatches.filter((r) => (filters.engine ? [filters.engine] : KINDS).some((k) => s.matches.includes(r.engines[k].status))).length;
            const pressed = filters.statuses.includes(s.id);
            return (
              <button key={s.id} type="button" className="lamp" data-tone={lampTone[s.lamp]} aria-pressed={pressed} disabled={count === 0 && !pressed} onClick={() => toggleStatus(s.id)}>
                <LampIcon status={s.lamp} size={14} />
                {s.label}
                <span className="compat-count">{count}</span>
              </button>
            );
          })}
        </div>
      </div>

      <p className="compat-summary" aria-live="polite">
        {filtered ? `${rows.length} of ${compatibility.rows.length} workflows` : `${compatibility.rows.length} workflows`}
        {filters.engine && ` · ${nameOf(filters.engine)} highlighted`}
        {filtered && (
          <button type="button" className="compat-clear" onClick={clear}>
            Clear filters
          </button>
        )}
      </p>

      <div className="table-wrap compat-wrap" role="region" aria-label="Engine compatibility">
        <table className="compat-table stack-table" data-engine={filters.engine ?? undefined}>
          <thead>
            <tr>
              <th scope="col">Workflow</th>
              {KINDS.map((k) => (
                <th key={k} scope="col" data-engine={k}>
                  <span className="th-engine">
                    <EngineLogo kind={k} size={16} />
                    {nameOf(k)}
                  </span>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.key} data-open={open === row || undefined} onClick={(e) => !(e.target as Element).closest("a, button") && openRow(row)}>
                <th scope="row">
                  <button type="button" className="compat-open" data-row={rowSlug(row)} aria-haspopup="dialog" onClick={() => openRow(row)}>
                    <span dangerouslySetInnerHTML={{ __html: row.workflow }} />
                    <ChevronRight size={14} className="compat-open-go" aria-hidden="true" />
                  </button>
                </th>
                {KINDS.map((k) => (
                  <td key={k} data-label={nameOf(k)} data-engine={k}>
                    <SupportLamp support={row.engines[k]} />
                  </td>
                ))}
              </tr>
            ))}
            {rows.length === 0 && (
              <tr className="compat-empty">
                <td colSpan={KINDS.length + 1}>
                  <p>No workflows match these filters.</p>
                  <button type="button" className="compat-clear" onClick={clear}>
                    Clear filters
                  </button>
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>

      {/* Rendered at the body, outside the docs' prose styles. */}
      {mounted &&
        createPortal(
          <EvidenceDrawer
            row={open}
            list={rows.includes(open!) ? rows : compatibility.rows}
            engine={filters.engine}
            onGo={(row) => update({ row: rowSlug(row) })}
            onClose={() => update({ row: null })}
            onClosed={returnFocus}
          />,
          document.body,
        )}
    </div>
  );
}

function EvidenceDrawer({ row, list, engine, onGo, onClose, onClosed }: { row: CompatRow | null; list: CompatRow[]; engine: EngineKind | null; onGo: (row: CompatRow) => void; onClose: () => void; onClosed: (slug: string) => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const shown = useRef<CompatRow | null>(null);
  if (row) shown.current = row;
  const current = row ?? shown.current;

  useEffect(() => {
    const d = dialog.current;
    if (!d) return;
    if (row && !d.open) {
      d.showModal();
      d.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    }
    if (!row && d.open) {
      d.close();
      // The page behind a modal is inert, so focus can only go back once the dialog has closed.
      if (shown.current) onClosed(rowSlug(shown.current));
    }
  }, [row, onClosed]);

  const index = current ? list.indexOf(current) : -1;
  const prev = index > 0 ? list[index - 1] : null;
  const next = index >= 0 && index < list.length - 1 ? list[index + 1] : null;
  const titleId = "compat-drawer-title";

  return (
    <dialog
      ref={dialog}
      className="compat-drawer"
      aria-labelledby={titleId}
      onCancel={(e) => (e.preventDefault(), onClose())}
      onClick={(e) => e.target === e.currentTarget && onClose()}
      onKeyDown={(e) => {
        if (e.altKey || e.ctrlKey || e.metaKey || (e.target as Element).closest("input, textarea")) return;
        if (e.key === "ArrowUp" && prev) (e.preventDefault(), onGo(prev));
        if (e.key === "ArrowDown" && next) (e.preventDefault(), onGo(next));
      }}
    >
      {current && (
        <div className="compat-drawer-body">
          <header className="compat-drawer-head">
            <h2 id={titleId} dangerouslySetInnerHTML={{ __html: current.workflow }} />
            <div className="compat-drawer-nav">
              <button type="button" className="icon-button" aria-label="Previous workflow" title="Previous workflow (↑)" disabled={!prev} onClick={() => prev && onGo(prev)}>
                <ChevronLeft size={18} aria-hidden="true" />
              </button>
              <span className="compat-drawer-pos" aria-hidden="true">
                {index + 1} / {list.length}
              </span>
              <button type="button" className="icon-button" aria-label="Next workflow" title="Next workflow (↓)" disabled={!next} onClick={() => next && onGo(next)}>
                <ChevronRight size={18} aria-hidden="true" />
              </button>
              <button type="button" className="icon-button" aria-label="Close" title="Close (Esc)" onClick={onClose} data-autofocus>
                <X size={18} aria-hidden="true" />
              </button>
            </div>
          </header>

          <ul className="compat-plates" aria-label="Support on each engine">
            {KINDS.map((k) => (
              <li key={k} data-current={engine === k || undefined}>
                <span className="compat-plate-engine">
                  <EngineLogo kind={k} size={18} />
                  {nameOf(k)}
                </span>
                <SupportLamp support={current.engines[k]} showNote={false} />
                {current.engines[k].note && <span className="compat-plate-note">{current.engines[k].note}</span>}
              </li>
            ))}
          </ul>

          {(current.blocks.length > 0 || current.tests.length === 0) && (
            <section className="compat-evidence" aria-labelledby="compat-evidence-title">
              <h3 id="compat-evidence-title">How it was checked</h3>
              {current.blocks.length === 0 && <p className="compat-muted">No notes for this workflow yet.</p>}
              {current.blocks.map((b, i) => (
                <article key={i} className="compat-check">
                  <header className="compat-check-head">
                    {b.engine ? (
                      <>
                        <EngineLogo kind={b.engine} size={16} />
                        {nameOf(b.engine)}
                      </>
                    ) : (
                      <>
                        <NotebookText size={16} aria-hidden="true" />
                        {current.blocks.some((x) => x.engine) ? "Every engine" : "Notes"}
                      </>
                    )}
                    {b.commands.length > 0 && <CopyButton text={b.commands.join("\n")} label={b.engine ? `Copy the ${nameOf(b.engine)} commands` : "Copy the commands"} />}
                  </header>
                  {b.commands.length > 0 ? (
                    <pre className="compat-cmds">
                      {b.commands.map((c) => (
                        <code key={c}>{c}</code>
                      ))}
                    </pre>
                  ) : (
                    <p dangerouslySetInnerHTML={{ __html: b.note }} />
                  )}
                </article>
              ))}
            </section>
          )}

          {current.tests.length > 0 && (
            <section className="compat-evidence" aria-labelledby="compat-tests-title">
              <h3 id="compat-tests-title">Live tests</h3>
              <p className="compat-muted">Each runs against the real engine, not a mock.</p>
              {current.tests.map((t) => (
                <article key={t.name} className="compat-check compat-test">
                  <header className="compat-check-head">
                    <FlaskConical size={16} aria-hidden="true" />
                    <code className="compat-test-name">{t.name}</code>
                    <a className="compat-source" href={`${REPO_URL}/blob/main/src-tauri/src/live.rs#L${t.line}`} target="_blank" rel="noopener" aria-label={`Source of ${t.name} on GitHub`}>
                      Source
                      <ExternalLink size={12} aria-hidden="true" />
                    </a>
                  </header>
                  {t.summary && <p dangerouslySetInnerHTML={{ __html: t.summary }} />}
                  <p className="compat-runs-on">
                    <span>Runs on</span>
                    {t.engines.map((k) => (
                      <span key={k} className="compat-runs-engine">
                        <EngineLogo kind={k} size={14} />
                        {shortOf(k)}
                      </span>
                    ))}
                  </p>
                  <div className="compat-cmd-line">
                    <pre className="compat-cmds">
                      <code>{t.command}</code>
                    </pre>
                    <CopyButton text={t.command} label={`Copy the command that runs ${t.name}`} />
                  </div>
                </article>
              ))}
            </section>
          )}

          <footer className="compat-drawer-foot">
            <a className="text-link" href={`${REPO_URL}/blob/main/docs/compatibility.md?plain=1#L${current.line}`} target="_blank" rel="noopener">
              See this row in docs/compatibility.md
            </a>
          </footer>
        </div>
      )}
    </dialog>
  );
}
