import { shortcutList } from "@app/lib/shortcuts";
import { useEffect, useRef, useState, type MouseEvent } from "react";
import { Dialog, Popover } from "react-aria-components";
import { Link, useNavigate, useParams } from "react-router";
import { CompatMatrix } from "../components/CompatMatrix";
import { DiagramTools } from "../components/Diagrams";
import { DocsLayout } from "../components/DocsLayout";
import { DownloadPicker } from "../components/Downloads";
import { BASE, Kbd } from "../components/ui";
import { docDescription, docTitle, hasDoc, reactDocs, useDoc, type Heading } from "../content";
import { compatibility } from "../data";
import { allContextGroups, shortcutAnchor } from "../shortcut-groups";
import { GalleryDoc } from "./Gallery";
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
  const onInternal = useInternalLinks();
  const [appLink, setAppLink] = useState<HTMLAnchorElement | null>(null);
  const appLinkRef = useRef<HTMLAnchorElement | null>(null);
  const prose = useRef<HTMLDivElement>(null);
  // A quayside:// link is left to the browser, which hands it to the app; the popover says what to
  // expect, since a browser without Quayside installed does nothing at all.
  const onClick = (e: MouseEvent<HTMLElement>) => {
    const a = (e.target as HTMLElement).closest<HTMLAnchorElement>("a.app-link");
    if (!a) return onInternal(e);
    appLinkRef.current = a;
    setAppLink(a);
  };
  const editPath = slug === "release-notes" ? "CHANGELOG.md" : `website/content/docs/${slug}.md`;
  return (
    <DocsLayout slug={slug} title={doc.meta.title ?? slug} description={doc.meta.description} headings={doc.headings} editPath={editPath}>
      {slug === "install" && <DownloadPicker />}
      <div ref={prose} className="prose" onClick={onClick} dangerouslySetInnerHTML={{ __html: doc.html }} />
      <DiagramTools prose={prose} page={{ path: `docs/${slug}`, section: "Quayside docs" }} html={doc.html} />
      <Popover className="app-link-popover" triggerRef={appLinkRef} isOpen={!!appLink} onOpenChange={(open) => !open && setAppLink(null)} placement="bottom start" offset={6}>
        <Dialog className="app-link-dialog" aria-labelledby="app-link-title">
          <p id="app-link-title" className="app-link-title">
            Opening Quayside…
          </p>
          <p>Your browser may ask before it opens the app. If nothing happens, install Quayside, or update it to 0.11.1 or later and open it once.</p>
          <Link to="/docs/install" onClick={() => setAppLink(null)}>
            Download Quayside
          </Link>
        </Dialog>
      </Popover>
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
        <CompatMatrix />
      </div>
    </DocsLayout>
  );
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
  const slug = shortcutAnchor;
  const headings: Heading[] = [{ depth: 2, id: "everywhere", text: "Everywhere" }, ...groups.map((g) => ({ depth: 2, id: slug(g.title), text: g.title }))];
  return (
    <DocsLayout slug="keyboard-shortcuts" title={reactDocs["keyboard-shortcuts"].title} description={reactDocs["keyboard-shortcuts"].description} headings={headings} editPath="src/lib/shortcuts.ts">
      <div className="prose">
        <p>
          Press <Kbd keys={["?"]} /> anywhere in Quayside to see the shortcuts for where you are. This page is built from the same list the app uses, so it's always
          current. On macOS, Command (⌘) does what Ctrl does here, and Quayside shows its shortcuts with ⌘.
        </p>
        <p>
          Shortcuts that are one key without Ctrl or Alt, such as <Kbd keys={["?"]} />, <Kbd keys={["["]} /> and <Kbd keys={["]"]} />, turn off with{" "}
          <strong>Single-key shortcuts</strong> in <Link to="/docs/settings#keyboard">Settings &gt; Keyboard</Link>, for speech input or keys pressed by accident. Then{" "}
          <Kbd keys={["Ctrl", "/"]} /> shows the shortcuts.
        </p>
        <p>
          While you type in a terminal, shortcuts that use Ctrl or Alt go to the shell: <Kbd keys={["Ctrl", "K"]} /> deletes to the end of the line there
          instead of opening the command palette. <Kbd keys={["F6"]} /> moves focus out of the terminal, and the shortcuts work again. On macOS, shortcuts
          with Command work in a terminal too.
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
  const exists = hasDoc(slug);
  useEffect(() => {
    if (exists) document.title = `${docTitle(slug)} · Quayside docs`;
  }, [slug, exists]);
  if (!exists) return <NotFound />;
  if (slug === "compatibility") return <CompatibilityDoc />;
  if (slug === "keyboard-shortcuts") return <ShortcutsDoc />;
  if (slug === "gallery") return <GalleryDoc />;
  return <MarkdownDoc slug={slug} />;
}

export { docDescription };
