import { useEffect, useRef } from "react";
import { SITE } from "./PageActions";
import { BASE } from "./ui";

/** Each post's comments live in a GitHub Discussion in the Announcements category, so only giscus and maintainers start threads. */
const GISCUS = {
  "data-repo": "IEvangelist/quayside",
  "data-repo-id": "R_kgDOWY33gA",
  "data-category": "Announcements",
  "data-category-id": "DIC_kwDOWY33gM4DOd0R",
  "data-mapping": "specific",
  "data-strict": "1",
  "data-reactions-enabled": "1",
  "data-emit-metadata": "0",
  "data-input-position": "top",
  "data-lang": "en",
  "data-loading": "lazy",
};

function shownTheme(): "light" | "dark" {
  const t = document.documentElement.dataset.theme;
  if (t === "light" || t === "dark") return t;
  return matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

/**
 * giscus renders in its own frame and only loads https themes, so a local server can't hand it
 * public/giscus/. Locally the published copy is used; set VITE_GISCUS_THEME_BASE to try edits first.
 */
function themeUrl() {
  const local = /^(localhost|127\.0\.0\.1|\[::1\])$/.test(location.hostname);
  const base = (import.meta.env.VITE_GISCUS_THEME_BASE as string | undefined) ?? (local ? `${SITE}giscus/` : new URL(`${BASE}giscus/`, location.origin).href);
  return `${base}${shownTheme()}.css`;
}

export function Comments({ slug }: { slug: string }) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const script = document.createElement("script");
    script.src = "https://giscus.app/client.js";
    script.async = true;
    script.crossOrigin = "anonymous";
    for (const [k, v] of Object.entries({ ...GISCUS, "data-term": `blog/${slug}`, "data-theme": themeUrl() })) script.setAttribute(k, v);
    el.append(script);

    const retheme = () =>
      el.querySelector<HTMLIFrameElement>("iframe.giscus-frame")?.contentWindow?.postMessage({ giscus: { setConfig: { theme: themeUrl() } } }, "https://giscus.app");
    const watch = new MutationObserver(retheme);
    watch.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    const system = matchMedia("(prefers-color-scheme: dark)");
    system.addEventListener("change", retheme);
    return () => {
      watch.disconnect();
      system.removeEventListener("change", retheme);
      el.replaceChildren();
    };
  }, [slug]);

  return (
    <section className="post-comments" aria-labelledby="post-comments-title">
      <h2 id="post-comments-title">Comments</h2>
      <p>
        Sign in with GitHub to comment or react. Comments are stored in the repo's{" "}
        <a href="https://github.com/IEvangelist/quayside/discussions/categories/announcements" target="_blank" rel="noopener">
          GitHub Discussions
        </a>
        .
      </p>
      <div ref={host} className="giscus" />
    </section>
  );
}
