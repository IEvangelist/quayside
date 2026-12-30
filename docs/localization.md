# Localization

Quayside's interface is written in English, and its messages go through a catalog that machine translation fills in for the Preview languages: Deutsch, Español, Français, 日本語, Português (Brasil) and 中文（简体）. People pick one in Settings > Appearance > Language ([docs](../website/content/docs/settings.md#language)). This page is for contributors: writing messages, the catalog, the translation workflow, correcting a translation, the pseudo-locale and the ratchet that keeps untranslated text from growing.

## Writing a message

A message is written in English where it's shown, with an id:

```tsx
import { T, useT } from "../lib/i18n";

const t = useT();
t("settings.appearance.language.label", "Language");
t("settings.appearance.theme.hint", "System follows your {{os}} light or dark setting.", { os: osName });
```

- In a component, take `t` from `useT()`, so the component renders again when the language changes. `t` imported from `src/lib/i18n.tsx` works anywhere else, such as a toast's text built outside React.
- Code outside React calls `t` when it runs, never while its module loads, or the text stays in the language the window had then. A table of labels keeps its shape with getters (`{ id: "pinkink", get label() { return t("preferences.accent.pinkink", "Pink Ink"); } }`), and an exported value that holds text is an `export let` that `onLanguageChange` sets again, as `credentialStore` in `src/lib/platform.ts` is. A component that shows text from such a helper takes `useT()` itself, so it renders again, and puts `t` in the dependencies of a `useMemo` that keeps the text.
- An id is dotted lowerCamelCase words that say where the text is: `settings.appearance.language.label`. Keep the id when the English changes; the workflow translates the new English. Give text a new id only when it means something else.
- `{{name}}` takes a value. A number is formatted for the language (`1,234`, or `1.234` in German); pass a string, such as a port, to keep its digits as they are.
- Write whole sentences. A sentence put together from pieces can't be translated, because other languages order the pieces differently.
- A shared component that says something about a list takes the whole message from its caller: NoResults' `fact`, and ListStates' `loading`, `failed` and `fact`. A word such as `what="images"` only picks NoResults' quip.
- Code doesn't change or compare text people read. A word that goes mid-sentence gets its own form for it, as `triggerText(trigger, true)` and `whenWords(when, true)` have, instead of `toLowerCase()`. Look things up by an id or a status: a job by the subject `runTask` gave it (`runningOn` in `src/lib/apps.ts`), an image's signature by its verdict.
- A value that people read has to go through `t()` too; the ratchet counts a literal passed as a value.
- Text that comes from Rust stays in English: an engine's errors, insights, desktop notifications and MCP confirmations. Translating it would take ids and values across the IPC boundary. Pass it into a message as a value, and don't wrap it in `t()`.

Plural and select messages are objects with an `other` form:

```tsx
t("images.count", { one: "{{count}} image", other: "{{count}} images" }, { count });
t("settings.appearance.language.coverage", { "=0": "Not translated yet", other: "{{percent}} translated" }, { count, percent });
t("settings.appearance.theme.hint", { windows: "…including high contrast.", other: "…light or dark setting." }, { select: platform, os: osName });
```

`count` picks a plural form by the language's own rules (`Intl.PluralRules`), after an exact `=n` form if there is one. A language's file has the forms English has; when its rules ask for one it lacks, such as French's `many` for a round million, `t()` uses `other`. `select` picks the form with that name, or `other`.

Text with a link or other markup inside it is `<T>`. `{{#name}}…{{/name}}` hands the text between to a function in `values`, and `{{name}}` takes a node:

```tsx
<T id="labs.hint" message="Turn it on in {{#labs}}Labs{{/labs}}." values={{ labs: (text) => <Link href="/settings?section=labs">{text}</Link> }} />
```

When a Preview language's file doesn't have a `<T>` message yet, `<T>` shows the English with each run of it in a `<span lang="en">`, so screen readers pronounce it as English (WCAG 3.1.2). Values and sections stay where they'd be in English, so a flex row keeps its items, but a rule such as `.row > span + span` can match those spans: give a `<T>` inside such a row a wrapper of its own. `t()` returns a string, so English it falls back to isn't marked. The page's `lang` stays `en` until a language's file has translations.

Dates and numbers follow the language through the helpers in `src/lib/format.ts`: `formatDate`, `formatDateTime`, `formatTime` and `formatRelative` take Unix seconds, and `formatCount`, `formatCompact` ("1.2M"), `formatBytes` and `formatPercent` take numbers. `formatLocale()` in `src/lib/locale.ts` gives the locale for any other `Intl` formatter. English keeps the system's formats; another language takes the system's region when the system has that language (`de-AT`), and its own defaults otherwise. `pnpm test` fails on a formatter left to the system's language, such as `toLocaleString()` with no locale or `new Intl.NumberFormat(undefined, …)` (`src/test/formatLanguage.test.ts`).

