import { open } from "@tauri-apps/plugin-dialog";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Ban, Check, CircleCheck, CircleX, FileKey, Hammer, Square, Terminal, Trash, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Button as AriaButton, Checkbox, Dialog, FieldError, Heading, Input, Label, Modal, ModalOverlay, Text, TextField, ToggleButton, ToggleButtonGroup } from "react-aria-components";
import type { EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { buildkitApi, builderNameProblem, endpointProblem, type NewBuilder, type SetupReport } from "../lib/buildkit";
import { useActiveKind } from "../lib/engine";
import { t, useT, type Translate } from "../lib/i18n";
import { useUi } from "../lib/ui";
import { StepRow } from "./NetDiag";
import { Banner, Button, DialogBody } from "./ui";

type DriverId = "dockerContainer" | "remote" | "kubernetes";

function drivers(t: Translate): { id: DriverId; label: string; about: string }[] {
  return [
    { id: "dockerContainer", label: t("builderCreateDialog.driver.container.label", "Container"), about: t("builderCreateDialog.driver.container.about", "Runs BuildKit in a container on this engine: builds for other platforms, saves caches anywhere and keeps its own cache apart from the engine's.") },
    { id: "remote", label: t("builderCreateDialog.driver.remote.label", "Remote BuildKit"), about: t("builderCreateDialog.driver.remote.about", "Builds on a BuildKit daemon somewhere else: a build server over TCP, or any computer you reach over SSH with a key.") },
    // i18n-ignore: a product's name.
    { id: "kubernetes", label: "Kubernetes", about: t("builderCreateDialog.driver.kubernetes.about", "Runs BuildKit as a deployment in the cluster your kubeconfig's current context points at.") },
  ];
}

/** Common platforms; leave all off for what BuildKit reports on its own. */
const PLATFORMS = ["linux/amd64", "linux/arm64", "linux/arm/v7", "linux/riscv64"];

export interface BuilderForm {
  name: string;
  driver: DriverId;
  image: string;
  endpoint: string;
  tls: boolean;
  caCert: string;
  cert: string;
  key: string;
  serverName: string;
  namespace: string;
  replicas: string;
  platforms: string[];
  load: boolean;
  makeDefault: boolean;
}

export const emptyBuilderForm = (): BuilderForm => ({
  name: "",
  driver: "dockerContainer",
  image: "",
  endpoint: "",
  tls: false,
  caCert: "",
  cert: "",
  key: "",
  serverName: "",
  namespace: "",
  replicas: "1",
  platforms: [],
  load: true,
  makeDefault: false,
});

/** What's wrong with the form, field by field, in the backend's words. */
export function builderFormProblems(form: BuilderForm, existing: string[]): Partial<Record<"name" | "endpoint" | "caCert" | "pair" | "replicas", string>> {
  const p: Partial<Record<"name" | "endpoint" | "caCert" | "pair" | "replicas", string>> = {};
  const name = builderNameProblem(form.name, existing);
  if (name) p.name = name;
  if (form.driver === "remote") {
    const endpoint = endpointProblem(form.endpoint);
    if (endpoint) p.endpoint = endpoint;
    if (form.tls && form.endpoint.trim().startsWith("tcp://")) {
      if (!form.caCert.trim()) p.caCert = t("builderCreateDialog.problems.caCert", "Choose the CA certificate that signed BuildKit's certificate.");
      if (!!form.cert.trim() !== !!form.key.trim()) p.pair = t("builderCreateDialog.problems.pair", "A client certificate needs its key, and a key needs its certificate.");
    }
  }
  if (form.driver === "kubernetes") {
    const n = Number(form.replicas);
    if (!Number.isInteger(n) || n < 1 || n > 20) p.replicas = t("builderCreateDialog.problems.replicas", "Choose from 1 to 20 replicas.");
  }
  return p;
}

/** The spec the backend takes for a form. */
export function builderSpec(form: BuilderForm): NewBuilder {
  const tcp = form.endpoint.trim().startsWith("tcp://");
  const driver: NewBuilder["driver"] =
    form.driver === "dockerContainer"
      ? { kind: "dockerContainer", image: form.image.trim() || null }
      : form.driver === "remote"
        ? {
            kind: "remote",
            endpoint: form.endpoint.trim(),
            tls: form.tls && tcp ? { caCert: form.caCert.trim(), cert: form.cert.trim() || null, key: form.key.trim() || null, serverName: form.serverName.trim() || null } : null,
          }
        : { kind: "kubernetes", namespace: form.namespace.trim() || null, replicas: Number(form.replicas) || 1 };
  return { name: form.name.trim(), driver, platforms: form.platforms, load: form.load, makeDefault: form.makeDefault };
}

function Field({
  label,
  value,
  onChange,
  error,
  description,
  placeholder,
  name,
  autoFocus,
  after,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  error?: string | null;
  description?: ReactNode;
  placeholder?: string;
  name: string;
  autoFocus?: boolean;
  after?: ReactNode;
}) {
  return (
    <TextField className="field" value={value} onChange={onChange} isInvalid={!!error} validationBehavior="aria" name={name} autoFocus={autoFocus}>
      <Label className="field-label">{label}</Label>
      <div className={after ? "run-row run-row-picker" : undefined}>
        <Input className="input mono" placeholder={placeholder} spellCheck={false} autoComplete="off" />
        {after}
      </div>
      {!error && description && (
        <Text slot="description" className="field-description">
          {description}
        </Text>
      )}
      <FieldError className="field-error">{error}</FieldError>
    </TextField>
  );
}

function Check2({ label, about, name, isSelected, onChange }: { label: string; about: string; name: string; isSelected: boolean; onChange: (v: boolean) => void }) {
  return (
    <Checkbox className="checkbox" name={name} isSelected={isSelected} onChange={onChange}>
      {({ isSelected: on }) => (
        <>
          <span className="checkbox-box" aria-hidden="true">
            {on && <Check size={12} strokeWidth={3} />}
          </span>
          <span>
            {label}
            <span className="field-description netc-check-about">{about}</span>
          </span>
        </>
      )}
    </Checkbox>
  );
}

/** The commands creating the builder will run, read from the backend as the form settles. */
function WhatWillChange({ spec, ready }: { spec: NewBuilder; ready: boolean }) {
  const t = useT();
  const engine = useActiveKind();
  const key = JSON.stringify(spec);
  const [settled, setSettled] = useState(key);
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(key), 250);
    return () => window.clearTimeout(timer);
  }, [key]);
  const plan = useQuery({ queryKey: ["builder-plan", engine, settled], queryFn: () => buildkitApi.builderPlan(engine, JSON.parse(settled) as NewBuilder), enabled: ready, staleTime: Infinity, retry: false });
  return (
    <section className="bk-plan" aria-labelledby="bk-plan-title">
      <h3 id="bk-plan-title" className="field-label">
        {t("builderCreateDialog.plan.title", "What will change")}
      </h3>
      {!ready ? (
        <p className="field-description">{t("builderCreateDialog.plan.notReady", "Fill in the fields above to see the commands Quayside runs.")}</p>
      ) : plan.error ? (
        <p className="field-error">{plan.error.message}</p>
      ) : (
        <ol className="bk-plan-list" aria-busy={plan.isFetching || undefined}>
          {(plan.data ?? []).map((p) => (
            <li key={p.command} className="bk-plan-step">
              <Terminal size={14} aria-hidden="true" className="subtle" />
              <span className="bk-plan-text">
                <code className="mono bk-plan-command" translate="no">
                  {p.command}
                </code>
                <span className="subtle">{p.does}</span>
              </span>
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

const VERDICT = {
  pass: { tone: "ok", icon: CircleCheck },
  warn: { tone: "warn", icon: TriangleExclamationPoint },
  fail: { tone: "danger", icon: CircleX },
} as const;

/** The steps of making the builder, each with its lamp, result, time and evidence, then the verdict. */
function Progress({ report, running }: { report: SetupReport; running: boolean }) {
  const t = useT();
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  const verdict = report.verdict;
  const look = verdict && verdict.status in VERDICT ? VERDICT[verdict.status as keyof typeof VERDICT] : null;
  const latest = [...report.steps].reverse().find((s) => s.status !== "pending");
  return (
    <div className="trace-result">
      <p className="visually-hidden" role="status">
        {verdict ? verdict.summary : latest ? `${latest.title}. ${latest.summary}` : t("builderCreateDialog.progress.making", "Making {{name}}", { name: report.name })}
      </p>
      {verdict && look && (
        <Banner tone={look.tone} icon={look.icon} title={verdict.summary} quiet>
          {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
        </Banner>
      )}
      <ol className="steps trace-steps" aria-label={t("builderCreateDialog.progress.steps", "Steps making {{name}}", { name: report.name })} aria-busy={running || undefined}>
        {report.steps.map((step, i) => {
          const isOpen = toggled[step.id] ?? step.status === "fail";
          return <StepRow key={step.id} step={step} index={i + 1} open={isOpen} onToggle={() => setToggled((prev) => ({ ...prev, [step.id]: !isOpen }))} />;
        })}
      </ol>
    </div>
  );
}

/**
 * Create a Builder: a name, a driver with its fields, platforms and two switches, the commands it
 * will run, then the steps as they run. Making one runs as an Activity job, so closing the dialog
 * doesn't stop it.
 */
export function BuilderCreateDialog({ isOpen, onClose, existing }: { isOpen: boolean; onClose: () => void; existing: string[] }) {
  const t = useT();
  const engine = useActiveKind();
  const { runTask, cancel, notify } = useActivity();
  const { confirm } = useUi();
  const queryClient = useQueryClient();
  const aboutId = useId();
  const [form, setForm] = useState<BuilderForm>(emptyBuilderForm);
  const [submitted, setSubmitted] = useState(false);
  const [report, setReport] = useState<SetupReport | null>(null);
  const [job, setJob] = useState<string | null>(null);
  const [failure, setFailure] = useState<{ message: string; stopped: boolean } | null>(null);
  const running = !!job && !report?.verdict && !failure;
  const problems = builderFormProblems(form, existing);
  const ready = Object.keys(problems).length === 0;
  const spec = builderSpec(form);
  const driverList = drivers(t);
  const update = (patch: Partial<BuilderForm>) => setForm((f) => ({ ...f, ...patch }));
  const remote = form.driver === "remote";
  const tcp = form.endpoint.trim().startsWith("tcp://");
  const ssh = form.endpoint.trim().startsWith("ssh://");
  const shown = (field: keyof typeof problems) => (submitted ? problems[field] : null);
  // A result on screen needs no toast; once the dialog closes, the job's end toasts as usual.
  const showing = useRef(isOpen);
  showing.current = isOpen;
  useEffect(
    () => () => {
      showing.current = false;
    },
    [],
  );

  useEffect(() => {
    if (!isOpen) return;
    setForm(emptyBuilderForm());
    setSubmitted(false);
    setReport(null);
    setJob(null);
    setFailure(null);
  }, [isOpen]);

  const pick = async (field: "caCert" | "cert" | "key", title: string) => {
    const picked = await open({ title, multiple: false, filters: [{ name: t("builderCreateDialog.certFilter", "Certificates and keys"), extensions: ["pem", "crt", "cer", "key"] }] });
    if (typeof picked === "string") update({ [field]: picked });
  };

  const create = () => {
    setSubmitted(true);
    if (!ready) return;
    setReport(null);
    setFailure(null);
    const name = spec.name;
    runTask(
      engine,
      t("builderCreateDialog.task.title", "Make builder {{name}}", { name }),
      (jobId, onOutput) => {
        setJob(jobId);
        let said = "";
        return buildkitApi
          .builderCreate(engine, spec, jobId, (r) => {
            setReport(r);
            const latest = [...r.steps].reverse().find((s) => s.status !== "pending" && s.summary);
            const line = latest ? `${latest.title}: ${latest.summary}` : "";
            if (line && line !== said) onOutput((said = line));
          })
          .then(
            (final) => {
              setReport(final);
              if (final.verdict?.status === "fail") throw { code: "command", message: final.verdict.fix ?? final.verdict.summary, detail: null } satisfies EngineErrorPayload;
            },
            (e: EngineErrorPayload) => {
              setFailure(e.code === "cancelled" ? { message: t("builderCreateDialog.task.stopped", "Stopped making {{name}}.", { name }), stopped: true } : { message: e.message, stopped: false });
              throw e;
            },
          )
          .finally(() => void queryClient.invalidateQueries({ queryKey: [engine, "builders"] }));
      },
      { title: t("builderCreateDialog.task.done", "Made builder {{name}}", { name }), invalidate: ["builders"], quiet: () => showing.current, quietFailure: () => showing.current },
    );
  };

  const removeFailed = async () => {
    const name = report?.name;
    if (!name) return;
    const ok = await confirm({ title: t("builderCreateDialog.remove.title", "Remove {{name}}?", { name }), body: t("builderCreateDialog.remove.body", "BuildKit didn't start, so the builder holds nothing yet. Removing it frees the name to try again."), confirmLabel: t("builderCreateDialog.remove.confirm", "Remove") });
    if (!ok) return;
    try {
      await buildkitApi.builderRemove(engine, name);
      notify({ tone: "ok", title: t("builderCreateDialog.remove.done", "Removed {{name}}", { name }) }, "info");
      setReport(null);
      setJob(null);
    } catch (e) {
      notify({ tone: "danger", title: t("builderCreateDialog.remove.failed", "Couldn't remove {{name}}", { name }), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      void queryClient.invalidateQueries({ queryKey: [engine, "builders"] });
    }
  };

  const ended = !!report?.verdict || !!failure;
  const failed = report?.verdict?.status === "fail";
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form
            className="run-form bk-create"
            noValidate
            onSubmit={(event) => {
              event.preventDefault();
              if (!job) create();
            }}
          >
            <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {t("builderCreateDialog.title", "Create a Builder")}
              </Heading>
              <p className="muted">{t("builderCreateDialog.lede", "A BuildKit builder for docker buildx and Quayside's builds.")}</p>
            </div>

            <DialogBody>
            {job ? (
              <>
                {failure && (
                  <Banner tone={failure.stopped ? "warn" : "danger"} icon={failure.stopped ? Square : CircleX} title={failure.stopped ? failure.message : t("builderCreateDialog.failed.title", "The builder wasn't made")}>
                    {failure.stopped ? t("builderCreateDialog.stopped.hint", "What was made stays; remove it from its menu if you don't want it.") : failure.message}
                  </Banner>
                )}
                {report ? <Progress report={report} running={running} /> : <p className="field-description">{t("builderCreateDialog.starting", "Starting…")}</p>}
              </>
            ) : (
              <>
                {/* i18n-ignore: an example builder name, typed as it is. */}
                <Field label={t("builderCreateDialog.name.label", "Name")} name="builder-name" value={form.name} onChange={(name) => update({ name })} error={shown("name")} placeholder="multiarch…" autoFocus />

                <fieldset className="run-section">
                  <legend className="field-label">{t("builderCreateDialog.driver.label", "Driver")}</legend>
                  <ToggleButtonGroup
                    className="segmented"
                    aria-label={t("builderCreateDialog.driver.label", "Driver")}
                    aria-describedby={aboutId}
                    selectionMode="single"
                    disallowEmptySelection
                    selectedKeys={[form.driver]}
                    onSelectionChange={(keys) => {
                      const next = [...keys][0];
                      if (next) update({ driver: String(next) as DriverId });
                    }}
                  >
                    {driverList.map((d) => (
                      <ToggleButton key={d.id} id={d.id} className="segment">
                        {d.label}
                      </ToggleButton>
                    ))}
                  </ToggleButtonGroup>
                  <p id={aboutId} className="field-description">
                    {driverList.find((d) => d.id === form.driver)?.about}
                  </p>
                </fieldset>

                {form.driver === "dockerContainer" && (
                  <Field
                    label={t("builderCreateDialog.image.label", "BuildKit image")}
                    name="builder-image"
                    value={form.image}
                    onChange={(image) => update({ image })}
                    // i18n-ignore: an image reference, typed as it is.
                    placeholder="moby/buildkit:buildx-stable-1…"
                    description={t("builderCreateDialog.image.description", "Leave it empty for Buildx's own choice. Pin a version, or a mirror your network allows.")}
                  />
                )}

                {remote && (
                  <div className="run-section">
                    <Field
                      label={t("builderCreateDialog.endpoint.label", "Endpoint")}
                      name="builder-endpoint"
                      value={form.endpoint}
                      onChange={(endpoint) => update({ endpoint })}
                      error={shown("endpoint")}
                      // i18n-ignore: an example address, typed as it is.
                      placeholder="tcp://buildkit.example.com:1234…"
                      description={
                        ssh
                          ? t("builderCreateDialog.endpoint.ssh", "Quayside checks SSH first with BatchMode, so a key or an agent has to answer: nothing asks for a password, and the host has to be in known_hosts already.")
                          : t("builderCreateDialog.endpoint.description", "tcp://host:port for buildkitd listening on TCP, or ssh://user@host to reach one over SSH.")
                      }
                    />
                    {tcp && <Check2 label={t("builderCreateDialog.tls.label", "Use TLS")} name="builder-tls" about={t("builderCreateDialog.tls.about", "BuildKit's certificate is checked against your CA certificate; add a client certificate if buildkitd asks for one.")} isSelected={form.tls} onChange={(tls) => update({ tls })} />}
                    {tcp && form.tls && (
                      <div className="bk-tls">
                        <Field
                          label={t("builderCreateDialog.caCert.label", "CA certificate")}
                          name="builder-ca"
                          value={form.caCert}
                          onChange={(caCert) => update({ caCert })}
                          error={shown("caCert")}
                          // i18n-ignore: an example path, typed as it is.
                          placeholder="C:\certs\ca.pem…"
                          after={
                            <Button icon={FileKey} onPress={() => void pick("caCert", t("builderCreateDialog.caCert.choose", "Choose the CA certificate"))}>
                              {t("builderCreateDialog.browse", "Browse…")}
                            </Button>
                          }
                        />
                        <div className="run-row netc-pair">
                          <Field
                            label={t("builderCreateDialog.cert.label", "Client certificate")}
                            name="builder-cert"
                            value={form.cert}
                            onChange={(cert) => update({ cert })}
                            placeholder={t("builderCreateDialog.optional", "Optional…")}
                            after={
                              <Button icon={FileKey} onPress={() => void pick("cert", t("builderCreateDialog.cert.choose", "Choose the client certificate"))}>
                                {t("builderCreateDialog.browse", "Browse…")}
                              </Button>
                            }
                          />
                          <Field
                            label={t("builderCreateDialog.key.label", "Client key")}
                            name="builder-key"
                            value={form.key}
                            onChange={(key) => update({ key })}
                            placeholder={t("builderCreateDialog.optional", "Optional…")}
                            after={
                              <Button icon={FileKey} onPress={() => void pick("key", t("builderCreateDialog.key.choose", "Choose the client key"))}>
                                {t("builderCreateDialog.browse", "Browse…")}
                              </Button>
                            }
                          />
                        </div>
                        {submitted && problems.pair && <p className="field-error">{problems.pair}</p>}
                        <Field label={t("builderCreateDialog.serverName.label", "Server name")} name="builder-server-name" value={form.serverName} onChange={(serverName) => update({ serverName })} placeholder={t("builderCreateDialog.serverName.placeholder", "The endpoint's host…")} description={t("builderCreateDialog.serverName.description", "When BuildKit's certificate names another host than the endpoint does.")} />
                      </div>
                    )}
                    {ssh && (
                      <p className="netc-why">
                        <Ban size={14} aria-hidden="true" />
                        <span>{t("builderCreateDialog.tls.overSsh", "TLS files are for a builder over TCP. Over SSH, SSH protects the connection.")}</span>
                      </p>
                    )}
                  </div>
                )}

                {form.driver === "kubernetes" && (
                  <div className="run-row netc-pair">
                    {/* i18n-ignore: Kubernetes' default namespace, typed as it is. */}
                    <Field label={t("builderCreateDialog.namespace.label", "Namespace")} name="builder-namespace" value={form.namespace} onChange={(namespace) => update({ namespace })} placeholder="default…" description={t("builderCreateDialog.namespace.description", "Where BuildKit's deployment goes.")} />
                    <Field label={t("builderCreateDialog.replicas.label", "Replicas")} name="builder-replicas" value={form.replicas} onChange={(replicas) => update({ replicas })} error={shown("replicas")} placeholder="1" description={t("builderCreateDialog.replicas.description", "BuildKit pods to run, from 1 to 20.")} />
                  </div>
                )}

                <fieldset className="run-section">
                  <legend className="field-label">{t("builderCreateDialog.platforms.label", "Platforms")}</legend>
                  <div className="suggest-row" role="group" aria-label={t("builderCreateDialog.platforms.label", "Platforms")}>
                    {PLATFORMS.map((p) => {
                      const on = form.platforms.includes(p);
                      return (
                        <AriaButton key={p} className="suggest-chip mono" aria-pressed={on} onPress={() => update({ platforms: on ? form.platforms.filter((x) => x !== p) : [...form.platforms, p] })}>
                          {p}
                        </AriaButton>
                      );
                    })}
                  </div>
                  <p className="field-description">
                    {form.platforms.length
                      ? remote
                        ? t("builderCreateDialog.platforms.remote", "Builds for these platforms go to this builder; set them when it's one node of several.")
                        : t("builderCreateDialog.platforms.chosen", "Builds for these platforms come to this builder first. Others still run, through emulation.")
                      : t("builderCreateDialog.platforms.none", "None chosen: the builder offers what BuildKit reports, emulated platforms included.")}
                  </p>
                </fieldset>

                <fieldset className="run-section">
                  <legend className="visually-hidden">{t("builderCreateDialog.options.label", "Options")}</legend>
                  <Check2 label={t("builderCreateDialog.load.label", "Put built images into the engine")} name="builder-load" about={t("builderCreateDialog.load.about", "Without it, images stay in the builder's cache until a build loads or pushes them.")} isSelected={form.load} onChange={(load) => update({ load })} />
                  <Check2 label={t("builderCreateDialog.makeDefault.label", "Use it for builds")} name="builder-default" about={t("builderCreateDialog.makeDefault.about", "docker build and Quayside's builds use this builder until you choose another.")} isSelected={form.makeDefault} onChange={(makeDefault) => update({ makeDefault })} />
                </fieldset>

                <WhatWillChange spec={spec} ready={ready} />
              </>
            )}
            </DialogBody>

            <div className="dialog-actions">
              {running ? (
                <Button icon={Square} onPress={() => job && cancel(job)}>
                  {t("builderCreateDialog.stop", "Stop")}
                </Button>
              ) : ended ? (
                <>
                  {failed && report?.created && (
                    <Button variant="quiet" icon={Trash} onPress={() => void removeFailed()}>
                      {t("builderCreateDialog.removeButton", "Remove {{name}}", { name: report.name })}
                    </Button>
                  )}
                  {(failed || failure) && (
                    <Button
                      onPress={() => {
                        setJob(null);
                        setReport(null);
                        setFailure(null);
                      }}
                    >
                      {t("builderCreateDialog.changeSettings", "Change Settings")}
                    </Button>
                  )}
                  <Button variant="primary" onPress={onClose}>
                    {t("builderCreateDialog.done", "Done")}
                  </Button>
                </>
              ) : (
                <>
                  <Button onPress={onClose}>{t("builderCreateDialog.cancel", "Cancel")}</Button>
                  <Button type="submit" variant="primary" icon={Hammer}>
                    {t("builderCreateDialog.create", "Create Builder")}
                  </Button>
                </>
              )}
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
