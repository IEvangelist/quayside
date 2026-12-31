import { renderToString } from "react-dom/server";
import { StaticRouter } from "react-router";
import { App, LANDING_TITLE } from "./App";
import { shortcutList } from "@app/lib/shortcuts";
import { allContextGroups } from "./shortcut-groups";
import { docCardShot, docDescription, docOrder, docShare, docShots, docTitle, hasDoc, loadDoc, publishedNav } from "./content";
import { compatibility, release, REPO_URL, shots, type EngineKind } from "./data";
import { engines } from "./lamps.mjs";
import { CONTRIBUTORS_DESCRIPTION, CONTRIBUTORS_TITLE } from "./pages/Contributors";
import { authors, loadPost, postBySlug, posts } from "./blog";
import { BLOG_DESCRIPTION, BLOG_TITLE } from "./pages/Blog";
import { gallerySections } from "./pages/Gallery";
import changelog from "../../CHANGELOG.md?raw";

const rawDocs = import.meta.glob<string>("../content/docs/*.md", { query: "?raw", import: "default", eager: true });

// Share cards for pages without a screenshot show the page's own shell commands instead.
function docCommands(slug: string): string[] {
  const src = (rawDocs[`../content/docs/${slug}.md`] ?? "").replace(/\r\n/g, "\n");
  const lines: string[] = [];
  for (const block of src.matchAll(/```(?:powershell|pwsh|sh|bash|shell)\n([\s\S]*?)```/g)) {
    for (const line of block[1].split("\n")) {
      const cmd = line.replace(/\s+#.*$/, "").trim();
      if (cmd && !cmd.startsWith("#")) lines.push(cmd);
    }
  }
  return lines.slice(0, 7);
}

const BASE = import.meta.env.BASE_URL;
// SITE_URL lets a local build point share links at a local server, for previewing cards.
const SITE = (import.meta.env.SITE_URL as string | undefined) ?? "https://ievangelist.github.io/quayside/";
const LANDING_DESCRIPTION =
  "A native desktop app for running containers on WSL Containers, Docker Engine, Podman or Apple's containers, on Windows, with previews for macOS and Linux. It doesn't need Docker Desktop or an account, and it sends no telemetry.";
const LANDING_SHARE = "Quayside: containers on your desktop without Docker Desktop";

/** Every path to prerender, relative to the site root. */
export function routes(): string[] {
  return ["/", "/contributors", ...docOrder.map((d) => `/docs/${d.slug}`), "/blog", ...posts.map((p) => `/blog/${p.slug}`)];
}

export type Card =
  | { kind: "landing"; headline: string; sub: string; shot: string }
  | { kind: "hub"; headline: string; sub: string; section: string; engines: { kind: string; name: string }[] }
  | { kind: "shot"; headline: string; sub: string; section: string; area?: string; shot: string | null; commands?: string[] }
  | { kind: "engines"; headline: string; sub: string; section: string; tallies: { kind: string; name: string; verified: number; built: number; no: number; total: number }[] }
  | { kind: "keys"; headline: string; sub: string; section: string; keys: { label: string; keys: string[] }[] }
  | { kind: "release"; headline: string; sub: string; section: string; version: string; date: string | null; notes: string[] };

export interface Share {
  path: string;
  /** The card's file name under og/. */
  image: string;
  title: string;
  ogTitle: string;
  description: string;
  imageAlt: string;
  card: Card;
}

/**
 * What a release's share card lists, at most four: its theme headings, or for a release without
 * them, the first sentence of each entry.
 */
function releaseHighlights(version: string): string[] {
  const start = changelog.indexOf(`## [${version}]`);
  if (start < 0) return [];
  const rest = changelog.slice(start).split(/\r?\n/).slice(1);
  const end = rest.findIndex((l) => l.startsWith("## "));
  const lines = rest.slice(0, end < 0 ? undefined : end);
  const themes = lines
    .filter((l) => l.startsWith("### "))
    .map((l) => l.slice(4).trim())
    .filter((t) => !/^(added|changed|fixed|other fixes|behind the release)$/i.test(t));
  if (themes.length) return themes.slice(0, 4);
  return lines
    .filter((l) => l.startsWith("- "))
    .slice(0, 4)
    .map((l) => {
      const text = l
        .slice(2)
        .replace(/\s*\((?:\[[^\]]+\]\([^)]+\)(?:,\s*)?)+\)/g, "")
        .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
        .replace(/`/g, "")
        .replace(/\*\*/g, "");
      // Entries that open with a short title ("Watch and rebuild: …") show just the title.
      const label = /^([^:]{6,60}):\s/.exec(text)?.[1];
      if (label) return label;
      const sentence = /^.*?[.!?](?=\s|$)/.exec(text)?.[0] ?? text;
      return sentence.length > 150 ? `${sentence.slice(0, 147).replace(/\s+\S*$/, "")}…` : sentence;
    });
}

function section(slug: string) {
  return publishedNav.find((g) => g.items.some((i) => i.slug === slug))?.title ?? "Docs";
}

function shotAlt(id: string | null) {
  return (id && shots[id]?.alt) || "";
}

/** RSS 2.0 for the blog, newest post first. */
export function feed(): string {
  const x = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const items = posts.map((p) => {
    const url = `${SITE}blog/${p.slug}`;
    return `    <item>
      <title>${x(p.meta.title)}</title>
      <link>${url}</link>
      <guid isPermaLink="true">${url}</guid>
      <pubDate>${new Date(`${p.meta.date}T12:00:00Z`).toUTCString()}</pubDate>
      <dc:creator>${x(p.meta.author)}</dc:creator>
      <description>${x(p.meta.description)}</description>
${p.tags.map((t) => `      <category>${x(t)}</category>`).join("\n")}
    </item>`;
  });
  return `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <channel>
    <title>The Quayside blog</title>
    <link>${SITE}blog</link>
    <atom:link href="${SITE}blog/rss.xml" rel="self" type="application/rss+xml" />
    <description>${x(BLOG_DESCRIPTION)}</description>
    <language>en-us</language>
${items.join("\n")}
  </channel>
</rss>
`;
}

/** What every page shows when it's shared: its title, copy and a card drawn just for it. */
export function shares(): Share[] {
  const landing: Share = {
    path: "/",
    image: "home.png",
    title: LANDING_TITLE,
    ogTitle: LANDING_SHARE,
    description: LANDING_DESCRIPTION,
    imageAlt: `Quayside: where your containers come ashore. ${shotAlt("containers")}`,
    card: {
      kind: "landing",
      headline: "Where your containers come ashore.",
      sub: "A native desktop app for WSL Containers, Docker Engine, Podman and Apple's containers. Windows, with macOS and Linux previews. No Docker Desktop, no account, no telemetry.",
      shot: "containers",
    },
  };
  const contributors: Share = {
    path: "/contributors",
    image: "contributors.png",
    title: CONTRIBUTORS_TITLE,
    ogTitle: "Contributors",
    description: CONTRIBUTORS_DESCRIPTION,
    imageAlt: `Quayside contributors. ${CONTRIBUTORS_DESCRIPTION}`,
    card: { kind: "shot", headline: "Contributors", sub: CONTRIBUTORS_DESCRIPTION, section: "Community", shot: null },
  };
  const docs = docOrder.map(({ slug }): Share => {
    const headline = slug === "release-notes" ? `What's new in Quayside ${release.version}` : docShare(slug);
    const description = docDescription(slug);
    const base = { path: `/docs/${slug}`, image: `${slug}.png`, title: `${docTitle(slug)} · Quayside docs`, ogTitle: headline, description };
    const where = section(slug);
    if (slug === "compatibility") {
      const tallies = engines.map((e) => {
        const kind = e.kind as EngineKind;
        const count = (s: string) => compatibility.rows.filter((r) => r.engines[kind].status === s).length;
        return { kind, name: e.name, verified: count("yes"), built: count("built") + count("unverified"), no: count("no"), total: compatibility.rows.length };
      });
      const summary = tallies.map((t) => `${t.name}: ${t.verified} verified`).join(", ");
      return { ...base, imageAlt: `${headline}. ${summary}.`, card: { kind: "engines", headline, sub: description, section: where, tallies } };
    }
    if (slug === "introduction") {
      const list = engines.map((e) => ({ kind: e.kind, name: e.name }));
      return {
        ...base,
        imageAlt: `${headline}. The Quayside mark connected to the WSL Containers, Docker Engine, Podman and Apple Containers marks.`,
        card: { kind: "hub", headline, sub: description, section: where, engines: list },
      };
    }
    if (slug === "keyboard-shortcuts") {
      const keys = shortcutList.filter((s) => ["palette", "containers", "pull", "search", "help"].includes(s.id));
      return {
        ...base,
        imageAlt: `${headline}. ${keys.map((k) => `${k.keys.join("+")}: ${k.label}`).join("; ")}.`,
        card: { kind: "keys", headline, sub: description, section: where, keys },
      };
    }
    if (slug === "release-notes") {
      const date = release.publishedAt ? new Date(release.publishedAt).toLocaleDateString("en-US", { year: "numeric", month: "long", day: "numeric", timeZone: "UTC" }) : null;
      const notes = releaseHighlights(release.version);
      return {
        ...base,
        imageAlt: `${headline}${date ? `, released ${date}` : ""}. ${notes.join(" ")}`,
        card: { kind: "release", headline, sub: description, section: where, version: release.version, date, notes },
      };
    }
    const shot = docCardShot(slug) ?? docShots(slug)[0] ?? (slug === "gallery" ? "containers" : null);
    if (!shot) {
      const commands = docCommands(slug);
      if (commands.length) {
        return {
          ...base,
          imageAlt: `${headline}. A PowerShell window with the commands ${commands.join(", ")}.`,
          card: { kind: "shot", headline, sub: description, section: where, shot, commands },
        };
      }
    }
    return { ...base, imageAlt: `${headline}. ${shotAlt(shot)}`.trim(), card: { kind: "shot", headline, sub: description, section: where, shot } };
  });
  const blog: Share = {
    path: "/blog",
    image: "blog.png",
    title: BLOG_TITLE,
    ogTitle: "The Quayside blog",
    description: BLOG_DESCRIPTION,
    imageAlt: `The Quayside blog. ${shotAlt(posts[0]?.meta.cover ?? null)}`.trim(),
    card: { kind: "shot", headline: "The Quayside blog", sub: BLOG_DESCRIPTION, section: "Posts", area: "blog", shot: posts[0]?.meta.cover ?? null },
  };
  const articles = posts.map((p): Share => {
    const headline = p.meta.share ?? p.meta.title;
    const shot = p.meta.cover ?? null;
    return {
      path: `/blog/${p.slug}`,
      image: `blog-${p.slug}.png`,
      title: `${p.meta.title} · Quayside blog`,
      ogTitle: headline,
      description: p.meta.description,
      imageAlt: `${headline}. ${shotAlt(shot)}`.trim(),
      card: { kind: "shot", headline, sub: p.meta.description, section: p.meta.author, area: "blog", shot },
    };
  });
  return [landing, contributors, ...docs, blog, ...articles];
}

