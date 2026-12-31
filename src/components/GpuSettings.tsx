import { Ban, Circle, CircleCheck, CircleX, Download, Gpu as GpuIcon, Info, LoaderCircle, RefreshCw, TriangleExclamationPoint, Wrench } from "lucide-react";
import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { toEngineError, type EngineInfo } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useGpuCheck } from "../lib/gpuCheck";
import { engineGpusKey, gpuApi, useEngineGpus, type EngineGpus, type GpuCheckReport, type GpuReadiness } from "../lib/gpus";
import { gpuLine, readinessLabels, useGpuHost } from "../lib/gpuDetails";
import { t, T, useT } from "../lib/i18n";
import { CopyButton } from "./DetailLayout";
import { ApiChips } from "./Gpus";
import { StepRow } from "./NetDiag";
import { Snippet } from "./Snippet";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, IconButton } from "./ui";

const readinessLamp: Record<GpuReadiness, Omit<LampSpec, "label">> = {
  ready: { tone: "ok", icon: CircleCheck },
  setup: { tone: "warn", icon: Wrench },
  noGpu: { tone: "idle", icon: Ban },
  unsupported: { tone: "idle", icon: Ban },
  notRunning: { tone: "idle", icon: Circle },
  unknown: { tone: "info", icon: Info },
};

export function gpuLamp(row: EngineGpus | undefined, checking = false): LampSpec {
  if (!row || checking) return { tone: "info", label: row ? readinessLabels[row.state] : t("gpuSettings.lamp.checking", "Checking"), icon: LoaderCircle, spin: true };
  return { ...readinessLamp[row.state], label: readinessLabels[row.state] };
}

const verdictLook = {
  pass: { tone: "ok", icon: CircleCheck },
  warn: { tone: "warn", icon: TriangleExclamationPoint },
  fail: { tone: "danger", icon: CircleX },
} as const;

