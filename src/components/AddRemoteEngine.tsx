import { Channel } from "@tauri-apps/api/core";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open as openFile } from "@tauri-apps/plugin-dialog";
import { ChevronDown, CircleCheck, CircleX, Copy, Fingerprint, FolderOpen, Plug, ShieldCheck, Square, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import {
  Button as AriaButton,
  ComboBox,
  Dialog,
  FieldError,
  Heading,
  Input,
  Label,
  ListBox,
  ListBoxItem,
  Modal,
  ModalOverlay,
  Popover,
  Select,
  SelectValue,
  Text,
  TextField,
  ToggleButton,
  ToggleButtonGroup,
  type Key,
} from "react-aria-components";
import { useActivity } from "../lib/activity";
import { api, call, type EngineErrorPayload } from "../lib/api";
import { useEngine } from "../lib/engine";
import { useT, type Translate } from "../lib/i18n";
import { platform } from "../lib/platform";
import { REMOTE_KEY, useRemoteOverview, type Draft, type HostKey, type KeyFile, type RemoteKind, type RemoteOverview, type RemoteReport, type RemoteView, type SshHost } from "../lib/remoteEngines";
import {
  aliasSentence,
  connectionOf,
  defaultName,
  draftOf,
  fingerprintGroups,
  formFor,
  formProblems,
  hostKeyFile,
  typedHasParts,
  withTypedHost,
  type FormField,
  type RemoteForm,
} from "../lib/remoteForm";
import { reportMarkdown } from "../lib/remoteReport";
import { StepRow } from "./NetDiag";
import { Snippet } from "./Snippet";
import { Banner, Button, DialogBody } from "./ui";

/** The dialog's calls, which load with it rather than at startup. */
const dialogApi = {
  hosts: () => call<SshHost[]>("remote_ssh_hosts"),
  keys: (path?: string) => call<KeyFile[]>("remote_ssh_keys", { path: path ?? null }),
  test: (draft: Draft, jobId: string, onReport: (report: RemoteReport) => void) => {
    const channel = new Channel<RemoteReport>();
    channel.onmessage = onReport;
    return call<RemoteReport>("remote_engine_test", { draft, jobId, onReport: channel });
  },
  trust: (draft: Draft, fingerprint: string) => call<HostKey>("remote_engine_trust", { draft, fingerprint }),
  add: (draft: Draft, options: { id?: string | null; socket?: string | null; useNow: boolean }) =>
    call<RemoteOverview>("remote_engine_add", { draft, id: options.id ?? null, socket: options.socket ?? null, useNow: options.useNow }),
};

// i18n-ignore-start: product names, the same in every language.
const KINDS: { id: RemoteKind; label: string }[] = [
  { id: "docker", label: "Docker Engine" },
  { id: "podman", label: "Podman" },
];
// i18n-ignore-end

const kindAbout = (t: Translate): Record<RemoteKind, string> => ({
  docker: t("addRemoteEngine.kind.dockerAbout", "Quayside drives it with this computer's docker CLI over SSH, and makes a Docker context so your terminal can use it too."),
  podman: t("addRemoteEngine.kind.podmanAbout", "Quayside runs Podman's commands on the host over SSH, and adds a Podman connection for your terminal when this computer has Podman."),
});

const authOptions = (t: Translate): { id: RemoteForm["auth"]; label: string }[] => [
  { id: "agent", label: t("addRemoteEngine.auth.agent", "SSH agent") },
  { id: "key", label: t("addRemoteEngine.auth.key", "Key file") },
];

const verdictLook = (t: Translate) =>
  ({
    pass: { tone: "ok", icon: CircleCheck, word: t("addRemoteEngine.verdict.pass", "Ready") },
    warn: { tone: "warn", icon: TriangleExclamationPoint, word: t("addRemoteEngine.verdict.warn", "Works, with a warning") },
    fail: { tone: "danger", icon: CircleX, word: t("addRemoteEngine.verdict.fail", "Can't connect") },
    skipped: { tone: "info", icon: Square, word: t("addRemoteEngine.verdict.skipped", "Stopped") },
  }) as const;

const noClientHelp = (t: Translate) =>
  platform === "windows"
    ? t("addRemoteEngine.noClient.windows", "Turn on OpenSSH Client in Settings > System > Optional features, then open this dialog again.")
    : t("addRemoteEngine.noClient.install", "Install the OpenSSH client with your package manager, then open this dialog again.");

function Field({
  label,
  value,
  onChange,
  problem,
  description,
  placeholder,
  name,
  mono = true,
  autoFocus,
  inputRef,
  onBlur,
  autoComplete = "off",
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  problem?: string;
  description?: ReactNode;
  placeholder?: string;
  name: string;
  mono?: boolean;
  autoFocus?: boolean;
  inputRef?: RefObject<HTMLInputElement | null>;
  onBlur?: () => void;
  /** What the field holds, for autofill and assistive technology (WCAG 1.3.5); off for anything without a purpose of its own. */
  autoComplete?: string;
}) {
  return (
    <TextField className="field" value={value} onChange={onChange} isInvalid={!!problem} validationBehavior="aria" autoFocus={autoFocus} name={name} onBlur={onBlur}>
      <Label className="field-label">{label}</Label>
      <Input ref={inputRef} className={mono ? "input mono" : "input"} placeholder={placeholder} spellCheck={false} autoComplete={autoComplete} />
      {description && !problem && (
        <Text slot="description" className="field-description">
          {description}
        </Text>
      )}
      <FieldError className="field-error">{problem}</FieldError>
    </TextField>
  );
}

/** One-of-two choices, described by the text under them. */
function Choice<T extends string>({ label, value, options, onChange, isDisabled, describedBy }: { label: string; value: T; options: { id: T; label: string }[]; onChange: (v: T) => void; isDisabled?: boolean; describedBy: string }) {
  return (
    <ToggleButtonGroup
      className="segmented"
      aria-label={label}
      aria-describedby={describedBy}
      selectionMode="single"
      disallowEmptySelection
      isDisabled={isDisabled}
      selectedKeys={[value]}
      onSelectionChange={(keys) => {
        const next = [...keys][0];
        if (next) onChange(String(next) as T);
      }}
    >
      {options.map((o) => (
        <ToggleButton key={o.id} id={o.id} className="segment">
          {o.label}
        </ToggleButton>
      ))}
    </ToggleButtonGroup>
  );
}

/** A key in the picker: its file, then its type and fingerprint, or why it won't sign in. */
function keyHint(t: Translate, key: KeyFile): string {
  if (key.problem) return key.problem;
  const parts = [key.key ? `${key.key.keyType} ${key.key.fingerprint}` : null, key.encrypted ? t("addRemoteEngine.key.passphrase", "has a passphrase") : null, key.comment].filter(Boolean);
  return parts.join(" · ");
}

/** The host key someone compares before Quayside trusts it, grouped so it reads in blocks. */
function HostKeyCheck({ report, onTrust, trusting, error }: { report: RemoteReport; onTrust: () => void; trusting: boolean; error: string | null }) {
  const t = useT();
  const offered = report.hostKey!;
  const titleId = useId();
  const groups = fingerprintGroups(offered.fingerprint);
  return (
    <div className="remote-hostkey" role="group" aria-labelledby={titleId}>
      <p id={titleId} className="remote-hostkey-title">
        <Fingerprint size={16} aria-hidden="true" />
        {t("addRemoteEngine.hostKey.title", "{{host}} offered a host key nothing on this computer trusts yet", { host: offered.host })}
      </p>
      <p className="remote-fingerprint" translate="no">
        <span className="remote-fingerprint-type">{offered.keyType}</span>
        <span className="visually-hidden">{offered.fingerprint}</span>
        <span className="remote-fingerprint-groups mono" aria-hidden="true">
          {groups.map((g, i) => (
            <span key={i} className="code-group">
              {g}
            </span>
          ))}
        </span>
      </p>
      <p className="remote-hostkey-text">{t("addRemoteEngine.hostKey.compare", "Compare it with the fingerprint the host itself shows. On {{host}}, run:", { host: offered.host })}</p>
      {/* i18n-ignore: a command, typed as it is. */}
      <Snippet text={`ssh-keygen -lf ${hostKeyFile(offered.keyType)}`} label={t("addRemoteEngine.copyCommand", "Copy command")} lang="shellscript" />
      <p className="remote-hostkey-text">{t("addRemoteEngine.hostKey.trustHint", "Trust it only if they match. Quayside records it in its own known_hosts file; your ~/.ssh stays as it is.")}</p>
      {error && <p className="field-error">{error}</p>}
      <div className="remote-hostkey-actions">
        <Button variant="primary" icon={ShieldCheck} isPending={trusting} onPress={onTrust}>
          {t("addRemoteEngine.hostKey.trust", "Trust and Test Again")}
        </Button>
      </div>
    </div>
  );
}

/** The streamed test: the verdict on top once there is one, then every step. */
function TestResult({ report, running, trust }: { report: RemoteReport; running: boolean; trust: ReactNode }) {
  const t = useT();
  const { notify } = useActivity();
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  useEffect(() => setToggled({}), [report.startedMs]);
  const verdict = report.verdict;
  const concluded = !!verdict;
  // The verdict lands below the form; bring it (and the buttons after it, when they fit) into view.
  const verdictRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (concluded) verdictRef.current?.scrollIntoView({ block: "start" });
  }, [concluded, report.startedMs]);
  const looks = verdictLook(t);
  const look = verdict && verdict.status in looks ? looks[verdict.status as keyof typeof looks] : null;
  const latest = [...report.steps].reverse().find((s) => s.status !== "pending" && s.status !== "running");
  const copy = () => void navigator.clipboard.writeText(reportMarkdown(report)).then(() => notify({ tone: "ok", title: t("addRemoteEngine.test.copied", "Copied the test report") }, "info"));
  return (
    <div className="trace-result">
      <p className="visually-hidden" role="status">
        {verdict
          ? t("addRemoteEngine.test.status.verdict", "{{verdict}}. {{summary}}", { verdict: look?.word ?? "", summary: verdict.summary })
          : latest
            ? t("addRemoteEngine.test.status.step", "{{step}}: {{summary}}", { step: latest.title, summary: latest.summary })
            : t("addRemoteEngine.test.running", "Testing the connection")}
      </p>
      <div ref={verdictRef} className="remote-verdict" hidden={!verdict}>
        {verdict?.next === "trust" && report.hostKey
          ? trust
          : verdict &&
            look && (
              <Banner
                tone={look.tone}
                icon={look.icon}
                title={verdict.summary}
                quiet
                actions={
                  verdict.status !== "pass" && (
                    <Button size="sm" icon={Copy} onPress={copy}>
                      {t("addRemoteEngine.test.copyReport", "Copy Report")}
                    </Button>
                  )
                }
              >
                {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
                {verdict.snippet && <Snippet text={verdict.snippet} label={t("addRemoteEngine.copyCommand", "Copy command")} />}
              </Banner>
            )}
      </div>
      <ol className="steps trace-steps" aria-label={t("addRemoteEngine.test.steps", "Testing {{target}}", { target: report.target })} aria-busy={running || undefined}>
        {report.steps.map((step, i) => {
          // A host key to check has its own panel above, so its step stays folded.
          const open = toggled[step.id] ?? ((step.status === "fail" || step.status === "warn") && verdict?.next !== "trust");
          return <StepRow key={step.id} step={step} index={i + 1} open={open} onToggle={() => setToggled((was) => ({ ...was, [step.id]: !open }))} />;
        })}
      </ol>
    </div>
  );
}