A list inside a sentence goes through `formatList` in `src/lib/lists.ts`, which joins it the way the window's language does: "web, api and worker" in English, "web, api und worker" in German and "web、api、worker" in Japanese. `formatList(names, "or")` joins with "or", `formatList(names, "and", 3)` names three and counts the rest ("web, api, worker and 2 more"), and `formatListParts` puts elements such as links between the language's words. A list follows the language rather than the system's region, and English is written without a comma before "and". `extract` and `pnpm test` refuse a message that only joins placeholders, such as `{{rest}} and {{last}}` or `{{names}} and {{count}} more`, since English's "and" and commas would show in every language.

## The catalog

`node scripts/i18n.mjs extract` (or `pnpm i18n extract`) collects every message from `src/` into `src/locales/strings.en.json`, nested by id, with tabs as the workflow writes the other languages. Don't edit it by hand. `pnpm test` fails when it's out of date, when two places give one id different English, and when a message isn't a literal it can read. `pnpm i18n check` runs the same checks on their own. When you remove a message, or change its placeholders or its plural forms, `extract` also takes its translations out of the other languages' files, so they're translated again; commit those files with yours.

English is never loaded at runtime: it's in the code. Each Preview language's file, `src/locales/strings.<code>.json`, is a chunk of its own that loads when someone picks it. The codes are Azure AI Translator's: `pt` is Portuguese (Brazil).

A production build swaps each id for a key of one to three characters, in the code and in each language's chunk, so ids cost almost nothing in the app however descriptive they are. The dev server and the tests keep the ids, and so does every file in the repository.

## Machine translation

