import type { ReactNode } from "react";
import { Dialog, Heading, Modal, ModalOverlay, Switch } from "react-aria-components";
import { useT } from "../lib/i18n";
import { Button, DialogBody, modalClass, type DialogSize } from "./ui";

/**
 * Parts of the UI kit only pages and dialogs opened after startup use. The rest of the kit, in ui.tsx,
 * loads at startup with the Containers page.
 */

/** Related actions joined into one control, like Stop | Restart. */
export function ButtonGroup({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div role="group" aria-label={label} className="btn-group">
      {children}
    </div>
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