/** Add Remote Engine, and Edit for one already added: who to sign in as, then a test before it's saved. `autoTest` tests the engine being changed as the dialog opens, as Test Connection on a Portability tab asks. */
export default function AddRemoteEngineDialog({ edit, autoTest = false, onClose }: { edit: RemoteView | null; autoTest?: boolean; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const { selectRemote } = useEngine();
  const overview = useRemoteOverview().data;
  const [form, setForm] = useState<RemoteForm>(() => formFor(edit));
  const [showProblems, setShowProblems] = useState(false);
  const [report, setReport] = useState<RemoteReport | null>(null);
  const [testedFor, setTestedFor] = useState<string | null>(null);
  const [job, setJob] = useState<string | null>(null);
  const [trusting, setTrusting] = useState(false);
  const [trustError, setTrustError] = useState<string | null>(null);
  const [saving, setSaving] = useState<"save" | "use" | null>(null);
  const [error, setError] = useState<EngineErrorPayload | null>(null);
  const [pickedKeys, setPickedKeys] = useState<KeyFile[]>([]);
  const jobRef = useRef<string | null>(null);
  const refs = {
    host: useRef<HTMLInputElement>(null),
    user: useRef<HTMLInputElement>(null),
    port: useRef<HTMLInputElement>(null),
    key: useRef<HTMLButtonElement>(null),
    name: useRef<HTMLInputElement>(null),
  };
  const ids = { about: useId(), kind: useId(), host: useId(), auth: useId(), test: useId() };

  const hosts = useQuery({ queryKey: ["remote-ssh-hosts"], queryFn: dialogApi.hosts, staleTime: 60_000 });
  const keys = useQuery({ queryKey: ["remote-ssh-keys"], queryFn: () => dialogApi.keys(), staleTime: 60_000, enabled: form.auth === "key" });

  // A test running when the dialog closes stops with it.
  useEffect(() => () => void (jobRef.current && api.cancelJob(jobRef.current)), []);

  const taken = useMemo(() => (overview?.engines ?? []).filter((e) => e.id !== edit?.id).map((e) => e.name), [overview, edit]);
  const problems = formProblems(form, taken);
  const shown = showProblems ? problems : {};
  const blocked = Object.keys(problems).length > 0;
  const connection = connectionOf(form);
  const unchanged = !!edit && connection === connectionOf(formFor(edit));
  const passed = !!report?.verdict && report.verdict.next === "add" && testedFor === connection;
  const stale = !!report?.verdict && testedFor !== null && testedFor !== connection;
  const canSave = !blocked && !job && (passed || unchanged);
  const noClient = overview != null && !overview.ssh.path;
  const noDocker = overview != null && form.kind === "docker" && !overview.dockerCli;
  const alias = hosts.data?.find((h) => h.alias.toLowerCase() === form.host.trim().toLowerCase());
  // The chevron lists every host; typing lists those whose alias holds what's typed.
  const [allHosts, setAllHosts] = useState(false);
  const hostChoices = useMemo(() => {
    const typed = form.host.trim().toLowerCase();
    return allHosts || !typed ? (hosts.data ?? []) : (hosts.data ?? []).filter((h) => h.alias.toLowerCase().includes(typed));
  }, [allHosts, form.host, hosts.data]);
  const keyChoices = useMemo(() => {
    const all = [...(keys.data ?? []), ...pickedKeys];
    if (form.key && !all.some((k) => k.path === form.key)) all.push({ path: form.key, key: null, comment: null, encrypted: false, problem: null });
    return all.filter((k, i) => all.findIndex((o) => o.path === k.path) === i);
  }, [keys.data, pickedKeys, form.key]);
  const chosenKey = keyChoices.find((k) => k.path === form.key);

  const update = (patch: Partial<RemoteForm>) => setForm((f) => ({ ...f, ...patch }));

  const focusFirstProblem = () => {
    const order: FormField[] = ["host", "user", "port", "key", "name"];
    const first = order.find((f) => problems[f]);
    if (first) refs[first].current?.focus();
  };

  const test = async (restart = false) => {
    setShowProblems(true);
    if (blocked) {
      focusFirstProblem();
      return;
    }
    // The ref, not `job`: Trust and Test Again runs this from the render it was pressed in, which can
    // show a host key while the first test is still finishing. A restart stops that test.
    const running = jobRef.current;
    if (running && !restart) return;
    if (running) void api.cancelJob(running);
    const id = crypto.randomUUID();
    jobRef.current = id;
    setJob(id);
    setError(null);
    setTrustError(null);
    const testing = connection;
    setTestedFor(testing);
    try {
      const done = await dialogApi.test(draftOf(form), id, (r) => jobRef.current === id && setReport(r));
      if (jobRef.current === id) setReport(done);
      // The test kept what the host said with the engine, so the remote engines' portability
      // columns read it again.
      if (done.facts) void client.invalidateQueries({ queryKey: REMOTE_KEY });
    } catch (e) {
      if (jobRef.current !== id) return;
      const failure = e as EngineErrorPayload;
      if (failure.code === "cancelled") {
        setReport((r) => r && { ...r, steps: r.steps.map((s) => (s.status === "pending" || s.status === "running" ? { ...s, status: "skipped" } : s)), verdict: { status: "skipped", summary: t("addRemoteEngine.test.stopped", "The test was stopped."), fix: null, snippet: null, next: null } });
      } else {
        setError(failure);
      }
    } finally {
      if (jobRef.current === id) {
        jobRef.current = null;
        setJob(null);
      }
    }
  };

  // Test Connection from a Portability tab opens the engine's dialog already testing, once as it
  // opens. Started after mounting settles, so a remount (React's StrictMode does one) starts it
  // once rather than cancelling it.
  useEffect(() => {
    if (!autoTest) return;
    const start = window.setTimeout(() => void test(), 0);
    return () => window.clearTimeout(start);
  }, [autoTest]);

  const stop = () => {
    if (job) void api.cancelJob(job);
  };

  const trust = async () => {
    const offered = report?.hostKey;
    if (!offered) return;
    setTrusting(true);
    setTrustError(null);
    try {
      await dialogApi.trust(draftOf(form), offered.fingerprint);
      setTrusting(false);
      await test(true);
    } catch (e) {
      setTrustError((e as EngineErrorPayload).message);
      setTrusting(false);
    }
  };

  const save = async (useNow: boolean) => {
    if (!canSave) return;
    setSaving(useNow ? "use" : "save");
    setError(null);
    const draft = draftOf(form);
    let added: RemoteOverview;
    try {
      added = await dialogApi.add(draft, { id: edit?.id ?? null, socket: passed ? report?.socket : null, useNow: false });
      client.setQueryData(REMOTE_KEY, added);
    } catch (e) {
      setError(e as EngineErrorPayload);
      setSaving(null);
      return;
    }
    const engine = added.engines.find((e) => e.name.toLowerCase() === draft.name.toLowerCase());
    if (useNow && engine) {
      try {
        await selectRemote(engine.id);
      } catch (e) {
        const failure = e as EngineErrorPayload;
        onClose();
        notify({ tone: "danger", title: t("addRemoteEngine.done.switchFailed", "Added {{name}}, but couldn't switch to it", { name: engine.name }), description: failure.detail ?? failure.message }, "failure");
        return;
      }
    }
    onClose();
    notify(
      {
        tone: "ok",
        title: edit
          ? t("addRemoteEngine.done.saved", "Saved {{name}}", { name: draft.name })
          : useNow
            ? t("addRemoteEngine.done.using", "Using {{name}}", { name: draft.name })
            : t("addRemoteEngine.done.added", "Added {{name}}", { name: draft.name }),
      },
      "success",
    );
  };

  const chooseKey = async () => {
    const picked = await openFile({ title: t("addRemoteEngine.key.pickerTitle", "Choose your private key"), multiple: false, directory: false });
    if (typeof picked !== "string") return;
    try {
      const [key] = await dialogApi.keys(picked);
      if (key) {
        setPickedKeys((list) => [...list.filter((k) => k.path !== key.path), key]);
        update({ key: key.path });
      }
    } catch (e) {
      setError(e as EngineErrorPayload);
    }
  };

  const busy = saving !== null;
  const title = edit ? t("addRemoteEngine.title.edit", "Edit {{name}}", { name: edit.name }) : t("addRemoteEngine.title.add", "Add a Remote Engine");
  const primaryIsTest = !canSave || (!!edit && !unchanged && !passed);
  const nameValue = form.named ? form.name : form.host.trim() ? defaultName(form.host) : "";

  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && !busy && onClose()} isDismissable={!busy}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog" aria-describedby={ids.about}>
          <form
            className="run-form remote-form"
            noValidate
            onSubmit={(event) => {
              event.preventDefault();
              if (primaryIsTest) void test();
              else void save(!edit);
            }}
          >
            <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {title}
              </Heading>
              <p id={ids.about} className="muted">{t("addRemoteEngine.about", "Docker Engine or Podman on another computer, reached over SSH. Quayside signs in with your SSH agent or a key file, and never asks for a password.")}</p>
            </div>

            <DialogBody className="remote-body">
              {noClient && (
                <Banner tone="danger" icon={Plug} title={t("addRemoteEngine.noClient.title", "This computer has no SSH client")}>
                  {noClientHelp(t)}
                </Banner>
              )}
              {error && (
                <Banner tone="danger" icon={TriangleExclamationPoint} title={edit ? t("addRemoteEngine.error.notSaved", "The changes weren't saved") : t("addRemoteEngine.error.notAdded", "The engine wasn't added")}>
                  {error.detail ? `${error.message} ${error.detail}` : error.message}
                </Banner>
              )}

              <fieldset className="run-section">
                <legend className="field-label">{t("addRemoteEngine.kind.label", "Engine")}</legend>
                <Choice label={t("addRemoteEngine.kind.label", "Engine")} value={form.kind} options={KINDS} onChange={(kind) => update({ kind })} isDisabled={!!job} describedBy={ids.kind} />
                <p id={ids.kind} className="field-description">
                  {kindAbout(t)[form.kind]}
                </p>
                {noDocker && (
                  <p className="netc-issue" data-tone="warning">
                    <TriangleExclamationPoint size={14} aria-hidden="true" />
                    <span>{t("addRemoteEngine.kind.noDockerCli", "This computer has no docker CLI, and Quayside needs one for a Docker engine elsewhere. Download it in Settings > Docker API, or choose Podman.")}</span>
                  </p>
                )}
              </fieldset>

              <ComboBox
                className="field"
                allowsCustomValue
                inputValue={form.host}
                onInputChange={(host) => {
                  setAllHosts(false);
                  update({ host });
                }}
                onSelectionChange={(k) => {
                  if (k != null) update({ host: String(k) });
                }}
                onOpenChange={(open, trigger) => setAllHosts(open && trigger === "manual")}
                menuTrigger="input"
                items={hostChoices}
                isInvalid={!!shown.host}
                isDisabled={!!job}
                aria-describedby={ids.host}
                name="remote-host"
              >
                <Label className="field-label">{t("addRemoteEngine.host.label", "Host")}</Label>
                <div className="combo">
                  <Input
                    ref={refs.host}
                    className="input mono"
                    placeholder={t("addRemoteEngine.host.placeholder", "build-box or 10.0.0.12…")}
                    spellCheck={false}
                    autoComplete="off"
                    autoFocus={!edit}
                    aria-invalid={!!shown.host || undefined}
                    onPaste={(event) => {
                      const text = event.clipboardData.getData("text");
                      if (!typedHasParts(text)) return;
                      event.preventDefault();
                      setForm((f) => withTypedHost(f, text));
                    }}
                    onBlur={() => {
                      if (typedHasParts(form.host)) setForm((f) => withTypedHost(f, f.host));
                    }}
                  />
                  {!!hosts.data?.length && (
                    <AriaButton className="btn btn-icon btn-quiet btn-sm combo-toggle" aria-label={t("addRemoteEngine.host.showAll", "Show hosts from your SSH config")}>
                      <ChevronDown size={14} aria-hidden="true" />
                    </AriaButton>
                  )}
                </div>
                <p id={ids.host} className={shown.host ? "field-error" : "field-description"}>
                  {shown.host ??
                    (alias ? aliasSentence(alias) : null) ??
                    t("addRemoteEngine.host.hint", "A host from your SSH config, a host name or an address. Pasting ssh://user@host:port fills in the user and port as well.")}
                </p>
                <Popover className="popover combo-popover" placement="bottom start">
                  <ListBox className="menu">
                    {(h: NonNullable<typeof hosts.data>[number]) => (
                      <ListBoxItem id={h.alias} className="menu-item" textValue={h.alias}>
                        <span className="menu-item-label mono">{h.alias}</span>
                        <span className="menu-item-hint mono">{[h.user ? `${h.user}@` : "", h.hostName ?? "", h.port ? `:${h.port}` : ""].join("")}</span>
                      </ListBoxItem>
                    )}
                  </ListBox>
                </Popover>
              </ComboBox>

              <div className="run-section remote-pair-wrap">
                <div className="run-row remote-pair">
                  <Field
                    label={t("addRemoteEngine.user.label", "User")}
                    name="remote-user"
                    value={form.user}
                    onChange={(user) => update({ user })}
                    problem={shown.user}
                    placeholder={alias?.user ?? t("addRemoteEngine.user.placeholder", "Optional")}
                    inputRef={refs.user}
                    autoComplete="username"
                  />
                  <Field label={t("addRemoteEngine.port.label", "Port")} name="remote-port" value={form.port} onChange={(port) => update({ port })} problem={shown.port} placeholder={alias?.port ? String(alias.port) : "22"} inputRef={refs.port} />
                </div>
                {!shown.user && !shown.port && <p className="field-description">{t("addRemoteEngine.userPort.hint", "Leave them empty for what ssh would use: your SSH config's, else your user name here and port 22.")}</p>}
              </div>

              <fieldset className="run-section">
                <legend className="field-label">{t("addRemoteEngine.auth.label", "Sign in with")}</legend>
                <Choice label={t("addRemoteEngine.auth.label", "Sign in with")} value={form.auth} options={authOptions(t)} onChange={(auth) => update({ auth })} isDisabled={!!job} describedBy={ids.auth} />
                {form.auth === "agent" ? (
                  <p id={ids.auth} className="field-description">
                    {t("addRemoteEngine.auth.agentHint", "The keys your SSH agent holds, and the IdentityFile your SSH config names for this host, the way ssh signs in from a terminal.")}
                  </p>
                ) : (
                  <div className="remote-key">
                    <Select
                      className="field remote-key-select"
                      selectedKey={form.key || null}
                      onSelectionChange={(k: Key | null) => update({ key: k == null ? "" : String(k) })}
                      isInvalid={!!shown.key}
                      isDisabled={!!job}
                      placeholder={t("addRemoteEngine.key.choose", "Choose a key…")}
                      aria-describedby={ids.auth}
                    >
                      <Label className="visually-hidden">{t("addRemoteEngine.key.label", "Key file")}</Label>
                      <AriaButton ref={refs.key} className="input select-trigger">
                        <SelectValue>
                          {({ selectedText, isPlaceholder }) => (
                            <span className={isPlaceholder ? "subtle" : "truncate mono"}>{isPlaceholder ? (keys.isPending ? t("addRemoteEngine.key.reading", "Reading ~/.ssh…") : t("addRemoteEngine.key.choose", "Choose a key…")) : selectedText}</span>
                          )}
                        </SelectValue>
                        <ChevronDown size={14} aria-hidden="true" className="subtle" />
                      </AriaButton>
                      <Popover className="popover combo-popover" placement="bottom start">
                        <ListBox className="menu" items={keyChoices} renderEmptyState={() => <p className="menu-empty">{t("addRemoteEngine.key.none", "No private keys in ~/.ssh. Choose a key file.")}</p>}>
                          {(k) => (
                            <ListBoxItem id={k.path} className="menu-item" textValue={k.path} isDisabled={!!k.problem && !k.key}>
                              <span className="menu-item-label mono">{k.path}</span>
                              <span className="menu-item-hint">{keyHint(t, k)}</span>
                            </ListBoxItem>
                          )}
                        </ListBox>
                      </Popover>
                    </Select>
                    <Button icon={FolderOpen} onPress={() => void chooseKey()} isDisabled={!!job}>
                      {t("addRemoteEngine.key.browse", "Choose File…")}
                    </Button>
                    <p id={ids.auth} className={shown.key ? "field-error" : "field-description"}>
                      {shown.key ??
                        (chosenKey
                          ? chosenKey.encrypted
                            ? t("addRemoteEngine.key.encrypted", "This key has a passphrase, which Quayside never asks for. Add it to your SSH agent with ssh-add, and Quayside signs in through the agent.")
                            : keyHint(t, chosenKey) || t("addRemoteEngine.key.only", "Quayside passes this key to ssh, and only this one.")
                          : t("addRemoteEngine.key.only", "Quayside passes this key to ssh, and only this one."))}
                    </p>
                  </div>
                )}
              </fieldset>

              <Field
                label={t("addRemoteEngine.name.label", "Name")}
                name="remote-name"
                value={nameValue}
                onChange={(name) => update({ name, named: true })}
                problem={shown.name}
                // i18n-ignore: an example engine name, typed as it is.
                placeholder="build-box…"
                mono={false}
                inputRef={refs.name}
                description={t("addRemoteEngine.name.hint", "The switcher and the status bar show the engine by this name.")}
              />

              <section className="remote-test" aria-labelledby={ids.test}>
                <div className="remote-test-head">
                  <h3 id={ids.test} className="remote-test-title">
                    {t("addRemoteEngine.test.title", "Connection test")}
                  </h3>
                  {stale && <span className="subtle remote-test-stale">{t("addRemoteEngine.test.stale", "You changed the connection since this test. Test it again.")}</span>}
                </div>
                {report ? (
                  <TestResult report={report} running={!!job} trust={<HostKeyCheck report={report} onTrust={() => void trust()} trusting={trusting} error={trustError} />} />
                ) : (
                  <p className="field-description">
                    {t("addRemoteEngine.test.hint", "Quayside signs in, finds the engine and its version, reaches its API and times a round trip, then shows each step. Nothing is saved until you add the engine.")}
                  </p>
                )}
              </section>
            </DialogBody>

            <div className="dialog-actions">
              <Button onPress={onClose} isDisabled={busy}>
                {t("addRemoteEngine.actions.cancel", "Cancel")}
              </Button>
              {job ? (
                <Button key="stop" icon={Square} onPress={stop}>
                  {t("addRemoteEngine.test.stop", "Stop Test")}
                </Button>
              ) : (
                <Button
                  key="test"
                  type={primaryIsTest ? "submit" : "button"}
                  variant={primaryIsTest && report?.verdict?.next !== "trust" ? "primary" : "default"}
                  isDisabled={busy || noClient}
                  onPress={primaryIsTest ? undefined : () => void test()}
                >
                  {report ? t("addRemoteEngine.test.again", "Test Again") : t("addRemoteEngine.test.start", "Test Connection")}
                </Button>
              )}
              {edit ? (
                <Button type={primaryIsTest ? "button" : "submit"} variant={primaryIsTest ? "default" : "primary"} isDisabled={!canSave || busy} isPending={saving === "save"} onPress={primaryIsTest ? () => void save(false) : undefined}>
                  {t("addRemoteEngine.actions.save", "Save")}
                </Button>
              ) : (
                <>
                  <Button isDisabled={!canSave || busy} isPending={saving === "save"} onPress={() => void save(false)}>
                    {t("addRemoteEngine.actions.add", "Add")}
                  </Button>
                  <Button type={primaryIsTest ? "button" : "submit"} variant={primaryIsTest ? "default" : "primary"} isDisabled={!canSave || busy} isPending={saving === "use"} onPress={primaryIsTest ? () => void save(true) : undefined}>
                    {t("addRemoteEngine.actions.addAndUse", "Add and Use")}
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
