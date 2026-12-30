import type { HighlighterCore } from "shiki/core";

/**
 * Syntax highlighting for previews. Shiki's JavaScript regex engine keeps it free of WebAssembly
 * (the app's content policy doesn't allow it), and grammars load on first use.
 */
let highlighter: Promise<HighlighterCore> | null = null;
const loaded = new Set<string>();

const grammars: Record<string, () => Promise<unknown>> = {
  javascript: () => import("@shikijs/langs/javascript"),
  jsx: () => import("@shikijs/langs/jsx"),
  typescript: () => import("@shikijs/langs/typescript"),
  tsx: () => import("@shikijs/langs/tsx"),
  python: () => import("@shikijs/langs/python"),
  ruby: () => import("@shikijs/langs/ruby"),
  go: () => import("@shikijs/langs/go"),
  rust: () => import("@shikijs/langs/rust"),
  java: () => import("@shikijs/langs/java"),
  kotlin: () => import("@shikijs/langs/kotlin"),
  csharp: () => import("@shikijs/langs/csharp"),
  fsharp: () => import("@shikijs/langs/fsharp"),
  vb: () => import("@shikijs/langs/vb"),
  c: () => import("@shikijs/langs/c"),
  cpp: () => import("@shikijs/langs/cpp"),
  php: () => import("@shikijs/langs/php"),
  lua: () => import("@shikijs/langs/lua"),
  perl: () => import("@shikijs/langs/perl"),
  swift: () => import("@shikijs/langs/swift"),
  dart: () => import("@shikijs/langs/dart"),
  scala: () => import("@shikijs/langs/scala"),
  sql: () => import("@shikijs/langs/sql"),
  html: () => import("@shikijs/langs/html"),
  css: () => import("@shikijs/langs/css"),
  scss: () => import("@shikijs/langs/scss"),
  less: () => import("@shikijs/langs/less"),
  vue: () => import("@shikijs/langs/vue"),
  svelte: () => import("@shikijs/langs/svelte"),
  graphql: () => import("@shikijs/langs/graphql"),
  proto: () => import("@shikijs/langs/proto"),
  shellscript: () => import("@shikijs/langs/shellscript"),
  powershell: () => import("@shikijs/langs/powershell"),
  bat: () => import("@shikijs/langs/bat"),
  json: () => import("@shikijs/langs/json"),
  jsonc: () => import("@shikijs/langs/jsonc"),
  json5: () => import("@shikijs/langs/json5"),
  yaml: () => import("@shikijs/langs/yaml"),
  toml: () => import("@shikijs/langs/toml"),
  ini: () => import("@shikijs/langs/ini"),
  dotenv: () => import("@shikijs/langs/dotenv"),
  properties: () => import("@shikijs/langs/properties"),
  xml: () => import("@shikijs/langs/xml"),
  csv: () => import("@shikijs/langs/csv"),
  tsv: () => import("@shikijs/langs/tsv"),
  markdown: () => import("@shikijs/langs/markdown"),
  log: () => import("@shikijs/langs/log"),
  rst: () => import("@shikijs/langs/rst"),
  docker: () => import("@shikijs/langs/docker"),
  nginx: () => import("@shikijs/langs/nginx"),
  make: () => import("@shikijs/langs/make"),
  ignore: () => import("@shikijs/langs/codeowners"),
};

function getHighlighter() {
  highlighter ??= (async () => {
    const [{ createHighlighterCore }, { createJavaScriptRegexEngine }, light, dark] = await Promise.all([
      import("shiki/core"),
      import("shiki/engine/javascript"),
      import("@shikijs/themes/github-light-default"),
      import("@shikijs/themes/github-dark-default"),
    ]);
    // GitHub Light's comment gray (#6E7781) falls under 4.5:1 on Quayside's tinted surfaces; the
    // gray GitHub moved to since (#59636E) passes on all of them.
    const lightTheme = JSON.parse(JSON.stringify(light.default).replace(/#6e7781/gi, "#59636e")) as typeof light.default; // token-exempt: a Shiki theme's own colors
    return createHighlighterCore({ themes: [lightTheme, dark.default], langs: [], engine: createJavaScriptRegexEngine({ forgiving: true }) });
  })();
  return highlighter;
}

export function canHighlight(lang: string | undefined): lang is string {
  return !!lang && lang in grammars;
}

/**
 * HTML for highlighted code. Both themes are emitted as CSS variables so the preview follows the
 * app's light/dark switch without re-highlighting.
 */
export async function highlight(code: string, lang: string): Promise<string> {
  const h = await getHighlighter();
  if (!loaded.has(lang)) {
    const grammar = (await grammars[lang]()) as { default: Parameters<HighlighterCore["loadLanguage"]>[0] };
    await h.loadLanguage(grammar.default);
    loaded.add(lang);
  }
  return h.codeToHtml(code, {
    lang,
    themes: { light: "github-light-default", dark: "github-dark-default" },
    defaultColor: false,
    // The box that scrolls the code takes focus, not Shiki's `pre`, whose ring that box would cut off.
    tabindex: false,
    // GitHub's light comment gray is too faint on Quayside's code background; the token meets WCAG AA.
    colorReplacements: { "github-light-default": { "#6e7781": "var(--code-comment-light)" } }, // token-exempt: the key is the theme's color being replaced
  });
}
