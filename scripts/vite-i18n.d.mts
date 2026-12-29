import type { Plugin } from "vite";

/** React Aria's locales for the Preview languages, which load as chunks of their own. */
export const LAZY_ARIA_LOCALES: string[];

/** Builds React Aria's Preview-language strings as lazy chunks and `virtual:quayside/i18n-meta` (scripts/vite-i18n.mjs). */
export function quaysideI18n(options?: { ariaLocales?: string[] }): Plugin;

/** A short key for each of an English catalog's ids, which a production build uses in their place. */
export function idKeys(english: unknown): Map<string, string>;

/** A Preview language's catalog by key, without the messages English no longer has. */
export function rewriteCatalog(tree: unknown, keys: ReadonlyMap<string, string>): Record<string, unknown>;

/** `code` with each message id `keys` knows replaced by its key, or null when nothing changes. */
export function rewriteIds(file: string, code: string, keys: ReadonlyMap<string, string>): string | null;
