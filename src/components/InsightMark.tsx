import { CircleAlert, TriangleExclamationPoint } from "lucide-react";
import { Link } from "react-aria-components";
import { useT } from "../lib/i18n";
import { INSIGHT_WORD, insightHref, type Insight } from "../lib/insights";

/**
 * A quiet mark on a row that Quayside has a problem or warning insight about: a shape and a word
 * that open the insight on the AI page. Info-level insights never mark rows.
 */
export function InsightMark({ insight }: { insight: Insight | null }) {
  const t = useT();
  if (!insight || insight.severity === "info") return null;
  const Icon = insight.severity === "problem" ? TriangleExclamationPoint : CircleAlert;
  const word = INSIGHT_WORD[insight.kind];
  return (
    <Link className="insight-mark" data-severity={insight.severity} href={insightHref(insight)} aria-label={t("insightMark.label", "{{word}}. Insight: {{title}}", { word, title: insight.title })}>
      <Icon size={12} aria-hidden="true" />
      <span title={insight.title}>{word}</span>
    </Link>
  );
}
