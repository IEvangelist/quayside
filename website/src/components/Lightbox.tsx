import { ChevronLeft, ChevronRight, X } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import { flushSync } from "react-dom";

interface Zoomed {
  src: string;
  alt: string;
  width: number;
  height: number;
  /** Set for gallery tiles, which show one theme regardless of the page's. */
  theme?: string;
}

const reducedMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The screenshot currently showing inside a zoom button (one per theme is rendered). */
function visibleImage(button: HTMLElement): HTMLImageElement | null {
  return [...button.querySelectorAll("img")].find((img) => img.offsetParent !== null) ?? null;
}

function zoomed(button: HTMLElement, img: HTMLImageElement): Zoomed {
  return { src: img.currentSrc || img.src, alt: img.alt, width: img.width, height: img.height, theme: button.dataset.shotTheme };
}

/** The screenshots a zoomed one can step through: the others inside the same [data-gallery]. */
function gallery(button: HTMLElement): HTMLElement[] {
  const root = button.closest("[data-gallery]");
  return root ? [...root.querySelectorAll<HTMLElement>(".shot-zoom")].filter((b) => visibleImage(b)) : [];
}

/** Morphs between the thumbnail and the enlarged image when the browser supports it. */
function morph(thumb: HTMLImageElement | null, update: () => void) {
  if (!document.startViewTransition || reducedMotion() || !thumb) {
    update();
    return;
  }
  thumb.style.viewTransitionName = "zoom";
  const t = document.startViewTransition(() => {
    thumb.style.viewTransitionName = "";
    flushSync(update);
  });
  void t.finished.finally(() => (thumb.style.viewTransitionName = ""));
}

/**
 * Click any screenshot to see it at full size; click again, press Esc or use the close button to
 * go back. Works for screenshots rendered by React and by the Markdown plugin alike. Inside a
 * [data-gallery], the arrow buttons and the Left and Right keys step to the neighboring screenshot.
 */
export function Lightbox() {
  const dialog = useRef<HTMLDialogElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const busy = useRef(false);
  const set = useRef<HTMLElement[]>([]);
  const [shot, setShot] = useState<Zoomed | null>(null);
  const [index, setIndex] = useState(-1);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const onClick = (e: globalThis.MouseEvent) => {
      const button = (e.target as Element | null)?.closest?.<HTMLElement>(".shot-zoom");
      if (!button || dialog.current?.open || busy.current) return;
      const img = visibleImage(button);
      if (!img) return;
      e.preventDefault();
      opener.current = button;
      busy.current = true;
      const list = gallery(button);
      set.current = list.length > 1 ? list : [];
      morph(img, () => {
        busy.current = false;
        setShot(zoomed(button, img));
        setIndex(set.current.indexOf(button));
        dialog.current?.showModal();
      });
    };
    document.addEventListener("click", onClick);
    return () => document.removeEventListener("click", onClick);
  }, []);

  const step = (delta: number) => {
    const list = set.current;
    if (index < 0 || !list.length) return;
    const next = (index + delta + list.length) % list.length;
    const button = list[next];
    const img = visibleImage(button);
    if (!img) return;
    opener.current = button;
    setFailed(false);
    setShot(zoomed(button, img));
    setIndex(next);
    // Warm the next one in the same direction, so holding an arrow key doesn't wait on the network.
    const ahead = visibleImage(list[(next + delta + list.length) % list.length]);
    if (ahead) new Image().src = ahead.currentSrc || ahead.src;
  };

  const onStep = (delta: number) => (e: MouseEvent) => {
    e.stopPropagation();
    step(delta);
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (index < 0 || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
    e.preventDefault();
    step(e.key === "ArrowLeft" ? -1 : 1);
  };

  const close = () => {
    if (!dialog.current?.open) return;
    setFailed(false);
    const button = opener.current;
    const thumb = button ? visibleImage(button) : null;
    // After stepping through a gallery, the screenshot to shrink back into may be off screen.
    const box = thumb?.getBoundingClientRect();
    if (box && (box.bottom < 0 || box.top > innerHeight)) thumb!.scrollIntoView({ block: "center" });
    const enlarged = dialog.current?.querySelector("img");
    if (enlarged) enlarged.style.viewTransitionName = "zoom";
    const finish = () => {
      if (enlarged) enlarged.style.viewTransitionName = "";
      if (thumb) thumb.style.viewTransitionName = "zoom";
      flushSync(() => {
        dialog.current?.close();
        setShot(null);
        setIndex(-1);
      });
      set.current = [];
    };
    if (!document.startViewTransition || reducedMotion() || !thumb) {
      finish();
      button?.focus();
      return;
    }
    const t = document.startViewTransition(finish);
    void t.finished.finally(() => {
      if (thumb) thumb.style.viewTransitionName = "";
      button?.focus();
    });
  };

  return (
    <dialog
      ref={dialog}
      className="lightbox"
      aria-label={shot ? `Screenshot: ${shot.alt}` : "Screenshot"}
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
      onClick={close}
      onKeyDown={onKeyDown}
    >
      {shot && (
        <>
          {failed ? (
            <p className="lightbox-error">This screenshot didn't load. Close it and try again.</p>
          ) : (
            <img key={shot.src} src={shot.src} alt={shot.alt} width={shot.width} height={shot.height} onError={() => setFailed(true)} />
          )}
          <p className="lightbox-caption" aria-hidden="true">
            {shot.alt}
          </p>
        </>
      )}
      {index >= 0 && (
        <>
          <p className="lightbox-count" role="status">
            {index + 1} of {set.current.length}
            {shot?.theme ? `, ${shot.theme} theme` : ""}
            <span className="sr-only">: {shot?.alt}</span>
          </p>
          <button type="button" className="icon-button lightbox-step lightbox-prev" aria-label="Previous screenshot" title="Previous screenshot (Left)" onClick={onStep(-1)}>
            <ChevronLeft size={24} aria-hidden="true" />
          </button>
          <button type="button" className="icon-button lightbox-step lightbox-next" aria-label="Next screenshot" title="Next screenshot (Right)" onClick={onStep(1)}>
            <ChevronRight size={24} aria-hidden="true" />
          </button>
        </>
      )}
      <button type="button" className="icon-button lightbox-close" aria-label="Close screenshot" autoFocus>
        <X size={20} aria-hidden="true" />
      </button>
    </dialog>
  );
}