const escape = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/"/g, "&quot;");
const json = (data: unknown) => JSON.stringify(data).replace(/</g, "\\u003c");

function structuredData(share: Share, url: string) {
  const post = share.path.startsWith("/blog/") ? postBySlug(share.path.slice(6)) : undefined;
  if (post) {
    const author = authors[post.meta.author];
    return {
      "@context": "https://schema.org",
      "@type": "BlogPosting",
      headline: post.meta.title,
      description: post.meta.description,
      url,
      mainEntityOfPage: url,
      image: `${SITE}og/${share.image}`,
      datePublished: post.meta.date,
      keywords: post.tags.join(", "),
      author: { "@type": "Person", name: post.meta.author, url: author?.links[0]?.href },
      publisher: { "@type": "Organization", name: "Quayside", url: SITE },
    };
  }
  if (share.path === "/blog") {
    return {
      "@context": "https://schema.org",
      "@type": "Blog",
      name: "The Quayside blog",
      description: BLOG_DESCRIPTION,
      url,
      blogPost: posts.map((p) => ({ "@type": "BlogPosting", headline: p.meta.title, url: `${SITE}blog/${p.slug}`, datePublished: p.meta.date })),
    };
  }
  if (share.path === "/") {
    return {
      "@context": "https://schema.org",
      "@type": "SoftwareApplication",
      name: "Quayside",
      description: LANDING_DESCRIPTION,
      url,
      image: `${SITE}og/${share.image}`,
      applicationCategory: "DeveloperApplication",
      operatingSystem: "Windows, macOS, Linux",
      softwareVersion: release.version,
      downloadUrl: release.assets.x64?.url ?? release.url,
      license: "https://opensource.org/licenses/MIT",
      offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
      author: { "@type": "Person", name: "David Pine", url: "https://github.com/IEvangelist" },
      codeRepository: REPO_URL,
    };
  }
  const isDoc = share.path.startsWith("/docs/");
  return {
    "@context": "https://schema.org",
    "@type": "BreadcrumbList",
    itemListElement: [
      { "@type": "ListItem", position: 1, name: "Quayside", item: SITE },
      ...(isDoc ? [{ "@type": "ListItem", position: 2, name: "Docs", item: `${SITE}docs/introduction` }] : []),
      { "@type": "ListItem", position: isDoc ? 3 : 2, name: isDoc ? share.title.replace(/ · Quayside docs$/, "") : share.ogTitle, item: url },
    ],
  };
}

