import { t } from "./i18n";
import { formatLocale } from "./locale";

export { validLocale } from "./locale";

/** The formatters for one locale, built on first use and again when the language changes it. */
interface Formatters {
  locale: string | undefined;
  bytes: Map<string, Intl.NumberFormat>;
  percent: Intl.NumberFormat;
  count: Intl.NumberFormat;
  relative: Intl.RelativeTimeFormat;
  absolute: Intl.DateTimeFormat;
  day: Intl.DateTimeFormat;
  // Built on first use, since most windows never show them.
  time?: Intl.DateTimeFormat;
  clock?: Intl.DateTimeFormat;
  compact?: Intl.NumberFormat;
}

let formatters: Formatters | null = null;
function fmt(): Formatters {
  const locale = formatLocale();
  if (formatters && formatters.locale === locale) return formatters;
  formatters = {
    locale,
    bytes: new Map(),
    percent: new Intl.NumberFormat(locale, { style: "percent", maximumFractionDigits: 1, minimumFractionDigits: 1 }),
    count: new Intl.NumberFormat(locale),
    relative: new Intl.RelativeTimeFormat(locale, { numeric: "auto", style: "long" }),
    absolute: new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }),
    day: new Intl.DateTimeFormat(locale, { dateStyle: "medium" }),
  };
  return formatters;
}

const byteUnits = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"] as const;

/** Formats bytes with SI units (1 kB = 1000 B), matching what container CLIs display. */
export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes)) return "—";
  let value = Math.max(0, bytes);
  let unit = 0;
  while (value >= 1000 && unit < byteUnits.length - 1) {
    value /= 1000;
    unit += 1;
  }
  const digits = unit === 0 || value >= 100 ? 0 : 1;
  if (unit === 0) return `${formatCount(Math.round(value))} B`;
  const key = `${byteUnits[unit]}:${digits}`;
  const { bytes: cache, locale } = fmt();
  let formatter = cache.get(key);
  if (!formatter) {
    formatter = new Intl.NumberFormat(locale, {
      style: "unit",
      unit: byteUnits[unit],
      unitDisplay: "short",
      maximumFractionDigits: digits,
    });
    cache.set(key, formatter);
  }
  return formatter.format(value);
}

/** Formats a value already expressed in percent (e.g. 12.5 → "12.5%"). */
export function formatPercent(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—";
  return fmt().percent.format(value / 100);
}

export const formatCount = (n: number) => fmt().count.format(n);

/** A count shortened for a dense row: "12K" and "3.4M" in English, "1,2 Mio." in German. */
export function formatCompact(n: number): string {
  const f = fmt();
  return (f.compact ??= new Intl.NumberFormat(f.locale, { notation: "compact", maximumFractionDigits: 1 })).format(n);
}

const steps: [Intl.RelativeTimeFormatUnit, number][] = [
  ["second", 60],
  ["minute", 60],
  ["hour", 24],
  ["day", 7],
  ["week", 4.345],
  ["month", 12],
  ["year", Number.POSITIVE_INFINITY],
];

/** Formats a Unix timestamp (seconds) relative to `now` (milliseconds). */
export function formatRelative(unixSeconds: number | null | undefined, now = Date.now()): string {
  if (unixSeconds == null) return "—";
  const { relative } = fmt();
  let delta = unixSeconds - now / 1000;
  if (Math.abs(delta) < 45) return relative.format(0, "second");
  for (const [unit, size] of steps) {
    if (Math.abs(delta) < size) return relative.format(Math.round(delta), unit);
    delta /= size;
  }
  return relative.format(Math.round(delta), "year");
}

/** A Unix time in seconds as a Date, or null when there's no time to show, such as an unreadable one. */
const dateOf = (unixSeconds: number | null | undefined) => (unixSeconds != null && Number.isFinite(unixSeconds) ? new Date(unixSeconds * 1000) : null);

export function formatDateTime(unixSeconds: number | null | undefined): string {
  const date = dateOf(unixSeconds);
  return date ? fmt().absolute.format(date) : "";
}

/** The date alone, for where the time of day doesn't matter: "Dec 12, 2026". */
export function formatDate(unixSeconds: number | null | undefined): string {
  const date = dateOf(unixSeconds);
  return date ? fmt().day.format(date) : "";
}

/** The time of day: "3:04 PM", or with `seconds` "3:04:05 PM", in English. */
export function formatTime(unixSeconds: number | null | undefined, seconds = false): string {
  const date = dateOf(unixSeconds);
  if (!date) return "";
  const f = fmt();
  const format = seconds ? (f.clock ??= new Intl.DateTimeFormat(f.locale, { timeStyle: "medium" })) : (f.time ??= new Intl.DateTimeFormat(f.locale, { timeStyle: "short" }));
  return format.format(date);
}

// English's rules whatever the language: the nouns are English.
const plural = new Intl.PluralRules("en");
/** `pluralize(3, "container")` → "3 containers", in English whatever the language. Text people read is a plural message instead (docs/localization.md). */
export function pluralize(count: number, singular: string, pluralForm = `${singular}s`): string {
  return `${formatCount(count)} ${plural.select(count) === "one" ? singular : pluralForm}`;
}

export function shortId(id: string): string {
  return id.replace(/^sha256:/, "").slice(0, 12);
}

/** Compact age for dense lists: "now", "5m", "8h", "3d", "5w", "2mo", "1y" in English. Rounds like formatRelative, which screen readers get. */
export function formatAge(unixSeconds: number | null | undefined, now = Date.now()): string {
  if (unixSeconds == null || Number.isNaN(unixSeconds)) return "";
  const s = Math.max(0, now / 1000 - unixSeconds);
  if (s < 45) return t("format.age.now", "now");
  const age = (unit: string, n: number) => t("format.age.compact", { m: "{{n}}m", h: "{{n}}h", d: "{{n}}d", w: "{{n}}w", mo: "{{n}}mo", other: "{{n}}y" }, { select: unit, n });
  for (const [size, unit, max] of [
    [60, "m", 60],
    [3600, "h", 24],
    [86400, "d", 14],
    [86400 * 7, "w", 9],
    [86400 * 30, "mo", 12],
  ] as const) {
    const value = Math.round(s / size);
    if (value < max) return age(unit, Math.max(1, value));
  }
  return age("y", Math.max(1, Math.round(s / (86400 * 365))));
}