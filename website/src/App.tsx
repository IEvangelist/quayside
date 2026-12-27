import { TooltipLayer } from "@app/components/Tooltips";
import { Suspense, useEffect } from "react";
import { Navigate, Route, Routes, useLocation } from "react-router";
import { Lightbox } from "./components/Lightbox";
import { ScrollToTop } from "./components/Search";
import { loadPost } from "./blog";
import { loadDoc } from "./content";
import { SiteFooter, SiteHeader } from "./components/ui";
import { Contributors } from "./pages/Contributors";
import { BlogIndex, BlogPostPage } from "./pages/Blog";
import { DocPage } from "./pages/Doc";
import { Landing } from "./pages/Landing";
import { NotFound } from "./pages/NotFound";

export const LANDING_TITLE = "Quayside · Containers on WSL, Docker or Podman, without Docker Desktop";

/** Starts loading a doc's content as soon as a link to it is hovered or focused. */
function usePrefetchDocs() {
  useEffect(() => {
    const warm = (e: Event) => {
      const a = (e.target as Element | null)?.closest?.("a");
      const href = a?.getAttribute("href") ?? "";
      const m = /\/docs\/([^/?#]+)/.exec(href);
      if (m) void loadDoc(m[1])?.catch(() => undefined);
      const p = /\/blog\/([^/?#.]+)$/.exec(href.split(/[?#]/)[0]);
      if (p) void loadPost(p[1])?.catch(() => undefined);
    };
    document.addEventListener("pointerover", warm, { passive: true });
    document.addEventListener("focusin", warm);
    return () => {
      document.removeEventListener("pointerover", warm);
      document.removeEventListener("focusin", warm);
    };
  }, []);
}

/** New pages start at the top; links to a section scroll to it. */
function ScrollManager() {
  const { pathname, hash } = useLocation();
  useEffect(() => {
    if (hash) {
      document.getElementById(decodeURIComponent(hash.slice(1)))?.scrollIntoView();
      return;
    }
    window.scrollTo({ top: 0 });
  }, [pathname, hash]);
  return null;
}

function Home() {
  useEffect(() => {
    document.title = LANDING_TITLE;
  }, []);
  return <Landing />;
}

export function App() {
  usePrefetchDocs();
  return (
    <>
      <a className="skip-link" href="#main">
        Skip to content
      </a>
      <ScrollManager />
      <SiteHeader />
      <Suspense fallback={<main id="main" className="docs-loading" aria-busy="true" />}>
        <Routes>
          <Route path="/" element={<Home />} />
          <Route path="/contributors" element={<Contributors />} />
          <Route path="/docs" element={<Navigate to="/docs/introduction" replace />} />
          <Route path="/docs/:slug" element={<DocPage />} />
          <Route path="/blog" element={<BlogIndex />} />
          <Route path="/blog/:slug" element={<BlogPostPage />} />
          <Route path="*" element={<NotFound />} />
        </Routes>
      </Suspense>
      <SiteFooter />
      <Lightbox />
      <ScrollToTop />
      <TooltipLayer />
    </>
  );
}
