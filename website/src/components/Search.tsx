import { ArrowUp, CornerDownLeft, FileText, Hash, Search as SearchIcon, X } from "lucide-react";
import { Fragment, useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { Dialog, Modal, ModalOverlay } from "react-aria-components";
import { useNavigate } from "react-router";
import type { Hit } from "../search-index";

type Index = typeof import("../search-index");
let loading: Promise<Index> | null = null;
const loadIndex = () => (loading ??= import("../search-index"));

/** Wraps each query term in <mark>. */
function highlight(text: string, query: string): ReactNode {
  const terms = query.trim().split(/\s+/).filter(Boolean).map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  if (terms.length === 0) return text;
  const parts = text.split(new RegExp(`(${terms.join("|")})`, "gi"));
  return parts.map((p, i) => (i % 2 === 1 ? <mark key={i}>{p}</mark> : <Fragment key={i}>{p}</Fragment>));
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
      <button type="button" className="search-button" onClick={() => setOpen(true)} onPointerEnter={() => void loadIndex()} onFocus={() => void loadIndex()} aria-keyshortcuts="Control+K /">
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
  const navigate = useNavigate();
  const list = useRef<HTMLUListElement>(null);
  const id = useId();

  useEffect(() => {
    void loadIndex().then(setIndex);
  }, []);

  const hits: Hit[] = useMemo(() => (index ? index.search(query) : []), [index, query]);
  useEffect(() => setActive(0), [query]);
  useEffect(() => {
    list.current?.querySelector<HTMLElement>(`[data-index="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const go = useCallback(
    (hit: Hit | undefined) => {
      if (!hit) return;
      onClose();
      navigate(hit.to);
    },
    [navigate, onClose],
  );

  const suggestions = ["logs", "terminal", "trace a request", "Podman", "Ctrl"];

  return (
    <div className="search-panel">
      <div className="search-field">
        <SearchIcon size={18} aria-hidden="true" />
        <input
          autoFocus
          type="search"
          placeholder="Search the docs"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") {
              e.preventDefault();
              setActive((a) => Math.min(a + 1, hits.length - 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setActive((a) => Math.max(a - 1, 0));
            } else if (e.key === "Enter") {
              e.preventDefault();
              go(hits[active]);
            }
          }}
          role="combobox"
          aria-expanded={hits.length > 0}
          aria-controls={`${id}-results`}
          aria-activedescendant={hits.length ? `${id}-${active}` : undefined}
          aria-autocomplete="list"
          aria-label="Search the docs"
        />
        <button type="button" className="icon-button" aria-label="Close search" onClick={onClose}>
          <X size={18} aria-hidden="true" />
        </button>
      </div>
      {query.trim() === "" ? (
        <div className="search-empty">
          <p>Try</p>
          <ul className="search-suggestions">
            {suggestions.map((s) => (
              <li key={s}>
                <button type="button" onClick={() => setQuery(s)}>
                  {s}
                </button>
              </li>
            ))}
          </ul>
        </div>
      ) : hits.length === 0 ? (
        <div className="search-empty">
          <p>
            Nothing matches <strong>{query}</strong>. Try fewer words, or the name of a tab or setting.
          </p>
        </div>
      ) : (
        <ul ref={list} className="search-results" id={`${id}-results`} role="listbox" aria-label="Results">
          {hits.map((h, i) => (
            <li
              key={`${h.to}-${i}`}
              id={`${id}-${i}`}
              data-index={i}
              role="option"
              aria-selected={i === active}
              className="search-result"
              onPointerMove={() => setActive(i)}
              onClick={() => go(h)}
            >
              {h.heading ? <Hash className="search-result-icon" size={16} aria-hidden="true" /> : <FileText className="search-result-icon" size={16} aria-hidden="true" />}
              <span className="search-result-body">
                <span className="search-result-title">{highlight(h.heading || h.page, query)}</span>
                <span className="search-result-where">
                  {h.group} · {h.page}
                </span>
                <span className="search-result-excerpt">{highlight(h.excerpt, query)}</span>
              </span>
              <CornerDownLeft className="search-result-enter" size={14} aria-hidden="true" />
            </li>
          ))}
        </ul>
      )}
      <footer className="search-foot" aria-hidden="true">
        <span>
          <kbd>↑</kbd>
          <kbd>↓</kbd> to move
        </span>
        <span>
          <kbd>Enter</kbd> to open
        </span>
        <span>
          <kbd>Esc</kbd> to close
        </span>
      </footer>
      <span className="sr-only" role="status">
        {query.trim() ? `${hits.length} result${hits.length === 1 ? "" : "s"}` : ""}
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
