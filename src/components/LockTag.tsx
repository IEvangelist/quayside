import { Lock } from "lucide-react";
import { T, useT } from "../lib/i18n";

/**
 * Marks something the organization's policy or QUAYSIDE_FEATURES holds in place. Where it's set (a
 * registry key or a file) is in the tooltip and, for screen readers, in the text; View Policy under
 * Settings > About lists every key with its place too.
 */
export function LockTag({ source, label }: { source: string; label?: string }) {
  const t = useT();
  const text = label ?? t("lockTag.label", "Set by your organization");
  return (
    <span className="setting-lock" title={t("lockTag.title", "Set in {{source}}", { source })}>
      <Lock size={12} aria-hidden="true" />
      <T
        id="lockTag.text"
        message="{{label}}{{#where}}, in {{source}}{{/where}}"
        values={{ label: <span>{text}</span>, source, where: (where) => <span className="visually-hidden">{where}</span> }}
      />
    </span>
  );
}
