import { Pin, PinOff } from "lucide-react";
import type { Image } from "../lib/api";
import { formatDateTime } from "../lib/format";
import { t as translate, useT, type Translate } from "../lib/i18n";
import { usePin } from "../lib/detailQueries";
import type { MenuAction } from "./ui";
import { useUi } from "../lib/ui";

/** What a pin means, for its tooltip and accessible name. */
export const pinLabel = (i: Image, t: Translate = translate) =>
  i.pin === "app"
    ? t("pins.label.app", "Pinned by Quayside, which uses this image")
    : i.pin === "rollback" && i.held
      ? t("pins.label.held", "Kept until {{until}} so the update to {{reference}} can be rolled back", { until: formatDateTime(i.held.untilMs / 1000), reference: i.held.reference })
      : i.pin
        ? t("pins.label.pinned", "Pinned, so Quayside won't remove it")
        : null;

/** The mark beside a pinned image's name. */
export function PinMark({ image }: { image: Image }) {
  const t = useT();
  const label = pinLabel(image, t);
  if (!label) return null;
  return (
    <span className="pin-mark" role="img" aria-label={label} title={label}>
      <Pin size={12} aria-hidden="true" />
    </span>
  );
}

/** Pins or unpins an image's repository. Unpinning one Quayside uses, or keeps for a roll back, asks first. */
export function usePinAction() {
  const t = useT();
  const pin = usePin();
  const { confirm } = useUi();
  return async (i: Image) => {
    if (i.pin === "rollback" && i.held) {
      const ok = await confirm({
        title: t("pins.stopKeeping.title", "Stop keeping this image?"),
        body: t("pins.stopKeeping.body", "Quayside is keeping it until {{until}} so the update to {{reference}} can be rolled back. Once it isn't kept, Remove and Clean Up can delete it, and rolling back pulls it again.", { until: formatDateTime(i.held.untilMs / 1000), reference: i.held.reference }),
        confirmLabel: t("pins.stopKeeping.confirm", "Stop Keeping"),
      });
      if (ok) pin.mutate({ repository: i.id, pinned: false, label: t("pins.stopKeeping.previous", "the previous {{reference}}", { reference: i.held.reference }) });
      return;
    }
    if (!i.repository) return;
    if (i.pin === "app") {
      const ok = await confirm({
        title: t("pins.unpinApp.title", "Unpin {{repository}}?", { repository: i.repository }),
        body: t("pins.unpinApp.body", "Quayside uses this image itself, so it's pinned by default. Once it's unpinned, Remove and Clean Up can delete it. You can pin it again from its menu."),
        confirmLabel: t("pins.unpin", "Unpin"),
      });
      if (!ok) return;
    }
    pin.mutate({ repository: i.repository, pinned: !i.pin });
  };
}

/** The menu item that pins or unpins an image. */
export const pinMenuItem = (i: Image, t: Translate = translate): MenuAction =>
  i.pin === "rollback"
    ? { id: "pin", label: t("pins.menu.stopKeeping", "Stop Keeping…"), icon: PinOff }
    : i.pin
      ? { id: "pin", label: t("pins.unpin", "Unpin"), icon: PinOff }
      : { id: "pin", label: t("pins.menu.pin", "Pin"), icon: Pin, disabled: !i.repository, hint: i.repository ? undefined : t("pins.menu.untagged", "Untagged") };
