import { Play, Search, Square, X, type LucideIcon, type LucideProps } from "lucide-react";
import { useLayoutEffect, useRef, useState, type ComponentType, type HTMLAttributes, type ReactNode } from "react";
import { registerMenu } from "../lib/contextMenu";
import { useT } from "../lib/i18n";
import { shortcutKeys, shortcutText } from "../lib/platform";
import { afterStartup } from "./afterStartup";
import { Tip } from "./Tooltips";
import {
  Button as AriaButton,
  Dialog,
  Heading,
  Input,
  Label,
  Menu,
  MenuItem,
  MenuTrigger,
  Modal,
  ModalOverlay,
  Popover,
  SearchField,
  Separator,
  Switch,
  ToggleButton,
  ToggleButtonGroup,
  Tooltip,
  TooltipTrigger,
  type ButtonProps as AriaButtonProps,
  type Key,
} from "react-aria-components";

type Variant = "default" | "primary" | "danger" | "quiet";
export type IconType = LucideIcon | ComponentType<LucideProps>;

/** Solid stop glyph: an outlined square reads as a checkbox at small sizes. */
export function StopIcon(props: LucideProps) {
  return <Square {...props} fill="currentColor" />;
}

export function PlayIcon(props: LucideProps) {
  return <Play {...props} fill="currentColor" />;
}

export interface ButtonProps extends AriaButtonProps {
  variant?: Variant;
  size?: "md" | "sm";
  icon?: IconType;
  children?: ReactNode;
  /**
   * Why the action can't run now, such as "No unused networks"; false or null while it can. The button
   * stays in the tab order, reads as unavailable, ignores presses and says why in its tooltip, where
   * `isDisabled` would leave nobody the wiser. Pass it on every render, so the tooltip comes and goes in place.
   */
  unavailable?: string | false | null;
}

const cx = (...classes: (string | false | null | undefined)[]) => classes.filter(Boolean).join(" ");

export function Button({ variant = "default", size = "md", icon: Icon, children, className, unavailable, isPending, ...props }: ButtonProps) {
  const button = (
    <AriaButton
      {...props}
      // React Aria's pending state keeps a button focusable and drops its presses, a menu's or dialog's
      // trigger included; data-unavailable gives it the unavailable look instead of a busy one.
      isPending={isPending || !!unavailable}
      data-unavailable={unavailable ? "" : undefined}
      className={cx("btn", variant !== "default" && `btn-${variant}`, size === "sm" && "btn-sm", typeof className === "string" && className)}
    >
      {Icon && <Icon size={size === "sm" ? 14 : 16} aria-hidden="true" />}
      {children && <span className="btn-label">{children}</span>}
    </AriaButton>
  );
  return unavailable === undefined ? button : <Tip content={unavailable}>{button}</Tip>;
}

export interface IconButtonProps extends Omit<AriaButtonProps, "children"> {
  label: string;
  icon: IconType;
  variant?: Variant;
  size?: "md" | "sm";
  tooltip?: string;
}

/** An icon-only button that always carries an accessible name and a matching tooltip. */
export function IconButton({ label, icon: Icon, variant = "quiet", size = "md", tooltip, ...props }: IconButtonProps) {
  return (
    <TooltipTrigger delay={500}>
      <AriaButton {...props} aria-label={label} className={cx("btn btn-icon", `btn-${variant}`, size === "sm" && "btn-sm")}>
        <Icon size={16} aria-hidden="true" />
      </AriaButton>
      <Tooltip className="tooltip" offset={6}>
        {tooltip ?? label}
      </Tooltip>
    </TooltipTrigger>
  );
}

export interface MenuAction {
  id: string;
  label: string;
  icon?: IconType;
  danger?: boolean;
  disabled?: boolean;
  hint?: string;
  separatorBefore?: boolean;
}

