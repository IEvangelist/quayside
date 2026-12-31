import { useState } from "react";
import { Radio, RadioGroup } from "react-aria-components";
import { Link } from "react-router";
import { DocsLayout } from "../components/DocsLayout";
import { BASE } from "../components/ui";
import { docOrder, docShots, reactDocs, type Heading } from "../content";
import { shots } from "../data";

type Theme = "light" | "dark";
type Filter = Theme | "both";

interface Section {
  id: string;
  title: string;
  /** The docs page the screenshots are on, if any. */
  slug?: string;
  shots: string[];
}

/** Every screenshot once, under the first docs page that shows it, in nav order; the rest go last. */
function sections(): Section[] {
  const seen = new Set<string>();
  const take = (ids: string[]) =>
    ids.flatMap((id) => [id, `${id}-mac`, `${id}-linux`]).filter((id) => shots[id] && !seen.has(id) && seen.add(id));
  const out: Section[] = docOrder.map((d) => ({ id: d.slug, title: d.title, slug: d.slug, shots: take(docShots(d.slug)) })).filter((s) => s.shots.length > 0);
  const rest = take(Object.keys(shots));
  if (rest.length) out.push({ id: "elsewhere", title: "Home page and blog", shots: rest });
  return out;
}

const all = sections();
const total = all.reduce((n, s) => n + s.shots.length, 0);

/** The gallery's sections, for the Markdown export. */
export const gallerySections = all;

export const galleryHeadings: Heading[] = all.map((s) => ({ depth: 2, id: s.id, text: s.title }));

function Tile({ id, theme }: { id: string; theme: Theme }) {
  const shot = shots[id];
  return (
    <li>
      <button type="button" className="shot-zoom gallery-zoom" data-shot-theme={theme} aria-label={`Enlarge ${theme} screenshot`} aria-description={shot.alt}>
        <img src={`${BASE}${shot[theme]}`} alt={shot.alt} width={shot.width} height={shot.height} loading="lazy" decoding="async" />
        <span className="gallery-theme" aria-hidden="true">
          {theme === "light" ? "Light" : "Dark"}
        </span>
      </button>
    </li>
  );
}

export function GalleryDoc() {
  const [filter, setFilter] = useState<Filter>("both");
  const themes: Theme[] = filter === "both" ? ["light", "dark"] : [filter];
  return (
    <DocsLayout slug="gallery" title={reactDocs.gallery.title} description={reactDocs.gallery.description} headings={galleryHeadings} editPath="website/src/pages/Gallery.tsx">
      <div className="prose">
        <p>
          {total} screenshots of Quayside. Select one to enlarge it, then use the arrow buttons or the Left and Right keys to move through the rest.
        </p>
        <RadioGroup className="engine-tabs gallery-filter" aria-label="Theme" value={filter} onChange={(v) => setFilter(v as Filter)} orientation="horizontal">
          <Radio value="both" className="engine-tab">
            Both themes
          </Radio>
          <Radio value="light" className="engine-tab">
            Light
          </Radio>
          <Radio value="dark" className="engine-tab">
            Dark
          </Radio>
        </RadioGroup>
        <div data-gallery="">
          {all.map((s) => (
            <section key={s.id} className="gallery-section" aria-labelledby={s.id}>
              <h2 id={s.id}>{s.slug ? <Link to={`/docs/${s.slug}`}>{s.title}</Link> : s.title}</h2>
              <ul className="gallery-grid">{s.shots.flatMap((id) => themes.map((theme) => <Tile key={`${id}-${theme}`} id={id} theme={theme} />))}</ul>
            </section>
          ))}
        </div>
      </div>
    </DocsLayout>
  );
}
