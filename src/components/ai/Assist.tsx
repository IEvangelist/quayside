import { Sparkles } from "lucide-react";
import { lazy, Suspense, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { registerExplainable, useAiOn, useAssistDialog, type AssistInput, type AssistRequest } from "../../lib/ai";
import { Button } from "../ui";

/** The panel loads on first use, so assists cost the startup bundle only this button. */
const AssistPanel = lazy(() => import("./AssistPanel").then((m) => ({ default: m.AssistPanel })));
const AssistDialog = lazy(() => import("./AssistDialog").then((m) => ({ default: m.AssistDialog })));

export interface AssistOptions extends AssistRequest {
  /** Whether there's something to explain here; the button and palette command exist only then. */
  enabled?: boolean;
  /** Offer it in the command palette while it's on screen (default). Off for long lists. */
  palette?: boolean;
}

/**
 * An assist next to the facts it explains: a quiet button and, once pressed, its answer panel.
 * Both are `null` while AI is off, so nothing appears until a provider is chosen.
 */
export function useAssist({ label, subject, input, enabled = true, palette = true }: AssistOptions): { button: ReactNode; panel: ReactNode; open: boolean } {
  const on = useAiOn() && enabled;
  const id = useId();
  const [request, setRequest] = useState<{ input: AssistInput; key: number } | null>(null);
  const latest = useRef(input);
  latest.current = input;

  useEffect(() => {
    if (!on || !palette) return;
    return registerExplainable(id, { label, subject, input: () => latest.current() });
  }, [on, palette, id, label, subject]);

  if (!on) return { button: null, panel: null, open: false };
  const close = () => {
    setRequest(null);
    requestAnimationFrame(() => document.getElementById(id)?.focus());
  };
  const button = (
    <Button
      id={id}
      size="sm"
      variant="quiet"
      icon={Sparkles}
      className="assist-trigger"
      aria-expanded={request !== null}
      onPress={() => setRequest((r) => (r ? null : { input: input(), key: Date.now() }))}
    >
      {label}
    </Button>
  );
  const panel = request && (
    <Suspense fallback={<div className="assist assist-loading" aria-hidden="true" />}>
      <AssistPanel key={request.key} title={label} subject={subject} input={request.input} onClose={close} />
    </Suspense>
  );
  return { button, panel, open: request !== null };
}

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
