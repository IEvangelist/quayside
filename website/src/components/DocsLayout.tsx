import { ArrowLeft, ArrowRight, ArrowUpRight, ChevronDown, Home, Menu, PencilLine, X } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Link, NavLink, useLocation } from "react-router";
import { docOrder, publishedNav, type Heading } from "../content";
import { REPO_URL } from "../data";
import type { NavItem } from "../nav";
import { PageActions } from "./PageActions";
import { headerLinks } from "./ui";

export function useActiveHeading(headings: Heading[]) {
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

export function DocsSidebar({ slug }: { slug?: string }) {
  // Every section and sub-list starts open, so the whole set of pages can be scanned; readers can
  // fold what they don't need, and the page they're on always shows.
  const [closed, setClosed] = useState(() => new Set<string>());
  const [shownSlug, setShownSlug] = useState(slug);
  if (shownSlug !== slug) {
    setShownSlug(slug);
    setClosed((c) => new Set([...c].filter((key) => !openFor(slug).includes(key))));
  }
  const toggle = (key: string) =>
    setClosed((c) => {
      const next = new Set(c);
      if (!next.delete(key)) next.add(key);
      return next;
    });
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
      {publishedNav.map((group, g) => {
        const groupOpen = !closed.has(`group:${group.title}`);
        return (
          <div key={group.title} className="docs-nav-group">
            <h2>
              <button
                type="button"
                className="docs-nav-heading"
                aria-expanded={groupOpen}
                aria-controls={`docs-nav-group-${g}`}
                onClick={() => toggle(`group:${group.title}`)}
              >
                <span>{group.title}</span>
                <ChevronDown className="docs-nav-chevron" size={14} aria-hidden="true" />
              </button>
            </h2>
            <ul id={`docs-nav-group-${g}`} hidden={!groupOpen}>
              {group.items
                .filter((item) => !item.parent)
                .map((item) => {
                  const children = group.items.filter((c) => c.parent === item.slug);
                  if (children.length === 0) {
                    return (
                      <li key={item.slug}>
                        <DocsNavLink item={item} />
                      </li>
                    );
                  }
                  const itemOpen = !closed.has(`item:${item.slug}`);
                  const name = `${item.label ?? item.title} pages`;
                  return (
                    <li key={item.slug}>
                      <div className="docs-nav-row">
                        <DocsNavLink item={item} />
                        <button
                          type="button"
                          className="docs-nav-expand"
                          aria-label={name}
                          title={name}
                          aria-expanded={itemOpen}
                          aria-controls={`docs-nav-sub-${item.slug}`}
                          onClick={() => toggle(`item:${item.slug}`)}
                        >
                          <ChevronDown className="docs-nav-chevron" size={14} aria-hidden="true" />
                        </button>
                      </div>
                      <ul id={`docs-nav-sub-${item.slug}`} className="docs-nav-sub" hidden={!itemOpen}>
                        {children.map((c) => (
                          <li key={c.slug}>
                            <DocsNavLink item={c} />
                          </li>
                        ))}
                      </ul>
                    </li>
                  );
                })}
            </ul>
          </div>
        );
      })}
    </nav>
  );
}

/** The sections and parent pages that hold `slug`, so the current page is never hidden. */
function openFor(slug: string | undefined): string[] {
  const group = publishedNav.find((g) => g.items.some((i) => i.slug === slug));
  const item = group?.items.find((i) => i.slug === slug);
  if (!group || !item) return [];
  return [`group:${group.title}`, `item:${item.parent ?? item.slug}`];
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
  const sidebarRef = useRef<HTMLElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const toggleRef = useRef<HTMLButtonElement>(null);
  const closeMenu = () => {
    setMenuOpen(false);
    toggleRef.current?.focus();
  };
  useEffect(() => setMenuOpen(false), [location.pathname]);
  // The open drawer is modal: focus starts on Close, Tab cycles inside it and Escape closes it.
  useEffect(() => {
    if (!menuOpen) return;
    closeRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        closeMenu();
        return;
      }
      if (e.key !== "Tab" || !sidebarRef.current) return;
      const focusables = [...sidebarRef.current.querySelectorAll<HTMLElement>("a[href], button:not([disabled])")].filter((el) => el.offsetParent !== null);
      if (focusables.length === 0) return;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const inside = sidebarRef.current.contains(document.activeElement);
      if (e.shiftKey && (!inside || document.activeElement === first)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && (!inside || document.activeElement === last)) {
        e.preventDefault();
        first.focus();
      }
    };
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
  const Icon = item?.icon;
  const toc = headings.filter((h) => h.depth === 2 || h.depth === 3);

  return (
    <div className="docs" data-menu={menuOpen || undefined}>
      <div className="docs-rail" ref={railRef}>
        <aside className="docs-sidebar" id="docs-sidebar" aria-label="Docs navigation" ref={sidebarRef}>
          <div className="docs-drawer-head">
            <span className="docs-drawer-title">Docs</span>
            <button type="button" className="icon-button docs-drawer-close" ref={closeRef} aria-label="Close docs navigation" title="Close" onClick={closeMenu}>
              <X size={20} aria-hidden="true" />
            </button>
          </div>
          <DocsSidebar slug={slug} />
        </aside>
      </div>
      {menuOpen && <button type="button" className="docs-scrim" aria-label="Close docs navigation" tabIndex={-1} onClick={closeMenu} />}
      <main id="main" className="docs-main" tabIndex={-1}>
        <div className="docs-mobile-bar">
          <button type="button" className="button" ref={toggleRef} aria-expanded={menuOpen} aria-controls="docs-sidebar" onClick={() => setMenuOpen((o) => !o)}>
            <Menu size={16} aria-hidden="true" />
            All docs
          </button>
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
