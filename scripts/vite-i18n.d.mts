import type { Plugin } from "vite";

/** React Aria's locales for the Preview languages, which load as chunks of their own. */
export const LAZY_ARIA_LOCALES: string[];

/** Builds React Aria's Preview-language strings as lazy chunks and `virtual:quayside/i18n-meta` (scripts/vite-i18n.mjs). */
export function quaysideI18n(options?: { ariaLocales?: string[] }): Plugin;
