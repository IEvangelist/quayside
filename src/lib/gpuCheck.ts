import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useSyncExternalStore } from "react";
import { engineNames, type EngineErrorPayload, type EngineKind } from "./api";
import { useActivity } from "./activity";
import { engineGpusKey, gpuApi, type GpuCheckReport, type GpuCheckStep } from "./gpus";
import { t } from "./i18n";
import { stepStatusLabel, type StepStatus } from "./netdiag";

/** Check GPU (`src-tauri/src/host/gpu/check.rs`): Settings > Engines > GPUs runs it as an Activity job. */

export type GpuCheckState =
  | { phase: "idle" }
  | { phase: "running"; jobId: string | null; report: GpuCheckReport | null }
  | { phase: "done"; report: GpuCheckReport }
  | { phase: "cancelled"; report: GpuCheckReport | null }
  | { phase: "error"; error: EngineErrorPayload; report: GpuCheckReport | null };

const IDLE: GpuCheckState = { phase: "idle" };
const checks = new Map<EngineKind, GpuCheckState>();
const checkListeners = new Set<() => void>();
let panelsOnScreen = 0;

function setCheck(engine: EngineKind, state: GpuCheckState) {
  checks.set(engine, state);
  checkListeners.forEach((l) => l());
}

const subscribeChecks = (l: () => void) => (checkListeners.add(l), () => void checkListeners.delete(l));

/** A finished step as one line of the job's output in Activity. */
export function stepLine(step: GpuCheckStep): string {
  return `${stepStatusLabel[step.status]}: ${step.title}.${step.summary ? ` ${step.summary}` : ""}`;
}

const finished = (s: StepStatus) => s === "pass" || s === "warn" || s === "fail" || s === "skipped";

/**
 * Check GPU for one engine, as an Activity job: it keeps going when you leave Settings, and coming
 * back shows it. `allowPull` says the user saw the CUDA image's size and asked to pull it.
 */
export function useGpuCheck(engine: EngineKind) {
  const read = () => checks.get(engine) ?? IDLE;
  const state = useSyncExternalStore(subscribeChecks, read, read);
  const { runTask, cancel } = useActivity();
  const client = useQueryClient();

  useEffect(() => {
    panelsOnScreen += 1;
    return () => void (panelsOnScreen -= 1);
  }, []);

  const start = useCallback(
    (allowPull: boolean) => {
      let latest: GpuCheckReport | null = null;
      setCheck(engine, { phase: "running", jobId: null, report: null });
      runTask(
        engine,
        t("gpuCheck.job.check", "Check GPU on {{engine}}", { engine: engineNames[engine] }),
        async (jobId, onOutput) => {
          setCheck(engine, { phase: "running", jobId, report: null });
          const said = new Set<string>();
          let over = false;
          const show = (report: GpuCheckReport) => {
            for (const step of report.steps) {
              if (finished(step.status) && !said.has(step.id)) {
                said.add(step.id);
                onOutput(stepLine(step));
              }
            }
          };
          try {
            const report = await gpuApi.check(engine, allowPull, jobId, (r) => {
              if (over) return;
              latest = r;
              show(r);
              setCheck(engine, { phase: "running", jobId, report: r });
            });
            over = true;
            show(report);
            if (report.verdict) onOutput(report.verdict.summary);
            setCheck(engine, { phase: "done", report });
          } catch (e) {
            over = true;
            const error = e as EngineErrorPayload;
            setCheck(engine, error.code === "cancelled" ? { phase: "cancelled", report: latest } : { phase: "error", error, report: latest });
            throw e;
          } finally {
            void client.invalidateQueries({ queryKey: engineGpusKey(engine) });
          }
        },
        { title: t("gpuCheck.job.checked", "Checked GPUs on {{engine}}", { engine: engineNames[engine] }), invalidate: ["images"], quiet: () => panelsOnScreen > 0 },
      );
    },
    [client, engine, runTask],
  );

  const running = state.phase === "running" ? state.jobId : null;
  const stop = useCallback(() => {
    if (running) cancel(running);
  }, [cancel, running]);

  return { state, start, cancel: stop };
}

/** Test hook: forgets every check. */
export function resetGpuChecks() {
  checks.clear();
  checkListeners.forEach((l) => l());
}
