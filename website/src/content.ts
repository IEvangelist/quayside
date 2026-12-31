import { use } from "react";
import { docsNav, type NavItem } from "./nav";

export interface Heading {
  depth: number;
  id: string;
  text: string;
}

export interface DocMeta {
  title?: string;
  description?: string;
  /** The headline on the page's share card and its og:title. */
  share?: string;
  /** The screenshot on the share card, when it isn't the page's first. */
  card?: string;
}

export interface Doc {
  meta: DocMeta;
  headings: Heading[];
  html: string;
  shots?: string[];
}

const slugOf = (path: string) => path.replace(/^.*\//, "").replace(/\.md$/, "");

const markdownLoaders = import.meta.glob<Doc>(["../content/docs/*.md", "./generated/release-notes.md"], { import: "default" });
const metas = import.meta.glob<Omit<Doc, "html">>(["../content/docs/*.md", "./generated/release-notes.md"], {
  query: "?meta",
  import: "default",
  eager: true,
});

const loaders = new Map(Object.entries(markdownLoaders).map(([path, load]) => [slugOf(path), load]));
const metaBySlug = new Map(Object.entries(metas).map(([path, m]) => [slugOf(path), m]));

/** Docs written as React pages rather than Markdown, because they render generated data. */
export const reactDocs: Record<string, { title: string; description: string; share: string }> = {
  compatibility: {
    title: "Engine compatibility",
    description: "What every workflow does on WSL Containers, Docker Engine, Podman and Apple's containers, and how each was verified.",
    share: "What works on each engine Quayside runs",
  },
  "keyboard-shortcuts": {
    title: "Keyboard shortcuts",
    description: "Every keyboard shortcut in Quayside, from the command palette to moving between tabs.",
    share: "Every Quayside action, from the keyboard",
  },
  gallery: {
    title: "Screenshot gallery",
    description: "Every screenshot on this site, in the light and dark theme, grouped by the page that shows it.",
    share: "Every Quayside screenshot, light and dark",
  },
};

export function hasDoc(slug: string) {
  return loaders.has(slug) || slug in reactDocs;
}

export function docTitle(slug: string): string {
  return reactDocs[slug]?.title ?? metaBySlug.get(slug)?.meta.title ?? slug;
}

export function docDescription(slug: string): string {
  return reactDocs[slug]?.description ?? metaBySlug.get(slug)?.meta.description ?? "";
}

/** The share card headline: the page's `share` front matter, else its title. */
export function docShare(slug: string): string {
  return reactDocs[slug]?.share ?? metaBySlug.get(slug)?.meta.share ?? docTitle(slug);
}

export function docCardShot(slug: string): string | undefined {
  return metaBySlug.get(slug)?.meta.card;
}

/** The screenshots a page shows, in order; the first one goes on its share card. */
export function docShots(slug: string): string[] {
  return metaBySlug.get(slug)?.shots ?? [];
}

/** The nav, minus pages that don't exist yet. */
export const publishedNav = docsNav
  .map((g) => ({ ...g, items: g.items.filter((i) => hasDoc(i.slug)) }))
  .filter((g) => g.items.length > 0);

export const docOrder: NavItem[] = publishedNav.flatMap((g) => g.items);

const pending = new Map<string, Promise<Doc>>();
const ready = new Map<string, Doc>();

export function loadDoc(slug: string): Promise<Doc> | null {
  const load = loaders.get(slug);
  if (!load) return null;
  if (!pending.has(slug)) pending.set(slug, load().then((doc) => (ready.set(slug, doc), doc)));
  return pending.get(slug)!;
}

export function useDoc(slug: string): Doc | null {
  const doc = ready.get(slug);
  if (doc) return doc;
  const promise = loadDoc(slug);
  return promise ? use(promise) : null;
}
