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

## As built

- The Preview languages are German, Spanish, French, Japanese, Portuguese (Brazil) and Chinese (Simplified): Azure's `de`, `es`, `fr`, `ja`, `pt` and `zh-Hans`, which name the files, and `pt-BR` and `zh-Hans` as the setting's values. `LANGUAGES` in `src/lib/i18n.tsx` lists them.
- A message is `t(id, english, values)` or `<T id message values />` where it's shown; `scripts/i18n.mjs extract` writes `strings.en.json` from them, nested by id with tabs as resource-translator writes the other files. English is never loaded: it's the code. Placeholders are `{{name}}`, which the action protects; `{{#name}}…{{/name}}` around a link's text is protected by `customPlaceholderPatterns`, with the product names. Plural forms are objects keyed by `Intl.PluralRules` category (and `=n`), and `t()` uses `other` when a language's file lacks the category its rules pick.
- The Preview languages' files ship empty (`{}`): the workflow's first run, with no state manifest, translates every message.
- React Aria: `scripts/vite-i18n.mjs` points each of React Aria's string tables for the six languages' locales at a slot holding English, which the language's chunk fills when it's picked; `@react-aria/optimize-locales-plugin` still drops the other 27, and `scripts/check-bundle.mjs` fails if one gets in or a Preview language's strings load at startup. React Aria gets the format locale with the language as a private-use subtag (`de-DE-x-ui-de`), so its components render their strings again when only the language changes.
- The pseudo-locale is listed with the Preview languages, so it needs the flag too. The audit's `pseudo` mode is `narrow` (960x640, compact) with the language set to it, as its own CI job.
- The ratchet keeps a count per file in `src/locales/untranslated.json` and fails only on a file whose count rose, so a branch that adds a file isn't failed by it; `--update` writes the baseline.
- Shots `settings-language` and `settings-language-pseudo`. The `language` preference can be set or locked by policy.
