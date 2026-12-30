/**
 * Quayside in other languages (docs/localization.md). A message is written in English where it's
 * shown, with an id that stays the same when the English changes:
 *
 *   t("settings.appearance.language.label", "Language")
 *   t("settings.sections.count", { one: "{{count}} section", other: "{{count}} sections" }, { count })
 *   <T id="settings.appearance.language.off" message="Turn on {{#labs}}Preview languages{{/labs}} in Labs." values={{ labs: (text) => <a href="#/settings?section=labs">{text}</a> }} />
 *
 * `pnpm i18n extract` collects every message into src/locales/strings.en.json, the translation
 * workflow translates that file into each Preview language, and the window loads a language's file
 * only when someone picks it. English is never loaded: it's already in the code.
 */
import { createElement, Fragment, useSyncExternalStore, type ReactNode } from "react";
import { formatLocale, setFormatLocale, systemLocales } from "./locale";
import { isRecord } from "./storage";

// ───────────── Languages ─────────────

export type LanguageId = "en" | "de" | "es" | "fr" | "ja" | "pt-BR" | "zh-Hans";
/** What the Language setting holds: the system's language, one language, or the pseudo-locale. */
export type LanguageChoice = "system" | LanguageId | "pseudo";
/** What the window shows. */
export type UiLanguage = LanguageId | "pseudo";

export interface Language {
  id: LanguageId;
  /** In itself, as the language list shows it. */
  name: string;
  /** In English, for search. */
  english: string;
  /** Its catalog, src/locales/strings.<file>.json, named with Azure Translator's code. */
  file: string;
  /** The locale of React Aria's strings for it. */
  aria: string;
  /** Machine-translated: listed only while Preview languages is on in Labs. */
  preview: boolean;
}

// Names, not text: each language in itself, and in English as a fallback for Intl.DisplayNames.
// i18n-ignore-start
export const LANGUAGES: readonly Language[] = [
  { id: "en", name: "English", english: "English", file: "en", aria: "en-US", preview: false },
  { id: "de", name: "Deutsch", english: "German", file: "de", aria: "de-DE", preview: true },
  { id: "es", name: "Español", english: "Spanish", file: "es", aria: "es-ES", preview: true },
  { id: "fr", name: "Français", english: "French", file: "fr", aria: "fr-FR", preview: true },
  { id: "ja", name: "日本語", english: "Japanese", file: "ja", aria: "ja-JP", preview: true },
  { id: "pt-BR", name: "Português (Brasil)", english: "Portuguese (Brazil)", file: "pt", aria: "pt-BR", preview: true },
  { id: "zh-Hans", name: "中文（简体）", english: "Chinese (Simplified)", file: "zh-Hans", aria: "zh-CN", preview: true },
];
// i18n-ignore-end

/** Every value the Language setting takes. */
export const LANGUAGE_CHOICES: readonly LanguageChoice[] = ["system", ...LANGUAGES.map((l) => l.id), "pseudo"];

/** The pseudo-locale's tag: English, accented and longer. */
export const PSEUDO_TAG = "en-XA";

export const languageInfo = (id: UiLanguage): Language | undefined => LANGUAGES.find((l) => l.id === id);

/** A language and its script, so pt-PT matches pt-BR but zh-TW doesn't match zh-Hans. */
function family(tag: string): string | null {
  try {
    const locale = new Intl.Locale(tag).maximize();
    return `${locale.language}-${locale.script ?? ""}`;
  } catch {
    return null;
  }
}

/** The first of the system's languages Quayside has, in the system's order. */
export function matchLanguage(system: readonly string[], available: readonly LanguageId[]): LanguageId | null {
  for (const tag of system) {
    const wanted = family(tag);
    const found = wanted && available.find((id) => family(id) === wanted);
    if (found) return found;
  }
  return null;
}

/**
 * The language a choice shows. Preview languages and the pseudo-locale need Preview languages on in
 * Labs; without it they, like System, come down to English unless the system's language is one
 * Quayside has.
 */
