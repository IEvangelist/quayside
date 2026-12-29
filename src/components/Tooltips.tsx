import { cloneElement, useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactElement, type ReactNode } from "react";
import { Tooltip, TooltipTriggerStateContext } from "react-aria-components";

/** How long the pointer rests before a tooltip shows, as React Aria's TooltipTrigger waits. */
export const SHOW_DELAY = 500;
/** After one tooltip closes, the next shows at once for this long, so scanning a row stays quick. */
const WARM_FOR = 600;
/** Grace for the pointer to cross the gap onto the tooltip, which stays open while hovered. */
const HIDE_DELAY = 120;

// Markup for <Tip>, by the id it puts in data-tip.
const tips = new Map<string, ReactNode>();
const listeners = new Set<() => void>();
const subscribe = (fn: () => void) => (listeners.add(fn), () => void listeners.delete(fn));
const changed = () => listeners.forEach((fn) => fn());

/**
 * A tooltip with markup for any element, focusable or not: `<Tip content={<>…</>}><span>…</span></Tip>`.
 * The child must pass `data-*` props through to its element, as DOM elements and React Aria's do.
 * For plain text, a `title` attribute is enough: the tooltip layer draws it the same way.
 */
export function Tip({ content, children }: { content: ReactNode; children: ReactElement<Record<string, unknown>> }) {
  const id = useId();
  useLayoutEffect(() => {
    tips.set(id, content);
    changed();
  }, [id, content]);
  useLayoutEffect(
    () => () => {
      tips.delete(id);
      changed();
    },
    [id],
  );
  return cloneElement(children, { "data-tip": id });
}

interface Shown {
  el: Element;
  /** A title's text; `null` for a <Tip>. */
  text: string | null;
  tip: string | null;
  /** Shown for the pointer (the title is held back so the browser's own tooltip never appears) or for keyboard focus. */
  via: "pointer" | "focus";
}

/** The element whose tooltip `target` is in: the nearest one with a title or a <Tip>. */
function owner(target: EventTarget | null, held: Element | null): Element | null {
  for (let el = target instanceof Element ? target : null; el && el !== document.body; el = el.parentElement) {
    // A frame's title is its accessible name, not a tooltip, and the page inside it has its own.
    if (el.tagName === "IFRAME") return null;
    if (el === held || el.hasAttribute("data-tip") || el.getAttribute("title")?.trim()) return el;
  }
  return null;
}

function describedBy(el: Element, id: string, add: boolean) {
  const ids = (el.getAttribute("aria-describedby") ?? "").split(/\s+/).filter((x) => x && x !== id);
  if (add) ids.push(id);
  if (ids.length) el.setAttribute("aria-describedby", ids.join(" "));
  else el.removeAttribute("aria-describedby");
}

/**
 * Draws every `title` in the app, and every <Tip>, as Quayside's own tooltip: placed by React Aria so it
 * flips and shifts to stay in the window, shown after a short rest or on keyboard focus, hoverable, and
 * closed by Esc, a click, scrolling or leaving. Mount it once.
 *
 * For the pointer, the title is taken off the element while it's hovered, so the browser's tooltip never
 * shows, and the tooltip describes the element instead; leaving puts it back. Keyboard focus leaves the
 * title alone, since browsers don't show it then and screen readers read it as the description.
 */
