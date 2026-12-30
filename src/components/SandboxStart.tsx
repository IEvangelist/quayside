import { useQueryClient } from "@tanstack/react-query";
import { CircleCheck, CircleX, TriangleExclamationPoint } from "lucide-react";
import { useRef, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useNavigate } from "react-router";
import { api, engineNames, type EngineErrorPayload, type Sandbox } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { T, useT } from "../lib/i18n";
import { applyStep, sandboxApi, sandboxesKey, useSandboxPresets, type RunStep } from "../lib/sandboxes";
import { ReachList, StartSteps } from "./SandboxParts";
import { Banner, Button, DialogBody, PlayIcon } from "./ui";

type Phase = { kind: "review" } | { kind: "running" } | { kind: "done"; installError: string | null } | { kind: "failed"; message: string };

/** The agent's name for a sandbox made from a preset. */
export function useAgentName(preset: string | null): string | null {
  const presets = useSandboxPresets();
  return preset ? (presets.data?.find((p) => p.id === preset)?.name ?? null) : null;
}

/**
 * Everything the sandbox can reach and change, approved as one policy before it first starts. Approve
 * and Start turns it into the start's step timeline: the image, the gateway, the sandbox, its ports
 * and its install, then a verdict.
 */
export function ReviewDialog({ sandbox, onClose }: { sandbox: Sandbox; onClose: () => void }) {
  const t = useT();
  const engine = useActiveKind();
  const client = useQueryClient();
  const navigate = useNavigate();
  const { notify, cancel } = useActivity();
  const agentName = useAgentName(sandbox.preset);
  const [phase, setPhase] = useState<Phase>({ kind: "review" });
  const [steps, setSteps] = useState<RunStep[]>([]);
  const job = useRef<string | null>(null);
  const shown = useRef(true);
  const running = phase.kind === "running";
  const refresh = () => {
    void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
    void client.invalidateQueries({ queryKey: [engine, "containers"] });
  };

  const start = async () => {
    const id = crypto.randomUUID();
    job.current = id;
    setSteps([]);
    setPhase({ kind: "running" });
    try {
      const started = await sandboxApi.start(engine, sandbox.id, sandbox.needsReview ? sandbox.fingerprint : null, id, (step) => setSteps((s) => applyStep(s, step, Date.now())));
      setPhase({ kind: "done", installError: started.installError });
      if (!shown.current) notify({ tone: started.installError ? "warn" : "ok", title: t("sandboxStart.started", "Started the sandbox {{name}}", { name: sandbox.name }), description: started.installError ?? undefined }, "success");
    } catch (e) {
      const error = e as EngineErrorPayload;
      setPhase(error.code === "cancelled" ? { kind: "review" } : { kind: "failed", message: error.message });
      if (!shown.current && error.code !== "cancelled") notify({ tone: "danger", title: t("sandboxStart.startFailed", "Couldn't start {{name}}", { name: sandbox.name }), description: error.message }, "failure");
    } finally {
      job.current = null;
      refresh();
    }
  };
  const close = () => {
    shown.current = false;
    onClose();
  };

  const title =
    phase.kind === "review"
      ? sandbox.needsReview
        ? t("sandboxStart.title.review", "Review {{name}}", { name: sandbox.name })
        : t("sandboxStart.title.reach", "What {{name}} Can Reach", { name: sandbox.name })
      : phase.kind === "running"
        ? t("sandboxStart.title.starting", "Starting {{name}}", { name: sandbox.name })
        : phase.kind === "done"
          ? t("sandboxStart.title.started", "Started {{name}}", { name: sandbox.name })
          : t("sandboxStart.title.failed", "Couldn't Start {{name}}", { name: sandbox.name });
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && close()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <Heading slot="title" className="dialog-title">
            {title}
          </Heading>
          <DialogBody>
            {phase.kind === "review" ? (
              <>
                <p className="muted">
                  <T id="sandboxStart.review.intro" message={{ microVm: "{{image}} in its own microVM. This is everything it can reach and change:", other: "{{image}} on {{engine}}. This is everything it can reach and change:" }} values={{ image: <span className="mono">{sandbox.image}</span>, engine: engineNames[sandbox.engine], select: sandbox.isolation }} />
                </p>
                <ReachList lines={sandbox.reach} />
                {sandbox.devcontainer?.features?.length ? (
                  <Banner tone="info" icon={TriangleExclamationPoint} title={t("sandboxStart.review.features.title", "Dev Container features aren't installed")}>
                    {t("sandboxStart.review.features.body", "Its devcontainer.json asks for {{features}}. Sandboxes don't install features yet, so it starts without them.", { features: sandbox.devcontainer.features.join(", ") })}
                  </Banner>
                ) : null}
              </>
            ) : (
              <>
                <StartSteps steps={steps} sandbox={sandbox} agentName={agentName} running={running} />
                <p className="visually-hidden" role="status">
                  {phase.kind === "done" ? t("sandboxStart.status.running", "{{name}} is running.", { name: sandbox.name }) : phase.kind === "failed" ? t("sandboxStart.status.failed", "{{name}} didn't start.", { name: sandbox.name }) : ""}
                </p>
                {phase.kind === "done" && !phase.installError && (
                  <Banner tone="ok" icon={CircleCheck} title={t("sandboxStart.done.title", "{{name}} is running", { name: sandbox.name })} quiet>
                    {agentName ? t("sandboxStart.done.agent", "Open its terminal to run {{agent}}. Its flight recorder is following it.", { agent: agentName }) : t("sandboxStart.done.noAgent", "Its flight recorder is following it.")}
                  </Banner>
                )}
                {phase.kind === "done" && phase.installError && (
                  <Banner tone="warn" icon={TriangleExclamationPoint} title={t("sandboxStart.installFailed", "{{name}} is running, but its install command didn't finish", { name: sandbox.name })} quiet>
                    {phase.installError}
                  </Banner>
                )}
                {phase.kind === "failed" && (
                  <Banner tone="danger" icon={CircleX} title={t("sandboxStart.failed.title", "{{name}} didn't start", { name: sandbox.name })} quiet>
                    {phase.message}
                  </Banner>
                )}
              </>
            )}
          </DialogBody>
          <div className="dialog-actions">
            {phase.kind === "review" &&
              (sandbox.needsReview ? (
                <>
                  <Button onPress={close}>{t("sandboxStart.action.cancel", "Cancel")}</Button>
                  <Button variant="primary" icon={PlayIcon} onPress={() => void start()}>
                    {t("sandboxStart.action.approve", "Approve and Start")}
                  </Button>
                </>
              ) : (
                <Button onPress={close}>{t("sandboxStart.action.close", "Close")}</Button>
              ))}
            {running && (
              <>
                <Button onPress={() => job.current && cancel(job.current)}>{t("sandboxStart.action.cancel", "Cancel")}</Button>
                <Button onPress={close}>{t("sandboxStart.action.background", "Run in Background")}</Button>
              </>
            )}
            {phase.kind === "failed" && (
              <>
                <Button onPress={close}>{t("sandboxStart.action.close", "Close")}</Button>
                <Button variant="primary" onPress={() => void start()}>
                  {t("sandboxStart.action.retry", "Try Again")}
                </Button>
              </>
            )}
            {phase.kind === "done" && (
              <>
                <Button onPress={close}>{t("sandboxStart.action.done", "Done")}</Button>
                <Button
                  variant="primary"
                  onPress={() => {
                    close();
                    navigate(`/sandboxes/${encodeURIComponent(sandbox.id)}?tab=terminal${agentName ? "&run=agent" : ""}`);
                  }}
                >
                  {agentName ? t("sandboxStart.action.runAgent", "Run {{agent}}", { agent: agentName }) : t("sandboxStart.action.openTerminal", "Open Terminal")}
                </Button>
              </>
            )}
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Starts a sandbox that was approved before, telling the user if its install didn't finish. */
export function useStartSandbox() {
  const t = useT();
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  return async (sandbox: Sandbox) => {
    try {
      const started = await sandboxApi.start(engine, sandbox.id, null, crypto.randomUUID(), () => undefined);
      if (started.installError) notify({ tone: "warn", title: t("sandboxStart.installFailed", "{{name}} is running, but its install command didn't finish", { name: sandbox.name }), description: started.installError }, "failure");
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxStart.startFailed", "Couldn't start {{name}}", { name: sandbox.name }), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
      void client.invalidateQueries({ queryKey: [engine, "containers"] });
    }
  };
}

/** Stops a sandbox. */
export function useStopSandbox() {
  const t = useT();
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  return async (sandbox: Sandbox) => {
    try {
      await api.sandboxStop(engine, sandbox.id);
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxStart.stopFailed", "Couldn't stop {{name}}", { name: sandbox.name }), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
      void client.invalidateQueries({ queryKey: [engine, "containers"] });
    }
  };
}
