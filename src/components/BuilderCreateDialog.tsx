import { open } from "@tauri-apps/plugin-dialog";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Ban, Check, CircleCheck, CircleX, FileKey, Hammer, Square, Terminal, Trash, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Button as AriaButton, Checkbox, Dialog, FieldError, Heading, Input, Label, Modal, ModalOverlay, Text, TextField, ToggleButton, ToggleButtonGroup } from "react-aria-components";
import type { EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { buildkitApi, builderNameProblem, endpointProblem, type NewBuilder, type SetupReport } from "../lib/buildkit";
import { useActiveKind } from "../lib/engine";
import { useUi } from "../lib/ui";
import { StepRow } from "./NetDiag";
import { Banner, Button } from "./ui";

type DriverId = "dockerContainer" | "remote" | "kubernetes";

const DRIVERS: { id: DriverId; label: string; about: string }[] = [
  { id: "dockerContainer", label: "Container", about: "Runs BuildKit in a container on this engine: builds for other platforms, saves caches anywhere and keeps its own cache apart from the engine's." },
  { id: "remote", label: "Remote BuildKit", about: "Builds on a BuildKit daemon somewhere else: a build server over TCP, or any computer you reach over SSH with a key." },
  { id: "kubernetes", label: "Kubernetes", about: "Runs BuildKit as a deployment in the cluster your kubeconfig's current context points at." },
];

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
      if (!form.caCert.trim()) p.caCert = "Choose the CA certificate that signed BuildKit's certificate.";
      if (!!form.cert.trim() !== !!form.key.trim()) p.pair = "A client certificate needs its key, and a key needs its certificate.";
    }
  }
  if (form.driver === "kubernetes") {
    const n = Number(form.replicas);
    if (!Number.isInteger(n) || n < 1 || n > 20) p.replicas = "Choose from 1 to 20 replicas.";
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
  const engine = useActiveKind();
  const key = JSON.stringify(spec);
  const [settled, setSettled] = useState(key);
  useEffect(() => {
    const t = window.setTimeout(() => setSettled(key), 250);
    return () => window.clearTimeout(t);
  }, [key]);
  const plan = useQuery({ queryKey: ["builder-plan", engine, settled], queryFn: () => buildkitApi.builderPlan(engine, JSON.parse(settled) as NewBuilder), enabled: ready, staleTime: Infinity, retry: false });
  return (
    <section className="bk-plan" aria-labelledby="bk-plan-title">
      <h3 id="bk-plan-title" className="field-label">
        What will change
      </h3>
      {!ready ? (
        <p className="field-description">Fill in the fields above to see the commands Quayside runs.</p>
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
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  const verdict = report.verdict;
  const look = verdict && verdict.status in VERDICT ? VERDICT[verdict.status as keyof typeof VERDICT] : null;
  const latest = [...report.steps].reverse().find((s) => s.status !== "pending");
  return (
    <div className="trace-result">
      <p className="visually-hidden" role="status">
        {verdict ? verdict.summary : latest ? `${latest.title}. ${latest.summary}` : `Making ${report.name}`}
      </p>
      {verdict && look && (
        <Banner tone={look.tone} icon={look.icon} title={verdict.summary} quiet>
          {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
        </Banner>
      )}
      <ol className="steps trace-steps" aria-label={`Steps making ${report.name}`} aria-busy={running || undefined}>
        {report.steps.map((step, i) => {
          const isOpen = toggled[step.id] ?? step.status === "fail";
          return <StepRow key={step.id} step={step} index={i + 1} open={isOpen} onToggle={() => setToggled((t) => ({ ...t, [step.id]: !isOpen }))} />;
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
  const engine = useActiveKind();
  const { runTask, cancel, notify } = useActivity();
  const { confirm } = useUi();
  const queryClient = useQueryClient();
  const aboutId = useId();
  const [form, setForm] = useState<BuilderForm>(emptyBuilderForm);
  const [submitted, setSubmitted] = useState(false);
  const [report, setReport] = useState<SetupReport | null>(null);
  const [job, setJob] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const running = !!job && !report?.verdict && !failure;
  const problems = builderFormProblems(form, existing);
  const ready = Object.keys(problems).length === 0;
  const spec = builderSpec(form);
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
    const picked = await open({ title, multiple: false, filters: [{ name: "Certificates and keys", extensions: ["pem", "crt", "cer", "key"] }] });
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
      `Make builder ${name}`,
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
              setFailure(e.code === "cancelled" ? `Stopped making ${name}.` : e.message);
              throw e;
            },
          )
          .finally(() => void queryClient.invalidateQueries({ queryKey: [engine, "builders"] }));
      },
      { title: `Made builder ${name}`, invalidate: ["builders"], quiet: () => showing.current, quietFailure: () => showing.current },
    );
  };

  const removeFailed = async () => {
    const name = report?.name;
    if (!name) return;
    const ok = await confirm({ title: `Remove ${name}?`, body: "BuildKit didn't start, so the builder holds nothing yet. Removing it frees the name to try again.", confirmLabel: "Remove" });
    if (!ok) return;
    try {
      await buildkitApi.builderRemove(engine, name);
      notify({ tone: "ok", title: `Removed ${name}` }, "info");
      setReport(null);
      setJob(null);
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't remove ${name}`, description: (e as EngineErrorPayload).message }, "failure");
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
            <div>
              <Heading slot="title" className="dialog-title">
                Create a Builder
              </Heading>
              <p className="muted">A BuildKit builder for docker buildx and Quayside's builds.</p>
            </div>

            {job ? (
              <>
                {failure && (
                  <Banner tone={failure.startsWith("Stopped") ? "warn" : "danger"} icon={failure.startsWith("Stopped") ? Square : CircleX} title={failure.startsWith("Stopped") ? failure : "The builder wasn't made"}>
                    {failure.startsWith("Stopped") ? "What was made stays; remove it from its menu if you don't want it." : failure}
                  </Banner>
                )}
                {report ? <Progress report={report} running={running} /> : <p className="field-description">Starting…</p>}
              </>
            ) : (
              <>
                <Field label="Name" name="builder-name" value={form.name} onChange={(name) => update({ name })} error={shown("name")} placeholder="multiarch…" autoFocus />

                <fieldset className="run-section">
                  <legend className="field-label">Driver</legend>
                  <ToggleButtonGroup
                    className="segmented"
                    aria-label="Driver"
                    aria-describedby={aboutId}
                    selectionMode="single"
                    disallowEmptySelection
                    selectedKeys={[form.driver]}
                    onSelectionChange={(keys) => {
                      const next = [...keys][0];
                      if (next) update({ driver: String(next) as DriverId });
                    }}
                  >
                    {DRIVERS.map((d) => (
                      <ToggleButton key={d.id} id={d.id} className="segment">
                        {d.label}
                      </ToggleButton>
                    ))}
                  </ToggleButtonGroup>
                  <p id={aboutId} className="field-description">
                    {DRIVERS.find((d) => d.id === form.driver)?.about}
                  </p>
                </fieldset>

                {form.driver === "dockerContainer" && (
                  <Field
                    label="BuildKit image"
                    name="builder-image"
                    value={form.image}
                    onChange={(image) => update({ image })}
                    placeholder="moby/buildkit:buildx-stable-1…"
                    description="Leave it empty for Buildx's own choice. Pin a version, or a mirror your network allows."
                  />
                )}

                {remote && (
                  <div className="run-section">
                    <Field
                      label="Endpoint"
                      name="builder-endpoint"
                      value={form.endpoint}
                      onChange={(endpoint) => update({ endpoint })}
                      error={shown("endpoint")}
                      placeholder="tcp://buildkit.example.com:1234…"
                      description={
                        ssh
                          ? "Quayside checks SSH first with BatchMode, so a key or an agent has to answer: nothing asks for a password, and the host has to be in known_hosts already."
                          : "tcp://host:port for buildkitd listening on TCP, or ssh://user@host to reach one over SSH."
                      }
                    />
                    {tcp && <Check2 label="Use TLS" name="builder-tls" about="BuildKit's certificate is checked against your CA certificate; add a client certificate if buildkitd asks for one." isSelected={form.tls} onChange={(tls) => update({ tls })} />}
                    {tcp && form.tls && (
                      <div className="bk-tls">
                        <Field
                          label="CA certificate"
                          name="builder-ca"
                          value={form.caCert}
                          onChange={(caCert) => update({ caCert })}
                          error={shown("caCert")}
                          placeholder="C:\certs\ca.pem…"
                          after={
                            <Button icon={FileKey} onPress={() => void pick("caCert", "Choose the CA certificate")}>
                              Browse…
                            </Button>
                          }
                        />
                        <div className="run-row netc-pair">
                          <Field
                            label="Client certificate"
                            name="builder-cert"
                            value={form.cert}
                            onChange={(cert) => update({ cert })}
                            placeholder="Optional…"
                            after={
                              <Button icon={FileKey} onPress={() => void pick("cert", "Choose the client certificate")}>
                                Browse…
                              </Button>
                            }
                          />
                          <Field
                            label="Client key"
                            name="builder-key"
                            value={form.key}
                            onChange={(key) => update({ key })}
                            placeholder="Optional…"
                            after={
                              <Button icon={FileKey} onPress={() => void pick("key", "Choose the client key")}>
                                Browse…
                              </Button>
                            }
                          />
                        </div>
                        {submitted && problems.pair && <p className="field-error">{problems.pair}</p>}
                        <Field label="Server name" name="builder-server-name" value={form.serverName} onChange={(serverName) => update({ serverName })} placeholder="The endpoint's host…" description="When BuildKit's certificate names another host than the endpoint does." />
                      </div>
                    )}
                    {ssh && (
                      <p className="netc-why">
                        <Ban size={14} aria-hidden="true" />
                        <span>TLS files are for a builder over TCP. Over SSH, SSH protects the connection.</span>
                      </p>
                    )}
                  </div>
                )}

                {form.driver === "kubernetes" && (
                  <div className="run-row netc-pair">
                    <Field label="Namespace" name="builder-namespace" value={form.namespace} onChange={(namespace) => update({ namespace })} placeholder="default…" description="Where BuildKit's deployment goes." />
                    <Field label="Replicas" name="builder-replicas" value={form.replicas} onChange={(replicas) => update({ replicas })} error={shown("replicas")} placeholder="1" description="BuildKit pods to run, from 1 to 20." />
                  </div>
                )}

                <fieldset className="run-section">
                  <legend className="field-label">Platforms</legend>
                  <div className="suggest-row" role="group" aria-label="Platforms">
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
                        ? "Builds for these platforms go to this builder; set them when it's one node of several."
                        : "Builds for these platforms come to this builder first. Others still run, through emulation."
                      : "None chosen: the builder offers what BuildKit reports, emulated platforms included."}
                  </p>
                </fieldset>

                <fieldset className="run-section">
                  <legend className="visually-hidden">Options</legend>
                  <Check2 label="Put built images into the engine" name="builder-load" about="Without it, images stay in the builder's cache until a build loads or pushes them." isSelected={form.load} onChange={(load) => update({ load })} />
                  <Check2 label="Use it for builds" name="builder-default" about="docker build and Quayside's builds use this builder until you choose another." isSelected={form.makeDefault} onChange={(makeDefault) => update({ makeDefault })} />
                </fieldset>

                <WhatWillChange spec={spec} ready={ready} />
              </>
            )}

            <div className="dialog-actions">
              {running ? (
                <Button icon={Square} onPress={() => job && cancel(job)}>
                  Stop
                </Button>
              ) : ended ? (
                <>
                  {failed && report?.created && (
                    <Button variant="quiet" icon={Trash} onPress={() => void removeFailed()}>
                      Remove {report.name}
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
                      Change Settings
                    </Button>
                  )}
                  <Button variant="primary" onPress={onClose}>
                    Done
                  </Button>
                </>
              ) : (
                <>
                  <Button onPress={onClose}>Cancel</Button>
                  <Button type="submit" variant="primary" icon={Hammer}>
                    Create Builder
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
