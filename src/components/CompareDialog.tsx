import { ChevronDown } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button as AriaButton, ComboBox, FieldError, Input, Label, ListBox, ListBoxItem, Popover, Text, TextField } from "react-aria-components";
import { imageReference, matchesImage, type CompareRef } from "../lib/compare";
import { formatBytes, shortId } from "../lib/format";
import { useT } from "../lib/i18n";
import { useImages } from "../lib/queries";
import { Segmented } from "./ui";
import { FormDialog } from "./pageControls";

type Where = "local" | "remote";

/**
 * Picks an image to compare with: one on this engine (pick it, or type its name or ID), or any
 * reference in a registry, read straight from the registry without pulling it.
 */
export function CompareDialog({
  isOpen,
  title,
  submitLabel,
  initial,
  excludeId,
  onClose,
  onPick,
}: {
  isOpen: boolean;
  title: string;
  submitLabel: string;
  /** What the fields start with. */
  initial?: CompareRef | null;
  /** The image being compared from, left out of the list. */
  excludeId?: string;
  onClose: () => void;
  onPick: (ref: CompareRef) => void;
}) {
  const t = useT();
  const images = useImages();
  const [where, setWhere] = useState<Where>("local");
  const [local, setLocal] = useState("");
  const [remote, setRemote] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!isOpen) return;
    setWhere(initial?.kind ?? "local");
    setLocal(initial?.kind === "local" ? initial.ref : "");
    setRemote(initial?.kind === "remote" ? initial.ref : "");
    setError(null);
  }, [isOpen, initial]);

  const options = useMemo(
    () =>
      (images.data ?? [])
        .filter((i) => i.id !== excludeId)
        .map((i) => ({ id: i.id, value: imageReference(i) ?? shortId(i.id), image: i }))
        .sort((x, y) => x.value.localeCompare(y.value)),
    [images.data, excludeId],
  );

  const submit = () => {
    if (where === "local") {
      const key = local.trim();
      const found = key && (images.data ?? []).find((i) => matchesImage(i, key));
      if (!found) {
        setError(key ? t("compareDialog.local.missing", "{{image}} isn't on this engine. Pick an image from the list, or choose A Registry to read it from there.", { image: key }) : t("compareDialog.local.empty", "Pick an image."));
        return false;
      }
      onPick({ kind: "local", ref: imageReference(found) ?? found.id });
      return;
    }
    const ref = remote.trim();
    if (!ref || /\s/.test(ref)) {
      setError(ref ? t("compareDialog.remote.spaces", "A reference has no spaces, like node:22-slim or ghcr.io/owner/app:1.0.") : t("compareDialog.remote.empty", "Enter a reference, like node:22-slim."));
      return false;
    }
    onPick({ kind: "remote", ref, platform: null });
  };

  return (
    <FormDialog isOpen={isOpen} onOpenChange={(o) => !o && onClose()} title={title} submitLabel={submitLabel} onSubmit={submit}>
      <div className="compare-where">
        <span className="field-label" id="compare-where-label">
          {t("compareDialog.where.label", "Image from")}
        </span>
        <Segmented<Where>
          label={t("compareDialog.where.label", "Image from")}
          value={where}
          onChange={(w) => (setWhere(w), setError(null))}
          options={[
            { id: "local", label: t("compareDialog.where.local", "This Engine") },
            { id: "remote", label: t("compareDialog.where.remote", "A Registry") },
          ]}
        />
      </div>
      {where === "local" ? (
        <ComboBox
          className="field"
          allowsCustomValue
          inputValue={local}
          onInputChange={(v) => (setLocal(v), setError(null))}
          onSelectionChange={(k) => {
            const o = options.find((x) => x.id === k);
            if (o) setLocal(o.value);
          }}
          menuTrigger="focus"
          items={options}
          isInvalid={!!error}
          autoFocus
        >
          <Label className="field-label">{t("compareDialog.image.label", "Image")}</Label>
          <div className="combo">
            <Input className="input mono" placeholder={t("compareDialog.image.placeholder", "node:22-alpine or an image ID")} spellCheck={false} autoComplete="off" />
            <AriaButton className="btn btn-icon btn-quiet btn-sm combo-toggle" aria-label={t("compareDialog.image.show", "Show images")}>
              <ChevronDown size={14} aria-hidden="true" />
            </AriaButton>
          </div>
          <FieldError className="field-error">{error}</FieldError>
          <Popover className="popover combo-popover" placement="bottom start">
            <ListBox className="menu">
              {(o: (typeof options)[number]) => (
                <ListBoxItem id={o.id} className="menu-item" textValue={o.value}>
                  <span className="menu-item-label mono">{o.value}</span>
                  <span className="menu-item-hint">{imageReference(o.image) ? formatBytes(o.image.sizeBytes) : t("compareDialog.image.untagged", "Untagged · {{size}}", { size: formatBytes(o.image.sizeBytes) })}</span>
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
        </ComboBox>
      ) : (
        <TextField className="field" value={remote} onChange={(v) => (setRemote(v), setError(null))} isInvalid={!!error} autoFocus name="compare-reference">
          <Label className="field-label">{t("compareDialog.reference.label", "Reference")}</Label>
          {/* i18n-ignore: an example image reference, typed as it is. */}
          <Input className="input mono" spellCheck={false} autoComplete="off" placeholder="node:22-slim…" />
          <Text slot="description" className="field-description">
            {t("compareDialog.reference.description", "Quayside reads its layers from the registry without pulling it, for Linux on this PC's architecture when it lists several.")}
          </Text>
          <FieldError className="field-error">{error}</FieldError>
        </TextField>
      )}
    </FormDialog>
  );
}