export function resolveLanguage(choice: LanguageChoice, preview: boolean, system: readonly string[] = systemLocales()): UiLanguage {
  const available = LANGUAGES.filter((l) => preview || !l.preview).map((l) => l.id);
  if (choice === "pseudo" && preview) return "pseudo";
  if (choice !== "system" && choice !== "pseudo" && available.includes(choice)) return choice;
  return matchLanguage(system, available) ?? "en";
}

/**
 * The locale for dates and numbers. English and the pseudo-locale keep the system's formats; another
 * language takes the system's region when the system has that language too (de-AT for German), and
 * its own defaults otherwise.
 */
export function formatLocaleFor(language: UiLanguage, system: readonly string[] = systemLocales()): string | undefined {
  if (language === "en" || language === "pseudo") return system[0];
  const wanted = family(language);
  return system.find((tag) => family(tag) === wanted) ?? language;
}

/** A language's name in another language, for the list: "German", or "Allemand" in French. */
export function languageName(id: LanguageId, inTag: string): string {
  const fallback = languageInfo(id)?.english ?? id;
  try {
    const name = new Intl.DisplayNames([inTag], { type: "language" }).of(id);
    return name ? name.charAt(0).toLocaleUpperCase(inTag) + name.slice(1) : fallback;
  } catch {
    return fallback;
  }
}

// ───────────── Messages ─────────────

/** Plural or select forms: `other` always, plural categories or exact numbers ("=0"), or select values. */
export type Forms = { readonly other: string; readonly [form: string]: string };
export type Message = string | Forms;
/** Values for placeholders. Numbers are formatted for the locale; pass a string to keep the digits as they are. */
export type Values = Readonly<Record<string, string | number>>;
export type Translate = (id: string, message: Message, values?: Values) => string;
type Catalog = ReadonlyMap<string, Message>;

