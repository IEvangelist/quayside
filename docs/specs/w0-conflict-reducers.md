# Split shared files so features land independently

Backlog id `w0-conflict-reducers`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | Nothing |
| Touches | settings, demo, shots, workflows |

- Settings: move each section of `src/pages/Settings.tsx` (sections at lines 303 to 829) into `src/settings/sections/<id>.tsx`, each exporting its `Section`; `src/settings/registry.ts` lists them in order; `Settings.tsx` renders the registry and keeps search and `?section=` deep links. Nothing visible changes. A DOM test checks that every section id resolves and search finds a known row in each.
- Demo handlers: `demo/fixtures/handlers.ts` merges `import.meta.glob("./features/*.ts", { eager: true })` modules that export `handlers` and `scenarios`. A Vitest test fails on duplicate command names or scenario ids. `src/test/demo.test.ts` keeps working, since it reads the merged `handlers`.
- Screenshots: `website/scripts/shot-manifest.mjs` reads `website/shots.json` and every `website/shots/*.json`; a duplicate id fails `site:sync`. `e2e/docs-shots.mjs` and the site read through it, so nothing else changes.
- Audit routes: `e2e/a11y-demo.mjs` appends the `a11y` arrays exported by `e2e/flows/*.mjs` to `ROUTES` (the folder starts with a README).
- CI on demand: `ci.yml` gains `workflow_dispatch`; the `changes` job treats it like a push, so every job runs, and the summary names the event. `actionlint` and `zizmor .` are clean.
- Check: `pnpm test`, `pnpm build`, `pnpm demo:build`, `pnpm a11y:demo` with unchanged results, `pnpm site:build`.
