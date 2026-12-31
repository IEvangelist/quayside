import { CircleCheck, CornerDownRight, EyeOff, Wand } from "lucide-react";
import { useId, useMemo } from "react";
import { GridList, GridListItem } from "react-aria-components";
import { findingCounts, type DockerfileCheck, type DockerfileFinding } from "../../lib/craft";
import { useT, type Translate } from "../../lib/i18n";
import { formatList } from "../../lib/lists";
import { CopyButton } from "../DetailLayout";
import { categoryNames, RANK, severityLamps } from "../DockerfileChecks";
import { Lamp } from "../status";
import { Button, IconButton } from "../ui";

/** "1 problem, 7 warnings, 3 notes": each severity the findings have, each count with its own plural. */
export function severityCounts(t: Translate, findings: readonly DockerfileFinding[]): string {
  const counts = findingCounts(findings);
  return formatList(
    [
      counts.problems ? t("dockerfileChecks.findings.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: counts.problems }) : "",
      counts.warnings ? t("dockerfileChecks.findings.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: counts.warnings }) : "",
      counts.notes ? t("dockerfileChecks.findings.notes", { one: "{{count}} note", other: "{{count}} notes" }, { count: counts.notes }) : "",
    ].filter(Boolean),
    "unit",
  );
}

/** "Ln 3" on screen, and "Line 3" for screen readers; a finding over several lines gives its first and last. */
function where(f: DockerfileFinding, t: Translate) {
  const several = f.endLine > f.line;
  return {
    short: several ? t("dockerfileEditor.findings.linesShort", "Ln {{from}}–{{to}}", { from: f.line, to: f.endLine }) : t("dockerfileEditor.findings.lineShort", "Ln {{line}}", { line: f.line }),
    long: several ? t("dockerfileChecks.finding.lines", "Lines {{from}} to {{to}}", { from: String(f.line), to: String(f.endLine) }) : t("dockerfileChecks.finding.line", "Line {{line}}", { line: String(f.line) }),
  };
}

/** The finding the list has chosen: what Quayside found, why it matters and how to fix it. */
function FindingDetail({ finding, onOpen, onFix, onSkip }: { finding: DockerfileFinding; onOpen: (id: string) => void; onFix: (ids: string[]) => void; onSkip: (check: string) => void }) {
  const t = useT();
  const heading = useId();
  const at = where(finding, t);
  return (
    <section className="df-detail" aria-labelledby={heading}>
      <div className="df-detail-head">
        <Lamp spec={severityLamps(t)[finding.severity]} />
        <span className="df-detail-lines subtle num">{at.long}</span>
      </div>
      <h2 id={heading} className="df-detail-title">
        {finding.title}
      </h2>
      <p>{finding.detail}</p>
      <p>
        <strong>{`${t("dockerfileChecks.finding.fixLabel", "Fix:")} `}</strong>
        {finding.fix}
      </p>
      {finding.snippet && (
        <div className="df-snippet">
          <pre className="mono" translate="no">
            {finding.snippet}
          </pre>
          <CopyButton value={finding.snippet} label={t("dockerfileChecks.finding.copySnippet", "Copy the snippet")} copied={t("dockerfileChecks.finding.copiedSnippet", "Copied the snippet")} />
        </div>
      )}
      <div className="df-detail-foot">
        <div className="df-detail-actions">
          {finding.fixable && (
            <Button size="sm" icon={Wand} onPress={() => onFix([finding.id])}>
              {t("dockerfileChecks.finding.fixThis", "Fix This")}
            </Button>
          )}
          <Button size="sm" icon={CornerDownRight} onPress={() => onOpen(finding.id)}>
            {t("dockerfileEditor.findings.goToLine", "Go to Line")}
          </Button>
          {finding.dockerCheck && (
            <Button size="sm" icon={EyeOff} onPress={() => onSkip(finding.dockerCheck!)}>
              {t("dockerfileEditor.action.skipCheck", "Skip This Check")}
            </Button>
          )}
        </div>
        <span className="df-detail-rule subtle mono" translate="no">
          {finding.rule}
          {finding.dockerCheck ? ` · ${t("dockerfileChecks.finding.dockerCheck", "Docker check {{name}}", { name: finding.dockerCheck })}` : ""}
        </span>
      </div>
    </section>
  );
}

/**
 * The editor's findings for its bottom panel, laid out for a wide, short space: one row a finding,
 * worst first, with its severity, line, title, category and a fix, and the chosen finding's
 * explanation beside the list. The list is one tab stop; the arrow keys choose, Enter goes to the line.
 */
export function FindingsPanel({
  check,
  selected,
  stale,
  onSelect,
  onOpen,
  onFix,
  onSkip,
}: {
  check: Pick<DockerfileCheck, "findings">;
  selected: string | null;
  /** The last check failed, so these are from the one before. */
  stale?: boolean;
  /** A finding was chosen: show its lines. */
  onSelect: (id: string) => void;
  /** Enter, a double click or Go to Line: put the cursor on its line. */
  onOpen: (id: string) => void;
  onFix: (ids: string[]) => void;
  onSkip: (check: string) => void;
}) {
  const t = useT();
  const ordered = useMemo(() => [...check.findings].sort((a, b) => RANK[a.severity] - RANK[b.severity] || a.line - b.line), [check.findings]);
  if (ordered.length === 0) {
    return (
      <div className="df-panel-empty">
        <Lamp spec={{ tone: "ok", icon: CircleCheck, label: t("dockerfileEditor.findings.none", "No problems or warnings") }} />
        <p className="subtle">{t("dockerfileEditor.findings.noneBody", "Quayside checks the text as you type. Learn explains what each instruction does and where people slip.")}</p>
      </div>
    );
  }
  const shown = ordered.find((f) => f.id === selected) ?? ordered[0];
  const fixable = ordered.filter((f) => f.fixable);
  const lamps = severityLamps(t);
  const categories = categoryNames(t);
  return (
    <div className="df-findings-panel">
      <div className="df-findings-main">
        <div className="df-findings-bar">
          <span className="df-counts">
            {severityCounts(t, ordered)}
            {stale && <span className="df-stale"> {t("dockerfileEditor.findings.stale", "From the last check that worked")}</span>}
          </span>
          {fixable.length > 0 && (
            <Button size="sm" icon={Wand} onPress={() => onFix(fixable.map((f) => f.id))}>
              {t("dockerfileChecks.findings.review", { one: "Review {{count}} Fix…", other: "Review {{count}} Fixes…" }, { count: fixable.length })}
            </Button>
          )}
        </div>
        <GridList
          aria-label={t("dockerfileEditor.findings.label", "Findings")}
          className="df-finding-rows"
          selectionMode="single"
          selectionBehavior="replace"
          disallowEmptySelection
          selectedKeys={[shown.id]}
          onSelectionChange={(keys) => {
            const id = keys === "all" ? null : [...keys][0];
            if (id != null) onSelect(String(id));
          }}
          onAction={(id) => onOpen(String(id))}
        >
          {ordered.map((f) => {
            const at = where(f, t);
            return (
              <GridListItem
                key={f.id}
                id={f.id}
                textValue={t("dockerfileEditor.findings.row", "{{severity}}, {{line}}: {{title}}", { severity: lamps[f.severity].label, line: at.long, title: f.title })}
                className="df-finding-row"
                data-severity={f.severity}
              >
                <span className="df-finding-severity">
                  <Lamp spec={lamps[f.severity]} />
                </span>
                <span className="df-finding-at num">
                  <span aria-hidden="true">{at.short}</span>
                  <span className="visually-hidden">{at.long}</span>
                </span>
                <span className="df-finding-name" title={f.title}>
                  {f.title}
                </span>
                <span className="df-finding-category subtle">{categories[f.category]}</span>
                <span className="df-finding-act">{f.fixable && <IconButton size="sm" icon={Wand} label={t("dockerfileEditor.findings.fixNamed", "Fix: {{title}}", { title: f.title })} tooltip={t("dockerfileChecks.finding.fixThis", "Fix This")} onPress={() => onFix([f.id])} />}</span>
              </GridListItem>
            );
          })}
        </GridList>
      </div>
      <FindingDetail finding={shown} onOpen={onOpen} onFix={onFix} onSkip={onSkip} />
    </div>
  );
}