/** `{{name}}`, and `{{#name}}` and `{{/name}}` around the text `<T>` hands to a value. */
const TOKEN = /\{\{\s*([#/]?)([A-Za-z_]\w*)\s*\}\}/g;
const ENGLISH = new Intl.PluralRules("en");

const isForms = (value: unknown): value is Forms => isRecord(value) && typeof value.other === "string" && Object.values(value).every((v) => typeof v === "string");

/** A catalog file's nested messages by id. Anything that isn't a message is left out. */
export function flatten(tree: unknown, prefix = "", out = new Map<string, Message>()): Map<string, Message> {
  if (!isRecord(tree)) return out;
  for (const [key, value] of Object.entries(tree)) {
    const id = prefix ? `${prefix}.${key}` : key;
    if (typeof value === "string") out.set(id, value);
    else if (isForms(value)) out.set(id, value);
    else if (isRecord(value)) flatten(value, id, out);
  }
  return out;
}

/** The form for `count` (an exact "=n", then its plural category) or `select`; `other` when the language's file has neither. */
function pick(forms: Forms, values: Values | undefined, rules: Intl.PluralRules): string {
  const has = (key: string) => Object.hasOwn(forms, key);
  const count = values?.count;
  if (typeof count === "number") {
    const category = rules.select(count);
    return has(`=${count}`) ? forms[`=${count}`] : has(category) ? forms[category] : forms.other;
  }
  const select = values?.select;
  if (select != null && has(String(select))) return forms[String(select)];
  return forms.other;
}

/** Fills `{{name}}` from `values`; section marks are dropped, so their text reads plainly. */
function interpolate(text: string, values: Values | undefined, numbers: Intl.NumberFormat): string {
  if (!text.includes("{{")) return text;
  return text.replace(TOKEN, (match, mark: string, name: string) => {
    if (mark) return "";
    if (!values || !Object.hasOwn(values, name)) return match;
    const value = values[name];
    return typeof value === "number" ? numbers.format(value) : value;
  });
}

type Pseudo = (text: string) => string;

interface Translator {
  /** The message to show, before its placeholders are filled. */
  text: (id: string, message: Message, values: Values | undefined) => string;
  /** Whether the message shows in English in a window whose language has translations, for `<T>` to mark. */
  english: (id: string, message: Message) => boolean;
  numbers: Intl.NumberFormat;
}

function translator(language: UiLanguage, catalog: Catalog | null, pseudo: Pseudo | null, locale: string | undefined): Translator {
  const own = catalog && language !== "pseudo" ? new Intl.PluralRules(language) : ENGLISH;
  const pseudoMessages = new Map<string, Message>();
  // A message the catalog has in another shape (a string that became plural) waits for the next translation.
  const found = (id: string, message: Message) => {
    const entry = catalog?.get(id);
    return entry !== undefined && typeof entry === typeof message ? entry : undefined;
  };
  return {
    numbers: new Intl.NumberFormat(locale),
    english: (id, message) => !!catalog?.size && found(id, message) === undefined,
    text(id, message, values) {
      const translated = found(id, message);
      if (translated !== undefined) return typeof translated === "string" ? translated : pick(translated, values, own);
      if (pseudo) {
        let accented = pseudoMessages.get(id);
        if (accented === undefined) {
          accented = typeof message === "string" ? pseudo(message) : (Object.fromEntries(Object.entries(message).map(([form, text]) => [form, pseudo(text)])) as Forms);
          pseudoMessages.set(id, accented);
        }
        message = accented;
      }
      return typeof message === "string" ? message : pick(message, values, ENGLISH);
    },
  };
}

// ───────────── The window's language ─────────────

export interface LanguageState {
  /** What the window shows. */
  language: UiLanguage;
  /** For `<html lang>`: English until the language's catalog has translations, since the text is English until then. */
  tag: string;
  /** For dates, numbers and React Aria. */
  locale: string | undefined;
  /** A language on its way in. */
  loading: UiLanguage | null;
  /** The last language that couldn't load, and why; the window stays in the one before. */
  failed: { language: UiLanguage; message: string } | null;
  t: Translate;
}

interface Internal extends LanguageState {
  translator: Translator;
}

function snapshot(language: UiLanguage, catalog: Catalog | null, pseudo: Pseudo | null): Internal {
  const locale = formatLocale();
  const tr = translator(language, catalog, pseudo, locale);
  return {
    language,
    tag: language === "pseudo" ? PSEUDO_TAG : catalog?.size === 0 ? "en" : language,
    locale,
    loading: null,
    failed: null,
    translator: tr,
    t: (id, message, values) => interpolate(tr.text(id, message, values), values, tr.numbers),
  };
}

let state: Internal = snapshot("en", null, null);
const listeners = new Set<() => void>();
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};
function publish(next: Internal) {
  state = next;
  for (const listener of [...listeners]) listener();
}

/** Translates a message in the window's language. Components use `useT()`, which renders again when the language changes. */
export const t: Translate = (id, message, values) => state.t(id, message, values);

/** `t` for a component: a new function when the language changes, so the component shows it. */
export function useT(): Translate {
  return useSyncExternalStore(subscribe, () => state.t, () => state.t);
}

/** The window's language, and one loading or failed. */
export function useLanguage(): LanguageState {
  return useSyncExternalStore(subscribe, () => state, () => state);
}

export function currentLanguage(): LanguageState {
  return state;
}

/**
 * Calls `listener` after the window changes language, for text a module keeps outside React, such
 * as an exported value components read while they render. Returns a function that stops it.
 */
export function onLanguageChange(listener: () => void): () => void {
  let shown = state.t;
  return subscribe(() => {
    if (state.t === shown) return;
    shown = state.t;
    listener();
  });
}

const catalogs = import.meta.glob<unknown>(["../locales/strings.*.json", "!../locales/strings.en.json"], { import: "default" });

/** A Preview language's catalog, as its own chunk. */
export async function loadCatalog(file: string): Promise<Catalog> {
  const load = catalogs[`../locales/strings.${file}.json`];
  if (!load) throw new Error(t("i18n.missing", "Quayside has no strings for {{file}}.", { file }));
  return flatten(await load());
}

let switching = 0;

/**
 * Shows `language` once its catalog, and whatever `alongside` loads with it (React Aria's strings),
 * is in, so the window changes all at once. A later call wins over one still loading. Resolves
 * whether the window now shows it.
 */
export async function switchLanguage(language: UiLanguage, options: { alongside?: (language: UiLanguage) => Promise<unknown>; load?: (file: string) => Promise<Catalog> } = {}): Promise<boolean> {
  const mine = ++switching;
  if (language === state.language) {
    // Back to the language shown: nothing to load, and an earlier failure no longer applies.
    if (state.loading || state.failed) publish({ ...state, loading: null, failed: null });
    return true;
  }
  publish({ ...state, loading: language });
  try {
    const info = languageInfo(language);
    const [catalog, pseudo] = await Promise.all([
      info?.preview ? (options.load ?? loadCatalog)(info.file) : null,
      language === "pseudo" ? import("./pseudo").then((m) => m.pseudo) : null,
      options.alongside?.(language),
    ]);
    if (mine !== switching) return false;
    setFormatLocale(formatLocaleFor(language));
    const next = snapshot(language, catalog, pseudo);
    if (typeof document !== "undefined") document.documentElement.lang = next.tag;
    publish(next);
    return true;
  } catch (error) {
    if (mine !== switching) return false;
    publish({ ...state, loading: null, failed: { language, message: error instanceof Error ? error.message : String(error) } });
    return false;
  }
}

// ───────────── <T> ─────────────

export type RichValue = ReactNode | ((text: ReactNode) => ReactNode);

/**
 * A message with parts that aren't plain text: `{{name}}` takes a node from `values`, and
 * `{{#name}}…{{/name}}` hands the text between to a function in `values`, such as a link.
 *
 * A message the window's language doesn't have yet shows in English, and each run of its own text
 * is marked so in a `<span lang="en">`, for screen readers to read it as English (WCAG 3.1.2). Node
 * values and sections stay siblings of those runs, where they'd be in English, so a flex row keeps
 * its items and a selector like `.cell > .mono` still reaches them.
 */
export function T({ id, message, values }: { id: string; message: Message; values?: Readonly<Record<string, RichValue>> }) {
  useT();
  const { translator: tr } = state;
  const plain = Object.fromEntries(Object.entries(values ?? {}).filter((entry): entry is [string, string | number] => typeof entry[1] === "string" || typeof entry[1] === "number"));
  const text = tr.text(id, message, plain);
  const english = tr.english(id, message);
  type Level = { name: string; nodes: ReactNode[]; run: string };
  const root: Level = { name: "", nodes: [], run: "" };
  const stack: Level[] = [];
  const level = () => stack.at(-1) ?? root;
  let at = 0;
  let key = 0;
  const flush = (into: Level) => {
    if (!into.run) return;
    into.nodes.push(english && into.run.trim() ? createElement("span", { key: key++, lang: "en" }, into.run) : into.run);
    into.run = "";
  };
  const node = (value: ReactNode) => {
    const into = level();
    flush(into);
    into.nodes.push(createElement(Fragment, { key: key++ }, value));
  };
  for (const match of text.matchAll(TOKEN)) {
    if (match.index > at) level().run += text.slice(at, match.index);
    at = match.index + match[0].length;
    const [, mark, name] = match;
    if (mark === "#") stack.push({ name, nodes: [], run: "" });
    else if (mark === "/") {
      const open = stack.pop();
      if (!open) continue;
      flush(open);
      const wrap = values?.[open.name];
      const inner = createElement(Fragment, null, ...open.nodes);
      node(typeof wrap === "function" ? wrap(inner) : inner);
    } else {
      const value = values?.[name];
      if (value === undefined || typeof value === "function") level().run += match[0];
      else if (typeof value === "number") level().run += tr.numbers.format(value);
      else if (typeof value === "string") level().run += value;
      else node(value);
    }
  }
  if (at < text.length) level().run += text.slice(at);
  // An unclosed section keeps its text.
  flush(root);
  for (const open of stack) {
    flush(open);
    root.nodes.push(...open.nodes);
  }
  return createElement(Fragment, null, ...root.nodes);
}
