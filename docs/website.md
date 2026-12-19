# The website

The site at https://ievangelist.github.io/quayside/ lives in `website/`. It's a Vite and React app that shares the desktop app's design tokens and components, prerendered to static HTML and deployed to GitHub Pages by `.github/workflows/pages.yml` on every push to `main` that touches the app, the site or the docs. A release also triggers it, and it rebuilds weekly.

## Run it locally

```powershell
npm run site:dev        # http://localhost:4321/quayside/
npm run site:build      # static build in website/dist
npm run site:preview    # serve the build on http://localhost:4322/quayside/
```

`site:dev` and `site:build` start with `site:sync`, which writes `website/src/generated/` from the source of truth:

| Generated | From |
|---|---|
| Engine compatibility page and every engine-support lamp | `docs/compatibility.md` |
| Release notes page | `CHANGELOG.md` |
| Version and download links | The latest GitHub release (falls back to `src-tauri/tauri.conf.json` offline) |
| Keyboard shortcuts page | `shortcutList` and `contextShortcuts` in `src/lib/shortcuts.ts` |

## Screenshots

Screenshots come from the real app UI running in a browser against a mocked backend (`demo/`), so they never go stale:

```powershell
npm run demo:build                       # the app with mocked IPC, in dist-demo
npm run site:shots                       # every shot in website/shots.json, light and dark
npm run site:shots -- --only containers  # just some
```

Shots land in `website/public/shots/` and aren't committed; CI captures them on every deploy. Without them the site falls back to the images in `docs/images/` where one exists. `npm run demo:dev` serves the demo on port 1430 for working on the fixtures in `demo/fixtures/`. `src/test/demo.test.ts` fails when a backend command has no mock, so add one alongside any new command in `src/lib/api.ts`.

## Writing a page

Docs are Markdown in `website/content/docs/`, with a `title` and `description` in the front matter. Add the slug to `website/src/nav.ts` to put it in the sidebar; pages without a file are left out. Each of these goes on its own line:

- `::shot <id> | caption` shows a screenshot from `website/shots.json`, in the reader's theme, click to zoom.
- `::engines <workflow>` shows that workflow's support on each engine, from `docs/compatibility.md`. The build fails if nothing matches.
- `> [!NOTE]`, `> [!TIP]` and `> [!WARNING]` make callouts.

Prose follows `.github/skills/writing-whip/SKILL.md`. `site:build` runs `website/scripts/lint-prose.mjs` and fails on the mechanical tropes: dashes as pauses, smart quotes, filler phrases, bold-first bullets, title case and Wh-word headings.