function head(path: string, notFound: boolean) {
  const all = shares();
  const share = all.find((s) => s.path === path) ?? all[0];
  const title = notFound ? "Page not found · Quayside" : share.title;
  const url = `${SITE}${path.slice(1)}`;
  const image = `${SITE}og/${share.image}`;
  return [
    `<title>${escape(title)}</title>`,
    `<meta name="description" content="${escape(share.description)}">`,
    notFound ? `<meta name="robots" content="noindex">` : `<link rel="canonical" href="${url}">`,
    `<meta name="theme-color" media="(prefers-color-scheme: light)" content="#f0f2f4">`,
    `<meta name="theme-color" media="(prefers-color-scheme: dark)" content="#1b1f23">`,
    `<meta property="og:type" content="${path === "/" || path === "/contributors" || path === "/blog" ? "website" : "article"}">`,
    ...(!notFound && path.startsWith("/blog/") ? [`<meta property="article:published_time" content="${postBySlug(path.slice(6))?.meta.date ?? ""}">`, `<meta name="author" content="${escape(postBySlug(path.slice(6))?.meta.author ?? "")}">`] : []),
    `<meta property="og:site_name" content="Quayside">`,
    `<meta property="og:locale" content="en_US">`,
    `<meta property="og:title" content="${escape(notFound ? title : share.ogTitle)}">`,
    `<meta property="og:description" content="${escape(share.description)}">`,
    `<meta property="og:url" content="${notFound ? SITE : url}">`,
    `<meta property="og:image" content="${image}">`,
    ...(image.startsWith("https:") ? [`<meta property="og:image:secure_url" content="${image}">`] : []),
    `<meta property="og:image:type" content="image/png">`,
    `<meta property="og:image:width" content="1200">`,
    `<meta property="og:image:height" content="630">`,
    `<meta property="og:image:alt" content="${escape(share.imageAlt)}">`,
    `<meta name="twitter:card" content="summary_large_image">`,
    `<meta name="twitter:title" content="${escape(notFound ? title : share.ogTitle)}">`,
    `<meta name="twitter:description" content="${escape(share.description)}">`,
    `<meta name="twitter:image" content="${image}">`,
    `<meta name="twitter:image:alt" content="${escape(share.imageAlt)}">`,
    ...(!notFound && path.startsWith("/docs/") ? [`<link rel="alternate" type="text/markdown" href="${url}.md" title="${escape(share.title)} (Markdown)">`] : []),
    `<link rel="alternate" type="text/plain" href="${SITE}llms.txt" title="llms.txt">`,
    `<link rel="alternate" type="application/rss+xml" href="${SITE}blog/rss.xml" title="The Quayside blog">`,
    ...(notFound ? [] : [`<script type="application/ld+json">${json(structuredData(share, url))}</script>`]),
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
  const postSlug = path.startsWith("/blog/") ? path.slice(6) : null;
  const notFound = path === "/404" || (slug !== null && !hasDoc(slug)) || (postSlug !== null && !postBySlug(postSlug));
  if (slug) await loadDoc(slug);
  if (postSlug) await loadPost(postSlug);
  const html = renderToString(
    <StaticRouter basename={BASE.replace(/\/$/, "")} location={`${BASE.replace(/\/$/, "")}${path}`}>
      <App />
    </StaticRouter>,
  );
  return { html, head: head(path, notFound) };
}

/** What the Markdown export needs: every page in nav order, plus the generated pages' data. */
export function markdownInput() {
  return {
    pages: docOrder.map(({ slug }) => ({ slug, title: docTitle(slug), description: docDescription(slug), group: section(slug) })),
    shortcutList,
    shortcutGroups: allContextGroups(),
    gallery: gallerySections,
    release,
  };
}