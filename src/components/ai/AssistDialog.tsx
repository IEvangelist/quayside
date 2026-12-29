import { useMemo } from "react";
import { Dialog, Modal, ModalOverlay } from "react-aria-components";
import { closeAssist, type AssistRequest } from "../../lib/ai";
import { useT } from "../../lib/i18n";
import { AssistPanel } from "./AssistPanel";

/** An assist asked for where there's no room inline: a row's menu or the command palette. */
export function AssistDialog({ request }: { request: AssistRequest & { key: number } }) {
  const t = useT();
  // Facts are read once, when it opens.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const input = useMemo(() => request.input(), [request.key]);
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && closeAssist()} isDismissable>
      <Modal className="modal assist-modal">
        <Dialog className="assist-dialog" aria-label={t("assistDialog.label", "{{assist}}: {{subject}}", { assist: request.label, subject: request.subject })}>
          <AssistPanel key={request.key} title={request.label} subject={request.subject} input={input} onClose={closeAssist} />
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
