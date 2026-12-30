import { ClipboardPaste, Copy, Scissors, TextSelect } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { Menu, MenuItem, Popover, Separator, type Key } from "react-aria-components";
import type { MenuAction } from "../components/ui";
import { t } from "./i18n";
import { shortcutText } from "./platform";

/** A menu any element can offer on right-click, Shift+F10 or the Menu key. */
export interface MenuSpec {
  label: string;
  actions: MenuAction[];
  onAction: (id: string) => void;
  /** Called as the menu opens. */
  onOpen?: () => void;
}

/** A menu that depends on exactly what was clicked inside the element, such as one log line. */
export type MenuResolver = (target: Element) => MenuSpec | null;

const specs = new WeakMap<Element, MenuSpec | MenuResolver>();

/** Attaches a menu to an element; `ActionMenu` does this for its row automatically. */
export function registerMenu(el: Element | null, spec: MenuSpec | MenuResolver) {
  if (!el) return;
  specs.set(el, spec);
  el.setAttribute("data-menu-scope", "");
}

/** Ref callback that gives an element (a table row, a tile) its own context menu. */
export function useMenuScope(spec: MenuSpec) {
  const latest = useRef(spec);
  latest.current = spec;
  return useCallback((el: Element | null) => {
    if (!el) return;
    registerMenu(el, {
      get label() {
        return latest.current.label;
      },
      get actions() {
        return latest.current.actions;
      },
      onAction: (id) => latest.current.onAction(id),
    });
  }, []);
}

type Editable = HTMLInputElement | HTMLTextAreaElement;

function editableTarget(target: Element): Editable | null {
  const el = target.closest("input, textarea"); // i18n-ignore: a CSS selector
  if (!el) return null;
  if (el instanceof HTMLInputElement && !["text", "search", "url", "email", "tel", "password", "number", ""].includes(el.type)) return null;
  return el as Editable;
}

/** Ref callback for a menu that's built from the exact element clicked. */
export function useMenuResolver(resolve: MenuResolver) {
  const latest = useRef(resolve);
  latest.current = resolve;
  return useCallback((el: Element | null) => registerMenu(el, (target) => latest.current(target)), []);
}

function resolve(entry: MenuSpec | MenuResolver | undefined, target: Element) {
  return typeof entry === "function" ? entry(target) : (entry ?? null);
}

/** The menu for the nearest registered element: the row's own actions, or a scope's menu. */
function scopedMenu(target: Element): MenuSpec | null {
  for (let el: Element | null = target.closest("[data-menu-scope]"); el; el = el.parentElement?.closest("[data-menu-scope]") ?? null) {
    const spec = resolve(specs.get(el), target);
    if (spec) return spec;
  }
  const row = target.closest("[role=row]");
  const anchor = row?.querySelector("[data-action-menu]");
  return anchor ? resolve(specs.get(anchor), target) : null;
}

interface OpenMenu {
  x: number;
  y: number;
  spec: MenuSpec;
  keyboard: boolean;
}

function textMenu(el: Editable): MenuSpec {
  const selected = (el.selectionStart ?? 0) !== (el.selectionEnd ?? 0);
  const readOnly = el.readOnly || el.disabled;
  const secret = el instanceof HTMLInputElement && el.type === "password";
  return {
    label: t("contextMenu.edit.label", "Edit"),
    actions: [
      { id: "cut", label: t("contextMenu.edit.cut", "Cut"), icon: Scissors, hint: "Ctrl+X", disabled: !selected || readOnly || secret },
      { id: "copy", label: t("contextMenu.edit.copy", "Copy"), icon: Copy, hint: "Ctrl+C", disabled: !selected || secret },
      { id: "paste", label: t("contextMenu.edit.paste", "Paste"), icon: ClipboardPaste, hint: "Ctrl+V", disabled: readOnly },
      { id: "select", label: t("contextMenu.edit.selectAll", "Select All"), icon: TextSelect, hint: "Ctrl+A", separatorBefore: true, disabled: !el.value },
    ],
    onAction: (id) => {
      el.focus();
      if (id === "cut" || id === "copy") document.execCommand(id);
      else if (id === "select") el.select();
      else if (id === "paste")
        void navigator.clipboard.readText().then((text) => {
          el.focus();
          // insertText goes through the browser's editing pipeline, so React sees a normal change.
          document.execCommand("insertText", false, text);
        });
    },
  };
}

