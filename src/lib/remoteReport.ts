import { t } from "./i18n";
import { formatProbeTime, stepStatusLabel } from "./netdiag";
import type { RemoteReport } from "./remoteEngines";

const fence = (text: string) => {
  const ticks = "`".repeat(Math.max(3, ...[...text.matchAll(/`+/g)].map((m) => m[0].length + 1)));
  return `${ticks}\n${text}\n${ticks}`;
};

/** A remote engine's test as Markdown, for an issue or a message to whoever runs the host. */
export function reportMarkdown(report: RemoteReport): string {
  // i18n-ignore: product names
  const engine = report.kind === "docker" ? "Docker Engine" : "Podman";
  const lines = [
    `# ${t("remoteReport.markdown.title", "Remote engine test: {{target}}", { target: report.target })}`,
    "",
    `- ${t("remoteReport.markdown.engine", "Engine: {{engine}}", { engine })}`,
    `- ${t("remoteReport.markdown.when", "When: {{time}}", { time: new Date(report.startedMs).toISOString() })}`,
    "",
  ];
  if (report.verdict) {
    lines.push(`**${report.verdict.summary}**`, "");
    if (report.verdict.fix) lines.push(report.verdict.fix, "");
    if (report.verdict.snippet) lines.push(fence(report.verdict.snippet), "");
  }
  lines.push(`## ${t("remoteReport.markdown.steps", "Steps")}`, "");
  report.steps.forEach((step, i) => {
    const time = formatProbeTime(step.elapsedMs);
    lines.push(`${i + 1}. **${step.title}**: ${stepStatusLabel[step.status]}.${step.summary ? ` ${step.summary}` : ""}${time ? ` (${time})` : ""}`);
    if (step.explanation) lines.push(`   ${step.explanation}`);
    for (const e of step.evidence) lines.push("", fence(`$ ${e.command}${e.output ? `\n${e.output}` : ""}`).replace(/^/gm, "   "));
  });
  return `${lines.join("\n")}\n`;
}