/** Check GPU's steps as they run, then what it found. */
function CheckResult({ report, running }: { report: GpuCheckReport; running: boolean }) {
  const t = useT();
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  useEffect(() => setToggled({}), [report.startedMs]);
  const verdict = report.verdict;
  const look = verdict && verdict.status in verdictLook ? verdictLook[verdict.status as keyof typeof verdictLook] : null;
  const latest = [...report.steps].reverse().find((s) => s.status !== "pending" && s.status !== "running");
  return (
    <div className="gpu-check">
      <p className="visually-hidden" role="status">
        {verdict ? verdict.summary : latest ? `${latest.title}: ${latest.summary}` : t("gpuSettings.check.checking", "Checking GPUs")}
      </p>
      {verdict && look && (
        <Banner tone={look.tone} icon={look.icon} title={verdict.summary} quiet>
          {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
          {report.cuda?.driver && <p className="gpu-check-cuda">{t("gpuSettings.check.driver", "NVIDIA driver {{version}}", { version: report.cuda.driver })}</p>}
          {verdict.snippet && <Snippet text={verdict.snippet} label={t("gpuSettings.check.copyCommand", "Copy command")} />}
        </Banner>
      )}
      <ol className="steps trace-steps" aria-label={t("gpuSettings.check.steps", "Steps checking GPUs on {{name}}", { name: report.name })} aria-busy={running || undefined}>
        {report.steps.map((step, i) => {
          const open = toggled[step.id] ?? step.status === "fail";
          return <StepRow key={step.id} step={step} index={i + 1} open={open} onToggle={() => setToggled((prev) => ({ ...prev, [step.id]: !open }))} />;
        })}
      </ol>
    </div>
  );
}

/** What to do before an engine can pass an NVIDIA GPU, with the commands to copy. */
function Checklist({ row }: { row: EngineGpus }) {
  const t = useT();
  if (!row.checklist.length) return null;
  return (
    <ol className="gpu-checklist" aria-label={t("gpuSettings.checklist.label", "Set up GPUs for {{name}}", { name: row.name })}>
      {row.checklist.map((item) => (
        <li key={item.id} className="gpu-checklist-item" data-done={item.done ?? undefined}>
          <Lamp
            spec={
              item.done
                ? { tone: "ok", label: t("gpuSettings.checklist.done", "Done"), icon: CircleCheck }
                : item.done === false
                  ? { tone: "warn", label: t("gpuSettings.checklist.toDo", "To do"), icon: Circle }
                  : { tone: "idle", label: t("gpuSettings.checklist.notChecked", "Not checked yet"), icon: Circle }
            }
            hideLabel
          />
          <span className="gpu-checklist-text">
            <span className="gpu-checklist-title">{item.title}</span>
            <span className="subtle">{item.detail}</span>
            {item.command && (
              <span className="trace-command gpu-checklist-command" data-copy-scope="">
                <code className="mono" translate="no">
                  {item.command}
                </code>
                <CopyButton value={item.command} label={t("gpuSettings.checklist.copy", "Copy: {{title}}", { title: item.title })} />
              </span>
            )}
          </span>
        </li>
      ))}
    </ol>
  );
}

function GpuEngineRow({ info }: { info: EngineInfo }) {
  const t = useT();
  const query = useEngineGpus(info.kind);
  const client = useQueryClient();
  const { notify } = useActivity();
  const { state, start, cancel } = useGpuCheck(info.kind);
  const [refreshing, setRefreshing] = useState(false);
  const row = query.data;
  const name = row?.name ?? info.displayName;
  const running = state.phase === "running";
  const report = "report" in state ? state.report : null;
  const refresh = async () => {
    setRefreshing(true);
    try {
      client.setQueryData(engineGpusKey(info.kind), await gpuApi.engine(info.kind, true));
    } catch (e) {
      notify({ tone: "danger", title: t("gpuSettings.refresh.failed", "Couldn't check {{name}}", { name }), description: toEngineError(e).message }, "failure");
    } finally {
      setRefreshing(false);
    }
  };
  const plan = row?.check;
  const pull = plan?.kind === "cuda" && !plan.present;
  const summary =
    row?.summary ??
    (query.error
      ? t("gpuSettings.engine.failed", "Quayside couldn't tell what it can do with GPUs: {{error}}", { error: toEngineError(query.error).message })
      : t("gpuSettings.engine.asking", "Asking what it can do with this computer's GPUs…"));
  return (
    <li className="network-cert engine-network gpu-engine" data-state={row?.state ?? "checking"}>
      <div className="gpu-engine-top">
        <span className="network-cert-text">
          <span className="engine-network-head">
            <span className="network-cert-name">{name}</span>
            <Lamp spec={gpuLamp(row, refreshing)} />
            {row && <ApiChips apis={row.apis} />}
          </span>
          <span className="subtle engine-network-summary">{summary}</span>
          {row?.notes.map((note) => (
            <span key={note} className="setting-hint network-note engine-network-note">
              <Info size={14} aria-hidden="true" /> {note}
            </span>
          ))}
          {pull && !running && (
            <span className="setting-hint gpu-pull-note">
              <T
                id="gpuSettings.pull.note"
                message="Check GPU pulls {{image}} ({{size}} MB) from Docker Hub, then runs nvidia-smi in it."
                values={{ image: <span className="mono">{plan.shown}</span>, size: Math.round(plan.bytes / 1_000_000) }}
              />
            </span>
          )}
          {plan?.kind === "none" && plan.reason !== row?.summary && <span className="setting-hint">{plan.reason}</span>}
        </span>
        <span className="network-cert-actions">
          {running ? (
            <Button size="sm" onPress={cancel}>
              {t("gpuSettings.engine.cancel", "Cancel")}
            </Button>
          ) : (
            plan &&
            plan.kind !== "none" && (
              <Button size="sm" icon={pull ? Download : GpuIcon} onPress={() => start(pull)}>
                {pull ? t("gpuSettings.pull.button", "Pull and Check ({{size}} MB)", { size: Math.round(plan.bytes / 1_000_000) }) : t("gpuSettings.engine.check", "Check GPU")}
              </Button>
            )
          )}
          <IconButton label={t("gpuSettings.refresh.label", "Check GPUs on {{name}} again", { name })} icon={RefreshCw} isDisabled={refreshing || running} onPress={() => void refresh()} />
        </span>
      </div>
      {row && <Checklist row={row} />}
      {state.phase === "error" && (
        <p className="field-error" role="alert">
          {state.error.message}
        </p>
      )}
      {state.phase === "cancelled" && <p className="setting-hint">{t("gpuSettings.engine.cancelled", "Check GPU was cancelled.")}</p>}
      {report && <CheckResult report={report} running={running} />}
    </li>
  );
}

/** This computer's GPUs, then what each engine can give containers, with Check GPU. */
export function GpuSettings({ engines }: { engines: EngineInfo[] }) {
  const t = useT();
  const host = useGpuHost();
  const installed = engines.filter((e) => e.state.kind !== "missing");
  return (
    <div className="gpu-settings">
      {host.data ? (
        host.data.gpus.length ? (
          <ul className="gpu-host-list" aria-label={t("gpuSettings.host.label", "This computer's GPUs")}>
            {host.data.gpus.map((g) => (
              <li key={g.id} className="gpu-host" data-vendor={g.vendor}>
                <GpuIcon size={16} aria-hidden="true" className="gpu-host-icon" />
                <span className="gpu-host-text">{gpuLine(g)}</span>
              </li>
            ))}
          </ul>
        ) : (
          <p className="setting-hint">{t("gpuSettings.host.none", "Quayside found no GPU on this computer.")}</p>
        )
      ) : (
        <p className="setting-hint" aria-busy="true">
          {t("gpuSettings.host.looking", "Looking for GPUs…")}
        </p>
      )}
      {host.data?.cuda && <p className="setting-hint">{t("gpuSettings.host.cuda", "NVIDIA's driver supports CUDA {{version}}.", { version: host.data.cuda })}</p>}
      {installed.length ? (
        <ul className="network-cert-list engine-network-list gpu-engine-list" aria-label={t("gpuSettings.engines.label", "What each engine can give containers")}>
          {installed.map((e) => (
            <GpuEngineRow key={e.kind} info={e} />
          ))}
        </ul>
      ) : (
        <p className="setting-hint">{t("gpuSettings.engines.none", "No engine is installed here yet. Once one is, what it can do with these GPUs shows here.")}</p>
      )}
    </div>
  );
}
