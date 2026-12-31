import { cloneElement, useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactElement, type ReactNode } from "react";
import { Tooltip, TooltipTriggerStateContext } from "react-aria-components";

/** How long the pointer rests before a tooltip shows, as React Aria's TooltipTrigger waits. */
export const SHOW_DELAY = 500;
/** After one tooltip closes, the next shows at once for this long, so scanning a row stays quick. */
const WARM_FOR = 600;
/** Grace for the pointer to cross the gap onto the tooltip, which stays open while hovered. */
const HIDE_DELAY = 120;
/** How close a tooltip on something in the page comes to the page's edge. */
const PAGE_GAP = 8;

/**
 * How far to shift a tooltip of `width` that React Aria centers over `trigger` ("top") so it stays
 * inside `page`, PAGE_GAP from its edges: positive moves it right, 0 when it already fits. Centered
 * over a control near the page's left edge, such as a log line's chevron, it would cover the sidebar.
 */
export function pageNudge(page: { left: number; right: number }, trigger: { left: number; width: number }, width: number) {
  const left = trigger.left + trigger.width / 2 - width / 2;
  return Math.round(Math.max(0, page.left + PAGE_GAP - left) - Math.max(0, left + width - (page.right - PAGE_GAP)));
}

// Markup for <Tip>, by the id it puts in data-tip.
const tips = new Map<string, ReactNode>();
const listeners = new Set<() => void>();
const subscribe = (fn: () => void) => (listeners.add(fn), () => void listeners.delete(fn));
const changed = () => listeners.forEach((fn) => fn());

