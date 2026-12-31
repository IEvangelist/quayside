import { useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { AI_KEY, type AiView, type AssistInput, type AssistKind, type AssistRequest, type JobFacts, type TraceFacts } from "./ai";
import type { EngineKind } from "./api";
import { t } from "./i18n";
import type { TraceReport } from "./netdiag";

/**
 * What AI settings, the assist panel and the pages that offer assists use: saving a change, the
 * readable part of an answer, and the facts an assist sends. Apart from ai.ts, which startup loads
 * for the assist buttons, so these load with them.
 */

/** Saves a change and updates everything that reads the settings. */
export function useAiUpdate() {
  const queryClient = useQueryClient();
  return useCallback(
    async (change: AiView | Promise<AiView>) => {
      const view = await change;
      queryClient.setQueryData(AI_KEY, view);
      void queryClient.invalidateQueries({ queryKey: ["ai"], predicate: (q) => q.queryKey[1] !== "settings" });
      return view;
    },
    [queryClient],
  );
}

/** The prose part of a Fix with AI answer while it streams: edit blocks are shown as a diff once done. */
export function visibleAnswer(text: string, assist: AssistKind | AssistInput["assist"]): { text: string; editing: boolean } {
  if (assist !== "fix" && assist !== "containerize") return { text, editing: false };
  // Refine with AI names each file its blocks change on a `File:` line before them.
  const at = text.search(assist === "containerize" ? /^\s*(?:<{7}|(?:\*\*)?File:)/m : /^\s*<{7}/m);
  if (at < 0) return { text, editing: false };
  const before = text.slice(0, at).replace(/\n\s*(```+|~~~+)[\w-]*\s*$/, "");
  return { text: before.trimEnd(), editing: true };
}

/** A trace report's facts, as the trace panel has them. */
export function traceFacts(report: TraceReport): TraceFacts {
  return {
    source: report.source,
    target: report.target,
    host: report.host,
    port: report.port,
    protocol: report.protocol,
    url: report.url,
    targetContainer: report.targetContainer,
    steps: report.steps.map((s) => ({ title: s.title, status: s.status, summary: s.summary, explanation: s.explanation, evidence: s.evidence })),
    verdict: report.verdict,
  };
}

/** A failed job's facts, as the Activity panel has them. */
export function jobFacts(job: {
  kind: string;
  title: string;
  error?: { message: string; detail: string | null } | null;
  output: string[];
  startedAt: number;
  endedAt?: number;
  build?: { steps: { status: string; instruction: string; output: string[] }[] } | null;
}): JobFacts {
  const failed = job.build?.steps.find((s) => s.status === "failed");
  return {
    kind: job.kind,
    title: job.title,
    // i18n-ignore: a fact for the model, which the backend's English prompt (src-tauri/src/ai/context.rs) names "Error"
    error: job.error?.message ?? "It failed without a message.",
    detail: job.error?.detail ?? null,
    output: job.output.slice(-60),
    failedStep: failed ? { instruction: failed.instruction, output: failed.output.slice(-60) } : null,
    startedMs: job.startedAt,
    endedMs: job.endedAt,
  };
}

/** What a build in the history is called: its first tag, or its folder. */
export function buildName(record: { spec: { tags: string[]; context: string } }): string {
  // i18n-ignore: part of a build's subject in the AI history, matched on later
  return record.spec.tags[0] || record.spec.context.split(/[\\/]/).filter(Boolean).pop() || "image";
}

/** Diagnose for a failed build in the history, the same from its page and the AI page. */
export function buildFailureRequest(record: {
  engine: EngineKind;
  spec: { tags: string[]; context: string };
  error: string | null;
  progress: { steps: { status: string; instruction: string; output: string[] }[]; error: string | null };
  startedMs: number;
  finishedMs: number | null;
}): AssistRequest {
  // i18n-ignore: the subject of its answer in the AI history, matched on later
  const title = `Build ${buildName(record)}`;
  return {
    label: t("ai.assist.diagnose", "Diagnose"),
    subject: title,
    input: () => ({
      assist: "failure",
      engine: record.engine,
      job: jobFacts({
        kind: "build",
        title,
        // i18n-ignore: a fact for the model, in the backend's English prompt
        error: { message: record.error ?? "The build failed.", detail: record.progress.error },
        output: [],
        startedAt: record.startedMs,
        endedAt: record.finishedMs ?? undefined,
        build: record.progress,
      }),
    }),
  };
}