`.github/workflows/translate.yml` runs [IEvangelist/resource-translator](https://ievangelist.github.io/resource-translator/) whenever `strings.en.json` changes on main, and from **Actions** > **Translate** > **Run workflow**. Azure AI Translator translates the new and changed messages into each Preview language, and the workflow opens a pull request from the `machine-translation` branch, labeled `localization`, then starts CI on it, since a pull request opened with the workflow's own token starts none. `.github/resource-translator.yml` lists the languages, the files and the product names that stay as they are (Quayside, Docker, Podman, Compose, Kubernetes, Aspire, WSL and others): each is swapped for a placeholder before the text goes to the translator and put back after, and the glossary writes them as listed. Add a product name there when one appears in the interface.

The workflow needs three repository secrets, and until they're set every run skips with a notice that names them:

1. In the Azure portal, create a **Translator** resource. The free F0 tier translates 2 million characters a month ([pricing](https://azure.microsoft.com/pricing/details/translator/)). The catalog holds about 360,000 characters of English, so all six languages come to about 2.2 million, a little over a month of F0. A run sends only new and changed messages, which fits F0; translating every message again (see below) needs the S1 tier, or two months of F0.
2. From its **Keys and Endpoint** page, add these under the repository's **Settings** > **Secrets and variables** > **Actions**:
   - `AZURE_TRANSLATOR_SUBSCRIPTION_KEY`: either key.
   - `AZURE_TRANSLATOR_ENDPOINT`: the text translation endpoint, `https://api.cognitive.microsofttranslator.com/` for most resources.
   - `AZURE_TRANSLATOR_REGION`: the resource's location, such as `eastus`.
3. Run **Translate** by hand once. The committed state already covers GitHub Copilot's translations, so it translates only the messages added after them.

Each run commits `.github/resource-translator-state.json` with the translations. It holds a hash of each message's English and of its translation, so the next run translates only what's new or changed and leaves the rest alone.

The state also records the settings in `.github/resource-translator.yml`: the product names it protects, its glossary and its languages. Change any of them and the next run translates every message again, replacing earlier translations and corrections. After such a change, run **Translate** with **snapshot** checked. It records the files as they are, calls no translator, needs no secrets, and opens a pull request with the state.

## The first translations

GitHub Copilot wrote the first translations while the interface moved into the catalog, before the translator's secrets existed, and a snapshot recorded them, so Azure AI Translator translates only the messages that are new or changed after them. To translate a language's missing messages the same way:

1. `node scripts/i18n.mjs pending <code> > pending.json` writes the messages `strings.<code>.json` lacks, as `{ id: English }`.
2. Translate each value. Keep every `{{placeholder}}` and `{{#section}}…{{/section}}`, keep the names of plural and select forms (a plural message may add a form its language needs, such as `few`), and use the terms and voice below.
3. `node scripts/i18n.mjs fill <code> translated.json` puts them into the language's file in English's order, and leaves out and lists any with a problem.
4. Run **Translate** with **snapshot** checked, so the next machine translation keeps them.

## Terms and voice

The interface uses one word for each of these everywhere, and a correction should too:

| English | Deutsch | Español | Français | 日本語 | Português (Brasil) | 中文（简体） |
|---|---|---|---|---|---|---|
| container | Container | contenedor | conteneur | コンテナー | contêiner | 容器 |
| image | Image | imagen | image | イメージ | imagem | 镜像 |
| volume | Volume | volumen | volume | ボリューム | volume | 卷 |
| network | Netzwerk | red | réseau | ネットワーク | rede | 网络 |
| engine | Engine | motor | moteur | エンジン | mecanismo | 引擎 |
| app | App | aplicación | application | アプリ | aplicativo | 应用 |
| service | Dienst | servicio | service | サービス | serviço | 服务 |
| registry | Registry | registro | registre | レジストリ | registro | 注册表 |
| sandbox | Sandbox | espacio aislado | bac à sable | サンドボックス | área restrita | 沙盒 |
| port | Port | puerto | port | ポート | porta | 端口 |
| logs | Protokolle | registros | journaux | ログ | logs | 日志 |
| pull, push | Pullen, Pushen | extraer, insertar | tirer, envoyer | プル、プッシュ | efetuar pull, efetuar push | 拉取、推送 |
| Settings | Einstellungen | Configuración | Paramètres | 設定 | Configurações | 设置 |
| Turn On, Turn Off | Aktivieren, Deaktivieren | Activar, Desactivar | Activer, Désactiver | オンにする、オフにする | Ativar, Desativar | 打开、关闭 |

Product names stay as written, and so does **Labs**. Each language follows its own capitalization rather than English's title case, and addresses people as Microsoft's interfaces in that language do: Sie in German, tú in Spanish, vous in French, você in Portuguese, polite です/ます in Japanese and 你 in Chinese. Japanese and Chinese put a half-width space between their own script and Latin words or numbers.

## Correcting a translation

Edit the message in its language's file and open a pull request. Keep every `{{placeholder}}` and `{{#section}}…{{/section}}` the English has; `pnpm test` checks them against English. The workflow keeps your wording on later runs, because the translation no longer matches the hash it recorded. When the English for that message changes, the message is translated again and your correction is replaced, so check the next machine-translation pull request for it.

## Adding a language

1. Add Azure's code to `toLocales` in `.github/resource-translator.yml`.
2. Add the language to `LANGUAGES` in `src/lib/i18n.tsx`: its id (a BCP 47 tag), its name in itself, in English, its file code and React Aria's locale for it.
3. Add React Aria's locale to `LAZY_ARIA_LOCALES` in `scripts/vite-i18n.mjs` and to `LOADERS` in `src/lib/ariaStrings.ts`.
4. Add an empty `src/locales/strings.<code>.json` (`{}`), and the id to the `language` choice in `src-tauri/src/org/it.rs` and to the table in [managed settings](../website/content/docs/managed-settings.md#settings-a-policy-can-set). Then regenerate the policy templates (`QUAYSIDE_GOLDEN=update cargo test --lib org::it` from `src-tauri/`).
5. Run **Translate** by hand.

## React Aria's strings

React Aria's components carry strings of their own, such as a popover's Dismiss button for screen readers. `scripts/vite-i18n.mjs` builds each Preview language's into a chunk that loads with the language's catalog, and points React Aria's tables for those languages at objects that hold English until then. `@react-aria/optimize-locales-plugin` leaves React Aria's other languages out of the build, and `scripts/check-bundle.mjs` fails when one gets in, or when a Preview language's strings load at startup.

## The pseudo-locale

**Pseudo-locale**, listed with the Preview languages, shows every message from the catalog with its letters accented and about a third more text, in brackets: `[Šéţţîñĝš ŏñ]`. Translations run longer than English, and the brackets show where the start or the end of a label is cut off. Text that reads plainly hasn't gone through the catalog yet. The accessibility audit's `pseudo` mode (`pnpm a11y:demo --modes pseudo`) checks every route in it at the smallest window, 960x640 in compact density, and CI runs it in jobs of its own. A route's steps name controls in English; in this mode a name, or the text in a selector's `:has-text("…")`, also matches its accented form (`e2e/lib/pseudoName.mjs`), so moving a label into the catalog doesn't break the steps that click it.

## The ratchet

`src/locales/untranslated.json` counts, for each source file, the text people read that doesn't go through the catalog: JSX text, text attributes (`title`, `aria-label`, `placeholder` and any prop ending in `Label` or `Text`) and string literals that read as words. Literals in code attributes (`className`, `value` and the like) don't count, though JSX inside one does, as with the button an `action` prop shows. `pnpm test` fails when a file has more than its count there, and when a file the baseline doesn't have, such as a new one, has any: new code puts its text through the catalog from the start, and `ratchet --update` won't write such a file into the baseline.

```powershell
node scripts/i18n.mjs ratchet                    # each file against the baseline
node scripts/i18n.mjs ratchet --list src/pages/Containers.tsx   # what it counts, with line numbers
node scripts/i18n.mjs ratchet --update           # write the counts as the new baseline
```

After moving text into the catalog, run `--update` so the lower counts become the baseline. Text that isn't for people to read, such as a key name or a fixed command, can be marked: a comment with `i18n-ignore` covers its own line and the next, `i18n-ignore-start` and `i18n-ignore-end` cover the lines between them, and `i18n-ignore-file` covers the file.

Performance and the startup budget are in [performance.md](performance.md#languages).
