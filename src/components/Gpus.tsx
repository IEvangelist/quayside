import { Check } from "lucide-react";
import { useId } from "react";
import { Checkbox, Link } from "react-aria-components";
import { engineNames, toEngineError, type EngineKind } from "../lib/api";
import { apiLabels, choiceLine, useEngineGpus, useGpuHost, type GpuApiKind } from "../lib/gpus";
import { useT } from "../lib/i18n";
import { Segmented } from "./ui";

// The Run dialog's GPUs, and the API chips Settings shares. The list's chip is in GpuChip.tsx, a
// container's GPUs and their use in GpuStats.tsx and Settings > Engines > GPUs in GpuSettings.tsx,
// so each loads only where it shows.

export type GpuMode = "none" | "all" | "choose";

/** What a row's containers can use: "DirectX 12", "CUDA". */
export function ApiChips({ apis }: { apis: GpuApiKind[] }) {
  const t = useT();
  if (!apis.length) return null;
  const names = apis.map((a) => apiLabels[a]).reduce((first, second) => t("gpusPanel.apis.and", "{{first}} and {{second}}", { first, second }));
  return (
    <span className="gpu-apis" aria-label={t("gpusPanel.apis.label", "Containers can use {{apis}}", { apis: names })} role="group">
      {apis.map((a) => (
        <span key={a} className="gpu-api" data-api={a}>
          {apiLabels[a]}
        </span>
      ))}
    </span>
  );
}

// ───────────── Run dialog ─────────────

/**
 * The Run dialog's GPUs: None, All, or the GPUs to give the container when the engine can pass
 * them one at a time. What All gives on this engine is said under it.
 */
export function GpuField({
  engine,
  mode,
  chosen,
  onMode,
  onChosen,
  problem,
}: {
  engine: EngineKind;
  mode: GpuMode;
  chosen: string[];
  onMode: (mode: GpuMode) => void;
  onChosen: (chosen: string[]) => void;
  problem: string | null;
}) {
  const t = useT();
  const status = useEngineGpus(engine);
  const host = useGpuHost();
  const groupId = useId();
  const s = status.data;
  const canChoose = !!s && s.choices.length > 0;
  const options: { id: GpuMode; label: string }[] = [
    { id: "none", label: t("gpusPanel.mode.none", "None") },
    { id: "all", label: t("gpusPanel.mode.all", "All") },
    ...(canChoose ? [{ id: "choose" as const, label: t("gpusPanel.mode.choose", "Choose") }] : []),
  ];
  const label = t("gpusPanel.field.label", "GPUs");
  return (
    <fieldset className="run-section" data-section="gpus">
      <legend className="field-label">{label}</legend>
      {!s ? (
        <p className="field-description" aria-busy={!status.isError || undefined}>
          {status.isError
            ? t("gpusPanel.field.failed", "Quayside couldn't tell what {{engine}} can do with GPUs: {{error}}", { engine: engineNames[engine], error: toEngineError(status.error).message })
            : t("gpusPanel.field.checking", "Checking what {{engine}} can do with this computer's GPUs…", { engine: engineNames[engine] })}
        </p>
      ) : (
        <>
          <div className="gpu-field-row">
            <Segmented<GpuMode> label={label} value={mode} onChange={onMode} options={options} isDisabled={!s.all && mode === "none"} />
            {s.all && <ApiChips apis={s.apis} />}
          </div>
          <p className="field-description gpu-field-note">
            {s.summary}
            {s.all && !canChoose && s.chooseNote ? ` ${s.chooseNote}` : ""}
          </p>
          {s.state === "setup" && (
            <Link className="link gpu-field-link" href="/settings?section=engines">
              {t("gpusPanel.field.setUp", "Set up GPUs in Settings")}
            </Link>
          )}
          {mode === "choose" && canChoose && (
            <div className="gpu-choices" role="group" aria-labelledby={groupId}>
              <span id={groupId} className="visually-hidden">
                {t("gpusPanel.choices.label", "GPUs to give the container")}
              </span>
              {s.choices.map((c) => {
                const line = choiceLine(c, host.data);
                return (
                  <Checkbox
                    key={c.id}
                    className="checkbox gpu-choice"
                    isSelected={chosen.includes(c.id)}
                    onChange={(on) => onChosen(on ? [...chosen, c.id] : chosen.filter((id) => id !== c.id))}
                  >
                    {({ isSelected }) => (
                      <>
                        <span className="checkbox-box" aria-hidden="true">
                          {isSelected && <Check size={12} strokeWidth={3} />}
                        </span>
                        <span className="gpu-choice-text">
                          <span>{line.label}</span>
                          {line.detail && <span className="subtle">{line.detail}</span>}
                        </span>
                      </>
                    )}
                  </Checkbox>
                );
              })}
            </div>
          )}
          {problem && (
            <p className="field-error" role="alert">
              {problem}
            </p>
          )}
        </>
      )}
    </fieldset>
  );
}
