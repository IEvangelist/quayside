import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, CircleCheck, CircleX, Globe, Info, Lock, Play, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useState } from "react";
import { Checkbox, Dialog, Heading, Input, Label, Modal, ModalOverlay, Text, TextField } from "react-aria-components";
import { useNavigate } from "react-router";
import { TemplateIconWell, ConnectionPanel, LaunchSteps } from "./TemplateParts";
import { Banner, Button, SwitchControl } from "./ui";
import { useActivity } from "../lib/activity";
import { engineNames, type EngineErrorPayload } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatDateTime } from "../lib/format";
import { credentialStore } from "../lib/platform";
import {
  flightStore,
  portProblem,
  stepLine,
  takenProblem,
  templatesApi,
  useFlight,
  volumeNames,
  type LaunchPlan,
  type LaunchRequest,
  type Template,
} from "../lib/templates";

const planKey = (engine: string, template: string) => [engine, "templates-plan", template];

/** Starts a launch as an Activity job and returns the key its progress is followed by. */
export function useStartLaunch() {
  const { runTask } = useActivity();
  const engine = useActiveKind();
  return (template: Template, request: LaunchRequest): string => {
    const key = crypto.randomUUID();
    flightStore.start({ key, engine, template: template.id, name: request.name });
    runTask(
      engine,
      `Launch ${request.name}`,
      async (jobId, onOutput) => {
        flightStore.patch(key, () => ({ jobId }));
        try {
          const launch = await templatesApi.launch(engine, request, jobId, (event) => {
            flightStore.event(key, event);
            if (event.kind === "step" && event.status !== "running") {
              const step = flightStore.get(key)?.steps.find((s) => s.id === event.id);
              const line = step && stepLine(step);
              if (line) onOutput(line);
            } else if (event.kind === "log") {
              onOutput(event.line);
            }
          });
          flightStore.patch(key, () => ({ status: "succeeded", launch }));
        } catch (e) {
          const error = e as EngineErrorPayload;
          flightStore.patch(key, () => ({ status: error.code === "cancelled" ? "cancelled" : "failed", error }));
          throw e;
        }
      },
      {
        title: `Launched ${request.name}`,
        action: { label: "Show Connection", href: `/templates?launch=${encodeURIComponent(request.name)}` },
        invalidate: ["containers", "volumes", "images", "apps", "templates-launches"],
        // A dialog showing the result needs no toast; the job still lands in Activity.
        quiet: () => (flightStore.get(key)?.watched ?? 0) > 0,
        quietFailure: () => (flightStore.get(key)?.watched ?? 0) > 0,
      },
    );
    return key;
  };
}

interface Form {
  name: string;
  ports: Record<string, string>;
  keepData: boolean;
  expose: boolean;
  accept: boolean;
  inputs: Record<string, string>;
}

function initialForm(t: Template, plan: LaunchPlan): Form {
  return {
    name: plan.name,
    ports: Object.fromEntries(plan.ports.map((p) => [p.id, String(p.host)])),
    keepData: t.volumes.length > 0,
    expose: false,
    accept: plan.acceptedMs != null,
    inputs: Object.fromEntries(t.values.filter((v) => v.kind === "input").map((v) => [v.id, ""])),
  };
}

function formProblems(t: Template, plan: LaunchPlan, form: Form) {
  const ports: Record<string, string | null> = {};
  for (const p of t.ports) {
    const others = t.ports.filter((x) => x.id !== p.id && (form.ports[x.id] ?? "").trim()).map((x) => Number(form.ports[x.id]));
    ports[p.id] = portProblem(form.ports[p.id] ?? "", others);
  }
  const inputs: Record<string, string | null> = {};
  for (const v of t.values.filter((v) => v.kind === "input")) {
    const typed = (form.inputs[v.id] ?? "").trim();
    inputs[v.id] = !typed ? `Enter the ${v.label.toLowerCase()}.` : /\s/.test(typed) ? `The ${v.label.toLowerCase()} can't have spaces.` : null;
  }
  const name = takenProblem(t, plan, form.name.trim());
  const license = t.accept && !form.accept ? "Accept the license to launch it." : null;
  const any = !!name || !!license || Object.values(ports).some(Boolean) || Object.values(inputs).some(Boolean);
  return { name, ports, inputs, license, any };
}

