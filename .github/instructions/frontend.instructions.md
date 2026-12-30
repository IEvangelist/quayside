---
applyTo: "src/**,demo/**,website/src/**,index.html"
---

# Frontend: accessibility and responsive layout

The release gate is WCAG 2.2 AA on every route, at every supported window size, in every theme. The procedure and the latest results are in [`docs/accessibility.md`](../../docs/accessibility.md). Visual rules and the per-change quality bar are in [`DESIGN.md`](../../DESIGN.md) under "Do's and Don'ts".

## Accessibility

- Keyboard: every action works without a mouse. Tab order follows the visual order. Focus moves into a dialog, popover or dock when it opens and back to its trigger when it closes. Esc closes it.
- Focus: every focusable element shows a ring using `--focus-ring`. In forced colors the ring is an outline, because shadows are dropped. Focus is never hidden under a sticky header, toast or dock (WCAG 2.4.11), and no parent that clips its overflow cuts the ring off: draw it inside the control there, or give the clipping box the tab stop.
- Semantics: use React Aria components and native elements before adding ARIA. Every control has an accessible name that contains its visible text (WCAG 2.5.3). Icon-only buttons have a label and a tooltip.
- Tooltips: a plain-text hint is a `title` attribute; `TooltipLayer` (`src/components/Tooltips.tsx`, mounted once in the app and the docs site) draws every one as Quayside's tooltip, so the browser's never shows. For markup, wrap the element in `<Tip content={…}>`. Don't build another tooltip.
- Live regions: streaming content (logs, AI answers, traces) stays quiet and announces state changes through one polite status. Don't make a region that announces on every batch.
- Color: text meets 4.5:1 and UI parts 3:1 in light and dark. Status is never color alone; follow the Lamp Rule (shape plus a word).
- Forced colors: test with `forced-colors: active`. Anything drawn only by a background tint or box-shadow needs a border or outline there.
- Motion: transitions are 90 to 320 ms and drop to zero under `prefers-reduced-motion`. Use the `--dur-*` tokens, which already do this.
- Pointer: everything clickable shows `cursor: pointer`, fields show `text`, and disabled or inert items show `default`. The `:where()` rule in `app.css` covers most cases; don't override it by accident.
- Targets: pointer targets are at least 24x24 CSS px (WCAG 2.5.8).

## Responsive layout

- Supported sizes run from the 960x640 minimum window to ultrawide, with text at 100% and 200%. Check both ends.
- Size with `rem` and the spacing tokens so layouts scale with the Text size setting. Raw values in `src/styles/app.css` fail `src/test/tokens.test.ts`; add a token in `src/styles/tokens.css` instead.
- No fixed max widths on data pages. Prose keeps a 72ch measure.
- Tables fit their content and drop low-priority columns before they overflow. Chips and badges show whole; names truncate with an ellipsis and full text on hover (the `keep` rule in `src/lib/columns.ts`).
- Boxes that must never scroll use `overflow: clip`, not `hidden`.
- Nothing overlaps another control or runs past the window edge without a scrollable parent.
- The sidebar collapses to an icon rail under 860px. Settings keeps its section list beside the content at every supported size, narrowing it with the page. New pages follow the same breakpoints.
- A grid whose column holds text gets `minmax(0, 1fr)`, not an implicit `auto` track or a bare `1fr`, so a long value can't widen the column past its box (#93).
- The docs site (`website/src/`) is read on phones too. Check new pages at 375px wide for horizontal scroll and tap targets.

## Text and languages

- Text people read goes through `t(id, english, values)` or `<T>` from `src/lib/i18n.tsx`, with an id that says where it is (`settings.appearance.language.label`). Components take `t` from `useT()`, so they show a new language without a reload. [docs/localization.md](../../docs/localization.md) covers plurals, select, links inside a message and the catalog.
- Translations run about a third longer than English. Leave room for that; the `pseudo` mode of `pnpm a11y:demo` finds text that gets cut off.
- Dates and numbers go through `src/lib/format.ts` or `formatLocale()` from `src/lib/locale.ts`, and a list inside a sentence through `formatList` in `src/lib/lists.ts`, so they follow the language.

## Checks

```powershell
pnpm test                         # includes tokens.test.ts and the polling and render budgets
pnpm demo:build
pnpm a11y:demo                    # axe + pointer, focus, overlap, cut-off, spill and table rules in seven modes
pnpm a11y:demo --only <route>     # one route while iterating
pnpm flows --only <id>            # a feature's journeys through the demo (docs/testing.md)
```

The seven modes are `light`, `dark`, `forced`, `reduced`, `text200` (1920x1080), `narrow` (960x640, compact) and `pseudo` (the narrow window in the pseudo-locale, whose text runs a third longer). A finding fails the run. Fix it or, if it's a deliberate exception, add it to "Left as they are" in `docs/accessibility.md` with the reason.

A new Tauri command needs a handler in `demo/fixtures/handlers.ts` or a feature's `demo/fixtures/features/<id>.ts`, or `a11y:demo` and the flows can't load the page.
