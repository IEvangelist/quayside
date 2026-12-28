/**
 * The Models page's dialogs (docs: local-models): Pull a Model into Ollama or Docker Model Runner,
 * Test (one fixed prompt, the reply as it streams and how fast it came), and Use for Quayside AI,
 * which shows what changes in AI setup before anything does.
 */
import { useQueryClient } from "@tanstack/react-query";
import { CircleStop, Lock, RotateCw, Sparkles, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Dialog, FieldError, Heading, Input, Label, Modal, ModalOverlay, Radio, RadioGroup, Text, TextField } from "react-aria-components";
import { useActivity } from "../../lib/activity";
import { aiApi, useAi, useAiUpdate, type AiSettings } from "../../lib/ai";
import { api, type EngineErrorPayload } from "../../lib/api";
import { useActiveKind } from "../../lib/engine";
import { formatCount } from "../../lib/format";
import {
  aiBlock,
  aiPatch,
  hostPort,
  MODELS_KEY,
  modelsApi,
  nameProblem,
  PULL_SOURCE,
  pullTitle,
  refOf,
  seconds,
  SUGGESTED,
  TEST_PROMPT,
  TEST_TOKENS,
  usedForAi,
  type Model,
  type Provider,
  type Server,
  type TestResult,
} from "../../lib/models";
import { Banner, Button } from "../ui";

export interface ModelTarget {
  server: Server;
  model: Model;
}

/** Starts a pull as an Activity job with the layer progress image pulls have, and Cancel. */
export function usePullModel() {
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  return (server: Server, model: string) =>
    runTask(engine, pullTitle(model, server), (jobId, _output, _transfer, onProgress) => modelsApi.pull(refOf(server), model, jobId, onProgress), {
      title: `Pulled ${model} into ${server.name}`,
      invalidate: [],
      after: () => void queryClient.invalidateQueries({ queryKey: MODELS_KEY }),
      action: { label: "View Models", href: "/models" },
    });
}

