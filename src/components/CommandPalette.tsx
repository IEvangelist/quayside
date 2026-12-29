import { useEffect, useState, type ComponentType } from "react";
import { Dialog, Modal, ModalOverlay } from "react-aria-components";
import { useT } from "../lib/i18n";
import { useUi, useUiFlags } from "../lib/ui";

type Body = ComponentType<{ close: () => void }>;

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

  return (
    <ModalOverlay className="modal-overlay" isOpen={paletteOpen} onOpenChange={setPaletteOpen} isDismissable>
      <Modal className="modal palette">
        <Dialog aria-label={t("commandPalette.label", "Command palette")} style={{ outline: "none" }}>
          {({ close }) => (Body ? <Body close={close} /> : null)}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}