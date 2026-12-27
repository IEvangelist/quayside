import { Lock } from "lucide-react";

/**
 * Marks something the organization's policy or QUAYSIDE_FEATURES holds in place. Where it's set (a
 * registry key or a file) is in the tooltip and, for screen readers, in the text; View Policy under
 * Settings > About lists every key with its place too.
 */
export function LockTag({ source, label = "Set by your organization" }: { source: string; label?: string }) {
  return (
    <span className="setting-lock" title={`Set in ${source}`}>
      <Lock size={12} aria-hidden="true" />
      <span>{label}</span>
      <span className="visually-hidden">, in {source}</span>
    </span>
  );
}
