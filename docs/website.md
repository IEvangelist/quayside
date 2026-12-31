# The website

The site at https://ievangelist.github.io/quayside/ lives in `website/`. It's a Vite and React app that shares the desktop app's design tokens and components, prerendered to static HTML and deployed to GitHub Pages by `.github/workflows/pages.yml` on every push to `main` that touches the app, the site or the docs. A release also triggers it, and it rebuilds weekly.

## Run it locally

```powershell
pnpm site:dev           # http://localhost:4321/quayside/
pnpm site:build         # static build in website/dist
pnpm site:preview       # serve the build on http://localhost:4322/quayside/
```

`site:dev` and `site:build` start with `site:sync`, which writes `website/src/generated/` from the source of truth:

| Generated | From |
|---|---|
| Engine compatibility page and every engine-support lamp | `docs/compatibility.md` |
| Release notes page | `CHANGELOG.md` |
| Version and download links | The latest GitHub release (falls back to `src-tauri/tauri.conf.json` offline) |
| Keyboard shortcuts page | `shortcutList` in `src/lib/shortcuts.ts` and `contextShortcuts` in `src/lib/contextShortcuts.ts` |

### Engine compatibility page

The matrix filters by engine, status and text, and each workflow opens in a drawer. The filters and the open workflow are kept in the URL (`?engine=podman&status=no&row=<workflow>`), so a view can be shared. The drawer lays out each row's Evidence cell (`website/scripts/evidence.mjs`), so write the cell so it splits cleanly:

- Commands for one engine go in one clause, separated by semicolons: `` `wslc version`; `docker version` ``. A clause whose commands all start with one engine's CLI becomes that engine's command block.
- Prose about one engine starts with its name: `Podman: …. Docker Engine: …`.
- A live test is named in backticks (`` `lifecycle` ``). Its card shows the test's `///` summary from `src-tauri/src/live.rs`, so give every live test one.

## Screenshots

Screenshots come from the real app UI running in a browser against a mocked backend (`demo/`), so they never go stale:

```powershell
pnpm demo:build                          # the app with mocked IPC, in dist-demo
pnpm site:shots                          # every shot in website/shots.json, light and dark
pnpm site:shots --only containers        # just some
pnpm site:shots --readme                # also the README's pairs in docs/images
node e2e/social-preview.mjs              # docs/images/social-preview.png from the README's dark app graph
```

