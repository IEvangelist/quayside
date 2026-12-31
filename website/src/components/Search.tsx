import { ArrowUp, Clock, CornerDownLeft, FileText, Hash, LoaderCircle, Search as SearchIcon, X, type LucideIcon } from "lucide-react";
import { Fragment, useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { Dialog, Modal, ModalOverlay } from "react-aria-components";
import { Link, useNavigate } from "react-router";
import { docOrder } from "../content";
import type { Hit } from "../search-index";

type Index = typeof import("../search-index");
let loading: Promise<Index> | null = null;
const loadIndex = () => (loading ??= import("../search-index"));

const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Wraps each query term, and any close match it stood for, in <mark>. */
function highlight(text: string, query: string, extra: string[] = []): ReactNode {
  const terms = [...query.trim().split(/\s+/), ...extra].filter(Boolean).map(escape);
  if (terms.length === 0) return text;
  const parts = text.split(new RegExp(`(${terms.join("|")})`, "gi"));
  return parts.map((p, i) => (i % 2 === 1 ? <mark key={i}>{p}</mark> : <Fragment key={i}>{p}</Fragment>));
}

const RECENT_KEY = "quayside-site.search-recent";
interface Recent {
  to: string;
  title: string;
  page: string;
}
function readRecent(): Recent[] {
  try {
    const v = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((r) => typeof r?.to === "string" && typeof r?.title === "string").slice(0, 5) : [];
  } catch {
    return [];
  }
}
function remember(r: Recent) {
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify([r, ...readRecent().filter((x) => x.to !== r.to)].slice(0, 5)));
  } catch {
    // Private browsing can refuse storage; search still works without history.
  }
}

const START_HERE = ["introduction", "install", "engines", "containers", "keyboard-shortcuts", "troubleshooting"];
const iconFor = (to: string): LucideIcon | undefined => docOrder.find((d) => to === `/docs/${d.slug}` || to.startsWith(`/docs/${d.slug}#`))?.icon;

/** One row the arrow keys can land on, whatever section of the panel it's in. */
interface Option {
  to: string;
  title: ReactNode;
  label: string;
  page: string;
  icon: LucideIcon;
  excerpt?: ReactNode;
}

const isMac = () => typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);

