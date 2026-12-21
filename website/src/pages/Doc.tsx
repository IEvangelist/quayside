import { contextShortcuts, shortcutList, type ShortcutGroup } from "@app/lib/shortcuts";
import { useEffect, type MouseEvent } from "react";
import { useNavigate, useParams } from "react-router";
import { DocsLayout } from "../components/DocsLayout";
import { DownloadPicker } from "../components/Downloads";
import { BASE, EngineLogo, Kbd, SupportLamp } from "../components/ui";
import { docDescription, docTitle, hasDoc, reactDocs, useDoc, type Heading } from "../content";
import { compatibility, type EngineKind } from "../data";
import { engines } from "../lamps.mjs";
import { NotFound } from "./NotFound";

/** Same-site links inside rendered Markdown navigate in the app instead of reloading the page. */
function useInternalLinks() {
  const navigate = useNavigate();
  return (e: MouseEvent<HTMLElement>) => {
    const a = (e.target as HTMLElement).closest("a");
    if (!a || e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || a.target) return;
    const url = new URL(a.href, location.href);
    if (url.origin !== location.origin || !url.pathname.startsWith(BASE)) return;
    if (url.pathname === location.pathname && url.hash) return;
    e.preventDefault();
    navigate(`/${url.pathname.slice(BASE.length)}${url.hash}`);
  };
}

function MarkdownDoc({ slug }: { slug: string }) {
  const doc = useDoc(slug)!;
  const onClick = useInternalLinks();
  const editPath = slug === "release-notes" ? "CHANGELOG.md" : `website/content/docs/${slug}.md`;
  return (
    <DocsLayout slug={slug} title={doc.meta.title ?? slug} description={doc.meta.description} headings={doc.headings} editPath={editPath}>
      {slug === "install" && <DownloadPicker />}
      <div className="prose" onClick={onClick} dangerouslySetInnerHTML={{ __html: doc.html }} />
    </DocsLayout>
  );
}

function CompatibilityDoc() {
  const headings: Heading[] = [
    { depth: 2, id: "legend", text: "How to read it" },
    { depth: 2, id: "matrix", text: "Every workflow" },
  ];
  return (
    <DocsLayout slug="compatibility" title={reactDocs.compatibility.title} description={reactDocs.compatibility.description} headings={headings} editPath="docs/compatibility.md">
      <div className="prose">
        <h2 id="legend">How to read it</h2>
        <div dangerouslySetInnerHTML={{ __html: compatibility.intro }} />
        <h2 id="matrix">Every workflow</h2>
        <div className="table-wrap compat-wrap" role="region" aria-label="Engine compatibility">
          <table className="compat-table stack-table">
            <thead>
              <tr>
                <th scope="col">Workflow</th>
                {engines.map((e) => (
                  <th key={e.kind} scope="col">
                    <span className="th-engine">
                      <EngineLogo kind={e.kind as EngineKind} size={16} />
                      {e.name}
                    </span>
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {compatibility.rows.map((row) => (
                <tr key={row.key}>
                  <th scope="row">
                    <span dangerouslySetInnerHTML={{ __html: row.workflow }} />
                    {row.evidence && (
                      <details className="evidence">
                        <summary>How it was checked</summary>
                        <div dangerouslySetInnerHTML={{ __html: row.evidence }} />
                      </details>
                    )}
                  </th>
                  {engines.map((e) => (
                    <td key={e.kind} data-label={e.name}>
                      <SupportLamp support={row.engines[e.kind as EngineKind]} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </DocsLayout>
  );
}

function allContextGroups(): ShortcutGroup[] {
  const probes: [string, string][] = [
    ["/containers", ""],
    ["/containers/x", "?tab=inspect"],
    ["/containers/x", "?tab=logs"],
    ["/containers/x", "?tab=terminal"],
    ["/containers/x", "?tab=files"],
    ["/settings", ""],
  ];
  const seen = new Map<string, ShortcutGroup>();
  for (const [path, search] of probes) for (const g of contextShortcuts(path, search)) if (!seen.has(g.title)) seen.set(g.title, g);
  return [...seen.values()];
}

function ShortcutTable({ id, title, items }: { id: string; title: string; items: { label: string; keys: string[] }[] }) {
  return (
    <>
      <h2 id={id}>{title}</h2>
      <div className="table-wrap" role="region" aria-label={`${title} shortcuts`} tabIndex={0}>
        <table className="shortcut-table">
          <tbody>
            {items.map((s) => (
              <tr key={s.label}>
                <td>{s.label}</td>
                <td>
                  <Kbd keys={s.keys} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}

function ShortcutsDoc() {
  const groups = allContextGroups();
  const slug = (t: string) => t.toLowerCase().replace(/[^a-z0-9]+/g, "-");
  const headings: Heading[] = [{ depth: 2, id: "everywhere", text: "Everywhere" }, ...groups.map((g) => ({ depth: 2, id: slug(g.title), text: g.title }))];
  return (
    <DocsLayout slug="keyboard-shortcuts" title={reactDocs["keyboard-shortcuts"].title} description={reactDocs["keyboard-shortcuts"].description} headings={headings} editPath="src/lib/shortcuts.ts">
      <div className="prose">
        <p>
          Press <Kbd keys={["?"]} /> anywhere in Quayside to see the shortcuts for where you are. This page is built from the same list the app uses, so it's always
          current. On macOS, Command (⌘) does what Ctrl does here, and Quayside shows its shortcuts with ⌘.
        </p>
        <ShortcutTable id="everywhere" title="Everywhere" items={shortcutList} />
        {groups.map((g) => (
          <ShortcutTable key={g.title} id={slug(g.title)} title={g.title} items={g.items} />
        ))}
      </div>
    </DocsLayout>
  );
}

export function DocPage() {
  const { slug = "introduction" } = useParams();
  useEffect(() => {
    document.title = `${docTitle(slug)} · Quayside docs`;
  }, [slug]);
  if (!hasDoc(slug)) return <NotFound />;
  if (slug === "compatibility") return <CompatibilityDoc />;
  if (slug === "keyboard-shortcuts") return <ShortcutsDoc />;
  return <MarkdownDoc slug={slug} />;
}

export { docDescription };
