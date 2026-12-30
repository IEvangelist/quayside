/** Types for scripts/i18n.mjs, which the catalog and ratchet tests import. */

export type Message = string | { other: string; [form: string]: string };
export interface Scan {
  messages: { id: string; message: Message; file: string; line: number }[];
  problems: { file: string; line: number; problem: string }[];
  untranslated: { line: number; text: string }[];
}
export interface Catalog {
  [key: string]: Message | Catalog;
}

export const repo: string;
export const englishFile: string;
export const baselineFile: string;
export function sourceFiles(root?: string): string[];
export function readsAsText(text: string): boolean;
export function scanSource(file: string, code: string): Scan;
export function scanFiles(files?: string[]): Map<string, Scan>;
export function extract(scans?: Map<string, Scan>): { catalog: Catalog; problems: Scan["problems"] };
export function catalogText(catalog: Catalog): string;
export function flatten(tree: unknown): Map<string, Message>;
export function translationProblems(english: unknown, translated: unknown): string[];
export function pendingTranslations(english: unknown, translated: unknown): Record<string, Message>;
export function fillTranslations(english: unknown, translated: unknown, additions: Record<string, Message>): { tree: Catalog; problems: string[]; added: number };
export function pruneTranslations(english: unknown, translated: unknown): { tree: Catalog; dropped: string[] };
export function translations(): Record<string, unknown>;
export function countUntranslated(scans?: Map<string, Scan>): Record<string, number>;
export interface Change {
  file: string;
  count: number;
  baseline: number;
}
export function compareCounts(counts: Record<string, number>, baseline: Record<string, number>): { rose: Change[]; fell: Change[]; added: { file: string; count: number }[]; gone: string[] };
export function readBaseline(): Record<string, number>;
export function baselineText(counts: Record<string, number>): string;