/** Says what launching does, asks for a name, and starts it. Then shows how it goes and how to connect. */
export function LaunchDialog({ template: t, flightKey, onFlight, onClose }: { template: Template; flightKey: string | null; onFlight: (key: string) => void; onClose: () => void }) {
  const engine = useActiveKind();
  const flight = useFlight(flightKey);
  // Kept here, so Try Again after a failure starts from what was typed.
  const [form, setForm] = useState<Form | null>(null);
  useEffect(() => {
    if (!flightKey) return;
    flightStore.watch(flightKey, true);
    return () => flightStore.watch(flightKey, false);
  }, [flightKey]);
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog tpl-dialog" aria-label={`Launch ${t.name}`}>
          {flight ? (
            <LaunchProgress template={t} flight={flight} engine={engine} onRetry={() => onFlight("")} onClose={onClose} />
          ) : (
            <LaunchForm template={t} form={form} setForm={setForm} onStarted={onFlight} onClose={onClose} />
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function LaunchForm({
  template: t,
  form,
  setForm,
  onStarted,
  onClose,
}: {
  template: Template;
  form: Form | null;
  setForm: (form: Form) => void;
  onStarted: (key: string) => void;
  onClose: () => void;
}) {
  const engine = useActiveKind();
  const start = useStartLaunch();
  const plan = useQuery({ queryKey: planKey(engine, t.id), queryFn: () => templatesApi.plan(engine, t.id), staleTime: 0, gcTime: 0 });
  const [submitted, setSubmitted] = useState(false);
  useEffect(() => {
    if (plan.data && !form) setForm(initialForm(t, plan.data));
  }, [plan.data, form, t, setForm]);

  const head = (
    <div className="tpl-dialog-head">
      <TemplateIconWell icon={t.icon} />
      <div>
        <Heading slot="title" className="dialog-title">
          Launch {t.name}
        </Heading>
        <p className="muted">{t.description}</p>
      </div>
    </div>
  );

  if (plan.isPending || (plan.data && !form)) {
    return (
      <div className="run-form">
        {head}
        <p className="muted" role="status">
          Finding a free name and ports on {engineNames[engine]}…
        </p>
      </div>
    );
  }
  if (plan.error || !plan.data || !form) {
    return (
      <div className="run-form">
        {head}
        <Banner tone="danger" icon={CircleX} title={`Quayside couldn't get ${t.name} ready to launch`}>
          {(plan.error as EngineErrorPayload | null)?.message ?? "Try again."}
        </Banner>
        <div className="dialog-actions">
          <Button onPress={onClose}>Close</Button>
          <Button variant="primary" onPress={() => void plan.refetch()}>
            Try Again
          </Button>
        </div>
      </div>
    );
  }

  const p = plan.data;
  const problems = formProblems(t, p, form);
  const set = (patch: Partial<Form>) => setForm({ ...form, ...patch });
  const volumes = volumeNames(t, form.name.trim() || p.name);
  const downloading = p.downloads.length > 0;
  const submit = () => {
    setSubmitted(true);
    if (problems.any) return;
    const request: LaunchRequest = {
      template: t.id,
      name: form.name.trim(),
      ports: Object.fromEntries(
        Object.entries(form.ports)
          .filter(([, port]) => port.trim())
          .map(([id, port]) => [id, Number(port)]),
      ),
      keepData: form.keepData,
      expose: form.expose,
      acceptLicenses: form.accept,
      inputs: Object.fromEntries(Object.entries(form.inputs).map(([id, v]) => [id, v.trim()])),
    };
    onStarted(start(t, request));
  };
  const show = (problem: string | null, typed: boolean) => (submitted || typed ? problem : null);

  return (
    <form
      className="run-form"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      {head}
      <p className="tpl-facts">
        <span>On {engineNames[engine]}</span>
        <span className="mono" translate="no">
          {t.images.join(", ")}
        </span>
        <span>{downloading ? (t.size ? `Downloads about ${formatBytes(t.size)}` : "Downloads its images") : "Its images are already here"}</span>
      </p>
      <TextField className="field" value={form.name} onChange={(name) => set({ name })} name="template-name" autoFocus isInvalid={!!show(problems.name, form.name !== p.name)}>
        <Label className="field-label">Name</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {t.kind === "stack" ? "The app's name, and the start of its containers' and volumes' names." : "The container's name."}
        </Text>
        {show(problems.name, form.name !== p.name) && (
          <Text slot="errorMessage" className="field-error">
            {problems.name}
          </Text>
        )}
      </TextField>

      <fieldset className="run-section">
        <legend className="field-label">Ports</legend>
        <div className="tpl-ports-form">
          {t.ports.map((port) => {
            const planned = p.ports.find((x) => x.id === port.id);
            const problem = show(problems.ports[port.id], (form.ports[port.id] ?? "") !== String(planned?.host ?? ""));
            const errorId = `tpl-port-${port.id}-error`;
            return (
              <div key={port.id} className="tpl-port-row">
                <TextField
                  className="tpl-port-field"
                  value={form.ports[port.id] ?? ""}
                  onChange={(v) => set({ ports: { ...form.ports, [port.id]: v } })}
                  isInvalid={!!problem}
                  aria-label={`${port.label} port on this computer`}
                  aria-describedby={problem ? errorId : undefined}
                >
                  <Input className="input mono num" inputMode="numeric" placeholder="Any free" spellCheck={false} autoComplete="off" />
                </TextField>
                <span className="tpl-port-to">
                  <span aria-hidden="true">→ </span>
                  <span className="visually-hidden">to container port </span>
                  {port.container != null ? `${port.container}/${port.protocol}` : "the same port inside"} <span className="subtle">{port.label}</span>
                  {planned && planned.host !== port.preferred && <span className="subtle"> · {port.preferred} is in use</span>}
                </span>
                {problem && (
                  <p id={errorId} className="field-error tpl-port-error">
                    {problem}
                  </p>
                )}
              </div>
            );
          })}
        </div>
      </fieldset>

      <div className="tpl-switch-row">
        <div className="tpl-switch-text">
          <span className="field-label">Keep data in a volume</span>
          <span className="field-description">
            {t.kind === "stack"
              ? `Its data stays in ${volumes.join(" and ")} until you remove it with its data.`
              : t.volumes.length === 0
                ? `${t.name} keeps nothing worth saving.`
                : form.keepData
                  ? `In ${volumes.join(" and ")}, which ${volumes.length === 1 ? "stays" : "stay"} if the container is removed.`
                  : "Its data goes when the container is removed."}
          </span>
        </div>
        {t.kind === "container" && t.volumes.length > 0 && <SwitchControl label="Keep data in a volume" isSelected={form.keepData} onChange={(keepData) => set({ keepData })} />}
      </div>

      {t.values.length > 0 && (
        <fieldset className="run-section">
          <legend className="field-label">Credentials</legend>
          {t.values.some((v) => v.kind !== "input") && (
            <dl className="tpl-plan-values">
              {t.values
                .filter((v) => v.kind !== "input")
                .map((v) => (
                  <div key={v.id} className="tpl-value">
                    <dt>{v.label}</dt>
                    <dd>{v.kind === "fixed" && v.value != null ? <code className="mono">{v.value}</code> : <span className="subtle">Made when it launches</span>}</dd>
                  </div>
                ))}
            </dl>
          )}
          {t.values
            .filter((v) => v.kind === "input")
            .map((v) => (
              <TextField
                key={v.id}
                className="field tpl-plan-input"
                value={form.inputs[v.id] ?? ""}
                onChange={(text) => set({ inputs: { ...form.inputs, [v.id]: text } })}
                type={v.secret ? "password" : "text"}
                isInvalid={!!show(problems.inputs[v.id], false)}
              >
                <Label className="field-label">{v.label}</Label>
                <Input className="input mono" placeholder={v.input?.placeholder} spellCheck={false} autoComplete="off" />
                <Text slot="description" className="field-description">
                  {v.input?.help}{" "}
                  {v.input?.link && (
                    <a className="link" href={v.input.link} onClick={(e) => (e.preventDefault(), void openUrl(v.input!.link!))}>
                      Get one
                    </a>
                  )}
                </Text>
                {show(problems.inputs[v.id], false) && (
                  <Text slot="errorMessage" className="field-error">
                    {problems.inputs[v.id]}
                  </Text>
                )}
              </TextField>
            ))}
          {t.values.some((v) => v.secret) && <Text className="field-description">Quayside keeps the passwords in {credentialStore}, never in a file, and shows them only when you ask.</Text>}
        </fieldset>
      )}

      <div className="tpl-switch-row">
        <div className="tpl-switch-text">
          <span className="field-label">Reachable from other devices</span>
          <span className="field-description">
            {form.expose ? (
              <span className="tpl-warn">
                <Globe size={14} aria-hidden="true" />
                {t.auth
                  ? "Anyone on your network can reach its ports, and its passwords are all that keeps them out."
                  : `Anyone on your network can reach its ports, and ${t.name} doesn't ask for a password.`}
              </span>
            ) : (
              <span className="tpl-safe">
                <Lock size={14} aria-hidden="true" />
                Only this computer can connect, on 127.0.0.1.
              </span>
            )}
          </span>
        </div>
        <SwitchControl label="Reachable from other devices" isSelected={form.expose} onChange={(expose) => set({ expose })} />
      </div>

      {t.memory && (
        <p className="tpl-note">
          <Info size={14} aria-hidden="true" /> Give {engineNames[engine]} at least {t.memory} of memory for {t.name}.
        </p>
      )}

      {t.licenses.length > 0 && (
        <div className={t.accept ? "tpl-licenses" : undefined}>
          {t.accept ? (
            <>
              <Checkbox className="checkbox" isSelected={form.accept} onChange={(accept) => set({ accept })}>
                {({ isSelected }) => (
                  <>
                    <span className="checkbox-box" aria-hidden="true">
                      {isSelected && <Check size={12} strokeWidth={3} />}
                    </span>
                    I accept the {t.licenses.map((l) => l.name).join(" and ")}
                  </>
                )}
              </Checkbox>
              <p className="field-description">
                Read{" "}
                {t.licenses.map((l, i) => (
                  <span key={l.url}>
                    {i > 0 && " and "}
                    <a className="link" href={l.url} onClick={(e) => (e.preventDefault(), void openUrl(l.url))}>
                      the {l.name}
                    </a>
                  </span>
                ))}
                .{p.acceptedMs != null && ` You accepted it here on ${formatDateTime(Math.round(p.acceptedMs / 1000))}.`} Quayside sets the image's acceptance only after you tick this, and Launch waits until you do.
              </p>
              {show(problems.license, false) && <p className="field-error">{problems.license}</p>}
            </>
          ) : (
            <p className="field-description">
              {t.licenses.length === 1 ? "License: " : "Licenses: "}
              {t.licenses.map((l, i) => (
                <span key={l.url}>
                  {i > 0 && ", "}
                  <a className="link" href={l.url} onClick={(e) => (e.preventDefault(), void openUrl(l.url))}>
                    {l.name}
                  </a>
                </span>
              ))}
            </p>
          )}
        </div>
      )}

      <div className="dialog-actions">
        <Button onPress={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" icon={Play} isDisabled={(t.accept && !form.accept) || (submitted && problems.any)}>
          Launch
        </Button>
      </div>
    </form>
  );
}

function LaunchProgress({ template: t, flight, engine, onRetry, onClose }: { template: Template; flight: NonNullable<ReturnType<typeof useFlight>>; engine: ReturnType<typeof useActiveKind>; onRetry: () => void; onClose: () => void }) {
  const { cancel } = useActivity();
  const navigate = useNavigate();
  const launch = flight.launch;
  const go = (href: string) => {
    onClose();
    navigate(href);
  };
  return (
    <div className="run-form">
      <div className="tpl-dialog-head">
        <TemplateIconWell icon={t.icon} />
        <div>
          <Heading slot="title" className="dialog-title">
            {flight.status === "running" ? `Launching ${flight.name}` : flight.status === "succeeded" ? `${flight.name} is launched` : `${flight.name} didn't launch`}
          </Heading>
          <p className="muted">
            {t.name} on {engineNames[flight.engine]}
          </p>
        </div>
      </div>
      {flight.status === "succeeded" && launch && (
        <Banner
          tone={launch.ready === false ? "warn" : "ok"}
          icon={launch.ready === false ? TriangleExclamationPoint : CircleCheck}
          title={launch.ready === false ? `${launch.name} is running, but hasn't said it's ready` : `${launch.name} is ready`}
          quiet
        >
          {launch.ready === false && "Some images take longer on their first start. Its logs say how it's getting on."}
        </Banner>
      )}
      {flight.status === "failed" && flight.error && (
        <Banner tone="danger" icon={CircleX} title={flight.error.message} quiet>
          Quayside removed what it had made for {flight.name}, and kept the images it downloaded.
          {flight.error.detail && <pre className="detail-block output tpl-error-detail">{flight.error.detail}</pre>}
        </Banner>
      )}
      {flight.status === "cancelled" && (
        <Banner tone="info" icon={Info} title="Cancelled" quiet>
          Quayside removed what it had made for {flight.name}, and kept the images it downloaded.
        </Banner>
      )}
      <LaunchSteps flight={flight} />
      {flight.status === "succeeded" && launch && <ConnectionPanel launch={launch} engine={engine} />}
      <div className="dialog-actions">
        {flight.status === "running" ? (
          <>
            <Button onPress={() => flight.jobId && cancel(flight.jobId)} isDisabled={!flight.jobId}>
              Cancel
            </Button>
            <Button variant="primary" onPress={onClose}>
              Run in Background
            </Button>
          </>
        ) : flight.status === "succeeded" && launch ? (
          <>
            <Button onPress={() => go(launch.kind === "app" ? `/apps/${encodeURIComponent(launch.name)}` : `/containers/${encodeURIComponent(launch.containerId ?? launch.name)}`)}>
              {launch.kind === "app" ? "Open App" : "Open Container"}
            </Button>
            <Button variant="primary" onPress={onClose}>
              Done
            </Button>
          </>
        ) : (
          <>
            <Button onPress={onClose}>Close</Button>
            <Button variant="primary" onPress={onRetry}>
              Try Again
            </Button>
          </>
        )}
      </div>
    </div>
  );
}
