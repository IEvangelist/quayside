import { useEffect, useState, type ComponentType } from "react";
import { Dialog, Modal, ModalOverlay } from "react-aria-components";
import { useT } from "../lib/i18n";
import { useUi, useUiFlags } from "../lib/ui";

type Body = ComponentType<{ close: () => void; typedEarly?: string }>;

// The palette's commands load after startup (keeping first paint small) and are ready long before the first Ctrl+K.
let loaded: Body | null = null;
let loading: Promise<Body> | null = null;
function loadBody() {
  loading ??= import("./PaletteBody").then((m) => (loaded = m.PaletteBody));
  return loading;
}

export function CommandPalette() {
  const t = useT();
  const { setPaletteOpen } = useUi();
  const { paletteOpen } = useUiFlags();
  const [Body, setBody] = useState<Body | null>(() => loaded);
  // A Ctrl+K in the first moments after launch can come before the commands have loaded: what's
  // typed meanwhile is kept and becomes the search, rather than lost.
  const [typedEarly, setTypedEarly] = useState("");

  useEffect(() => {
    if (Body) return;
    const ready = () => void loadBody().then((b) => setBody(() => b));
    if (paletteOpen || !("requestIdleCallback" in window)) {
      ready();
      return;
    }
    const id = requestIdleCallback(ready, { timeout: 2000 });
    return () => cancelIdleCallback(id);
  }, [Body, paletteOpen]);

  useEffect(() => {
    if (!paletteOpen) return setTypedEarly("");
    if (Body) return;
    const keep = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
      // Once the search field is there, it takes its keys itself.
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return;
      if (e.key === "Backspace") setTypedEarly((s) => s.slice(0, -1));
      else if (e.key.length === 1) setTypedEarly((s) => s + e.key);
      else return;
      // The key is kept here, so the search field, should it appear before the key's character
      // lands, doesn't take it as well.
      e.preventDefault();
    };
    window.addEventListener("keydown", keep);
    return () => window.removeEventListener("keydown", keep);
  }, [Body, paletteOpen]);

  return (
    <ModalOverlay className="modal-overlay" isOpen={paletteOpen} onOpenChange={setPaletteOpen} isDismissable>
      <Modal className="modal palette">
        <Dialog aria-label={t("commandPalette.label", "Command palette")} style={{ outline: "none" }}>
          {({ close }) => (Body ? <Body close={close} typedEarly={typedEarly} /> : null)}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}