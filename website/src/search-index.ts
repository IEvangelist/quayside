import { shortcutList } from "@app/lib/shortcuts";
import { docOrder, publishedNav } from "./content";
import { compatibility } from "./data";
import { features } from "./features";
import { allContextGroups, shortcutAnchor } from "./shortcut-groups";

export interface Entry {
  /** Route path plus anchor, e.g. /docs/container-details#logs. */
  to: string;
  page: string;
  group: string;
  heading: string;
  text: string;
}

interface SearchDoc {
  meta: { title?: string; description?: string };
  sections: { id: string; heading: string; text: string }[];
}

const docs = import.meta.glob<SearchDoc>(["../content/docs/*.md", "./generated/release-notes.md"], { query: "?search", import: "default", eager: true });
const blogDocs = import.meta.glob<SearchDoc>("../content/blog/*.md", { query: "?search", import: "default", eager: true });
const slugOf = (path: string) => path.replace(/^.*\//, "").replace(/\.md$/, "");
const groupOf = (slug: string) => publishedNav.find((g) => g.items.some((i) => i.slug === slug))?.title ?? "Docs";
const titleOf = (slug: string) => docOrder.find((d) => d.slug === slug)?.title ?? slug;

function build(): Entry[] {
  const out: Entry[] = [];
  for (const [path, doc] of Object.entries(docs)) {
    const slug = slugOf(path);
    const page = doc.meta.title ?? titleOf(slug);
    for (const s of doc.sections) {
      out.push({ to: `/docs/${slug}${s.id ? `#${s.id}` : ""}`, page, group: groupOf(slug), heading: s.heading, text: s.id ? s.text : `${doc.meta.description ?? ""} ${s.text}` });
    }
  }
  const engineName = { wslc: "WSL Containers", docker: "Docker Engine", podman: "Podman", apple: "Apple Containers", windows: "Windows Containers" } as const;
  for (const row of compatibility.rows) {
    const cells = (["wslc", "docker", "podman", "apple", "windows"] as const).map((k) => `${engineName[k]}: ${row.engines[k].label}`);
    out.push({ to: "/docs/compatibility#matrix", page: "Engine compatibility", group: "Reference", heading: row.workflowText, text: `${cells.join(". ")}. ${row.evidenceText}` });
  }
  const groups = [{ title: "Everywhere", items: shortcutList }, ...allContextGroups()];
  for (const g of groups)
    for (const s of g.items) {
      out.push({ to: `/docs/keyboard-shortcuts#${shortcutAnchor(g.title)}`, page: "Keyboard shortcuts", group: "Everywhere in the app", heading: s.label, text: s.keys.join(" + ") });
    }
  for (const f of features) out.push({ to: `/#${f.id}`, page: "Home", group: "Features", heading: f.title, text: f.body });
  for (const [path, doc] of Object.entries(blogDocs)) {
    const slug = slugOf(path);
    const page = doc.meta.title ?? slug;
    for (const s of doc.sections) {
      out.push({ to: `/blog/${slug}${s.id ? `#${s.id}` : ""}`, page, group: "Blog", heading: s.heading, text: s.id ? s.text : `${doc.meta.description ?? ""} ${s.text}` });
    }
  }
  return out;
}

export const entries = build();

const norm = (s: string) => s.toLowerCase().normalize("NFKD").replace(/[\u0300-\u036f]/g, "");

export interface Hit extends Entry {
  score: number;
  /** The best matching stretch of text, for the result's excerpt. */
  excerpt: string;
  /** Matched by spelling distance, not by the exact terms. */
  fuzzy?: boolean;
  /** The words in the entry that the terms matched, for highlighting close matches. */
  matched: string[];
}

const words = (s: string) => s.match(/[a-z0-9]+/g) ?? [];
const vocab = entries.map((e) => new Set(words(norm(`${e.heading} ${e.page} ${e.text}`))));

/** Damerau-Levenshtein distance, giving up past `max`. */
function distance(a: string, b: string, max: number) {
  if (Math.abs(a.length - b.length) > max) return max + 1;
  let prev2: number[] = [];
  let prev = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i++) {
    const row = [i];
    let best = i;
    for (let j = 1; j <= b.length; j++) {
      const cost = a[i - 1] === b[j - 1] ? 0 : 1;
      let d = Math.min(prev[j] + 1, row[j - 1] + 1, prev[j - 1] + cost);
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) d = Math.min(d, prev2[j - 2] + 1);
      row.push(d);
      best = Math.min(best, d);
    }
    if (best > max) return max + 1;
    prev2 = prev;
    prev = row;
  }
  return prev[b.length];
}

/** The closest word in an entry to a misspelled term, if one is close enough to be what was meant. */
function nearest(term: string, vocabulary: Set<string>) {
  if (term.length < 4) return null;
  const max = term.length >= 8 ? 2 : 1;
  let found: string | null = null;
  let bestD = max + 1;
  for (const w of vocabulary) {
    if (w[0] !== term[0] && w[1] !== term[1]) continue;
    const d = distance(term, w.length > term.length + max ? w.slice(0, term.length + 1) : w, max);
    if (d < bestD) {
      bestD = d;
      found = w;
      if (d === 0) break;
    }
  }
  return found;
}

function excerptOf(e: Entry, text: string, needles: string[]) {
  const at = Math.max(0, Math.min(...needles.map((t) => text.indexOf(t)).filter((i) => i >= 0), text.length));
  const start = Math.max(0, at - 50);
  return `${start > 0 ? "…" : ""}${e.text.slice(start, start + 150).trim()}${start + 150 < e.text.length ? "…" : ""}`;
}

const wordStart = (hay: string, t: string) => new RegExp(`(^|[^a-z0-9])${t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`).test(hay);

/**
 * Scores every entry against all terms (each must match somewhere); headings count most, and a term at
 * the start of a word beats one buried inside it. When nothing matches exactly, close misspellings do.
 */
export function search(query: string, limit = 24): Hit[] {
  const terms = norm(query).split(/\s+/).filter(Boolean);
  if (terms.length === 0) return [];
  const exact = score(terms, false);
  const hits = exact.length ? exact : score(terms, true);
  return hits.sort((a, b) => b.score - a.score).slice(0, limit);
}

function score(terms: string[], fuzzy: boolean): Hit[] {
  const hits: Hit[] = [];
  entries.forEach((e, n) => {
    const heading = norm(e.heading);
    const page = norm(e.page);
    const text = norm(e.text);
    let score = 0;
    const matched: string[] = [];
    for (const raw of terms) {
      let t = raw;
      if (fuzzy && !heading.includes(t) && !page.includes(t) && !text.includes(t)) {
        const near = nearest(t, vocab[n]);
        if (!near) return;
        t = near;
        matched.push(near);
        score -= 4;
      }
      const inHeading = heading.includes(t);
      const inPage = page.includes(t);
      const inText = text.includes(t);
      if (!inHeading && !inPage && !inText) return;
      score +=
        (inHeading ? 12 : 0) +
        (heading.startsWith(t) ? 6 : 0) +
        (inHeading && wordStart(heading, t) ? 4 : 0) +
        (inPage ? 5 : 0) +
        (inText ? (wordStart(text, t) ? 2 : 0.5) + Math.min(3, text.split(t).length - 2) : 0);
    }
    if (heading === terms.join(" ")) score += 8;
    if (e.to.startsWith("/#")) score -= 3;
    hits.push({ ...e, score, fuzzy: fuzzy || undefined, matched, excerpt: excerptOf(e, text, [...terms, ...matched]) });
  });
  return hits;
}

export interface PageHits {
  /** Route path of the page, without an anchor. */
  path: string;
  page: string;
  group: string;
  hits: Hit[];
}

/** Hits gathered under their page, pages ordered by their best hit, so same-named sections read apart. */
export function byPage(hits: Hit[]): PageHits[] {
  const pages = new Map<string, PageHits>();
  for (const h of hits) {
    const path = h.to.split("#")[0];
    const key = `${path}|${h.page}`;
    let p = pages.get(key);
    if (!p) pages.set(key, (p = { path, page: h.page, group: h.group, hits: [] }));
    p.hits.push(h);
  }
  return [...pages.values()];
}