export function ActionMenu({
  label,
  actions,
  onAction,
  onOpen,
  trigger,
}: {
  label: string;
  actions: MenuAction[];
  onAction: (id: string) => void;
  /** Called as the menu opens, by its button or a right-click: for reading what an item depends on. */
  onOpen?: () => void;
  trigger: ReactNode;
}) {
  const disabledKeys = actions.filter((a) => a.disabled).map((a) => a.id);
  // The same actions open on right-click anywhere in the surrounding row.
  const anchor = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => registerMenu(anchor.current, { label, actions, onAction, onOpen }));
  return (
    <MenuTrigger onOpenChange={(open) => open && onOpen?.()}>
      <span ref={anchor} className="action-menu-anchor" data-action-menu="">
        {trigger}
      </span>
      <Popover className="popover" placement="bottom end" offset={4}>
        <Menu className="menu" aria-label={label} disabledKeys={disabledKeys} onAction={(key: Key) => onAction(String(key))}>
          {actions.flatMap((action) => [
            ...(action.separatorBefore ? [<Separator key={`${action.id}-sep`} className="menu-separator" />] : []),
            <MenuItem key={action.id} id={action.id} className="menu-item" data-danger={action.danger || undefined} textValue={action.label}>
              {action.icon && <action.icon size={16} aria-hidden="true" />}
              <span className="menu-item-label">{action.label}</span>
              {action.hint && <span className="menu-item-hint">{shortcutText(action.hint)}</span>}
            </MenuItem>,
          ])}
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}

/** Related actions joined into one control, like Stop | Restart. */
export function ButtonGroup({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div role="group" aria-label={label} className="btn-group">
      {children}
    </div>
  );
}

export function SearchFilter({
  label,
  value,
  onChange,
  placeholder,
  autoFocus,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  placeholder: string;
  autoFocus?: boolean;
}) {
  const t = useT();
  return (
    <SearchField className="search" aria-label={label} value={value} onChange={onChange} autoFocus={autoFocus} data-empty={value === "" || undefined}>
      <Search className="search-icon" size={14} aria-hidden="true" />
      <Input className="input" placeholder={placeholder} spellCheck={false} autoComplete="off" />
      <AriaButton className="btn btn-icon btn-quiet btn-sm search-clear" aria-label={t("ui.searchFilter.clear", "Clear search")}>
        <X size={14} aria-hidden="true" />
      </AriaButton>
    </SearchField>
  );
}

export function Segmented<T extends string>({
  label,
  labelledBy,
  value,
  options,
  onChange,
  isDisabled,
}: {
  label: string;
  /** Ids of visible text that names the control, such as a column's label and a row's number; `label` names it otherwise. */
  labelledBy?: string;
  value: T;
  options: { id: T; label: string; isDisabled?: boolean }[];
  onChange: (value: T) => void;
  isDisabled?: boolean;
}) {
  return (
    <ToggleButtonGroup
      className="segmented"
      aria-label={labelledBy ? undefined : label}
      aria-labelledby={labelledBy}
      selectionMode="single"
      disallowEmptySelection
      isDisabled={isDisabled}
      selectedKeys={[value]}
      onSelectionChange={(keys) => {
        const next = [...keys][0];
        if (next) onChange(String(next) as T);
      }}
    >
      {options.map((o) => (
        <ToggleButton key={o.id} id={o.id} className="segment" isDisabled={o.isDisabled}>
          {o.label}
        </ToggleButton>
      ))}
    </ToggleButtonGroup>
  );
}

export function SwitchControl({ label, isSelected, isDisabled, onChange }: { label: string; isSelected: boolean; isDisabled?: boolean; onChange: (v: boolean) => void }) {
  return (
    <Switch className="switch" isSelected={isSelected} isDisabled={isDisabled} onChange={onChange} aria-label={label}>
      <span className="switch-track" aria-hidden="true">
        <span className="switch-thumb" />
      </span>
    </Switch>
  );
}

/** Anything in a dialog's body the keyboard reaches on its own. */
const CONTROL = 'a[href], button, input, select, textarea, [tabindex]:not([tabindex="-1"]), [contenteditable="true"]';

/**
 * A dialog's body: the one part of a dialog that scrolls, between its header and its footer. While it
 * scrolls and holds no control, it takes focus itself, named after its dialog, so the keyboard can
 * scroll it. A body given its own tabIndex or name keeps them.
 */
