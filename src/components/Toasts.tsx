import { CircleCheck, CircleX, Info, TriangleExclamationPoint, X } from "lucide-react";
import { Button as AriaButton, Text, UNSTABLE_Toast as Toast, UNSTABLE_ToastContent as ToastContent, UNSTABLE_ToastRegion as ToastRegion } from "react-aria-components";
import { useNavigate } from "react-router";
import { toastQueue, type ToastContent as Content } from "../lib/activity";
import { Button } from "./ui";

const icons = { ok: CircleCheck, danger: CircleX, info: Info, warn: TriangleExclamationPoint };

export function Toasts() {
  const navigate = useNavigate();
  return (
    <ToastRegion queue={toastQueue} className="toast-region">
      {({ toast }) => {
        const content: Content = toast.content;
        const Icon = icons[content.tone];
        return (
          <Toast toast={toast} className="toast" data-tone={content.tone} style={{ viewTransitionName: toast.key }}>
            <Icon className="toast-icon" size={18} aria-hidden="true" />
            <ToastContent className="toast-content">
              <Text slot="title" className="toast-title">
                {content.title}
              </Text>
              {content.description && (
                <Text slot="description" className="toast-description">
                  {content.description}
                </Text>
              )}
              {content.action && (
                <div className="toast-actions">
                  <Button
                    size="sm"
                    onPress={() => {
                      const action = content.action!;
                      if ("href" in action) navigate(action.href);
                      else action.run();
                      toastQueue.close(toast.key);
                    }}
                  >
                    {content.action.label}
                  </Button>
                </div>
              )}
            </ToastContent>
            <AriaButton slot="close" className="btn btn-icon btn-quiet btn-sm" aria-label="Dismiss notification">
              <X size={14} aria-hidden="true" />
            </AriaButton>
          </Toast>
        );
      }}
    </ToastRegion>
  );
}