Shots land in `website/public/shots/` and aren't committed; CI captures them on deploy. Each feature can keep its screenshots in a file of its own, `website/shots/<id>.json`, read after `website/shots.json` in name order; an id used twice fails `site:sync`. A shot with `"mac": true` or `"linux": true` in `website/shots.json` is captured again as `<id>-mac` or `<id>-linux` with the demo's `?os=mac` or `?os=linux`. The Mac demo runs Apple's containers and paints stand-in traffic lights where macOS draws them; the Linux demo runs Docker Engine and Podman with Linux paths. Visitors on that OS see that capture instead. Set either to an object, such as `{ "alt": "..." }`, when its capture needs different fields. Each capture is fingerprinted from the demo build, `e2e/docs-shots.mjs` and its entry in `website/shots.json` (recorded in `website/public/shots/fingerprints.json`), and a shot whose fingerprint hasn't changed is reused instead of recaptured, so changes to the site alone skip capturing. CI caches the folder between runs. `--force` recaptures everything; `--readme` and `--png` always capture. `--readme` captures only the shots the README uses and writes them to `docs/images/` at 1800x1125 (the map is `README_IMAGES` in `e2e/docs-shots.mjs`); those are committed. GitHub has no API for the social preview, so upload `social-preview.png` in the repository's Settings › Social preview after redrawing it. Without them the site falls back to the images in `docs/images/` where one exists. `pnpm demo:dev` serves the demo on port 1430 for working on the fixtures in `demo/fixtures/`. A feature's fixtures can go in `demo/fixtures/features/<id>.ts`, exporting `handlers`; they're merged into the rest, using the shared helpers in `demo/fixtures/plumbing.ts`. Its scenarios read `scenario` from `demo/fixtures/world.ts`, start with the feature's id (`?scenario=<id>-<state>`) and are declared in the file's `scenarios` export, so two features can't claim the same one and flows can check theirs exist. `src/test/demo.test.ts` fails when a backend command has no mock, or two fixtures answer the same command or claim the same scenario, so add one alongside any new command in `src/lib/api.ts`. [testing.md](testing.md#demo-switches-and-scenarios) lists the demo's other URL switches (`?flags=`, `?policy=`, `?now=`, `?ipclog=1`).

## Sharing and Markdown

`site:build` also writes, for every page:

- A 1200x630 share card at `og/<page>.png`, drawn by `website/scripts/og.mjs` with the page's headline, description and first screenshot (the landing, introduction, compatibility, shortcuts and release notes pages have their own layouts). The page's `og:title` comes from a `share` line in its front matter, falling back to its title. Cards are cached in `node_modules/.cache/quayside-og` by their HTML, so a rebuild only redraws the ones that changed; delete that folder to force a full redraw.
- OpenGraph, Twitter and JSON-LD metadata (`website/src/entry-server.tsx`).
- A Markdown copy of each docs page at `docs/<page>.md`, plus `llms.txt` and `llms-full.txt` at the root, from `website/scripts/markdown-export.mjs`. The Copy page menu on each doc uses these.

To check cards locally, build with `SITE_URL=http://localhost:4322/quayside/`, run `pnpm site:preview`, and open a page in an OpenGraph previewer.

## Analytics

When `GA_MEASUREMENT_ID` is set, `site:build` adds the Google Analytics tag (`website/scripts/analytics.mjs`) to every page. The Pages workflow reads it from the `GA_MEASUREMENT_ID` repository variable; without it, the site builds with no tag. The tag doesn't load in browsers that send Do Not Track or Global Privacy Control. Keep the [privacy page](../website/content/docs/privacy.md) in step with what it collects.

## Search

Ctrl+K or / opens search. The index (`website/src/search-index.ts`) is built from every doc's sections, the compatibility matrix, the shortcuts and the landing features, and loads the first time search opens. New Markdown pages are indexed automatically.

## Writing a page

Docs are Markdown in `website/content/docs/`, with a `title`, `description` and `share` headline in the front matter. Links to docs pages that aren't written yet render as plain text until the page exists. Add the slug to `website/src/nav.ts` to put it in the sidebar; pages without a file are left out. Each of these goes on its own line:

- `::shot <id> | caption` shows a screenshot from `website/shots.json`, in the reader's theme, click to zoom.
- `::engines <workflow>` shows that workflow's support on each engine, from `docs/compatibility.md`. The build fails if nothing matches.
- `::diagram <id> | caption` draws a diagram from `website/src/diagrams.mjs` as inline SVG in the site's colors, in both themes. Each diagram is placed by hand on a grid of nodes, groups and edges (`website/src/diagram.mjs` documents the spec), and its `alt` text is what screen readers hear and what the Markdown copy prints above a Mermaid version of it. `website/scripts/diagrams.test.mjs` fails when a label doesn't fit its box. With `pnpm site:dev` running, `node e2e/diagram-shots.mjs` screenshots every diagram in both themes into `website/dist/diagram-shots`, and `node e2e/diagram-a11y.mjs` runs axe on each of them. On the page, each diagram has **Enlarge**, which opens it in a larger view (so does clicking it), and **Share**, which downloads it as SVG or PNG in the reader's theme, copies it as an image or copies a link to it (`#diagram-<id>`). `website/src/components/Diagrams.tsx` adds both, and `website/src/diagram-export.ts` writes the files.
- `::palettes` shows the Containers page in every palette as a grid in the reader's theme, and the lightbox steps through them. `website/src/palettes.mjs` lists the palettes and `website/shots/palettes.json` captures them with `"prefs": { "palette": "<id>" }`, which `pnpm site:shots` saves into the app's preferences before capturing. `website/scripts/palettes.test.mjs` fails when the app gains a palette the list doesn't have.
- `> [!NOTE]`, `> [!TIP]` and `> [!WARNING]` make callouts.

A path through the UI written as bold names, such as `**Extensions** > **Marketplace**`, becomes a link that opens Quayside on that page when the whole path is a key in `website/src/app-links.mjs`. The link is `quayside://open/extensions?tab=marketplace`, with a small icon after it, and clicking it shows a popover with a download link in case Quayside isn't installed. Paths in headings, links and code stay plain, and so do paths that aren't in the table, such as Windows' own **Settings** > **Apps**. To link a new path, add it to the table with a top-level page and at most one `tab`, `section` or `registry`; that's all the app opens (`src/lib/links.ts` and `src-tauri/src/links.rs`), since any web page can send it a link. `website/scripts/app-links.test.mjs` checks every route in the table, and the `docs-links-*` flows in `e2e/flows/w5-docs-polish.mjs` open each one in the demo and check that it lands on its page, tab or Settings section.

The Contributors page is built from GitHub by `website/scripts/contributors.mjs`. It counts the issues and pull requests each person opened, and ranks both rosters by total count, then pull request count, then handle or name. AI and automation credits count each issue or pull request once per tool: bot authorship, a disclosure in the description such as "written with help from Claude", or a `Co-authored-by` trailer on the pull request's commits. Mentions of a tool as a product feature don't count. Add a tool to `TOOLS` in that file to credit it.

The website workflow rebuilds when someone outside the project opens an issue, on pushes to main and daily, so new pull requests from forks show up within a day. Issues from the owner, members and collaborators don't start a rebuild; the next push or the daily run counts them. Pushes rebuild only when something the site reads changes: the app's UI (not its tests), the demo, the site, `docs/compatibility.md`, `docs/images/`, the changelog, the version and the lockfile. The build only reads from GitHub with the workflow's read-only token. When GitHub can't be reached it uses `website/contributors.json` and logs a warning; run `node website/scripts/contributors.mjs` to refresh that snapshot.

Prose follows `.github/skills/writing-whip/SKILL.md`. `site:build` runs `website/scripts/lint-prose.mjs` and fails on the mechanical tropes: dashes as pauses, smart quotes, filler phrases, bold-first bullets, title case and Wh-word headings.

## Writing a blog post

Posts are Markdown in `website/content/blog/`, one file per post, and the file name is the slug (`/blog/<slug>`). The index at `/blog` features the newest post and lists the rest by date. Front matter:

| Key | What it's for |
|---|---|
| `title`, `description` | The post's heading, lede, card text and metadata |
| `date` | `YYYY-MM-DD`; posts sort newest first |
| `author` | A name in `authors` in `website/src/blog.ts`, which holds the avatar, bio and links for the byline and author card |
| `tags` | Comma-separated topics |
| `cover` | A shot id from `website/shots.json`, shown at the top of the post, on its index card and on its share card |
| `share` | The share card headline, falling back to the title |

Posts use the same directives and prose rules as docs pages. `site:build` prerenders each post, draws its share card at `og/blog-<slug>.png`, adds it to search and writes `blog/rss.xml`.
