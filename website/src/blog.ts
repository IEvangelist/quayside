import { use } from "react";
import type { Doc, Heading } from "./content";

/** Front matter of a post in website/content/blog/. */
export interface PostMeta {
  title: string;
  description: string;
  /** Publication date, YYYY-MM-DD. */
  date: string;
  author: string;
  /** Comma-separated. */
  tags?: string;
  /** The screenshot at the top of the post, on its card in the index and on its share card. */
  cover?: string;
  /** The headline on the post's share card and its og:title. */
  share?: string;
}

export interface Post {
  slug: string;
  meta: PostMeta;
  tags: string[];
  headings: Heading[];
  minutes: number;
}

export interface Author {
  name: string;
  avatar: string;
  bio: string;
  links: { label: string; href: string }[];
}

export const authors: Record<string, Author> = {
  "David Pine": {
    name: "David Pine",
    avatar: "blog/david-pine.png",
    bio: "David works on Aspire at Microsoft and built Quayside. He writes about .NET, developer experience and the web at davidpine.dev.",
    links: [
      { label: "davidpine.dev", href: "https://davidpine.dev" },
      { label: "GitHub", href: "https://github.com/IEvangelist" },
      { label: "Bluesky", href: "https://bsky.app/profile/davidpine.dev" },
    ],
  },
};

const slugOf = (path: string) => path.replace(/^.*\//, "").replace(/\.md$/, "");

const loaders = new Map(
  Object.entries(import.meta.glob<Doc>("../content/blog/*.md", { import: "default" })).map(([path, load]) => [slugOf(path), load]),
);
const metas = import.meta.glob<{ meta: PostMeta; headings: Heading[]; words: number }>("../content/blog/*.md", { query: "?meta", import: "default", eager: true });

/** Every post, newest first. */
export const posts: Post[] = Object.entries(metas)
  .map(([path, m]) => ({
    slug: slugOf(path),
    meta: m.meta,
    tags: (m.meta.tags ?? "").split(",").map((t) => t.trim()).filter(Boolean),
    headings: m.headings,
    minutes: Math.max(1, Math.round(m.words / 230)),
  }))
  .sort((a, b) => b.meta.date.localeCompare(a.meta.date));

export const postBySlug = (slug: string) => posts.find((p) => p.slug === slug);

export function formatDate(date: string) {
  return new Date(`${date}T12:00:00Z`).toLocaleDateString("en-US", { year: "numeric", month: "long", day: "numeric", timeZone: "UTC" });
}

const pending = new Map<string, Promise<Doc>>();
const ready = new Map<string, Doc>();

export function loadPost(slug: string): Promise<Doc> | null {
  const load = loaders.get(slug);
  if (!load) return null;
  if (!pending.has(slug)) pending.set(slug, load().then((doc) => (ready.set(slug, doc), doc)));
  return pending.get(slug)!;
}

export function usePost(slug: string): Doc | null {
  const doc = ready.get(slug);
  if (doc) return doc;
  const promise = loadPost(slug);
  return promise ? use(promise) : null;
}
