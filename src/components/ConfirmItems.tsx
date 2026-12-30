import { CircleMinus, TriangleAlert } from "lucide-react";
import type { ConfirmItem } from "./ui";

/**
 * A bulk confirmation's list: every item the action affects, one row each, and each it leaves alone
 * with why. A name with a short form shows that, with the whole name in its tooltip and accessible name.
 */
export function ConfirmItems({ items, label }: { items: ConfirmItem[]; label: string }) {
  return (
    <ul className="confirm-items" aria-label={label}>
      {items.map((item) => (
        <li key={item.name} className="confirm-item" data-skip={item.skip ? "" : undefined}>
          <span className="confirm-item-name mono" translate="no" title={item.short ? item.name : undefined}>
            {item.short ? (
              <>
                <span aria-hidden="true">{item.short}</span>
                <span className="visually-hidden">{item.name}</span>
              </>
            ) : (
              item.name
            )}
          </span>
          {item.skip ? (
            <span className="confirm-item-skip">
              <CircleMinus size={14} aria-hidden="true" />
              {item.skip}
            </span>
          ) : item.warn ? (
            <span className="confirm-item-warn">
              <TriangleAlert size={14} aria-hidden="true" />
              {item.warn}
            </span>
          ) : (
            item.detail && <span className="confirm-item-detail">{item.detail}</span>
          )}
        </li>
      ))}
    </ul>
  );
}
