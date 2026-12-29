# Localization infrastructure

Backlog id `w3-i18n-infra`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `preview-languages` |
| Depends on | [w0-flags-policy](w0-flags-policy.md), [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | i18n, settings |

- A small `t()` and `<T>`, with plural and select through `Intl.PluralRules` and no large dependency. Catalogs are `src/locales/strings.<lang>.json`, loaded lazily; English messages are extracted from source with stable ids.
- Machine translation runs in CI with [IEvangelist/resource-translator](https://github.com/IEvangelist/resource-translator): `.github/workflows/translate.yml` translates new and changed English strings into the Preview languages and opens a pull request. It needs Azure AI Translator's key, endpoint and region as repository secrets, and skips with a notice until they're set.
- React Aria's strings for the chosen language load as lazy chunks (adjusting `@react-aria/optimize-locales-plugin`), and dates and numbers use `Intl` with that locale.
- Settings > Appearance > Language: System or English, plus the Preview languages while the flag is on.
- A pseudo-locale (accented and about 35% longer) and a `pseudo` mode in `a11y-demo.mjs` (narrow window) catch truncation.
- A ratchet test: the count of untranslated literal strings in `src/` can only go down.
- Tests: plural rules, loading, the ratchet. Performance: the runtime adds under 10 KB of startup JavaScript; English is bundled and other languages load lazily. Docs: `settings.md`; a contributor guide, `docs/localization.md`. Shots `settings-language`. CHANGELOG.
