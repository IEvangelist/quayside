# Every string through the catalog

Backlog id `w5-i18n-sweep`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `preview-languages` (shipped) |
| Depends on | [w3-i18n-infra](w3-i18n-infra.md) and every item with UI |
| Touches | every file under `src/` with text people read |

Why: [Localization infrastructure](w3-i18n-infra.md) landed `t()`, `<T>`, the catalog, the pseudo-locale and the ratchet, and moved 72 messages (Settings > Appearance and the Settings frame). The ratchet counted 11,356 messages left in 349 files when it landed. Until they're in the catalog, a Preview language shows mostly English.

## Shards

The sweep runs as seven sessions side by side, each owning its own files, so it doesn't take one session days. Counts are from the baseline when the infrastructure landed; items that land later add to them.

| Shard | Files | Messages then |
|---|---|---|
| `w5-i18n-pages-1` | `src/pages/` files starting A to E | 1,757 |
| `w5-i18n-pages-2` | `src/pages/` files starting F to Z | 1,725 |
| `w5-i18n-components-1` | `src/components/*.tsx` starting A to E | 1,315 |
| `w5-i18n-components-2` | `src/components/*.tsx` starting F to O | 1,843 |
| `w5-i18n-components-3` | `src/components/*.tsx` starting P to Z | 1,602 |
| `w5-i18n-components-4` | `src/components/*/` (every subfolder), `src/settings/`, and `src/*.tsx` (`App.tsx`, `main.tsx`) | 1,452 |
| `w5-i18n-lib` | `src/lib/` | 1,662 |

A shard changes only its own files, plus the generated `src/locales/strings.en.json` and `src/locales/untranslated.json`, plus layout fixes the pseudo-locale calls for (in `src/app.css` and the like, kept to the rules its own components use). When text a shard moves comes from a helper in another shard's file, the shard that owns the file moves it.

The shards start while the last feature items are still open. A shard leaves alone any of its files that an open branch changes: `git diff --name-only origin/main...<branch> -- src/` for each `origin/ievangelist-feat-*` branch ahead of main, checked when it starts and again before it reports. Those files go to `w5-i18n-mopup`, a last small shard once every feature has landed.

## Writing the messages

[docs/localization.md](../localization.md) is the guide. In short:

- In a component, `const t = useT()`; the plain `t` import only outside React.
- Ids are dotted lowerCamelCase by place: `containers.list.empty.title`, `images.detail.layers.title`. A shard uses the top-level words of its own pages and components, so two shards never write the same id.
- Whole sentences with `{{values}}`, never sentences put together from pieces. Plurals with `count`, choices with `select`, markup with `<T>` and `{{#section}}`.
- Numbers and dates through `src/lib/format.ts` and `formatLocale()`.
- Everything people read counts: JSX text, `aria-label`, `title`, `placeholder`, props ending in `Label` or `Text`, toasts, notifications, confirmation dialogs, empty states, menu items, table headers and the command palette's entries.
- Not for people to read (keys, CSS classes, fixed commands such as `docker compose up`, product names alone): an `i18n-ignore` comment. Product names inside a sentence stay in the sentence; `.github/resource-translator.yml` keeps them as they are, so add any the interface uses that it doesn't list.
- The English doesn't change. A message whose wording is wrong is fixed in a separate commit, with the flows that read it.

Text that comes from Rust (engine errors, insights, notification bodies, MCP confirmations) stays English in this item: it would need ids and values across the IPC boundary. The shards don't wrap it. Note it in docs/localization.md as a known limit, and in the settings docs' Language section.

## Each shard's checks

- `node scripts/i18n.mjs ratchet --list <file>` shows 0 for each of its files, apart from what's marked `i18n-ignore`; then `extract` and `ratchet --update`, committed with the change.
- `pnpm test` (the catalog check and the ratchet), `pnpm build`, the demo's `tsc`.
- The flows for its pages, unchanged, since English is unchanged.
- `pnpm a11y:demo --modes pseudo --only <its routes>`: no label cut off and nothing spilling out at 960x640, in the pseudo-locale. Fix what the longer text breaks.
- Switching the language on its pages: every message changes without a reload (a component that shows text from a helper takes `useT()` itself, so it renders again).
- Startup JavaScript stays under 900 KB. A production build swaps each id for a short key (docs/localization.md), so a message in startup code adds about 8 bytes; the 934 messages there when the sweep was planned come to about 7 KB. If a shard adds more than 4 KB at startup, say so with numbers; check-bundle fails over the budget.

## After the last shard

- `w5-i18n-mopup` moves the text in the files the shards left for open branches.
- The ratchet's total is 0. Make it strict: a file not in the baseline fails when it has any untranslated text, so new files can't add any. `docs/localization.md` says so.
- Count the catalog's characters and multiply by the six languages. Azure Translator's free F0 tier translates 2 million characters a month; if the first full run needs more, docs/localization.md says to use the S1 tier for it or let it run over two months, and the human steps in the final report say which.
- The machine translation itself runs when the three Azure Translator secrets exist: it isn't part of this item. Until then the Preview languages show English, and the pseudo-locale proves every message goes through the catalog.

## Docs

- [docs/localization.md](../localization.md): the known limit for Rust text, the strict ratchet, the translator tier.
- [settings.md](../../website/content/docs/settings.md#language): what a Preview language covers.
- `CHANGELOG.md` under Unreleased, one entry for the sweep. No new screenshots.