export function DialogBody({ className, children, ...props }: HTMLAttributes<HTMLDivElement>) {
  const ref = useRef<HTMLDivElement>(null);
  const own = props.tabIndex !== undefined || props["aria-label"] !== undefined || props["aria-labelledby"] !== undefined;
  const [name, setName] = useState<{ by: string | null; label: string | null } | null>(null);
  useLayoutEffect(() => {
    const body = ref.current;
    if (!body || own) return;
    let shown = "";
    const check = () => {
      const dialog = body.closest("[role=dialog], [role=alertdialog]");
      const reach = body.scrollHeight > body.clientHeight + 1 && !body.querySelector(CONTROL);
      const by = dialog?.getAttribute("aria-labelledby") ?? null;
      const label = dialog?.getAttribute("aria-label") ?? null;
      const next = reach ? `${by}|${label}` : "";
      if (next === shown) return;
      shown = next;
      setName(reach ? { by, label } : null);
    };
    // Its size and its content's, read after layout, so a check forces none: nothing here listens to scroll.
    const resized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(check);
    const watch = () => {
      resized?.disconnect();
      resized?.observe(body);
      for (const child of body.children) resized?.observe(child);
    };
    // A child coming or going is watched in turn; without ResizeObserver (tests) it's checked at once.
    const changed = new MutationObserver(() => (resized ? watch() : check()));
    watch();
    changed.observe(body, { childList: true });
    if (!resized) check();
    return () => {
      resized?.disconnect();
      changed.disconnect();
    };
  }, [own]);
  return (
    <div
      ref={ref}
      className={cx("dialog-body", className)}
      tabIndex={name ? 0 : undefined}
      role={name ? "region" : undefined}
      aria-labelledby={name?.by ?? undefined}
      aria-label={name && !name.by ? (name.label ?? undefined) : undefined}
      {...props}
    >
      {children}
    </div>
  );
}

/** A dialog's width: compact for confirmations and one field, wide for forms, full for explorers, diffs, logs and release notes. */
export type DialogSize = "compact" | "wide" | "full";

export const modalClass = (size: DialogSize = "compact") => cx("modal", size !== "compact" && `modal-${size}`);

/** One thing a bulk confirmation affects. */
export interface ConfirmItem {
  /** The whole name: shown in mono, or in the tooltip and the accessible name when `short` shows instead. */
  name: string;
  /** A short form to show in its place, such as a 12-character id. */
  short?: string;
  /** A quiet detail, where it matters: the driver, the size. */
  detail?: string;
  /** Why the action leaves this one alone, said in its row: "In use by shop-api-1, so it stays". */
  skip?: string;
  /** What taking this one costs beyond itself, said in its row in warn ink: "Quayside's Kubernetes cluster can't start without it". */
  warn?: string;
}

export interface ConfirmOptions {
  title: string;
  body: ReactNode;
  confirmLabel: string;
  tone?: "danger" | "primary";
  /** What the action affects, one row each, under the sentence in `body`. The title keeps the count. */
  items?: ConfirmItem[];
  /** The list's name for screen readers; the title when not given. */
  itemsLabel?: string;
  /** A last row adding the items up, such as the space a cleanup frees. */
  total?: { label: string; value: string };
  /** Compact unless the body needs the room, as findings with snippets do. */
  size?: DialogSize;
}

/** The list a bulk confirmation shows loads after first paint (ConfirmItems.tsx), or the moment one asks for it. */
const confirmItems = afterStartup(() => import("./ConfirmItems").then((m) => m.ConfirmItems));

