# Startup without what the first paint doesn't use

Backlog id `startup-diet`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w5-i18n-sweep](w5-i18n-sweep.md)'s batches up to components F to O and pages F to Z |
| Touches | `src/App.tsx`, `src/components/Activity.tsx`, `src/components/McpConfirm.tsx`, `src/components/NoResults.tsx`, `src/components/art.tsx`, and whichever of their callers load them |

Why: the startup bundle is 897 KB of its 900 KB budget once most of the localization sweep has landed, and the sweep's last two shards add a few KB more. Some of it never shows in the first paint: the Activity panel (15.5 KB), the no-results quips (7 KB), the empty states' illustrations (5 KB) and the MCP confirmation dialog (4.5 KB), measured with `source-map-explorer` on the production build.

## What changes

- Each of those loads after startup: when it's first shown, or when Quayside is idle, the way the command palette's commands already do (docs/performance.md). A part that must listen from the start, such as the MCP confirmation's event listener or the toasts the Activity panel feeds, stays small and eager, and the part people see loads on demand.
- Nothing a person does changes: an agent's confirmation appears as fast as it does now, a toast still shows at once, the panel opens on its first click or Ctrl+Shift+A, and an empty list shows its illustration and quip without a blank frame.
- Files the `src/lib` shard is still changing (`src/lib/*`) stay as they are.

## Checks

- `scripts/check-bundle.mjs`: startup under 880 KB on main after this lands, and the numbers before and after in docs/performance.md's startup row.
- DOM tests: the confirmation shows from an event that arrives before its chunk has loaded; the Activity panel opens on the first press; an empty state renders its illustration.
- The flows for the Activity panel, the MCP confirmation and empty states pass unchanged, in light and the pseudo-locale.
- The polling and render budgets (`pnpm test`) don't move.
