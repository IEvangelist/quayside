import { Check, ChevronDown, X } from "lucide-react";
import { useLayoutEffect, useRef } from "react";
import { Menu, MenuItem, MenuTrigger, Popover, Separator, type Selection } from "react-aria-components";
import { formatCount } from "../lib/format";
import { Button, IconButton, type IconType } from "./ui";

/** The filter menu and chips of a list's toolbar (DESIGN.md, "Toolbars"). */

export interface Choice<K extends string> {
  id: K;
  label: string;
  /** How many items picking it would show with the other filters as they are; none for a sort. */
  count?: number;
  /** Its accessible name when it has a count, such as "Databases, 6 templates". */
  name?: string;
  separatorAfter?: boolean;
}

/**
 * A toolbar button that opens a menu of checkable choices: one at a time for a category or a sort,
 * any number for filters. A choice that would show nothing says 0 and can still be picked.
 */
export function ChoiceMenu<K extends string>({
  text,
  triggerLabel,
  icon,
  badge,
  mode,
  choices,
  selected,
  onChange,
}: {
  /** What the button says. */
  text: string;
  /** The button's accessible name, which contains `text`; the menu takes it as its own. */
  triggerLabel: string;
  icon?: IconType;
  /** A count on the button, such as how many filters are on; hidden at 0. */
  badge?: number;
  mode: "single" | "multiple";
  choices: Choice<K>[];
  selected: K[];
  onChange: (selected: K[]) => void;
}) {
  return (
    <MenuTrigger>
      <Button className="filter-trigger" icon={icon} aria-label={triggerLabel}>
        {text}
        {/* The space keeps the text "Filters 2", inside a name such as "Filters, 2 on"; a flex row doesn't draw it. */}
        {badge ? " " : null}
        {badge ? (
          <span className="filter-trigger-count num" aria-hidden="true">
            {formatCount(badge)}
          </span>
        ) : null}
        <ChevronDown className="filter-trigger-chevron" size={14} aria-hidden="true" />
      </Button>
      <Popover className="popover" placement="bottom start" offset={4}>
        <Menu
          className="menu filter-menu"
          selectionMode={mode}
          disallowEmptySelection={mode === "single"}
          selectedKeys={selected}
          onSelectionChange={(keys: Selection) => {
            const ids = choices.map((c) => c.id);
            onChange(keys === "all" ? ids : ids.filter((id) => keys.has(id)));
          }}
        >
          {choices.flatMap((c) => [
            <MenuItem key={c.id} id={c.id} className="menu-item filter-item" textValue={c.label} aria-label={c.name}>
              {({ isSelected }) => (
                <>
                  <span className="filter-check" aria-hidden="true">
                    {isSelected && <Check size={14} strokeWidth={2.5} />}
                  </span>
                  <span className="menu-item-label">{c.label}</span>
                  {c.count != null && " "}
                  {c.count != null && (
                    <span className="filter-item-count num" aria-hidden={c.name ? "true" : undefined}>
                      {formatCount(c.count)}
                    </span>
                  )}
                </>
              )}
            </MenuItem>,
            ...(c.separatorAfter ? [<Separator key={`${c.id}-sep`} className="menu-separator" />] : []),
          ])}
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}

export interface FilterChip {
  id: string;
  label: string;
  onRemove: () => void;
}

/**
 * The filters that are on, as chips under the toolbar, each with a remove button that names it, and
 * Clear Filters. Removing a chip moves focus to the next one, or to `onEmpty` once none are left.
 */
export function FilterChips({
  label,
  chips,
  removeLabel,
  clearLabel,
  onClear,
  onEmpty,
}: {
  label: string;
  chips: FilterChip[];
  removeLabel: (chip: FilterChip) => string;
  clearLabel: string;
  onClear: () => void;
  /** Where focus goes when the last chip goes, since the chips and Clear Filters go with it. */
  onEmpty: () => void;
}) {
  const list = useRef<HTMLUListElement>(null);
  const ids = chips.map((c) => c.id).join(" ");
  // Set by a remove or Clear Filters here, and used once the chips change.
  const pending = useRef<{ index: number; ids: string } | null>(null);
  const empty = useRef(onEmpty);
  empty.current = onEmpty;
  useLayoutEffect(() => {
    const p = pending.current;
    if (!p || p.ids === ids) return;
    pending.current = null;
    const buttons = list.current?.querySelectorAll<HTMLButtonElement>(".filter-chip button");
    if (buttons?.length) buttons[Math.min(p.index, buttons.length - 1)].focus();
    else empty.current();
  }, [ids]);
  if (chips.length === 0) return null;
  return (
    <div className="filter-chips">
      <ul ref={list} className="filter-chip-list" aria-label={label}>
        {chips.map((chip, i) => (
          <li key={chip.id} className="filter-chip">
            <span className="filter-chip-label">{chip.label}</span>
            <IconButton
              size="sm"
              icon={X}
              label={removeLabel(chip)}
              onPress={() => {
                pending.current = { index: i, ids };
                chip.onRemove();
              }}
            />
          </li>
        ))}
      </ul>
      <Button
        size="sm"
        variant="quiet"
        onPress={() => {
          pending.current = { index: 0, ids };
          onClear();
        }}
      >
        {clearLabel}
      </Button>
    </div>
  );
}
