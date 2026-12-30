# The website in the Preview languages

Backlog id `website-i18n`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None (the site's language list) |
| Depends on | [w5-i18n-sweep](w5-i18n-sweep.md), whose catalog the app's languages use |
| Touches | `website/` (routes, the build, search, the sitemap), `website/content/` |

Why: the app speaks six Preview languages, but its website, 53 docs pages and the blog, is English only. People who pick Deutsch in Quayside land on English docs.

## What it does

- Each docs page and the landing page in Deutsch, Español, Français, 日本語, Português (Brasil) and 中文（简体）, under `/<code>/docs/…`, with a language list in the header and `hreflang` links in each page's head and the sitemap.
- Search per language.
- Screenshots stay English: they show the app in English, and the page says so once.
- A translated page records the hash of the English it came from. When the English changes, the page shows a note that it was translated from an earlier version and links the English, until it's translated again.
- The blog stays English.

## How it's translated

Markdown isn't a format resource-translator reads, so the site gets its own step: a script lists the pages whose English changed since their translation, and AI translates them with the terms and voice in [localization.md](../localization.md#terms-and-voice), keeping code, commands, `::shot` and `::diagram` lines, links and anchors. The prose lint runs on English only.

## Checks

- The build fails on a translated page with a broken link or anchor, or one whose English is gone.
- A flow per language: the header's language list, a docs page, search, and the stale-page note.
- Performance: each language's pages build in under a third of the English build's time, and a page's size grows by the `hreflang` links only.
