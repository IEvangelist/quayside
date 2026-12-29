/// <reference types="vite/client" />

/** React Aria's string tables for one locale (scripts/vite-i18n.mjs): each as its English strings and its strings in that locale. */
declare module "virtual:quayside/react-aria-strings/*" {
  const tables: [english: Record<string, unknown>, strings: Record<string, unknown>][];
  export default tables;
}

/** How much of the English catalog each language's file has (scripts/vite-i18n.mjs). */
declare module "virtual:quayside/i18n-meta" {
  /** Messages in strings.en.json. */
  export const messages: number;
  /** Of those, how many each strings.<file>.json has, by file code. */
  export const translated: Record<string, number>;
}