function selectionMenu(text: string): MenuSpec {
  return {
    label: t("contextMenu.selection.label", "Selection"),
    actions: [{ id: "copy", label: t("contextMenu.selection.copy", "Copy"), icon: Copy, hint: "Ctrl+C" }],
    onAction: () => void navigator.clipboard.writeText(text),
  };
}

/**
 * Replaces the browser's context menu everywhere. Right-click (or Shift+F10 / the Menu key) shows,
 * in order: an editing menu in text fields, Copy for selected text, then the nearest element's own
 * menu. Anywhere else nothing appears, rather than the browser's Back/Reload/Inspect.
 */
export function ContextMenuProvider({ children }: { children: ReactNode }) {
  const [open, setOpen] = useState<OpenMenu | null>(null);
  const anchor = useRef<HTMLDivElement>(null);
  const returnFocus = useRef<HTMLElement | null>(null);

  const openRef = useRef(false);
  openRef.current = open !== null;

  useEffect(() => {
    const show = (target: Element, point: { x: number; y: number }, keyboard: boolean) => {
      if (target.closest(".popover")) return;
      const editable = editableTarget(target);
      const selection = window.getSelection();
      const selected = selection && !selection.isCollapsed ? selection.toString() : "";
      const spec = editable ? textMenu(editable) : selected && selection?.containsNode(target, true) ? selectionMenu(selected) : scopedMenu(target);
      if (!spec) return;
      spec.onOpen?.();
      returnFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      setOpen({ ...point, spec, keyboard });
    };
    const onContextMenu = (event: MouseEvent) => {
      event.preventDefault();
      // Keyboard-invoked menus arrive without a pointer position; anchor them to the focused element.
      const keyboard = event.button !== 2 || (event.clientX === 0 && event.clientY === 0);
      const hit = event.target instanceof Element ? event.target : null;
      if (!hit || hit.closest(".context-menu")) return;
      if (keyboard) {
        const rect = hit.getBoundingClientRect();
        show(hit, { x: rect.left + 8, y: rect.top + Math.min(rect.height, 32) }, true);
        return;
      }
      const point = { x: event.clientX, y: event.clientY };
      if (!openRef.current) {
        show(hit, point, false);
        return;
      }
      // A menu is open, so the page underneath isn't hit-testable. Close it, then open a new one
      // for whatever is really under the pointer, like Windows does.
      flushSync(() => setOpen(null));
      requestAnimationFrame(() => {
        const target = document.elementFromPoint(point.x, point.y);
        if (target) show(target, point, false);
      });
    };
    // Capture, so components that stop propagation can't let the browser's menu through.
    document.addEventListener("contextmenu", onContextMenu, true);
    return () => document.removeEventListener("contextmenu", onContextMenu, true);
  }, []);
  const close = () => {
    setOpen(null);
    returnFocus.current?.focus({ preventScroll: true });
  };

  const disabledKeys = open?.spec.actions.filter((a) => a.disabled).map((a) => a.id) ?? [];

  return (
    <>
      {children}
      <div ref={anchor} className="context-anchor" style={{ left: open?.x ?? 0, top: open?.y ?? 0 }} aria-hidden="true" />
      {open && (
        <Popover className="popover context-menu" triggerRef={anchor} isOpen onOpenChange={(o) => !o && close()} placement="bottom start" offset={2} shouldFlip>
          <Menu
            className="menu"
            aria-label={open.spec.label}
            autoFocus={open.keyboard ? "first" : true}
            disabledKeys={disabledKeys}
            onAction={(key: Key) => {
              const spec = open.spec;
              setOpen(null);
              spec.onAction(String(key));
            }}
            onClose={close}
          >
            {open.spec.actions.flatMap((action) => [
              ...(action.separatorBefore ? [<Separator key={`${action.id}-sep`} className="menu-separator" />] : []),
              <MenuItem key={action.id} id={action.id} className="menu-item" data-danger={action.danger || undefined} textValue={action.label}>
                {action.icon && <action.icon size={16} aria-hidden="true" />}
                <span className="menu-item-label">{action.label}</span>
                {action.hint && <span className="menu-item-hint">{shortcutText(action.hint)}</span>}
              </MenuItem>,
            ])}
          </Menu>
        </Popover>
      )}
    </>
  );
}
