import { Pin, PinOff } from "lucide-react";
import type { Image } from "../lib/api";
import { formatDateTime } from "../lib/format";
import { usePin } from "../lib/queries";
import type { MenuAction } from "./ui";
import { useUi } from "../lib/ui";

/** What a pin means, for its tooltip and accessible name. */
export const pinLabel = (i: Image) =>
  i.pin === "app"
    ? "Pinned by Quayside, which uses this image"
    : i.pin === "rollback" && i.held
      ? `Kept until ${formatDateTime(i.held.untilMs / 1000)} so the update to ${i.held.reference} can be rolled back`
      : i.pin
        ? "Pinned, so Quayside won't remove it"
        : null;

/** The mark beside a pinned image's name. */
export function PinMark({ image }: { image: Image }) {
  const label = pinLabel(image);
  if (!label) return null;
  return (
    <span className="pin-mark" role="img" aria-label={label} title={label}>
      <Pin size={12} aria-hidden="true" />
    </span>
  );
}

/** Pins or unpins an image's repository. Unpinning one Quayside uses, or keeps for a roll back, asks first. */
export function usePinAction() {
  const pin = usePin();
  const { confirm } = useUi();
  return async (i: Image) => {
    if (i.pin === "rollback" && i.held) {
      const ok = await confirm({
        title: "Stop keeping this image?",
        body: `Quayside is keeping it until ${formatDateTime(i.held.untilMs / 1000)} so the update to ${i.held.reference} can be rolled back. Once it isn't kept, Remove and Clean Up can delete it, and rolling back pulls it again.`,
        confirmLabel: "Stop Keeping",
      });
      if (ok) pin.mutate({ repository: i.id, pinned: false, label: `the previous ${i.held.reference}` });
      return;
    }
    if (!i.repository) return;
    if (i.pin === "app") {
      const ok = await confirm({
        title: `Unpin ${i.repository}?`,
        body: "Quayside uses this image itself, so it's pinned by default. Once it's unpinned, Remove and Clean Up can delete it. You can pin it again from its menu.",
        confirmLabel: "Unpin",
      });
      if (!ok) return;
    }
    pin.mutate({ repository: i.repository, pinned: !i.pin });
  };
}

/** The menu item that pins or unpins an image. */
export const pinMenuItem = (i: Image): MenuAction =>
  i.pin === "rollback"
    ? { id: "pin", label: "Stop Keeping…", icon: PinOff }
    : i.pin
      ? { id: "pin", label: "Unpin", icon: PinOff }
      : { id: "pin", label: "Pin", icon: Pin, disabled: !i.repository, hint: i.repository ? undefined : "Untagged" };