/** The header's search button and the dialog it opens. Ctrl+K or / opens it from anywhere. */
export function Search() {
  const [open, setOpen] = useState(false);
  const [mac, setMac] = useState(false);
  useEffect(() => setMac(isMac()), []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = (e.target as HTMLElement | null)?.closest?.("input, textarea, [contenteditable=true]");
      if ((e.key === "k" || e.key === "K") && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        setOpen((o) => !o);
      } else if (e.key === "/" && !typing && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        setOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <>
      <button type="button" className="search-button" title={`Search docs (${mac ? "⌘" : "Ctrl"}+K)`} onClick={() => setOpen(true)} onPointerEnter={() => void loadIndex()} onFocus={() => void loadIndex()} aria-keyshortcuts="Control+K /">
        <SearchIcon size={16} aria-hidden="true" />
        <span className="search-button-label">Search docs</span>
        <span className="search-button-keys" aria-hidden="true">
          <kbd>{mac ? "⌘" : "Ctrl"}</kbd>
          <kbd>K</kbd>
        </span>
      </button>
      <ModalOverlay className="search-overlay" isOpen={open} onOpenChange={setOpen} isDismissable>
        <Modal className="search-modal">
          <Dialog className="search-dialog" aria-label="Search the docs">
            <SearchPanel onClose={() => setOpen(false)} />
          </Dialog>
        </Modal>
      </ModalOverlay>
    </>
  );
}

function SearchPanel({ onClose }: { onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState<Index | null>(null);
  const [active, setActive] = useState(0);
  const [recent, setRecent] = useState<Recent[]>([]);
  const navigate = useNavigate();
  const list = useRef<HTMLDivElement>(null);
  const id = useId();

  useEffect(() => {
    void loadIndex().then(setIndex);
    setRecent(readRecent());
  }, []);

  const q = query.trim();
  const hits: Hit[] = useMemo(() => (index && q ? index.search(q) : []), [index, q]);
  const fuzzy = hits.length > 0 && !!hits[0].fuzzy;

  const startHere: Option[] = useMemo(
    () =>
      START_HERE.flatMap((slug) => {
        const d = docOrder.find((x) => x.slug === slug);
        return d ? [{ to: `/docs/${d.slug}`, title: d.title, label: d.title, page: d.title, icon: d.icon }] : [];
      }),
    [],
  );

  const sections: { key: string; label: ReactNode; options: Option[] }[] = useMemo(() => {
    if (!q) {
      const out = [];
      if (recent.length)
        out.push({ key: "recent", label: "Recent", options: recent.map((r) => ({ to: r.to, title: r.title, label: r.title, page: r.page, icon: Clock, excerpt: r.page !== r.title ? r.page : undefined })) });
      out.push({ key: "start", label: "Start here", options: startHere });
      return out;
    }
    if (!index) return [];
    if (hits.length === 0) return [{ key: "start", label: "Or start from", options: startHere }];
    return index.byPage(hits).map((p) => {
      const PageIcon = iconFor(p.path) ?? FileText;
      return {
        key: p.path + p.page,
        label: (
          <>
            <PageIcon size={14} aria-hidden="true" />
            <span>
              <span className="search-group-page">{p.page}</span> · {p.group}
            </span>
          </>
        ),
        options: p.hits.map((h) => ({
          to: h.to,
          title: highlight(h.heading || h.page, q, h.matched),
          label: h.heading || h.page,
          page: h.page,
          icon: h.heading ? Hash : PageIcon,
          excerpt: highlight(h.excerpt, q, h.matched),
        })),
      };
    });
  }, [q, index, hits, recent, startHere]);

  const options = useMemo(() => sections.flatMap((s) => s.options), [sections]);
  useEffect(() => setActive(0), [q, index]);
  useEffect(() => {
    list.current?.querySelector<HTMLElement>(`[data-index="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const pick = useCallback(
    (o: Option) => {
      remember({ to: o.to, title: o.label, page: o.page });
      onClose();
    },
    [onClose],
  );
  const go = (o: Option | undefined) => {
    if (!o) return;
    pick(o);
    navigate(o.to);
  };

  let n = -1;
  const status = !q ? "" : !index ? "Loading the index" : hits.length === 0 ? "No results" : `${hits.length} result${hits.length === 1 ? "" : "s"}${fuzzy ? ", close matches" : ""}`;

  return (
    <div className="search-panel">
      <div className="search-field">
        <SearchIcon size={18} aria-hidden="true" />
        <input
          autoFocus
          type="search"
          enterKeyHint="go"
          autoComplete="off"
          spellCheck={false}
          placeholder="Search the docs"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") {
              e.preventDefault();
              setActive((a) => (options.length ? (a + 1) % options.length : 0));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setActive((a) => (options.length ? (a - 1 + options.length) % options.length : 0));
            } else if (e.key === "Home" && options.length && e.ctrlKey) {
              e.preventDefault();
              setActive(0);
            } else if (e.key === "End" && options.length && e.ctrlKey) {
              e.preventDefault();
              setActive(options.length - 1);
            } else if (e.key === "Enter") {
              e.preventDefault();
              go(options[active]);
            } else if (e.key === "Escape" && query) {
              e.preventDefault();
              e.stopPropagation();
              setQuery("");
            }
          }}
          role="combobox"
          aria-expanded={options.length > 0}
          aria-controls={`${id}-results`}
          aria-activedescendant={options.length ? `${id}-${active}` : undefined}
          aria-autocomplete="list"
          aria-label="Search the docs"
        />
        {query && (
          <button type="button" className="search-clear" onClick={() => setQuery("")}>
            Clear
          </button>
        )}
        <button type="button" className="icon-button" aria-label="Close search" onClick={onClose}>
          <X size={18} aria-hidden="true" />
        </button>
      </div>
      <div ref={list} className="search-results" id={`${id}-results`} role="listbox" aria-label={q ? "Results" : "Suggestions"}>
        {q && !index && (
          <p className="search-note" role="presentation">
            <LoaderCircle className="search-spin" size={16} aria-hidden="true" />
            Loading the index…
          </p>
        )}
        {q && index && hits.length === 0 && (
          <div className="search-note search-none" role="presentation">
            <strong>
              Nothing matches “<span translate="no">{q}</span>”
            </strong>
            <span>Try fewer words, or the name of a tab, setting or engine.</span>
          </div>
        )}
        {fuzzy && (
          <p className="search-note" role="presentation">
            <span>
              No exact matches for “<span translate="no">{q}</span>”. These are close.
            </span>
          </p>
        )}
        {sections.map((s) => (
          <div key={s.key} role="group" aria-labelledby={`${id}-g-${s.key}`} className="search-group">
            <div id={`${id}-g-${s.key}`} className="search-group-label" role="presentation">
              {s.label}
            </div>
            {s.options.map((o) => {
              const i = ++n;
              const Icon = o.icon;
              return (
                <div key={`${o.to}-${i}`} id={`${id}-${i}`} data-index={i} role="option" aria-selected={i === active} className="search-result" onPointerMove={() => i !== active && setActive(i)}>
                  <Link
                    to={o.to}
                    tabIndex={-1}
                    className="search-result-link"
                    onClick={(e) => {
                      if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                      pick(o);
                    }}
                  >
                    <Icon className="search-result-icon" size={16} aria-hidden="true" />
                    <span className="search-result-body">
                      <span className="search-result-title">{o.title}</span>
                      {o.excerpt && <span className="search-result-excerpt">{o.excerpt}</span>}
                    </span>
                    <CornerDownLeft className="search-result-enter" size={14} aria-hidden="true" />
                  </Link>
                </div>
              );
            })}
          </div>
        ))}
      </div>
      <footer className="search-foot" aria-hidden="true">
        <span>
          <kbd>↑</kbd>
          <kbd>↓</kbd> to move
        </span>
        <span>
          <kbd>Enter</kbd> to open
        </span>
        <span>
          <kbd>Esc</kbd> {query ? "to clear" : "to close"}
        </span>
      </footer>
      <span className="sr-only" role="status">
        {status}
      </span>
    </div>
  );
}

/** Appears once you've scrolled a screen down; the ring shows how far through the page you are. */
export function ScrollToTop() {
  const [shown, setShown] = useState(false);
  const ring = useRef<SVGCircleElement>(null);
  useEffect(() => {
    let frame = 0;
    const update = () => {
      frame = 0;
      const max = document.documentElement.scrollHeight - innerHeight;
      const progress = max > 0 ? scrollY / max : 0;
      setShown(scrollY > innerHeight * 0.9);
      ring.current?.style.setProperty("stroke-dashoffset", String(100 - progress * 100));
    };
    const onScroll = () => (frame ||= requestAnimationFrame(update));
    update();
    addEventListener("scroll", onScroll, { passive: true });
    addEventListener("resize", onScroll);
    return () => {
      removeEventListener("scroll", onScroll);
      removeEventListener("resize", onScroll);
      cancelAnimationFrame(frame);
    };
  }, []);
  return (
    <button
      type="button"
      className="to-top"
      data-shown={shown || undefined}
      aria-label="Back to top"
      title="Back to top"
      tabIndex={shown ? 0 : -1}
      aria-hidden={!shown}
      onClick={() => {
        const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;
        scrollTo({ top: 0, behavior: reduce ? "auto" : "smooth" });
        document.querySelector<HTMLElement>(".site-brand")?.focus({ preventScroll: true });
      }}
    >
      <svg className="to-top-ring" viewBox="0 0 40 40" aria-hidden="true">
        <defs>
          <linearGradient id="to-top-ink" x1="0" y1="0" x2="1" y2="1">
            <stop offset="0" stopColor="var(--accent)" />
            <stop offset="1" stopColor="var(--accent-2)" />
          </linearGradient>
        </defs>
        <circle cx="20" cy="20" r="18" pathLength="100" className="to-top-track" />
        <circle ref={ring} cx="20" cy="20" r="18" pathLength="100" className="to-top-progress" />
      </svg>
      <ArrowUp size={18} aria-hidden="true" />
    </button>
  );
}
