import { contextShortcuts, shortcutList } from "@app/lib/shortcuts";
import { docOrder, publishedNav } from "./content";
import { compatibility } from "./data";
import { features } from "./features";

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
const slugOf = (path: string) => path.replace(/^.*\//, "").replace(/\.md$/, "");
const strip = (html: string) => {
  // Repeat until stable so nested fragments like `<scr<b>ipt>` can't reassemble into a tag.
  let out = html;
  for (let prev = ""; prev !== out; ) {
    prev = out;
    out = out.replace(/<[^>]+>/g, "");
  }
  return out.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, "&");
};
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
  for (const row of compatibility.rows) {
    const cells = (["wslc", "docker", "podman"] as const).map((k) => `${k === "wslc" ? "WSL Containers" : k === "docker" ? "Docker Engine" : "Podman"}: ${row.engines[k].label}`);
    out.push({ to: "/docs/compatibility#matrix", page: "Engine compatibility", group: "Reference", heading: strip(row.workflow), text: `${cells.join(". ")}. ${strip(row.evidence)}` });
  }
  const groups = [{ title: "Everywhere", items: shortcutList }, ...contextShortcuts("/containers/x", "?tab=logs"), ...contextShortcuts("/containers/x", "?tab=files")];
  for (const g of groups)
    for (const s of g.items) {
      const anchor = g.title.toLowerCase().replace(/[^a-z0-9]+/g, "-");
      out.push({ to: `/docs/keyboard-shortcuts#${anchor}`, page: "Keyboard shortcuts", group: "Everywhere in the app", heading: s.label, text: s.keys.join(" + ") });
    }
  for (const f of features) out.push({ to: `/#${f.id}`, page: "Home", group: "Features", heading: f.title, text: f.body });
  return out;
}

export const entries = build();

const norm = (s: string) => s.toLowerCase().normalize("NFKD").replace(/[\u0300-\u036f]/g, "");

export interface Hit extends Entry {
  score: number;
  /** The best matching stretch of text, for the result's excerpt. */
  excerpt: string;
}

/** Scores every entry against all terms (each must match somewhere); headings count most. */
export function search(query: string, limit = 12): Hit[] {
  const terms = norm(query).split(/\s+/).filter(Boolean);
  if (terms.length === 0) return [];
  const hits: Hit[] = [];
  for (const e of entries) {
    const heading = norm(e.heading);
    const page = norm(e.page);
    const text = norm(e.text);
    let score = 0;
    let ok = true;
    for (const t of terms) {
      const inHeading = heading.includes(t);
      const inPage = page.includes(t);
      const inText = text.includes(t);
      if (!inHeading && !inPage && !inText) {
        ok = false;
        break;
      }
      score += (inHeading ? 12 : 0) + (heading.startsWith(t) ? 6 : 0) + (inPage ? 5 : 0) + (inText ? 2 + Math.min(3, text.split(t).length - 2) : 0);
    }
    if (!ok) continue;
    if (e.to.startsWith("/#")) score -= 3;
    const at = Math.max(0, Math.min(...terms.map((t) => text.indexOf(t)).filter((i) => i >= 0), text.length));
    const start = Math.max(0, at - 50);
    const excerpt = `${start > 0 ? "…" : ""}${e.text.slice(start, start + 150).trim()}${start + 150 < e.text.length ? "…" : ""}`;
    hits.push({ ...e, score, excerpt });
  }
  return hits.sort((a, b) => b.score - a.score).slice(0, limit);
}
