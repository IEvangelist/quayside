import { t } from "./i18n";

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
