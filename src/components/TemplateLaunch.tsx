import { useQuery } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, CircleCheck, CircleX, Globe, Info, Lock, Play, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useState } from "react";
import { Checkbox, Dialog, Heading, Input, Label, Modal, ModalOverlay, Radio, RadioGroup, Text, TextField } from "react-aria-components";
import { useNavigate } from "react-router";
import { TemplateIconWell, ConnectionPanel, LaunchSteps } from "./TemplateParts";
import { Banner, Button, DialogBody, SwitchControl } from "./ui";
import { useActivity } from "../lib/activity";
import { engineNames, type EngineErrorPayload } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatBytes, formatDateTime } from "../lib/format";
import { formatList } from "../lib/lists";
import { T, useT, type Translate } from "../lib/i18n";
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
  type NewerTag,
  type Template,
} from "../lib/templates";

const planKey = (engine: string, template: string) => [engine, "templates-plan", template];

/** Starts a launch as an Activity job and returns the key its progress is followed by. */
export function useStartLaunch() {
  const t = useT();
  const { runTask } = useActivity();
  const engine = useActiveKind();
  return (template: Template, request: LaunchRequest): string => {
    const key = crypto.randomUUID();
    flightStore.start({ key, engine, template: template.id, name: request.name });
    runTask(
      engine,
      t("templateLaunch.job.title", "Launch {{name}}", { name: request.name }),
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
        title: t("templateLaunch.job.done", "Launched {{name}}", { name: request.name }),
        action: { label: t("templateLaunch.job.showConnection", "Show Connection"), href: `/templates?launch=${encodeURIComponent(request.name)}` },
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
  /** The tested tag, or the newer one a check found. */
  version: "tested" | "newer";
}

function initialForm(tpl: Template, plan: LaunchPlan): Form {
  return {
    name: plan.name,
    ports: Object.fromEntries(plan.ports.map((p) => [p.id, String(p.host)])),
    keepData: tpl.volumes.length > 0,
    expose: false,
    accept: plan.acceptedMs != null,
    inputs: Object.fromEntries(tpl.values.filter((v) => v.kind === "input").map((v) => [v.id, ""])),
    version: "tested",
  };
}

function formProblems(tpl: Template, plan: LaunchPlan, form: Form, t: Translate) {
  const ports: Record<string, string | null> = {};
  for (const p of tpl.ports) {
    const others = tpl.ports.filter((x) => x.id !== p.id && (form.ports[x.id] ?? "").trim()).map((x) => Number(form.ports[x.id]));
    ports[p.id] = portProblem(form.ports[p.id] ?? "", others);
  }
  const inputs: Record<string, string | null> = {};
  for (const v of tpl.values.filter((v) => v.kind === "input")) {
    const typed = (form.inputs[v.id] ?? "").trim();
    inputs[v.id] = !typed ? t("templateLaunch.input.empty", "Enter the {{label}}.", { label: v.label.toLowerCase() }) : /\s/.test(typed) ? t("templateLaunch.input.spaces", "The {{label}} can't have spaces.", { label: v.label.toLowerCase() }) : null;
  }
  const name = takenProblem(tpl, plan, form.name.trim());
  const license = tpl.accept && !form.accept ? t("templateLaunch.license.required", "Accept the license to launch it.") : null;
  const any = !!name || !!license || Object.values(ports).some(Boolean) || Object.values(inputs).some(Boolean);
  return { name, ports, inputs, license, any };
}

/** Says what launching does, asks for a name, and starts it. Then shows how it goes and how to connect. */
export function LaunchDialog({
  template: tpl,
  newer,
  flightKey,
  onFlight,
  onClose,
}: {
  template: Template;
  /** A newer tag of its image than the tested one, which the form offers. */
  newer?: NewerTag;
  flightKey: string | null;
  onFlight: (key: string) => void;
  onClose: () => void;
}) {
  const t = useT();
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
        <Dialog className="dialog tpl-dialog" aria-label={t("templateLaunch.dialog.title", "Launch {{name}}", { name: tpl.name })}>
          {flight ? (
            <LaunchProgress template={tpl} flight={flight} engine={engine} onRetry={() => onFlight("")} onClose={onClose} />
          ) : (
            <LaunchForm template={tpl} newer={newer} form={form} setForm={setForm} onStarted={onFlight} onClose={onClose} />
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** The tested tag or the newer one a check found. A new major version says what it can change. */
function VersionPicker({ template: tpl, newer, value, onChange }: { template: Template; newer: NewerTag; value: Form["version"]; onChange: (v: Form["version"]) => void }) {
  const t = useT();
  return (
    <RadioGroup className="choice-list tpl-versions" value={value} onChange={(v) => onChange(v as Form["version"])} aria-labelledby="tpl-version-label">
      <span id="tpl-version-label" className="field-label">
        {t("templateLaunch.version.label", "Version")}
      </span>
      <Radio value="tested" className="choice">
        <span className="choice-mark" aria-hidden="true" />
        <span className="choice-text">
          <span className="choice-title mono" translate="no">
            {newer.current}
          </span>
          <span className="subtle">{t("templateLaunch.version.tested", "The version Quayside tested with this template.")}</span>
        </span>
      </Radio>
      <Radio value="newer" className="choice">
        <span className="choice-mark" aria-hidden="true" />
        <span className="choice-text">
          <span className="choice-title mono" translate="no">
            {newer.newer}
          </span>
          <span className="subtle">
            {newer.major
              ? t("templateLaunch.version.newerMajor", "A newer major version, which Quayside hasn't tested with this template.")
              : t("templateLaunch.version.newer", "A newer version, which Quayside hasn't tested with this template.")}
          </span>
          {newer.major && (
            <span className="choice-why">
              <TriangleExclamationPoint size={14} aria-hidden="true" />
              {t("templateLaunch.version.majorWarning", "A new major version can change the ports, settings or data {{name}} expects. Quayside tested {{tested}}.", {
                name: tpl.name,
                tested: newer.current,
              })}
            </span>
          )}
        </span>
      </Radio>
    </RadioGroup>
  );
}

function LaunchForm({
  template: tpl,
  newer,
  form,
  setForm,
  onStarted,
  onClose,
}: {
  template: Template;
  newer?: NewerTag;
  form: Form | null;
  setForm: (form: Form) => void;
  onStarted: (key: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const engine = useActiveKind();
  const start = useStartLaunch();
  const plan = useQuery({ queryKey: planKey(engine, tpl.id), queryFn: () => templatesApi.plan(engine, tpl.id), staleTime: 0, gcTime: 0 });
  const [submitted, setSubmitted] = useState(false);
  useEffect(() => {
    if (plan.data && !form) setForm(initialForm(tpl, plan.data));
  }, [plan.data, form, tpl, setForm]);

  const head = (
    <div className="dialog-header tpl-dialog-head">
      <TemplateIconWell icon={tpl.icon} />
      <div>
        <Heading slot="title" className="dialog-title">
          {t("templateLaunch.dialog.title", "Launch {{name}}", { name: tpl.name })}
        </Heading>
        <p className="muted">{tpl.description}</p>
      </div>
    </div>
  );

  if (plan.isPending || (plan.data && !form)) {
    return (
      <div className="run-form">
        {head}
        <DialogBody>
        <p className="muted" role="status">
          {t("templateLaunch.plan.finding", "Finding a free name and ports on {{engine}}…", { engine: engineNames[engine] })}
        </p>
        </DialogBody>
      </div>
    );
  }
  if (plan.error || !plan.data || !form) {
    return (
      <div className="run-form">
        {head}
        <DialogBody>
        <Banner tone="danger" icon={CircleX} title={t("templateLaunch.plan.failed", "Quayside couldn't get {{name}} ready to launch", { name: tpl.name })}>
          {(plan.error as EngineErrorPayload | null)?.message ?? t("templateLaunch.plan.tryAgain", "Try again.")}
        </Banner>
        </DialogBody>
        <div className="dialog-actions">
          <Button onPress={onClose}>{t("templateLaunch.close", "Close")}</Button>
          <Button variant="primary" onPress={() => void plan.refetch()}>
            {t("templateLaunch.tryAgain", "Try Again")}
          </Button>
        </div>
      </div>
    );
  }

  const p = plan.data;
  const problems = formProblems(tpl, p, form, t);
  const set = (patch: Partial<Form>) => setForm({ ...form, ...patch });
  const volumes = volumeNames(tpl, form.name.trim() || p.name);
  const downloading = p.downloads.length > 0;
  const useNewer = !!newer && form.version === "newer";
  const submit = () => {
    setSubmitted(true);
    if (problems.any) return;
    const request: LaunchRequest = {
      template: tpl.id,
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
      ...(useNewer ? { tag: newer.newer } : {}),
    };
    onStarted(start(tpl, request));
  };
  const show = (problem: string | null, typed: boolean) => (submitted || typed ? problem : null);
  const licenseLinks = tpl.licenses.map((l) => (
    <a key={l.url} className="link" href={l.url} onClick={(e) => (e.preventDefault(), void openUrl(l.url))}>
      {t("templateLaunch.license.link", "the {{name}}", { name: l.name })}
    </a>
  ));
  const licenses = licenseLinks.length ? licenseLinks.reduce((a, b) => <T id="templateLaunch.and" message="{{a}} and {{b}}" values={{ a, b }} />) : null;

  return (
    <form
      className="run-form"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      {head}
      <DialogBody>
      <p className="tpl-facts">
        <span>{t("templateLaunch.facts.engine", "On {{engine}}", { engine: engineNames[engine] })}</span>
        <span className="mono" translate="no">
          {useNewer ? newer.image : tpl.images.join(", ")}
        </span>
        <span>
          {useNewer
            ? t("templateLaunch.facts.downloadNewer", "Downloads it unless {{engine}} has it", { engine: engineNames[engine] })
            : downloading
              ? tpl.size
                ? t("templateLaunch.facts.downloadSize", "Downloads about {{size}}", { size: formatBytes(tpl.size) })
                : t("templateLaunch.facts.download", "Downloads its images")
              : t("templateLaunch.facts.downloaded", "Its images are already here")}
        </span>
      </p>
      {newer && <VersionPicker template={tpl} newer={newer} value={form.version} onChange={(version) => set({ version })} />}
      <TextField className="field" value={form.name} onChange={(name) => set({ name })} name="template-name" autoFocus isInvalid={!!show(problems.name, form.name !== p.name)}>
        <Label className="field-label">{t("templateLaunch.name.label", "Name")}</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {tpl.kind === "stack" ? t("templateLaunch.name.hintStack", "The app's name, and the start of its containers' and volumes' names.") : t("templateLaunch.name.hintContainer", "The container's name.")}
        </Text>
        {show(problems.name, form.name !== p.name) && (
          <Text slot="errorMessage" className="field-error">
            {problems.name}
          </Text>
        )}
      </TextField>

      <fieldset className="run-section">
        <legend className="field-label">{t("templateLaunch.ports.label", "Ports")}</legend>
        <div className="tpl-ports-form">
          {tpl.ports.map((port) => {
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
                  aria-label={t("templateLaunch.ports.hostLabel", "{{label}} port on this computer", { label: port.label })}
                  aria-describedby={problem ? errorId : undefined}
                >
                  <Input className="input mono num" inputMode="numeric" placeholder={t("templateLaunch.ports.anyFree", "Any free")} spellCheck={false} autoComplete="off" />
                </TextField>
                <span className="tpl-port-to">
                  <span aria-hidden="true">→ </span>
                  <span className="visually-hidden">{t("templateLaunch.ports.toContainerPort", "to container port")} </span>
                  {port.container != null ? `${port.container}/${port.protocol}` : t("templateLaunch.ports.samePort", "the same port inside")} <span className="subtle">{port.label}</span>
                  {planned && planned.host !== port.preferred && <span className="subtle"> · {t("templateLaunch.ports.inUse", "{{port}} is in use", { port: String(port.preferred) })}</span>}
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
          <span className="field-label">{t("templateLaunch.keepData.label", "Keep data in a volume")}</span>
          <span className="field-description">
            {tpl.kind === "stack"
              ? t("templateLaunch.keepData.stack", "Its data stays in {{volumes}} until you remove it with its data.", { volumes: formatList(volumes) })
              : tpl.volumes.length === 0
                ? t("templateLaunch.keepData.nothing", "{{name}} keeps nothing worth saving.", { name: tpl.name })
                : form.keepData
                  ? t("templateLaunch.keepData.kept", { one: "In {{volumes}}, which stays if the container is removed.", other: "In {{volumes}}, which stay if the container is removed." }, { count: volumes.length, volumes: formatList(volumes) })
                  : t("templateLaunch.keepData.gone", "Its data goes when the container is removed.")}
          </span>
        </div>
        {tpl.kind === "container" && tpl.volumes.length > 0 && <SwitchControl label={t("templateLaunch.keepData.label", "Keep data in a volume")} isSelected={form.keepData} onChange={(keepData) => set({ keepData })} />}
      </div>

      {tpl.values.length > 0 && (
        <fieldset className="run-section">
          <legend className="field-label">{t("templateLaunch.credentials.label", "Credentials")}</legend>
          {tpl.values.some((v) => v.kind !== "input") && (
            <dl className="tpl-plan-values">
              {tpl.values
                .filter((v) => v.kind !== "input")
                .map((v) => (
                  <div key={v.id} className="tpl-value">
                    <dt>{v.label}</dt>
                    <dd>{v.kind === "fixed" && v.value != null ? <code className="mono">{v.value}</code> : <span className="subtle">{t("templateLaunch.credentials.generated", "Made when it launches")}</span>}</dd>
                  </div>
                ))}
            </dl>
          )}
          {tpl.values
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
                      {t("templateLaunch.credentials.getOne", "Get one")}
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
          {tpl.values.some((v) => v.secret) && <Text className="field-description">{t("templateLaunch.credentials.store", "Quayside keeps the passwords in {{store}}, never in a file, and shows them only when you ask.", { store: credentialStore })}</Text>}
        </fieldset>
      )}

      <div className="tpl-switch-row">
        <div className="tpl-switch-text">
          <span className="field-label">{t("templateLaunch.expose.label", "Reachable from other devices")}</span>
          <span className="field-description">
            {form.expose ? (
              <span className="tpl-warn">
                <Globe size={14} aria-hidden="true" />
                {tpl.auth
                  ? t("templateLaunch.expose.auth", "Anyone on your network can reach its ports, and its passwords are all that keeps them out.")
                  : t("templateLaunch.expose.open", "Anyone on your network can reach its ports, and {{name}} doesn't ask for a password.", { name: tpl.name })}
              </span>
            ) : (
              <span className="tpl-safe">
                <Lock size={14} aria-hidden="true" />
                {t("templateLaunch.expose.local", "Only this computer can connect, on 127.0.0.1.")}
              </span>
            )}
          </span>
        </div>
        <SwitchControl label={t("templateLaunch.expose.label", "Reachable from other devices")} isSelected={form.expose} onChange={(expose) => set({ expose })} />
      </div>

      {tpl.memory && (
        <p className="tpl-note">
          <Info size={14} aria-hidden="true" /> {t("templateLaunch.memory", "Give {{engine}} at least {{memory}} of memory for {{name}}.", { engine: engineNames[engine], memory: tpl.memory, name: tpl.name })}
        </p>
      )}

      {tpl.licenses.length > 0 && (
        <div className={tpl.accept ? "tpl-licenses" : undefined}>
          {tpl.accept ? (
            <>
              <Checkbox className="checkbox" isSelected={form.accept} onChange={(accept) => set({ accept })}>
                {({ isSelected }) => (
                  <>
                    <span className="checkbox-box" aria-hidden="true">
                      {isSelected && <Check size={12} strokeWidth={3} />}
                    </span>
                    {t("templateLaunch.license.accept", "I accept the {{licenses}}", { licenses: formatList(tpl.licenses.map((l) => l.name)) })}
                  </>
                )}
              </Checkbox>
              <p className="field-description">
                {p.acceptedMs != null ? (
                  <T
                    id="templateLaunch.license.readAccepted"
                    message="Read {{licenses}}. You accepted it here on {{date}}. Quayside sets the image's acceptance only after you tick this, and Launch waits until you do."
                    values={{ licenses, date: formatDateTime(Math.round(p.acceptedMs / 1000)) }}
                  />
                ) : (
                  <T id="templateLaunch.license.read" message="Read {{licenses}}. Quayside sets the image's acceptance only after you tick this, and Launch waits until you do." values={{ licenses }} />
                )}
              </p>
              {show(problems.license, false) && <p className="field-error">{problems.license}</p>}
            </>
          ) : (
            <p className="field-description">
              {t("templateLaunch.license.list", { one: "License:", other: "Licenses:" }, { count: tpl.licenses.length })}{" "}
              {tpl.licenses.map((l, i) => (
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

      </DialogBody>
      <div className="dialog-actions">
        <Button onPress={onClose}>{t("templateLaunch.cancel", "Cancel")}</Button>
        <Button type="submit" variant="primary" icon={Play} isDisabled={(tpl.accept && !form.accept) || (submitted && problems.any)}>
          {t("templateLaunch.launch", "Launch")}
        </Button>
      </div>
    </form>
  );
}

function LaunchProgress({ template: tpl, flight, engine, onRetry, onClose }: { template: Template; flight: NonNullable<ReturnType<typeof useFlight>>; engine: ReturnType<typeof useActiveKind>; onRetry: () => void; onClose: () => void }) {
  const t = useT();
  const { cancel } = useActivity();
  const navigate = useNavigate();
  const launch = flight.launch;
  const go = (href: string) => {
    onClose();
    navigate(href);
  };
  return (
    <div className="run-form">
      <div className="dialog-header tpl-dialog-head">
        <TemplateIconWell icon={tpl.icon} />
        <div>
          <Heading slot="title" className="dialog-title">
            {flight.status === "running" ? t("templateLaunch.progress.launching", "Launching {{name}}", { name: flight.name }) : flight.status === "succeeded" ? t("templateLaunch.progress.launched", "{{name}} is launched", { name: flight.name }) : t("templateLaunch.progress.failed", "{{name}} didn't launch", { name: flight.name })}
          </Heading>
          <p className="muted">
            {t("templateLaunch.progress.where", "{{template}} on {{engine}}", { template: tpl.name, engine: engineNames[flight.engine] })}
          </p>
        </div>
      </div>
      <DialogBody>
      {flight.status === "succeeded" && launch && (
        <Banner
          tone={launch.ready === false ? "warn" : "ok"}
          icon={launch.ready === false ? TriangleExclamationPoint : CircleCheck}
          title={launch.ready === false ? t("templateLaunch.progress.notReady", "{{name}} is running, but hasn't said it's ready", { name: launch.name }) : t("templateLaunch.progress.ready", "{{name}} is ready", { name: launch.name })}
          quiet
        >
          {launch.ready === false && t("templateLaunch.progress.slowStart", "Some images take longer on their first start. Its logs say how it's getting on.")}
        </Banner>
      )}
      {flight.status === "failed" && flight.error && (
        <Banner tone="danger" icon={CircleX} title={flight.error.message} quiet>
          {t("templateLaunch.progress.cleanedUp", "Quayside removed what it had made for {{name}}, and kept the images it downloaded.", { name: flight.name })}
          {flight.error.detail && <pre className="detail-block output tpl-error-detail">{flight.error.detail}</pre>}
        </Banner>
      )}
      {flight.status === "cancelled" && (
        <Banner tone="info" icon={Info} title={t("templateLaunch.progress.cancelled", "Cancelled")} quiet>
          {t("templateLaunch.progress.cleanedUp", "Quayside removed what it had made for {{name}}, and kept the images it downloaded.", { name: flight.name })}
        </Banner>
      )}
      <LaunchSteps flight={flight} />
      {flight.status === "succeeded" && launch && <ConnectionPanel launch={launch} engine={engine} />}
      </DialogBody>
      <div className="dialog-actions">
        {flight.status === "running" ? (
          <>
            <Button onPress={() => flight.jobId && cancel(flight.jobId)} isDisabled={!flight.jobId}>
              {t("templateLaunch.cancel", "Cancel")}
            </Button>
            <Button variant="primary" onPress={onClose}>
              {t("templateLaunch.background", "Run in Background")}
            </Button>
          </>
        ) : flight.status === "succeeded" && launch ? (
          <>
            <Button onPress={() => go(launch.kind === "app" ? `/apps/${encodeURIComponent(launch.name)}` : `/containers/${encodeURIComponent(launch.containerId ?? launch.name)}`)}>
              {launch.kind === "app" ? t("templateLaunch.openApp", "Open App") : t("templateLaunch.openContainer", "Open Container")}
            </Button>
            <Button variant="primary" onPress={onClose}>
              {t("templateLaunch.done", "Done")}
            </Button>
          </>
        ) : (
          <>
            <Button onPress={onClose}>{t("templateLaunch.close", "Close")}</Button>
            <Button variant="primary" onPress={onRetry}>
              {t("templateLaunch.tryAgain", "Try Again")}
            </Button>
          </>
        )}
      </div>
    </div>
  );
}
