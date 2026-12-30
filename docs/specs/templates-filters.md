# Filters for the Templates page

Backlog id `templates-filters`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | None |
| Touches | `src/pages/Templates.tsx`, `src/lib/templates.ts`, demo fixtures for templates, `DESIGN.md` |

Why: the Templates page has one text filter over a long catalog grouped by category. Narrowing it to "a database that runs here, with a web page, that needs no license" means scrolling every section and reading each card.

## Filters beside the text filter

- To the right of the text filter, in the toolbar's existing pattern (the Ports page's segmented choice beside its filter):
  - a segmented choice: All, Containers and Apps (`kind=container`, `kind=stack`). A Compose template is tagged App on its row and launches on the Apps page, and Stacks is also one of the catalog's categories, holding only some of them, so the choice isn't called Stacks;
  - a Category menu: All Categories, then each category with its count;
  - a Filters menu of checkable items, each with its count:
    - Runs on This Computer (`support` is available; on by default when any template can't run here);
    - Has a Web Page (`web`);
    - No Sign-In (`auth` is false);
    - No License to Accept (`accept` is false);
    - Launched (it has launches on this engine);
  - a sort menu: By Category (the sections, as now), By Name, and By Download Size (smallest first, using `size`).
- Each active filter shows as a removable chip under the toolbar, and Clear Filters removes them all. The chips scroll with the list, so the pinned toolbar stays one or two rows at the smallest window. The Filters button shows how many are on.
- Counts follow the other filters, so a choice that would show nothing says 0 and stays selectable.
- With a sort other than By Category, the page is one list without sections, and each row puts its category before its summary.
- The choices are in the URL (`?kind=stack&category=databases&has=web,no-license&sort=size`), so Back, a reload and a shared link keep them, and the page's own state follows the URL. `?has=` with nothing after it means every filter is off, so turning Runs on This Computer off survives a reload.
- When filters and text match nothing, `NoResults` says which filters are on, with Clear Filters.
- Keyboard: every control is reachable in the toolbar's order; the menus are React Aria menus with checkable items; a chip's remove button names its filter. The page's sections keep their headings for screen readers.

## Checks and docs

- DOM tests: each filter, their combination with text, counts, sorting, the URL round trip, and the no-results state.
- A flow, `e2e/flows/templates-filters.mjs`: narrow to apps with a web page that need no license, sort by size, reload and keep the filters, clear them; at 960x640 and a wide window, in every audit mode including the pseudo-locale, where the toolbar wraps rather than overflowing.
- Performance: filtering a 500-template catalog stays within the render budget in [docs/testing.md](../testing.md) (`src/test/perf/templatesRender.dom.test.tsx`); nothing new polls.
- The Templates docs page describes the filters, with screenshots in light and dark (`website/shots/templates-filters.json`).
- `DESIGN.md` adds the filter menu and chips to the toolbar pattern.
- One CHANGELOG entry under `## [Unreleased]`.