/**
 * A tooltip with markup for any element, focusable or not: `<Tip content={<>…</>}><span>…</span></Tip>`.
 * The child must pass `data-*` props through to its element, as DOM elements and React Aria's do.
 * For plain text, a `title` attribute is enough: the tooltip layer draws it the same way. With no
 * content it draws nothing, so a tooltip that comes and goes keeps its element in place.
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
  return cloneElement(children, content || content === 0 ? { "data-tip": id } : {});
}

interface Shown {
  el: Element;
  /** A title's text; `null` for a <Tip>. */
  text: string | null;
  tip: string | null;
  /** Shown for the pointer (the title is held back so the browser's own tooltip never appears) or for keyboard focus. */
  via: "pointer" | "focus";
  /** How many times its control has moved under it, so it's placed again. */
  moves: number;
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
 * flips and shifts to stay in the window, shown after a short rest or on keyboard focus, and hoverable.
 * It stays while the pointer is on its control or on the tooltip, or keyboard focus is on its control,
 * whatever scrolls or gets clicked elsewhere, and follows its control when that scrolls. It closes on
 * Esc, on a click on its control, or once both pointer and focus have left (WCAG 1.4.13). Mount it once.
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
  const markup = useSyncExternalStore(
    subscribe,
    () => (shown?.tip ? tips.get(shown.tip) : undefined),
    () => undefined,
  );

  useEffect(() => {
    // The element the pointer is on, with the title it held back; shown or waiting to be.
    let held: { el: Element; title: string | null } | null = null;
    let open: Shown | null = null;
    // What holds the open tooltip up: the pointer on its control or on it, and keyboard focus on its control.
    let hovered = false;
    let focused = false;
    // Where the pointer last was, to tell after a scroll whether it's still on the control.
    let at: { x: number; y: number } | null = null;
    let showTimer = 0;
    let hideTimer = 0;
    let closedAt = 0;
    let watch: MutationObserver | null = null;
    // While a tooltip shows, a check that its control is still there: a row can be removed under
    // the pointer. Nothing runs while none shows.
    let gone = 0;

    const show = (next: Shown | null) => {
      if (open && open.el !== next?.el) describedBy(open.el, id, false);
      if (!next && open) closedAt = Date.now();
      if (!next || next.el !== open?.el) hovered = focused = false;
      open = next;
      if (next && (next.via === "pointer" || next.tip)) describedBy(next.el, id, true);
      if (next && !gone) gone = window.setInterval(() => open && !open.el.isConnected && hide(), 500);
      if (!next && gone) {
        window.clearInterval(gone);
        gone = 0;
      }
      triggerRef.current = next?.el ?? null;
      setShown(next);
    };
    const hide = () => {
      window.clearTimeout(showTimer);
      window.clearTimeout(hideTimer);
      if (open) show(null);
    };
    const focusVisible = (el: Element) => el === document.activeElement && el.matches(":focus-visible");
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
      if (tip) return { el, text: null, tip, via: "pointer", moves: 0 };
      return title?.trim() ? { el, text: title, tip: null, via: "pointer", moves: 0 } : null;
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
    const reveal = (next: Shown) => {
      show(next);
      hovered = true;
      focused = focusVisible(next.el);
    };

    const onOver = (e: PointerEvent) => {
      if (e.pointerType === "touch") return;
      at = { x: e.clientX, y: e.clientY };
      if (tooltipRef.current?.contains(e.target as Node)) {
        window.clearTimeout(hideTimer);
        hovered = open !== null;
        return;
      }
      const el = owner(e.target, held?.el ?? null);
      if (el && el === held?.el) {
        window.clearTimeout(hideTimer);
        hovered = open?.el === el;
        return;
      }
      window.clearTimeout(showTimer);
      release();
      if (!el) {
        window.clearTimeout(hideTimer);
        hovered = false;
        // Focus on its control keeps it; otherwise it waits a moment for the pointer to reach it.
        if (open && !focused) hideTimer = window.setTimeout(hide, HIDE_DELAY);
        return;
      }
      hold(el);
      if (open?.el === el) {
        // Back on the control focus holds it up for: it describes the control while the title is held back.
        window.clearTimeout(hideTimer);
        describedBy(el, id, true);
        hovered = true;
        return;
      }
      const next = content(el, held!.title);
      if (!next) return hide();
      const warm = open !== null || Date.now() - closedAt < WARM_FOR;
      window.clearTimeout(hideTimer);
      if (warm) reveal(next);
      else {
        if (open) show(null);
        showTimer = window.setTimeout(() => el.isConnected && held?.el === el && reveal(next), SHOW_DELAY);
      }
    };
    const onMove = (e: PointerEvent) => {
      if (e.pointerType !== "touch") at = { x: e.clientX, y: e.clientY };
    };
    const onOut = (e: PointerEvent) => {
      // Leaving the window.
      if (e.relatedTarget) return;
      at = null;
      hovered = false;
      window.clearTimeout(showTimer);
      release();
      if (!focused) hide();
    };
    // A click on its control dismisses it, as with the browser's own; the title stays held until the
    // pointer leaves. A click anywhere else leaves it to the pointer and focus.
    const onDown = (e: PointerEvent) => {
      const target = e.target as Node;
      if (open?.el.contains(target) || held?.el.contains(target)) hide();
    };
    const onFocus = (e: FocusEvent) => {
      const el = e.target instanceof Element ? e.target : null;
      if (!el?.matches(":focus-visible")) return;
      if (open?.el === el) {
        focused = true;
        window.clearTimeout(hideTimer);
        return;
      }
      const tip = el.getAttribute("data-tip");
      // With the pointer resting on it, its title is already held back.
      const pointer = held?.el === el;
      const text = pointer ? held!.title : el.getAttribute("title");
      if (!tip && !text?.trim()) return;
      window.clearTimeout(showTimer);
      window.clearTimeout(hideTimer);
      show({ el, text: tip ? null : text, tip, via: pointer ? "pointer" : "focus", moves: 0 });
      focused = true;
      hovered = pointer;
    };
    const onBlur = (e: FocusEvent) => {
      if (open?.el !== e.target) return;
      focused = false;
      if (!hovered) hide();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    // Only a scroll that moves the control matters; a followed log scrolling elsewhere leaves the
    // tooltip be. Once its control moves, the tooltip goes with it while the pointer is still on the
    // control or the tooltip, or focus is on the control, and closes otherwise.
    const onScroll = (e: Event) => {
      if (!open) return;
      const target = e.target;
      if (target instanceof Node && target !== document && (tooltipRef.current?.contains(target) || !target.contains(open.el))) return;
      const under = at ? document.elementFromPoint?.(at.x, at.y) : null;
      hovered = !!under && (open.el.contains(under) || !!tooltipRef.current?.contains(under));
      const r = open.el.getBoundingClientRect();
      const onScreen = r.bottom > 0 && r.right > 0 && r.top < window.innerHeight && r.left < window.innerWidth;
      if (!onScreen || (!hovered && !focused)) return hide();
      open = { ...open, moves: open.moves + 1 };
      setShown(open);
    };

    document.addEventListener("pointerover", onOver, true);
    document.addEventListener("pointermove", onMove, { capture: true, passive: true });
    document.addEventListener("pointerout", onOut, true);
    document.addEventListener("pointerdown", onDown, true);
    document.addEventListener("focusin", onFocus, true);
    document.addEventListener("focusout", onBlur, true);
    document.addEventListener("keydown", onKey, true);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("blur", hide);
    return () => {
      document.removeEventListener("pointerover", onOver, true);
      document.removeEventListener("pointermove", onMove, true);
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

  // A tooltip on something in the page stays inside the page (pageNudge).
  const [nudge, setNudge] = useState<{ for: Shown | null; px: number }>({ for: null, px: 0 });
  useLayoutEffect(() => {
    const tip = tooltipRef.current;
    const page = shown?.el.closest("main");
    if (!shown || !tip || !page) return;
    const px = pageNudge(page.getBoundingClientRect(), shown.el.getBoundingClientRect(), tip.offsetWidth);
    setNudge((was) => (was.for === shown && was.px === px ? was : { for: shown, px }));
  }, [shown, body]);

  if (!shown || body == null) return null;
  // Standalone, React Aria's Tooltip still reads the trigger's state from context for positioning. It
  // asks to close when the pointer leaves the tooltip and when the control's container scrolls; the
  // layer's own listeners decide both, so those asks do nothing.
  const state = { isOpen: true, shouldSkipAnimation: shown.moves > 0, open: () => {}, close: () => {} };
  return (
    <TooltipTriggerStateContext.Provider value={state}>
      {/* A new key places it again after its control moved. */}
      <Tooltip key={shown.moves} ref={tooltipRef} className={shown.tip ? "tooltip" : "tooltip tooltip-text"} triggerRef={triggerRef} isOpen offset={6} crossOffset={nudge.for === shown ? nudge.px : 0} placement="top">
        <div id={id}>{body}</div>
      </Tooltip>
    </TooltipTriggerStateContext.Provider>
  );
}
