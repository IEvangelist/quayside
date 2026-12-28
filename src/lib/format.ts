/**
 * A language tag Intl accepts, or `undefined` for the default. On Linux, WebKitGTK reports the
 * POSIX locale, such as "C" when LANG isn't set, and Intl throws on that.
 */
export function validLocale(tag: string | undefined): string | undefined {
  if (!tag) return undefined;
  try {
    return Intl.getCanonicalLocales(tag)[0];
  } catch {
    return undefined;
  }
}

const locale = validLocale(typeof navigator === "undefined" ? undefined : navigator.languages?.[0]);

const byteUnits = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"] as const;
const byteFormatters = new Map<string, Intl.NumberFormat>();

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
  let formatter = byteFormatters.get(key);
  if (!formatter) {
    formatter = new Intl.NumberFormat(locale, {
      style: "unit",
      unit: byteUnits[unit],
      unitDisplay: "short",
      maximumFractionDigits: digits,
    });
    byteFormatters.set(key, formatter);
  }
  return formatter.format(value);
}

const percentFormatter = new Intl.NumberFormat(locale, { style: "percent", maximumFractionDigits: 1, minimumFractionDigits: 1 });

/** Formats a value already expressed in percent (e.g. 12.5 → "12.5%"). */
export function formatPercent(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—";
  return percentFormatter.format(value / 100);
}

const countFormatter = new Intl.NumberFormat(locale);
export const formatCount = (n: number) => countFormatter.format(n);

const relative = new Intl.RelativeTimeFormat(locale, { numeric: "auto", style: "long" });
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
  let delta = unixSeconds - now / 1000;
  if (Math.abs(delta) < 45) return relative.format(0, "second");
  for (const [unit, size] of steps) {
    if (Math.abs(delta) < size) return relative.format(Math.round(delta), unit);
    delta /= size;
  }
  return relative.format(Math.round(delta), "year");
}

const absolute = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" });
export function formatDateTime(unixSeconds: number | null | undefined): string {
  if (unixSeconds == null) return "";
  return absolute.format(new Date(unixSeconds * 1000));
}

const day = new Intl.DateTimeFormat(locale, { dateStyle: "medium" });
/** The date alone, for where the time of day doesn't matter: "Dec 12, 2026". */
export function formatDate(unixSeconds: number | null | undefined): string {
  if (unixSeconds == null) return "";
  return day.format(new Date(unixSeconds * 1000));
}

const plural = new Intl.PluralRules(locale);
/** `pluralize(3, "container")` → "3 containers". Only for English nouns with regular plurals. */
export function pluralize(count: number, singular: string, pluralForm = `${singular}s`): string {
  return `${formatCount(count)} ${plural.select(count) === "one" ? singular : pluralForm}`;
}

export function shortId(id: string): string {
  return id.replace(/^sha256:/, "").slice(0, 12);
}

/** Compact age for dense lists: "now", "5m", "8h", "3d", "5w", "2mo", "1y". Rounds like formatRelative, which screen readers get. */
export function formatAge(unixSeconds: number | null | undefined, now = Date.now()): string {
  if (unixSeconds == null || Number.isNaN(unixSeconds)) return "";
  const s = Math.max(0, now / 1000 - unixSeconds);
  if (s < 45) return "now";
  for (const [size, unit, max] of [
    [60, "m", 60],
    [3600, "h", 24],
    [86400, "d", 14],
    [86400 * 7, "w", 9],
    [86400 * 30, "mo", 12],
  ] as const) {
    const value = Math.round(s / size);
    if (value < max) return `${Math.max(1, value)}${unit}`;
  }
  return `${Math.max(1, Math.round(s / (86400 * 365)))}y`;
}