/** Pull a Model: a name, the server it goes into, and where the server downloads it from. */
export function PullModelDialog({ isOpen, targets, initial, onClose }: { isOpen: boolean; targets: Server[]; initial: Provider | null; onClose: () => void }) {
  const pull = usePullModel();
  const [provider, setProvider] = useState<Provider | null>(null);
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!isOpen) return;
    setProvider(initial && targets.some((t) => t.provider === initial) ? initial : (targets[0]?.provider ?? null));
    setName("");
    setError(null);
    // Opening picks the server; the list refreshing while it's open doesn't change the choice.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isOpen, initial]);
  const server = targets.find((t) => t.provider === provider) ?? null;

  const submit = () => {
    if (!server) return;
    const model = name.trim();
    const problem = nameProblem(model) ?? (server.models.some((m) => m.id === model) ? `${server.name} already has ${model}.` : null);
    if (problem) {
      setError(problem);
      return;
    }
    pull(server, model);
    onClose();
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal">
        <Dialog className="dialog">
          <form
            className="run-form models-pull"
            onSubmit={(e) => {
              e.preventDefault();
              submit();
            }}
          >
            <Heading slot="title" className="dialog-title">
              Pull a Model
            </Heading>
            {targets.length === 0 ? (
              <p className="muted">
                Quayside pulls into Ollama and Docker Model Runner, and neither is running on this computer. Start one, and this page lists it. LM Studio, Foundry Local and Podman AI Lab get their
                own models.
              </p>
            ) : (
              <>
                {targets.length > 1 && (
                  <RadioGroup className="models-pull-into" orientation="horizontal" value={provider} onChange={(v) => (setProvider(v as Provider), setError(null))}>
                    <Label className="field-label">Into</Label>
                    <div className="models-pull-choices">
                      {targets.map((t) => (
                        <Radio key={t.provider} value={t.provider} className="radio-chip">
                          {t.name}
                        </Radio>
                      ))}
                    </div>
                  </RadioGroup>
                )}
                <TextField className="field" value={name} onChange={(v) => (setName(v), setError(null))} isInvalid={!!error} autoFocus name="model-name">
                  <Label className="field-label">{targets.length > 1 ? "Model" : `Model for ${server?.name}`}</Label>
                  <Input className="input mono" placeholder={SUGGESTED[provider ?? "ollama"]?.[0]} spellCheck={false} autoComplete="off" />
                  <Text slot="description" className="field-description">
                    {provider === "modelRunner" ? "A name from Docker Hub's ai namespace, such as ai/smollm2, or an hf.co name." : "A name from Ollama's library, such as qwen3:0.6b."}
                  </Text>
                  <FieldError className="field-error">{error}</FieldError>
                </TextField>
                {provider && SUGGESTED[provider] && (
                  <div className="models-suggest">
                    <span className="subtle">Small ones to start with</span>
                    <ul className="models-suggest-list" aria-label="Small models">
                      {SUGGESTED[provider]!.map((s) => (
                        <li key={s}>
                          <Button size="sm" variant="quiet" className="mono" onPress={() => (setName(s), setError(null))} aria-label={`Use ${s}`}>
                            {s}
                          </Button>
                        </li>
                      ))}
                    </ul>
                  </div>
                )}
                {provider && <p className="subtle models-pull-source">{PULL_SOURCE[provider]} The download shows in Activity, where you can cancel it.</p>}
              </>
            )}
            <div className="dialog-actions">
              <Button onPress={onClose}>{targets.length === 0 ? "Close" : "Cancel"}</Button>
              {targets.length > 0 && (
                <Button type="submit" variant="primary">
                  Pull
                </Button>
              )}
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

type TestPhase = "running" | "done" | "stopped" | "error";

interface TestState {
  phase: TestPhase;
  text: string;
  result: TestResult | null;
  error: EngineErrorPayload | null;
}

/** Test: sends the one fixed prompt to the model and shows the reply as it streams, then how fast it came. */
export function TestModelDialog({ target, canUse, onClose, onUse }: { target: ModelTarget | null; canUse: boolean; onClose: () => void; onUse: () => void }) {
  const [run, setRun] = useState(0);
  const [state, setState] = useState<TestState>({ phase: "running", text: "", result: null, error: null });
  const job = useRef<string | null>(null);

  useEffect(() => {
    if (!target) return;
    const jobId = crypto.randomUUID();
    job.current = jobId;
    let alive = true;
    setState({ phase: "running", text: "", result: null, error: null });
    modelsApi
      .test(refOf(target.server), target.model.id, jobId, (text) => alive && setState((s) => ({ ...s, text: s.text + text })))
      .then((result) => alive && setState((s) => ({ ...s, phase: "done", result, text: result.reply || s.text })))
      .catch((e: EngineErrorPayload) => alive && setState((s) => ({ ...s, phase: e.code === "cancelled" ? "stopped" : "error", error: e })));
    return () => {
      alive = false;
      job.current = null;
      void api.cancelJob(jobId).catch(() => {});
    };
  }, [target, run]);

  const stop = () => {
    if (job.current) void api.cancelJob(job.current).catch(() => {});
  };
  const r = state.result;
  const status =
    state.phase === "running"
      ? state.text
        ? "Answering…"
        : "Waiting for the first token. A model that isn't in memory loads first."
      : state.phase === "stopped"
        ? "Stopped."
        : state.phase === "done" && r
          ? `Answered in ${seconds(r.totalMs)}.${r.cutShort ? ` It stopped at Test's ${TEST_TOKENS}-token limit.` : ""}`
          : "";

  return (
    <ModalOverlay className="modal-overlay" isOpen={!!target} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog models-test">
          {target && (
            <>
              <Heading slot="title" className="dialog-title">
                Test <span className="mono">{target.model.id}</span>
              </Heading>
              <div className="dialog-body models-test-body">
                <p className="subtle">
                  {target.server.name} at <span className="mono">{hostPort(target.server.address)}</span>. Quayside sends this one prompt and nothing else.
                </p>
                <p className="models-test-prompt">
                  <span className="subtle">Prompt</span>
                  <q>{r?.prompt ?? TEST_PROMPT}</q>
                </p>
                <div className="models-test-reply" aria-label="Reply" aria-busy={state.phase === "running"} role="region" tabIndex={0}>
                  {state.text || <span className="subtle">{state.phase === "running" ? "…" : "No reply."}</span>}
                </div>
                <p className="models-test-status" role="status">
                  {status}
                </p>
                {state.phase === "error" && state.error && (
                  <Banner tone="danger" icon={TriangleExclamationPoint} title={`${target.model.id} didn't answer`}>
                    {state.error.message}
                  </Banner>
                )}
                {state.phase === "done" && r && (
                  <dl className="models-test-facts">
                    {r.tokensPerSecond != null && (
                      <div>
                        <dt className="stencil">Speed</dt>
                        <dd className="num">{formatCount(Math.round(r.tokensPerSecond))} tokens/s</dd>
                      </div>
                    )}
                    {r.firstTokenMs != null && (
                      <div>
                        <dt className="stencil">First token</dt>
                        <dd className="num">{seconds(r.firstTokenMs)}</dd>
                      </div>
                    )}
                    {r.loadMs != null && r.loadMs > 0 && (
                      <div>
                        <dt className="stencil">Loading</dt>
                        <dd className="num">{seconds(r.loadMs)}</dd>
                      </div>
                    )}
                    {r.tokens != null && (
                      <div>
                        <dt className="stencil">Tokens</dt>
                        <dd className="num">{formatCount(r.tokens)}</dd>
                      </div>
                    )}
                  </dl>
                )}
              </div>
              <div className="dialog-actions">
                {state.phase === "running" ? (
                  <Button icon={CircleStop} onPress={stop}>
                    Stop
                  </Button>
                ) : (
                  <Button icon={RotateCw} onPress={() => setRun((n) => n + 1)}>
                    Test Again
                  </Button>
                )}
                <Button onPress={onClose}>Close</Button>
                {canUse && state.phase === "done" && (
                  <Button variant="primary" icon={Sparkles} onPress={onUse}>
                    Use for Quayside AI…
                  </Button>
                )}
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

const PROVIDER_NAMES: Record<AiSettings["provider"], string> = { off: "Off", copilot: "GitHub Copilot", openAi: "OpenAI-Compatible", local: "Local Model" };

/** What Quayside's AI uses now, in the three rows Use for Quayside AI changes, and whether the address is one. */
function nowRows(s: AiSettings): [string, string, string, boolean] {
  switch (s.provider) {
    case "off":
      return ["Off", "None", "None", false];
    case "copilot":
      return [PROVIDER_NAMES.copilot, "GitHub's service", s.copilotModel || "Auto", false];
    case "openAi":
      return [PROVIDER_NAMES.openAi, s.endpoint || "None", s.endpointModel || "None", !!s.endpoint];
    default:
      return [PROVIDER_NAMES.local, s.localEndpoint || "The usual address", s.localModel || "None", !!s.localEndpoint];
  }
}

/** Use for Quayside AI: the AI setup rows now and after, then Cancel (focused) or Use This Model. */
export function UseForAiDialog({ target, onClose }: { target: ModelTarget | null; onClose: () => void }) {
  const ai = useAi();
  const update = useAiUpdate();
  const { notify } = useActivity();
  const [saving, setSaving] = useState(false);
  const view = ai.data;
  const blocked = target && aiBlock(view, target.model);
  const already = target && usedForAi(view, target.server, target.model.id);

  const confirm = async () => {
    if (!target || !view) return;
    setSaving(true);
    try {
      await update(aiApi.save({ ...view.settings, ...aiPatch(target.server, target.model.id) }));
      notify(
        { tone: "ok", title: `Quayside's AI now uses ${target.model.id}`, description: `${target.server.name} at ${hostPort(target.server.address)}.`, action: { label: "Open AI Setup", href: "/ai" } },
        "success",
      );
      onClose();
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't save the AI settings", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setSaving(false);
    }
  };

  const now = view ? nowRows(view.settings) : null;
  return (
    <ModalOverlay className="modal-overlay" isOpen={!!target} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog" role="alertdialog">
          {({ close }) =>
            target && (
              <>
                <Heading slot="title" className="dialog-title">
                  Use <span className="mono">{target.model.id}</span> for Quayside AI?
                </Heading>
                <div className="dialog-body models-use">
                  <p>Diagnose, Explain, the other assists and Ask Quayside send their questions to this model on {target.server.name}, on this computer.</p>
                  {now && (
                    <table className="kv models-use-change" aria-label="What changes in AI setup">
                      <thead>
                        <tr>
                          <th scope="col">
                            <span className="visually-hidden">Setting</span>
                          </th>
                          <th scope="col">Now</th>
                          <th scope="col">After</th>
                        </tr>
                      </thead>
                      <tbody>
                        <tr>
                          <th scope="row">Provider</th>
                          <td>{now[0]}</td>
                          <td>{PROVIDER_NAMES.local}</td>
                        </tr>
                        <tr>
                          <th scope="row">Address</th>
                          <td className={now[3] ? "mono" : undefined}>{now[1]}</td>
                          <td className="mono">{target.server.api}</td>
                        </tr>
                        <tr>
                          <th scope="row">Model</th>
                          <td className={now[2] === "Auto" || now[2] === "None" ? undefined : "mono"}>{now[2]}</td>
                          <td className="mono">{target.model.id}</td>
                        </tr>
                      </tbody>
                    </table>
                  )}
                  {blocked ? (
                    <Banner tone="info" icon={Lock} title="Quayside's AI can't use it" quiet>
                      {blocked}
                    </Banner>
                  ) : target.model.tools === false ? (
                    <Banner tone="warn" icon={TriangleExclamationPoint} title={`${target.model.id} wasn't trained to call tools`} quiet>
                      The assists read logs and inspect containers through tools, so its answers may stop before they find the cause. A model that calls tools, such as qwen3 or llama3.2, does
                      better.
                    </Banner>
                  ) : null}
                  {view && !view.runtime.installed && !blocked && <p className="subtle">AI setup also downloads the Copilot runtime the assists run on, once.</p>}
                </div>
                <div className="dialog-actions">
                  <Button autoFocus onPress={close}>
                    Cancel
                  </Button>
                  {!blocked && (
                    <Button variant="primary" isPending={saving} isDisabled={!view || !!already} onPress={() => void confirm()}>
                      {already ? "In Use" : "Use This Model"}
                    </Button>
                  )}
                </div>
              </>
            )
          }
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
