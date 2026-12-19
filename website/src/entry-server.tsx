import { renderToString } from "react-dom/server";
import { StaticRouter } from "react-router";
import { App, LANDING_TITLE } from "./App";
import { docDescription, docOrder, docTitle, hasDoc, loadDoc } from "./content";
import { shots } from "./data";

const BASE = import.meta.env.BASE_URL;
const SITE = "https://ievangelist.github.io/quayside/";
const LANDING_DESCRIPTION =
  "Quayside is a fast, native Windows app for running containers on WSL Containers, Docker Engine or Podman. No Docker Desktop, no account, no telemetry.";

/** Every path to prerender, relative to the site root. */
export function routes(): string[] {
  return ["/", ...docOrder.map((d) => `/docs/${d.slug}`)];
}

const escape = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/"/g, "&quot;");

function head(path: string, notFound: boolean) {
  const slug = path === "/docs" ? "introduction" : path.startsWith("/docs/") ? path.slice(6) : null;
  const title = notFound ? "Page not found · Quayside" : slug ? `${docTitle(slug)} · Quayside docs` : LANDING_TITLE;
  const description = (slug && docDescription(slug)) || LANDING_DESCRIPTION;
  const url = `${SITE}${path.slice(1)}`;
  return [
    `<title>${escape(title)}</title>`,
    `<meta name="description" content="${escape(description)}">`,
    notFound ? `<meta name="robots" content="noindex">` : `<link rel="canonical" href="${url}">`,
    `<meta property="og:type" content="website">`,
    `<meta property="og:site_name" content="Quayside">`,
    `<meta property="og:title" content="${escape(title)}">`,
    `<meta property="og:description" content="${escape(description)}">`,
    `<meta property="og:url" content="${url}">`,
    `<meta property="og:image" content="${SITE}social-preview.png">`,
    `<meta name="twitter:card" content="summary_large_image">`,
    ...(path === "/" ? heroPreload() : []),
  ].join("\n    ");
}

/** The hero screenshot is lazy (one per theme); preload only the one the visitor's theme shows. */
function heroPreload() {
  const shot = shots.containers;
  if (!shot) return [];
  return [
    `<link rel="preload" as="image" href="${BASE}${shot.light}" media="(prefers-color-scheme: light)" fetchpriority="high">`,
    `<link rel="preload" as="image" href="${BASE}${shot.dark}" media="(prefers-color-scheme: dark)" fetchpriority="high">`,
  ];
}

export async function render(path: string) {
  const slug = path === "/docs" ? "introduction" : path.startsWith("/docs/") ? path.slice(6) : null;
  const notFound = path === "/404" || (slug !== null && !hasDoc(slug));
  if (slug) await loadDoc(slug);
  const html = renderToString(
    <StaticRouter basename={BASE.replace(/\/$/, "")} location={`${BASE.replace(/\/$/, "")}${path}`}>
      <App />
    </StaticRouter>,
  );
  return { html, head: head(path, notFound) };
}
