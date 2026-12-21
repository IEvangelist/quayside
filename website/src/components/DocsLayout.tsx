import { ArrowLeft, ArrowRight, ArrowUpRight, Home, Menu, PencilLine, X } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Link, NavLink, useLocation } from "react-router";
import { docOrder, publishedNav, type Heading } from "../content";
import { REPO_URL } from "../data";
import type { NavItem } from "../nav";
import { PageActions } from "./PageActions";
import { headerLinks } from "./ui";

function useActiveHeading(headings: Heading[]) {
  const [active, setActive] = useState<string | null>(null);
  useEffect(() => {
    const els = headings.map((h) => document.getElementById(h.id)).filter((e): e is HTMLElement => !!e);
    if (els.length === 0) return;
    const io = new IntersectionObserver(
      (entries) => {
        const visible = entries.filter((e) => e.isIntersecting).sort((a, b) => a.boundingClientRect.top - b.boundingClientRect.top);
        if (visible[0]) setActive(visible[0].target.id);
      },
      { rootMargin: "-80px 0px -65% 0px" },
    );
    els.forEach((el) => io.observe(el));
    return () => io.disconnect();
  }, [headings]);
  return active;
}

export function DocsSidebar() {
  return (
    <nav className="docs-nav" aria-label="Docs">
      <div className="docs-nav-group docs-site-links">
        <h2>Quayside</h2>
        <ul>
          <li>
            <Link to="/" className="docs-nav-link">
              <Home size={16} aria-hidden="true" />
              <span>Home</span>
            </Link>
          </li>
          {headerLinks
            .filter((l) => !l.to.startsWith("/docs"))
            .map((l) => (
              <li key={l.to}>
                <Link to={l.to} className="docs-nav-link">
                  <ArrowUpRight size={16} aria-hidden="true" />
                  <span>{l.label}</span>
                </Link>
              </li>
            ))}
        </ul>
      </div>
      {publishedNav.map((group) => (
        <div key={group.title} className="docs-nav-group">
          <h2>{group.title}</h2>
          <ul>
            {group.items
              .filter((item) => !item.parent)
              .map((item) => {
                const children = group.items.filter((c) => c.parent === item.slug);
                return (
                  <li key={item.slug}>
                    <DocsNavLink item={item} />
                    {children.length > 0 && (
                      <ul className="docs-nav-sub">
                        {children.map((c) => (
                          <li key={c.slug}>
                            <DocsNavLink item={c} />
                          </li>
                        ))}
                      </ul>
                    )}
                  </li>
                );
              })}
          </ul>
        </div>
      ))}
    </nav>
  );
}

function DocsNavLink({ item: { slug, title, label, icon: Icon } }: { item: NavItem }) {
  return (
    <NavLink to={`/docs/${slug}`} className="docs-nav-link" aria-label={label ? title : undefined}>
      <Icon size={16} aria-hidden="true" />
      <span>{label ?? title}</span>
    </NavLink>
  );
}

export function DocsLayout({
  slug,
  title,
  description,
  headings,
  editPath,
  children,
}: {
  slug: string;
  title: string;
  description?: string;
  headings: Heading[];
  editPath?: string;
  children: ReactNode;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const location = useLocation();
  const railRef = useRef<HTMLDivElement>(null);
  useEffect(() => setMenuOpen(false), [location.pathname]);
  useEffect(() => {
    if (!menuOpen) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setMenuOpen(false);
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [menuOpen]);
  useEffect(() => {
    const rail = railRef.current;
    if (!rail) return;
    let frame = 0;
    let lastBottom: number | undefined;
    const update = () => {
      frame = 0;
      const bottom = Math.floor(Math.min(rail.getBoundingClientRect().bottom, window.innerHeight));
      if (bottom === lastBottom) return;
      lastBottom = bottom;
      rail.style.setProperty("--docs-rail-bottom", `${bottom}px`);
    };
    const schedule = () => (frame ||= requestAnimationFrame(update));
    const observer = new ResizeObserver(schedule);
    observer.observe(rail);
    window.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", schedule);
    update();
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      window.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
    };
  }, []);
  const active = useActiveHeading(headings);
  const index = docOrder.findIndex((d) => d.slug === slug);
  const prev = index > 0 ? docOrder[index - 1] : null;
  const next = index >= 0 && index < docOrder.length - 1 ? docOrder[index + 1] : null;
  const item = docOrder[index];
  const group = publishedNav.find((g) => g.items.some((i) => i.slug === slug));
  const Icon = item?.icon;
  const toc = headings.filter((h) => h.depth === 2 || h.depth === 3);

  return (
    <div className="docs" data-menu={menuOpen || undefined}>
      <div className="docs-rail" ref={railRef}>
        <aside className="docs-sidebar" id="docs-sidebar" aria-label="Docs navigation">
          <button type="button" className="button docs-drawer-close" onClick={() => setMenuOpen(false)}>
            <X size={16} aria-hidden="true" />
            Close
          </button>
          <DocsSidebar />
        </aside>
      </div>
      {menuOpen && <button type="button" className="docs-scrim" aria-label="Close docs navigation" tabIndex={-1} onClick={() => setMenuOpen(false)} />}
      <main id="main" className="docs-main" tabIndex={-1}>
        <div className="docs-mobile-bar">
          <button type="button" className="button" aria-expanded={menuOpen} aria-controls="docs-sidebar" onClick={() => setMenuOpen((o) => !o)}>
            <Menu size={16} aria-hidden="true" />
            All docs
          </button>
          {group && <span className="docs-mobile-group">{group.title}</span>}
        </div>
        <article className="doc">
          <header className="doc-header">
            <PageActions slug={slug} title={title} />
            <h1>
              {Icon && (
                <span className="icon-tile" aria-hidden="true">
                  <Icon size={20} />
                </span>
              )}
              {title}
            </h1>
            {description && <p className="lede">{description}</p>}
          </header>
          {children}
          <footer className="doc-footer">
            {editPath && (
              <a className="text-link" href={`${REPO_URL}/edit/main/${editPath}`} target="_blank" rel="noopener">
                <PencilLine size={15} aria-hidden="true" />
                Edit this page on GitHub
              </a>
            )}
            <nav className="doc-pager" aria-label="Previous and next">
              {prev ? (
                <Link to={`/docs/${prev.slug}`} className="pager-link" rel="prev">
                  <span className="pager-dir">
                    <ArrowLeft size={14} aria-hidden="true" /> Previous
                  </span>
                  <span className="pager-title">{prev.title}</span>
                </Link>
              ) : (
                <span />
              )}
              {next && (
                <Link to={`/docs/${next.slug}`} className="pager-link pager-next" rel="next">
                  <span className="pager-dir">
                    Next <ArrowRight size={14} aria-hidden="true" />
                  </span>
                  <span className="pager-title">{next.title}</span>
                </Link>
              )}
            </nav>
          </footer>
        </article>
      </main>
      {toc.length > 1 && (
        <aside className="docs-toc" aria-labelledby="toc-title">
          <h2 id="toc-title">On this page</h2>
          <ul>
            {toc.map((h) => (
              <li key={h.id} data-depth={h.depth}>
                <a href={`#${h.id}`} aria-current={active === h.id ? "location" : undefined}>
                  {h.text}
                </a>
              </li>
            ))}
          </ul>
        </aside>
      )}
    </div>
  );
}
