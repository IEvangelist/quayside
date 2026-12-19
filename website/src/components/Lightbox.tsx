import { X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";

interface Zoomed {
  src: string;
  alt: string;
  width: number;
  height: number;
}

const reducedMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The screenshot currently showing inside a zoom button (one per theme is rendered). */
function visibleImage(button: HTMLElement): HTMLImageElement | null {
  return [...button.querySelectorAll("img")].find((img) => img.offsetParent !== null) ?? null;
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
 * go back. Works for screenshots rendered by React and by the Markdown plugin alike.
 */
export function Lightbox() {
  const dialog = useRef<HTMLDialogElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const busy = useRef(false);
  const [shot, setShot] = useState<Zoomed | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const onClick = (e: MouseEvent) => {
      const button = (e.target as Element | null)?.closest?.<HTMLElement>(".shot-zoom");
      if (!button || dialog.current?.open || busy.current) return;
      const img = visibleImage(button);
      if (!img) return;
      e.preventDefault();
      opener.current = button;
      busy.current = true;
      morph(img, () => {
        busy.current = false;
        setShot({ src: img.currentSrc || img.src, alt: img.alt, width: img.width, height: img.height });
        dialog.current?.showModal();
      });
    };
    document.addEventListener("click", onClick);
    return () => document.removeEventListener("click", onClick);
  }, []);

  const close = () => {
    if (!dialog.current?.open) return;
    setFailed(false);
    const button = opener.current;
    const thumb = button ? visibleImage(button) : null;
    const enlarged = dialog.current?.querySelector("img");
    if (enlarged) enlarged.style.viewTransitionName = "zoom";
    const finish = () => {
      if (enlarged) enlarged.style.viewTransitionName = "";
      if (thumb) thumb.style.viewTransitionName = "zoom";
      flushSync(() => {
        dialog.current?.close();
        setShot(null);
      });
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
    >
      {shot && (
        <>
          {failed ? (
            <p className="lightbox-error">This screenshot didn't load. Close it and try again.</p>
          ) : (
            <img src={shot.src} alt={shot.alt} width={shot.width} height={shot.height} onError={() => setFailed(true)} />
          )}
          <p className="lightbox-caption" aria-hidden="true">
            {shot.alt}
          </p>
        </>
      )}
      <button type="button" className="icon-button lightbox-close" aria-label="Close screenshot" autoFocus>
        <X size={20} aria-hidden="true" />
      </button>
    </dialog>
  );
}
