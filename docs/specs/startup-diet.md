# Startup without what the first paint doesn't use

Backlog id `startup-diet`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w5-i18n-sweep](w5-i18n-sweep.md)'s batches up to components F to O and pages F to Z |
| Touches | `src/App.tsx`, `src/components/Activity.tsx`, `src/components/McpConfirm.tsx`, `src/components/NoResults.tsx`, the modules they now load after startup (`ActivityPanel.tsx`, `McpConfirmDialog.tsx`, `NoResultsArt.tsx`) with `afterStartup.ts`, and the callers of what moved |

Why: the startup bundle is 897 KB of its 900 KB budget once most of the localization sweep has landed, and the sweep's last two shards add a few KB more. Some of it never shows in the first paint: the Activity panel (15.5 KB), the no-results quips (7 KB), the empty states' illustrations (5 KB) and the MCP confirmation dialog (4.5 KB), measured with `source-map-explorer` on the production build.

## What changes

- Each of those loads after startup: when it's first shown, or when Quayside is idle, the way the command palette's commands already do (docs/performance.md). `afterStartup()` in `src/components/afterStartup.ts` does this for each of them. A part that must listen from the start, such as the MCP confirmation's event listener or the toasts the Activity panel feeds, stays small and eager, and the part people see loads on demand.
- The Activity panel and its progress tracks move to `ActivityPanel.tsx`, and React Aria's tabs leave startup with them. The status bar and the running job's summary stay in `Activity.tsx`. Opening the panel before it has loaded waits for it, so it never opens empty.
- `McpConfirm.tsx` keeps the listener, the queue, the desktop notification and each request's deadline. The dialog moves to `McpConfirmDialog.tsx`, and a request that arrives before it waits in the queue.
- The quips and the empty container drawn in 3D move to `NoResultsArt.tsx`, which `App` preloads when Quayside is idle. `NoResults` keeps the fact and its actions, and a list that comes up empty before the art has loaded shows nothing until it arrives, then the illustration, the quip and the fact together.
- `art.tsx` stays at startup. Most of its 5 KB is on the first paint: the Quayside mark in the title bar and the splash, the GitHub mark in the title bar and the engine marks in the engine switcher. Its one empty-state illustration, the container on the Containers page's "No containers yet" (677 bytes), shows with a new user's first data.
- Nothing a person does changes: an agent's confirmation appears as fast as it does now, a toast still shows at once, the panel opens on its first click or Ctrl+Shift+A, and an empty list shows its illustration and quip without a blank frame.
- Files the `src/lib` shard is still changing (`src/lib/*`) stay as they are.

## Checks

- `scripts/check-bundle.mjs`: startup under 880 KB on main after this lands, and the numbers before and after in docs/performance.md's startup row. On d03033f0, with the localization sweep's last shards in, 928,498 bytes (907 KB) became 899,925 (879 KB).
- DOM tests (`src/test/startupDiet.dom.test.tsx`): the confirmation shows from an event that arrives before its chunk has loaded; the Activity panel opens on the first press; an empty state renders its illustration.
- The flows for the Activity panel, the MCP confirmation and empty states pass unchanged, in light and the pseudo-locale. `e2e/flows/startup-diet.mjs` reloads with each part's chunk held back and checks the moment before it arrives, in English and the pseudo-locale.
- The polling and render budgets (`pnpm test`) don't move.

## Next, if startup needs more room

- Exports the first paint doesn't use, at startup only because an eager module holds them: `useAssist` in `src/components/ai/Assist.tsx` (751 bytes, for lazy pages and the Activity panel), and `EngineUpdateButton`, `versionSentence` and `versionHint` in `src/components/EngineUpdates.tsx` (1.7 KB, for Settings).
- The engine switcher's list of engines, about 2.5 KB, could load the way the Activity panel does. The plate and `EngineAction`, which the welcome page shows, stay.