export function TooltipLayer() {
  const id = useId();
  const [shown, setShown] = useState<Shown | null>(null);
  const triggerRef = useRef<Element | null>(null);
  const tooltipRef = useRef<HTMLDivElement>(null);
  const hideRef = useRef(() => {});
  const markup = useSyncExternalStore(
    subscribe,
    () => (shown?.tip ? tips.get(shown.tip) : undefined),
    () => undefined,
  );

  useEffect(() => {
    // The element the pointer is on, with the title it held back; shown or waiting to be.
    let held: { el: Element; title: string | null } | null = null;
    let open: Shown | null = null;
    let showTimer = 0;
    let hideTimer = 0;
    let closedAt = 0;
    let watch: MutationObserver | null = null;

    const show = (next: Shown | null) => {
      if (open && open.el !== next?.el) describedBy(open.el, id, false);
      if (!next && open) closedAt = Date.now();
      open = next;
      if (next && (next.via === "pointer" || next.tip)) describedBy(next.el, id, true);
      triggerRef.current = next?.el ?? null;
      setShown(next);
    };
    const hide = () => {
      window.clearTimeout(showTimer);
      window.clearTimeout(hideTimer);
      if (open) show(null);
    };
    hideRef.current = hide;
    const release = () => {
      watch?.disconnect();
      watch = null;
      if (!held) return;
      const { el, title } = held;
      held = null;
      // React may have set a new title meanwhile; that one stays.
      if (title !== null && !el.hasAttribute("title")) el.setAttribute("title", title);
    };
    const content = (el: Element, title: string | null): Shown | null => {
      const tip = el.getAttribute("data-tip");
      if (tip) return { el, text: null, tip, via: "pointer" };
      return title?.trim() ? { el, text: title, tip: null, via: "pointer" } : null;
    };
    const hold = (el: Element) => {
      release();
      const title = el.getAttribute("title");
      if (title !== null) el.removeAttribute("title");
      held = { el, title };
      // A title React changes while it's held is taken up and held back again.
      watch = new MutationObserver(() => {
        const next = el.getAttribute("title");
        if (next === null || !held) return;
        el.removeAttribute("title");
        held.title = next;
        if (open?.el === el) show(content(el, next));
      });
      watch.observe(el, { attributes: true, attributeFilter: ["title", "data-tip"] });
    };

    const onOver = (e: PointerEvent) => {
      if (e.pointerType === "touch") return;
      if (tooltipRef.current?.contains(e.target as Node)) {
        window.clearTimeout(hideTimer);
        return;
      }
      const el = owner(e.target, held?.el ?? null);
      if (el && el === held?.el) {
        window.clearTimeout(hideTimer);
        return;
      }
      window.clearTimeout(showTimer);
      release();
      if (!el) {
        window.clearTimeout(hideTimer);
        if (open) hideTimer = window.setTimeout(() => show(null), HIDE_DELAY);
        return;
      }
      hold(el);
      const next = content(el, held!.title);
      if (!next) return hide();
      const warm = open !== null || Date.now() - closedAt < WARM_FOR;
      window.clearTimeout(hideTimer);
      if (warm) show(next);
      else {
        if (open) show(null);
        showTimer = window.setTimeout(() => el.isConnected && held?.el === el && show(next), SHOW_DELAY);
      }
    };
    const onOut = (e: PointerEvent) => {
      // Leaving the window.
      if (!e.relatedTarget) {
        hide();
        release();
      }
    };
    // A click dismisses it, as with the browser's own; the title stays held until the pointer leaves.
    const onDown = () => hide();
    const onFocus = (e: FocusEvent) => {
      const el = e.target instanceof Element ? e.target : null;
      if (!el?.matches(":focus-visible")) return;
      const tip = el.getAttribute("data-tip");
      const text = el.getAttribute("title");
      if (!tip && !text?.trim()) return;
      window.clearTimeout(showTimer);
      window.clearTimeout(hideTimer);
      show({ el, text: tip ? null : text, tip, via: "focus" });
    };
    const onBlur = (e: FocusEvent) => {
      if (open?.via === "focus" && open.el === e.target) hide();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    const onScroll = (e: Event) => {
      if (!tooltipRef.current?.contains(e.target as Node)) hide();
    };

    document.addEventListener("pointerover", onOver, true);
    document.addEventListener("pointerout", onOut, true);
    document.addEventListener("pointerdown", onDown, true);
    document.addEventListener("focusin", onFocus, true);
    document.addEventListener("focusout", onBlur, true);
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("blur", hide);
    // A row can be removed under the pointer.
    const gone = window.setInterval(() => open && !open.el.isConnected && hide(), 500);
    return () => {
      document.removeEventListener("pointerover", onOver, true);
      document.removeEventListener("pointerout", onOut, true);
      document.removeEventListener("pointerdown", onDown, true);
      document.removeEventListener("focusin", onFocus, true);
      document.removeEventListener("focusout", onBlur, true);
      document.removeEventListener("keydown", onKey, true);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("blur", hide);
      window.clearInterval(gone);
      hide();
      release();
    };
  }, [id]);

  const body = shown?.tip ? markup : shown?.text;
  if (!shown || body == null) return null;
  // Standalone, React Aria's Tooltip still reads the trigger's state from context for positioning.
  const state = { isOpen: true, shouldSkipAnimation: false, open: () => {}, close: () => hideRef.current() };
  return (
    <TooltipTriggerStateContext.Provider value={state}>
      <Tooltip ref={tooltipRef} className={shown.tip ? "tooltip" : "tooltip tooltip-text"} triggerRef={triggerRef} isOpen offset={6} placement="top">
        <div id={id}>{body}</div>
      </Tooltip>
    </TooltipTriggerStateContext.Provider>
  );
}
