import { useQueryClient } from "@tanstack/react-query";
import { CircleCheck, CircleX, TriangleExclamationPoint } from "lucide-react";
import { useRef, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useNavigate } from "react-router";
import { api, engineNames, type EngineErrorPayload, type Sandbox } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { applyStep, sandboxApi, sandboxesKey, useSandboxPresets, type RunStep } from "../lib/sandboxes";
import { ReachList, StartSteps } from "./SandboxParts";
import { Banner, Button, PlayIcon } from "./ui";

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
      if (!shown.current) notify({ tone: started.installError ? "warn" : "ok", title: `Started the sandbox ${sandbox.name}`, description: started.installError ?? undefined }, "success");
    } catch (e) {
      const error = e as EngineErrorPayload;
      setPhase(error.code === "cancelled" ? { kind: "review" } : { kind: "failed", message: error.message });
      if (!shown.current && error.code !== "cancelled") notify({ tone: "danger", title: `Couldn't start ${sandbox.name}`, description: error.message }, "failure");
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
        ? `Review ${sandbox.name}`
        : `What ${sandbox.name} Can Reach`
      : phase.kind === "running"
        ? `Starting ${sandbox.name}`
        : phase.kind === "done"
          ? `Started ${sandbox.name}`
          : `Couldn't Start ${sandbox.name}`;
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && close()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <Heading slot="title" className="dialog-title">
            {title}
          </Heading>
          <div className="dialog-body">
            {phase.kind === "review" ? (
              <>
                <p className="muted">
                  <span className="mono">{sandbox.image}</span> {sandbox.isolation === "microVm" ? "in its own microVM" : `on ${engineNames[sandbox.engine]}`}. This is everything it can reach and change:
                </p>
                <ReachList lines={sandbox.reach} />
                {sandbox.devcontainer?.features?.length ? (
                  <Banner tone="info" icon={TriangleExclamationPoint} title="Dev Container features aren't installed">
                    {`Its devcontainer.json asks for ${sandbox.devcontainer.features.join(", ")}. Sandboxes don't install features yet, so it starts without them.`}
                  </Banner>
                ) : null}
              </>
            ) : (
              <>
                <StartSteps steps={steps} sandbox={sandbox} agentName={agentName} running={running} />
                <p className="visually-hidden" role="status">
                  {phase.kind === "done" ? `${sandbox.name} is running.` : phase.kind === "failed" ? `${sandbox.name} didn't start.` : ""}
                </p>
                {phase.kind === "done" && !phase.installError && (
                  <Banner tone="ok" icon={CircleCheck} title={`${sandbox.name} is running`} quiet>
                    {agentName ? `Open its terminal to run ${agentName}. Its flight recorder is following it.` : "Its flight recorder is following it."}
                  </Banner>
                )}
                {phase.kind === "done" && phase.installError && (
                  <Banner tone="warn" icon={TriangleExclamationPoint} title={`${sandbox.name} is running, but its install command didn't finish`} quiet>
                    {phase.installError}
                  </Banner>
                )}
                {phase.kind === "failed" && (
                  <Banner tone="danger" icon={CircleX} title={`${sandbox.name} didn't start`} quiet>
                    {phase.message}
                  </Banner>
                )}
              </>
            )}
          </div>
          <div className="dialog-actions">
            {phase.kind === "review" &&
              (sandbox.needsReview ? (
                <>
                  <Button onPress={close}>Cancel</Button>
                  <Button variant="primary" icon={PlayIcon} onPress={() => void start()}>
                    Approve and Start
                  </Button>
                </>
              ) : (
                <Button onPress={close}>Close</Button>
              ))}
            {running && (
              <>
                <Button onPress={() => job.current && cancel(job.current)}>Cancel</Button>
                <Button onPress={close}>Run in Background</Button>
              </>
            )}
            {phase.kind === "failed" && (
              <>
                <Button onPress={close}>Close</Button>
                <Button variant="primary" onPress={() => void start()}>
                  Try Again
                </Button>
              </>
            )}
            {phase.kind === "done" && (
              <>
                <Button onPress={close}>Done</Button>
                <Button
                  variant="primary"
                  onPress={() => {
                    close();
                    navigate(`/sandboxes/${encodeURIComponent(sandbox.id)}?tab=terminal${agentName ? "&run=agent" : ""}`);
                  }}
                >
                  {agentName ? `Run ${agentName}` : "Open Terminal"}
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
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  return async (sandbox: Sandbox) => {
    try {
      const started = await sandboxApi.start(engine, sandbox.id, null, crypto.randomUUID(), () => undefined);
      if (started.installError) notify({ tone: "warn", title: `${sandbox.name} is running, but its install command didn't finish`, description: started.installError }, "failure");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't start ${sandbox.name}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
      void client.invalidateQueries({ queryKey: [engine, "containers"] });
    }
  };
}

/** Stops a sandbox. */
export function useStopSandbox() {
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  return async (sandbox: Sandbox) => {
    try {
      await api.sandboxStop(engine, sandbox.id);
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't stop ${sandbox.name}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
      void client.invalidateQueries({ queryKey: [engine, "containers"] });
    }
  };
}
