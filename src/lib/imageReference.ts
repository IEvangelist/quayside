import { t } from "./i18n";

/** Whether an image reference someone typed can be pulled or run, for Pull and Run. */

const referencePattern = /^[a-z0-9][a-z0-9._\-/:@]*$/i;

export function validateReference(value: string): string | null {
  const v = value.trim();
  if (!v) return t("ui.reference.empty", "Enter an image reference.");
  if (/\s/.test(v)) return t("ui.reference.spaces", "Image references can't contain spaces.");
  if (!referencePattern.test(v)) return t("ui.reference.characters", "Use letters, numbers, and {{characters}} only, starting with a letter or number.", { characters: ". _ - / : @" });
  if (/[/:@]$/.test(v) || v.includes("//")) return t("ui.reference.unfinished", "Finish the image name.");
  return null;
}