/** A blocking confirmation. Used only for destructive actions, which need protected focus. */
export function ConfirmDialog({
  isOpen,
  onOpenChange,
  options,
  onConfirm,
}: {
  isOpen: boolean;
  onOpenChange: (open: boolean) => void;
  options: ConfirmOptions | null;
  onConfirm: () => void;
}) {
  const t = useT();
  const Items = confirmItems.useLoaded(!!options?.items);
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={onOpenChange} isDismissable>
      <Modal className={modalClass(options?.size)}>
        <Dialog className="dialog" role="alertdialog">
          {({ close }) =>
            options && (
              <>
                <Heading slot="title" className="dialog-title">
                  {options.title}
                </Heading>
                <DialogBody>
                  {options.body}
                  {options.items && Items && <Items items={options.items} label={options.itemsLabel ?? options.title} total={options.total} />}
                </DialogBody>
                <div className="dialog-actions">
                  <Button autoFocus onPress={close}>
                    {t("ui.dialog.cancel", "Cancel")}
                  </Button>
                  <Button
                    variant={options.tone ?? "danger"}
                    onPress={() => {
                      onConfirm();
                      close();
                    }}
                  >
                    {options.confirmLabel}
                  </Button>
                </div>
              </>
            )
          }
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

export function FormDialog({
  isOpen,
  onOpenChange,
  title,
  children,
  submitLabel,
  onSubmit,
  isPending,
  hideSubmit,
  size,
}: {
  isOpen: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  children: ReactNode;
  submitLabel: string;
  onSubmit: () => boolean | void | Promise<boolean | void>;
  isPending?: boolean;
  /** Leaves only Cancel, while the dialog waits on something outside it. */
  hideSubmit?: boolean;
  /** Compact unless the form needs the room. */
  size?: DialogSize;
}) {
  const t = useT();
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={onOpenChange} isDismissable>
      <Modal className={modalClass(size)}>
        <Dialog className="dialog">
          {({ close }) => (
            <form
              onSubmit={async (event) => {
                event.preventDefault();
                const result = await onSubmit();
                if (result !== false) close();
              }}
            >
              <Heading slot="title" className="dialog-title">
                {title}
              </Heading>
              <DialogBody>{children}</DialogBody>
              <div className="dialog-actions">
                <Button onPress={close}>{t("ui.dialog.cancel", "Cancel")}</Button>
                {!hideSubmit && (
                  <Button type="submit" variant="primary" isPending={isPending}>
                    {submitLabel}
                  </Button>
                )}
              </div>
            </form>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

export function Banner({
  tone,
  icon: Icon,
  title,
  children,
  actions,
  quiet,
}: {
  tone: "warn" | "danger" | "info" | "ok";
  icon: LucideIcon;
  title: string;
  children?: ReactNode;
  actions?: ReactNode;
  /** Not announced, because a live region nearby already says it. */
  quiet?: boolean;
}) {
  return (
    <div className="banner" data-tone={tone} role={quiet ? undefined : tone === "info" || tone === "ok" ? "status" : "alert"}>
      <Icon className="banner-icon" size={18} aria-hidden="true" />
      <div className="banner-body">
        <p className="banner-title">{title}</p>
        {children && <div className="muted">{children}</div>}
        {actions && <div className="banner-actions">{actions}</div>}
      </div>
    </div>
  );
}

export function EmptyState({ art, title, children, actions }: { art?: ReactNode; title: string; children?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="empty">
      {art && <div className="empty-art">{art}</div>}
      <h2 className="empty-title">{title}</h2>
      {children && <div className="empty-body">{children}</div>}
      {actions && <div className="empty-actions">{actions}</div>}
    </div>
  );
}

export function SkeletonRows({ rows = 6, label, header = false }: { rows?: number; label: string; header?: boolean }) {
  return (
    <div className="table-frame" role="status" aria-label={label}>
      {header && <div className="skeleton-header" />}
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} style={{ display: "flex", gap: "var(--s4)", alignItems: "center", height: "var(--row)", padding: "0 var(--s3)", borderTop: i ? "var(--hairline) solid var(--line)" : 0 }}>
          <span className="skeleton" style={{ width: "6rem" }} />
          <span className="skeleton" style={{ width: `${30 + ((i * 17) % 25)}%` }} />
          <span className="skeleton" style={{ width: "12%", marginLeft: "auto" }} />
        </div>
      ))}
    </div>
  );
}

export function FieldLabel({ children, htmlFor }: { children: ReactNode; htmlFor?: string }) {
  return (
    <Label className="field-label" htmlFor={htmlFor}>
      {children}
    </Label>
  );
}

export function Kbd({ keys }: { keys: string[] }) {
  return (
    <span>
      {shortcutKeys(keys).map((k) => (
        <kbd key={k} className="kbd">
          {k}
        </kbd>
      ))}
    </span>
  );
}

export { cx };
