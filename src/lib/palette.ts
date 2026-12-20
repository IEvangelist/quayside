/** The command palette's model, kept apart from the component so it can be tested. */

export interface PaletteCommand<Icon = unknown> {
  id: string;
  label: string;
  icon: Icon;
  hint?: string;
  run: () => void;
}

export interface PaletteSection<C extends { label: string } = PaletteCommand> {
  id: string;
  title: string;
  items: C[];
}

/** Commands whose label contains the query, keeping section order; empty sections drop out. */
export function filterSections<C extends { label: string }>(sections: PaletteSection<C>[], query: string, contains: (text: string, sub: string) => boolean): PaletteSection<C>[] {
  const q = query.trim();
  if (!q) return sections;
  return sections.map((s) => ({ ...s, items: s.items.filter((c) => contains(c.label, q)) })).filter((s) => s.items.length > 0);
}

/** Adds "Ask Quayside: …" after the matches once something is typed and AI is on; it's never filtered out. */
export function withAsk<C extends { label: string }>(sections: PaletteSection<C>[], query: string, aiOn: boolean, make: (question: string) => C): PaletteSection<C>[] {
  const q = query.trim();
  if (!aiOn || !q) return sections;
  return [...sections, { id: "ask", title: "Ask Quayside", items: [make(q)] }];
}