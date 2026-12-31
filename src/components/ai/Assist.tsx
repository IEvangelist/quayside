import { lazy, Suspense } from "react";
import { useAiOn, useAssistDialog } from "../../lib/ai";

const AssistDialog = lazy(() => import("./AssistDialog").then((m) => ({ default: m.AssistDialog })));

/** Hosts the assist opened from a row's menu or the command palette. Mounted once, in the app shell. */
export function AssistHost() {
  const request = useAssistDialog();
  const on = useAiOn();
  if (!request || !on) return null;
  return (
    <Suspense fallback={null}>
      <AssistDialog request={request} />
    </Suspense>
  );
}
