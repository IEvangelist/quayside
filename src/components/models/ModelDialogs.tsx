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
import { aiApi, useAi, type AiSettings } from "../../lib/ai";
import { useAiUpdate } from "../../lib/aiAssist";
import { api, type EngineErrorPayload } from "../../lib/api";
import { useActiveKind } from "../../lib/engine";
import { formatCount } from "../../lib/format";
import { T, useT, type Translate } from "../../lib/i18n";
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
import { Banner, Button, DialogBody } from "../ui";

export interface ModelTarget {
  server: Server;
  model: Model;
}

/** Starts a pull as an Activity job with the layer progress image pulls have, and Cancel. */
export function usePullModel() {
  const t = useT();
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  return (server: Server, model: string) =>
    runTask(engine, pullTitle(model, server), (jobId, _output, _transfer, onProgress) => modelsApi.pull(refOf(server), model, jobId, onProgress), {
      title: t("modelDialogs.pull.done", "Pulled {{model}} into {{server}}", { model, server: server.name }),
      invalidate: [],
      after: () => void queryClient.invalidateQueries({ queryKey: MODELS_KEY }),
      action: { label: t("modelDialogs.pull.viewModels", "View Models"), href: "/models" },
    });
}

/** Pull a Model: a name, the server it goes into, and where the server downloads it from. */
export function PullModelDialog({ isOpen, targets, initial, onClose }: { isOpen: boolean; targets: Server[]; initial: Provider | null; onClose: () => void }) {
  const t = useT();
  const pull = usePullModel();
  const [provider, setProvider] = useState<Provider | null>(null);
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!isOpen) return;
    setProvider(initial && targets.some((target) => target.provider === initial) ? initial : (targets[0]?.provider ?? null));
    setName("");
    setError(null);
    // Opening picks the server; the list refreshing while it's open doesn't change the choice.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isOpen, initial]);
  const server = targets.find((target) => target.provider === provider) ?? null;

  const submit = () => {
    if (!server) return;
    const model = name.trim();
    const problem = nameProblem(model) ?? (server.models.some((m) => m.id === model) ? t("modelDialogs.pull.alreadyHas", "{{server}} already has {{model}}.", { server: server.name, model }) : null);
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
              {t("modelDialogs.pull.title", "Pull a Model")}
            </Heading>
            <DialogBody>
            {targets.length === 0 ? (
              <p className="muted">
                {t(
                  "modelDialogs.pull.noServers",
                  "Quayside pulls into Ollama and Docker Model Runner, and neither is running on this computer. Start one, and this page lists it. LM Studio, Foundry Local and Podman AI Lab get their own models.",
                )}
              </p>
            ) : (
              <>
                {targets.length > 1 && (
                  <RadioGroup className="models-pull-into" orientation="horizontal" value={provider} onChange={(v) => (setProvider(v as Provider), setError(null))}>
                    <Label className="field-label">{t("modelDialogs.pull.into.label", "Into")}</Label>
                    <div className="models-pull-choices">
                      {targets.map((target) => (
                        <Radio key={target.provider} value={target.provider} className="radio-chip">
                          {target.name}
                        </Radio>
                      ))}
                    </div>
                  </RadioGroup>
                )}
                <TextField className="field" value={name} onChange={(v) => (setName(v), setError(null))} isInvalid={!!error} autoFocus name="model-name">
                  <Label className="field-label">
                    {targets.length > 1 ? t("modelDialogs.pull.model.label", "Model") : t("modelDialogs.pull.model.labelFor", "Model for {{server}}", { server: server?.name ?? "" })}
                  </Label>
                  <Input className="input mono" placeholder={SUGGESTED[provider ?? "ollama"]?.[0]} spellCheck={false} autoComplete="off" />
                  <Text slot="description" className="field-description">
                    {provider === "modelRunner"
                      ? t("modelDialogs.pull.model.hintModelRunner", "A name from Docker Hub's {{namespace}} namespace, such as {{example}}, or an {{host}} name.", {
                          namespace: "ai",
                          example: "ai/smollm2",
                          host: "hf.co",
                        })
                      : t("modelDialogs.pull.model.hintOllama", "A name from Ollama's library, such as {{example}}.", { example: "qwen3:0.6b" })}
                  </Text>
                  <FieldError className="field-error">{error}</FieldError>
                </TextField>
                {provider && SUGGESTED[provider] && (
                  <div className="models-suggest">
                    <span className="subtle">{t("modelDialogs.pull.suggest.title", "Small ones to start with")}</span>
                    <ul className="models-suggest-list" aria-label={t("modelDialogs.pull.suggest.label", "Small models")}>
                      {SUGGESTED[provider]!.map((s) => (
                        <li key={s}>
                          <Button size="sm" variant="quiet" className="mono" onPress={() => (setName(s), setError(null))} aria-label={t("modelDialogs.pull.suggest.use", "Use {{model}}", { model: s })}>
                            {s}
                          </Button>
                        </li>
                      ))}
                    </ul>
                  </div>
                )}
                {provider && (
                  <p className="subtle models-pull-source">
                    {PULL_SOURCE[provider]} {t("modelDialogs.pull.activity", "The download shows in Activity, where you can cancel it.")}
                  </p>
                )}
              </>
            )}
            </DialogBody>
            <div className="dialog-actions">
              <Button onPress={onClose}>{targets.length === 0 ? t("modelDialogs.close", "Close") : t("modelDialogs.cancel", "Cancel")}</Button>
              {targets.length > 0 && (
                <Button type="submit" variant="primary">
                  {t("modelDialogs.pull.submit", "Pull")}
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
  const t = useT();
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
        ? t("modelDialogs.test.status.answering", "Answering…")
        : t("modelDialogs.test.status.waiting", "Waiting for the first token. A model that isn't in memory loads first.")
      : state.phase === "stopped"
        ? t("modelDialogs.test.status.stopped", "Stopped.")
        : state.phase === "done" && r
          ? r.cutShort
            ? t("modelDialogs.test.status.cutShort", "Answered in {{time}}. It stopped at Test's {{tokens}}-token limit.", { time: seconds(r.totalMs), tokens: TEST_TOKENS })
            : t("modelDialogs.test.status.answered", "Answered in {{time}}.", { time: seconds(r.totalMs) })
          : "";

  return (
    <ModalOverlay className="modal-overlay" isOpen={!!target} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog models-test">
          {target && (
            <>
              <Heading slot="title" className="dialog-title">
                <T id="modelDialogs.test.title" message="Test {{model}}" values={{ model: <span className="mono">{target.model.id}</span> }} />
              </Heading>
              <DialogBody className="models-test-body">
                <p className="subtle">
                  <T
                    id="modelDialogs.test.intro"
                    message="{{server}} at {{address}}. Quayside sends this one prompt and nothing else."
                    values={{ server: target.server.name, address: <span className="mono">{hostPort(target.server.address)}</span> }}
                  />
                </p>
                <p className="models-test-prompt">
                  <span className="subtle">{t("modelDialogs.test.prompt", "Prompt")}</span>
                  <q>{r?.prompt ?? TEST_PROMPT}</q>
                </p>
                <div className="models-test-reply" aria-label={t("modelDialogs.test.reply", "Reply")} aria-busy={state.phase === "running"} role="region" tabIndex={0}>
                  {state.text || <span className="subtle">{state.phase === "running" ? "…" : t("modelDialogs.test.noReply", "No reply.")}</span>}
                </div>
                <p className="models-test-status" role="status">
                  {status}
                </p>
                {state.phase === "error" && state.error && (
                  <Banner tone="danger" icon={TriangleExclamationPoint} title={t("modelDialogs.test.failed", "{{model}} didn't answer", { model: target.model.id })}>
                    {state.error.message}
                  </Banner>
                )}
                {state.phase === "done" && r && (
                  <dl className="models-test-facts">
                    {r.tokensPerSecond != null && (
                      <div>
                        <dt className="stencil">{t("modelDialogs.test.speed.label", "Speed")}</dt>
                        <dd className="num">{t("modelDialogs.test.speed.value", "{{speed}} tokens/s", { speed: formatCount(Math.round(r.tokensPerSecond)) })}</dd>
                      </div>
                    )}
                    {r.firstTokenMs != null && (
                      <div>
                        <dt className="stencil">{t("modelDialogs.test.firstToken", "First token")}</dt>
                        <dd className="num">{seconds(r.firstTokenMs)}</dd>
                      </div>
                    )}
                    {r.loadMs != null && r.loadMs > 0 && (
                      <div>
                        <dt className="stencil">{t("modelDialogs.test.loading", "Loading")}</dt>
                        <dd className="num">{seconds(r.loadMs)}</dd>
                      </div>
                    )}
                    {r.tokens != null && (
                      <div>
                        <dt className="stencil">{t("modelDialogs.test.tokens", "Tokens")}</dt>
                        <dd className="num">{formatCount(r.tokens)}</dd>
                      </div>
                    )}
                  </dl>
                )}
              </DialogBody>
              <div className="dialog-actions">
                {state.phase === "running" ? (
                  <Button icon={CircleStop} onPress={stop}>
                    {t("modelDialogs.test.stop", "Stop")}
                  </Button>
                ) : (
                  <Button icon={RotateCw} onPress={() => setRun((n) => n + 1)}>
                    {t("modelDialogs.test.again", "Test Again")}
                  </Button>
                )}
                <Button onPress={onClose}>{t("modelDialogs.close", "Close")}</Button>
                {canUse && state.phase === "done" && (
                  <Button variant="primary" icon={Sparkles} onPress={onUse}>
                    {t("modelDialogs.test.use", "Use for Quayside AI…")}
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

/** The providers' names, as AI setup lists them. */
const providerNames = (t: Translate): Record<AiSettings["provider"], string> => ({
  off: t("modelDialogs.use.provider.off", "Off"),
  copilot: "GitHub Copilot",
  openAi: t("modelDialogs.use.provider.openAi", "OpenAI-Compatible"),
  local: t("modelDialogs.use.provider.local", "Local Model"),
});

/** What Quayside's AI uses now, in the three rows Use for Quayside AI changes, and whether the address and the model are set rather than a word standing in for them. */
function nowRows(s: AiSettings, t: Translate): [string, string, string, boolean, boolean] {
  const names = providerNames(t);
  const none = t("modelDialogs.use.none", "None");
  switch (s.provider) {
    case "off":
      return [names.off, none, none, false, false];
    case "copilot":
      return [names.copilot, t("modelDialogs.use.copilotAddress", "GitHub's service"), s.copilotModel || t("modelDialogs.use.auto", "Auto"), false, !!s.copilotModel];
    case "openAi":
      return [names.openAi, s.endpoint || none, s.endpointModel || none, !!s.endpoint, !!s.endpointModel];
    default:
      return [names.local, s.localEndpoint || t("modelDialogs.use.usualAddress", "The usual address"), s.localModel || none, !!s.localEndpoint, !!s.localModel];
  }
}

/** Use for Quayside AI: the AI setup rows now and after, then Cancel (focused) or Use This Model. */
export function UseForAiDialog({ target, onClose }: { target: ModelTarget | null; onClose: () => void }) {
  const t = useT();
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
        {
          tone: "ok",
          title: t("modelDialogs.use.done", "Quayside's AI now uses {{model}}", { model: target.model.id }),
          description: t("modelDialogs.use.doneDetail", "{{server}} at {{address}}.", { server: target.server.name, address: hostPort(target.server.address) }),
          action: { label: t("modelDialogs.use.openAiSetup", "Open AI Setup"), href: "/ai" },
        },
        "success",
      );
      onClose();
    } catch (e) {
      notify({ tone: "danger", title: t("modelDialogs.use.failed", "Couldn't save the AI settings"), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setSaving(false);
    }
  };

  const now = view ? nowRows(view.settings, t) : null;
  return (
    <ModalOverlay className="modal-overlay" isOpen={!!target} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog" role="alertdialog">
          {({ close }) =>
            target && (
              <>
                <Heading slot="title" className="dialog-title">
                  <T id="modelDialogs.use.title" message="Use {{model}} for Quayside AI?" values={{ model: <span className="mono">{target.model.id}</span> }} />
                </Heading>
                <DialogBody className="models-use">
                  <p>
                    {t("modelDialogs.use.body", "Diagnose, Explain, the other assists and Ask Quayside send their questions to this model on {{server}}, on this computer.", {
                      server: target.server.name,
                    })}
                  </p>
                  {now && (
                    <table className="kv models-use-change" aria-label={t("modelDialogs.use.table.label", "What changes in AI setup")}>
                      <thead>
                        <tr>
                          <th scope="col">
                            <span className="visually-hidden">{t("modelDialogs.use.table.setting", "Setting")}</span>
                          </th>
                          <th scope="col">{t("modelDialogs.use.table.now", "Now")}</th>
                          <th scope="col">{t("modelDialogs.use.table.after", "After")}</th>
                        </tr>
                      </thead>
                      <tbody>
                        <tr>
                          <th scope="row">{t("modelDialogs.use.table.provider", "Provider")}</th>
                          <td>{now[0]}</td>
                          <td>{providerNames(t).local}</td>
                        </tr>
                        <tr>
                          <th scope="row">{t("modelDialogs.use.table.address", "Address")}</th>
                          <td className={now[3] ? "mono" : undefined}>{now[1]}</td>
                          <td className="mono">{target.server.api}</td>
                        </tr>
                        <tr>
                          <th scope="row">{t("modelDialogs.use.table.model", "Model")}</th>
                          <td className={now[4] ? "mono" : undefined}>{now[2]}</td>
                          <td className="mono">{target.model.id}</td>
                        </tr>
                      </tbody>
                    </table>
                  )}
                  {blocked ? (
                    <Banner tone="info" icon={Lock} title={t("modelDialogs.use.blocked", "Quayside's AI can't use it")} quiet>
                      {blocked}
                    </Banner>
                  ) : target.model.tools === false ? (
                    <Banner tone="warn" icon={TriangleExclamationPoint} title={t("modelDialogs.use.noTools.title", "{{model}} wasn't trained to call tools", { model: target.model.id })} quiet>
                      {t(
                        "modelDialogs.use.noTools.body",
                        "The assists read logs and inspect containers through tools, so its answers may stop before they find the cause. A model that calls tools, such as qwen3 or llama3.2, does better.",
                      )}
                    </Banner>
                  ) : null}
                  {view && !view.runtime.installed && !blocked && <p className="subtle">{t("modelDialogs.use.runtime", "AI setup also downloads the Copilot runtime the assists run on, once.")}</p>}
                </DialogBody>
                <div className="dialog-actions">
                  <Button autoFocus onPress={close}>
                    {t("modelDialogs.cancel", "Cancel")}
                  </Button>
                  {!blocked && (
                    <Button variant="primary" isPending={saving} isDisabled={!view || !!already} onPress={() => void confirm()}>
                      {already ? t("modelDialogs.use.inUse", "In Use") : t("modelDialogs.use.submit", "Use This Model")}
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
