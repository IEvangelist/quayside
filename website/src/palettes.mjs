// Quayside's palettes as the docs show them: `::palettes` in a docs page renders a screenshot of the
// Containers page in each one, and the lightbox steps through them. The screenshots are the
// palette-<id> entries of website/shots/palettes.json. Names and hints match src/lib/preferences.tsx.

export const palettes = [
  { id: "galvanized", name: "Galvanized", hint: "Cool neutral steel, the default" },
  { id: "harbor", name: "Harbor", hint: "Slate with a blue cast" },
  { id: "graphite", name: "Graphite", hint: "True neutral grays" },
  { id: "linen", name: "Linen", hint: "Warm paper and charcoal" },
  { id: "sage", name: "Sage", hint: "Soft green-gray, easy on the eyes" },
  { id: "dusk", name: "Dusk", hint: "Muted plum-gray" },
  { id: "ink", name: "Ink", hint: "Blackened plum and crisp white, from PinkInk" },
  { id: "mondrian", name: "Mondrian", hint: "Deep indigo, after the GitHub Copilot app's theme" },
  { id: "midnight", name: "Midnight", hint: "Crisp white, near-black" },
  { id: "contrast", name: "High Contrast", hint: "Strong rules, full-strength text" },
];

export const paletteShotIds = palettes.map((p) => `palette-${p.id}`);

const escape = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/** A grid of every palette, each tile showing the site's current theme, as one lightbox gallery. */
export function palettesHtml(base, shots) {
  const tiles = palettes
    .map((p) => {
      const shot = shots[`palette-${p.id}`];
      if (!shot) return "";
      const alt = escape(shot.alt);
      const img = (theme) => `<img class="shot-${theme}" src="${base}${shot[theme]}" alt="${alt}" width="${shot.width}" height="${shot.height}" loading="lazy" decoding="async">`;
      return `<li><figure class="palette-tile"><button type="button" class="shot-zoom palette-zoom" aria-label="Enlarge the ${escape(p.name)} palette" aria-description="${alt}">${img("light")}${img("dark")}</button><figcaption><strong>${escape(p.name)}</strong> ${escape(p.hint)}</figcaption></figure></li>`;
    })
    .filter(Boolean);
  if (!tiles.length) return `<p class="shot-missing">The palette screenshots are captured from the demo build (<code>pnpm site:shots</code>).</p>`;
  return `<div class="palette-gallery" data-gallery=""><ul class="palette-grid">${tiles.join("")}</ul></div>`;
}

/** The same list for the Markdown copies of the docs: each palette with links to both themes. */
export function palettesMarkdown(shots, site) {
  return palettes
    .filter((p) => shots[`palette-${p.id}`])
    .map((p) => {
      const s = shots[`palette-${p.id}`];
      return `- ${p.name}: ${p.hint} ([light](${site}${s.light}), [dark](${site}${s.dark}))`;
    })
    .join("\n");
}
