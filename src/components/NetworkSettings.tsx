import { useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  BookOpen,
  Circle,
  CircleCheck,
  CircleX,
  FilePlus2,
  KeyRound,
  LoaderCircle,
  Lock,
  LogOut,
  PlugZap,
  Save,
  ShieldCheck,
  Trash2,
  TriangleExclamationPoint,
  Undo2,
} from "lucide-react";
import { useEffect, useState } from "react";
import { Input, Label, Radio, RadioGroup, Text, TextArea, TextField } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { api, toEngineError } from "../lib/api";
import { DOCS_URL } from "../lib/docs";
import {
  expiry,
  formatFingerprint,
  INSPECTION_KEY,
  joinNames,
  missingField,
  modeLabels,
  NETWORK_KEY,
  networkApi,
  routeSentence,
  sameSettings,
  type CertificateInfo,
  type Inspection,
  type NetworkSettings,
  type NetworkStatus,
  type ProxyMode,
  type TestReport,
  type TestStepStatus,
} from "../lib/network";
import { CopyButton } from "./DetailLayout";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, ConfirmDialog, FormDialog, IconButton } from "./ui";

/** Shows a new status everywhere that reads it, and checks HTTPS inspection again under it. */
function useApply() {
  const client = useQueryClient();
  return (status: NetworkStatus) => {
    client.setQueryData(NETWORK_KEY, status);
    void client.invalidateQueries({ queryKey: INSPECTION_KEY });
  };
}

export function LockNote({ children = "Set by your organization" }: { children?: string }) {
  return (
    <span className="network-lock">
      <Lock size={14} aria-hidden="true" /> {children}
    </span>
  );
}

/** The proxy row's hint: what the chosen mode does. */
export function proxyHint(status: NetworkStatus, mode: ProxyMode): string {
  switch (mode) {
    case "system": {
      const vars = status.system.variables;
      if (vars.length) return `${joinNames(vars)} ${vars.length === 1 ? "is" : "are"} set, so Quayside follows ${vars.length === 1 ? "it" : "them"}.`;
      return `Follows ${status.system.source}${status.system.pac ? ", including automatic detection and auto-config scripts" : ". Auto-config scripts aren't supported on Linux yet"}.`;
    }
    case "manual":
      return "Enter the proxy and the addresses that skip it. Addresses on this computer always connect directly.";
    case "pac":
      return "Quayside runs the script for each address it connects to, as browsers do.";
    case "off":
      return "Quayside and the tools it runs connect directly, whatever the system or the proxy variables say.";
  }
}

const modes: ProxyMode[] = ["system", "manual", "pac", "off"];

/** The proxy mode and, for Manual and PAC Script, its fields. A mode that needs nothing typed saves at once. */
export function ProxySettings({ status, draft, onDraft }: { status: NetworkStatus; draft: NetworkSettings; onDraft: (next: NetworkSettings) => void }) {
  const apply = useApply();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const saved = status.settings;
  const locks = status.locks;
  const changed = !sameSettings(draft, saved);
  const missing = missingField(draft);

  const save = async (next: NetworkSettings) => {
    setBusy(true);
    setError(null);
    try {
      const fresh = await networkApi.save(next);
      apply(fresh);
      onDraft(fresh.settings);
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(false);
    }
  };

  const choose = (mode: ProxyMode) => {
    const next = { ...draft, mode };
    onDraft(next);
    setError(null);
    if (!missingField(next) && !(mode === "pac" && !status.system.pac)) void save(next);
  };

  const field = (key: "httpProxy" | "httpsProxy" | "pacUrl", label: string, placeholder: string, description?: string) => (
    <TextField className="field" value={draft[key]} onChange={(v) => onDraft({ ...draft, [key]: v })} isDisabled={busy} isReadOnly={locks[key]}>
      <Label className="field-label">{label}</Label>
      <Input
        className="input mono"
        placeholder={placeholder}
        spellCheck={false}
        autoComplete="off"
        onKeyDown={(e) => e.key === "Enter" && changed && !missing && void save(draft)}
      />
      {(description || locks[key]) && (
        <Text slot="description" className="field-description">
          {locks[key] ? <LockNote /> : description}
        </Text>
      )}
    </TextField>
  );

  return (
    <div className="network-proxy">
      <div className="network-mode">
        <RadioGroup className="segmented choice" aria-label="Proxy" value={draft.mode} onChange={(v) => choose(v as ProxyMode)} orientation="horizontal" isDisabled={locks.mode || busy}>
          {modes.map((m) => (
            <Radio key={m} value={m} className="segment" isDisabled={m === "pac" && !status.system.pac}>
              {modeLabels[m]}
            </Radio>
          ))}
        </RadioGroup>
        {locks.mode && <LockNote />}
      </div>
      {!status.system.pac && <p className="setting-hint">{status.system.pacReason}</p>}
      {draft.mode === "manual" && (
        <div className="network-fields">
          {field("httpProxy", "HTTP proxy", "http://proxy.contoso.com:8080")}
          {field("httpsProxy", "HTTPS proxy", "Same as HTTP", "For https:// addresses. Most proxies use one address for both.")}
          <TextField className="field network-bypass" value={draft.bypass} onChange={(bypass) => onDraft({ ...draft, bypass })} isDisabled={busy} isReadOnly={locks.bypass}>
            <Label className="field-label">Skip the proxy for</Label>
            <TextArea className="input mono network-textarea" rows={2} placeholder=".contoso.com, 10.0.0.0/8, <local>" spellCheck={false} />
            <Text slot="description" className="field-description">
              {locks.bypass ? <LockNote /> : "Hosts, domains such as .contoso.com, addresses and networks, separated by commas. <local> covers names without a dot."}
            </Text>
          </TextField>
        </div>
      )}
      {draft.mode === "pac" && status.system.pac && <div className="network-fields">{field("pacUrl", "Script address", "http://wpad.contoso.com/wpad.dat")}</div>}
      {(draft.mode === "manual" || draft.mode === "pac") && changed && (
        <div className="network-actions">
          <Button size="sm" variant="primary" icon={Save} isDisabled={!!missing || busy} onPress={() => void save(draft)}>
            Save Proxy
          </Button>
          <Button size="sm" variant="quiet" icon={Undo2} isDisabled={busy} onPress={() => onDraft(saved)}>
            Undo Changes
          </Button>
          {missing ? <span className="setting-hint">{missing}</span> : <span className="setting-hint">Not saved yet. Test them first if you like.</span>}
        </div>
      )}
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

/** How the usual addresses connect now, and anything that went wrong finding out. */
export function RouteLine({ status }: { status: NetworkStatus }) {
  return (
    <>
      <span className="setting-hint network-routes" aria-live="polite">
        {routeSentence(status.routes)}
      </span>
      {status.notes.map((n) => (
        <span key={n.text} className="setting-hint network-note">
          <TriangleExclamationPoint size={14} aria-hidden="true" /> {n.text}
        </span>
      ))}
    </>
  );
}

/** A user name and password for proxies that ask for one (Basic), kept in the credential store. */
export function SignInDialog({ isOpen, onOpenChange, username }: { isOpen: boolean; onOpenChange: (open: boolean) => void; username: string }) {
  const apply = useApply();
  const [user, setUser] = useState(username);
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (isOpen) {
      setUser(username);
      setPassword("");
      setError(null);
    }
  }, [isOpen, username]);
  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={onOpenChange}
      title="Proxy Sign-In"
      submitLabel="Save"
      isPending={busy}
      onSubmit={async () => {
        setBusy(true);
        setError(null);
        try {
          apply(await networkApi.signIn(user, password));
          return true;
        } catch (e) {
          setError(toEngineError(e).message);
          return false;
        } finally {
          setBusy(false);
        }
      }}
    >
      <p className="muted">For proxies that ask for a user name and password. The password goes to the credential store, never to Quayside's settings file.</p>
      <TextField className="field" value={user} onChange={setUser} isRequired autoFocus>
        <Label className="field-label">User name</Label>
        <Input className="input" autoComplete="username" spellCheck={false} />
      </TextField>
      <TextField className="field" value={password} onChange={setPassword} isRequired type="password">
        <Label className="field-label">Password</Label>
        <Input className="input" autoComplete="current-password" />
      </TextField>
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
    </FormDialog>
  );
}

export function SignInControls({ status, onSignIn }: { status: NetworkStatus; onSignIn: () => void }) {
  const apply = useApply();
  const { notify } = useActivity();
  if (!status.signedIn) {
    return (
      <Button size="sm" icon={KeyRound} isDisabled={!status.credentialStore} onPress={onSignIn}>
        Sign In to Proxy…
      </Button>
    );
  }
  const signOut = () =>
    void networkApi
      .signOut()
      .then(apply)
      .catch((e) => notify({ tone: "danger", title: "Couldn't sign out of the proxy", description: toEngineError(e).message }, "failure"));
  return (
    <div className="network-actions">
      <Button size="sm" icon={KeyRound} onPress={onSignIn}>
        Change Sign-In…
      </Button>
      <Button size="sm" variant="quiet" icon={LogOut} onPress={signOut}>
        Sign Out of Proxy
      </Button>
    </div>
  );
}

const stepLamp: Record<TestStepStatus, LampSpec> = {
  pending: { tone: "idle", label: "Waiting", icon: Circle },
  running: { tone: "info", label: "Running", icon: LoaderCircle, spin: true },
  pass: { tone: "ok", label: "Passed", icon: CircleCheck },
  warn: { tone: "warn", label: "Warning", icon: TriangleExclamationPoint },
  fail: { tone: "danger", label: "Failed", icon: CircleX },
};

const verdictLook = {
  pass: { tone: "ok", icon: CircleCheck, word: "Connected" },
  warn: { tone: "warn", icon: TriangleExclamationPoint, word: "Connected, with a warning" },
  fail: { tone: "danger", icon: CircleX, word: "Couldn't connect" },
} as const;

function elapsed(ms: number | null): string {
  if (ms == null) return "";
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
}

function TestResult({ report, running, onSignIn }: { report: TestReport; running: boolean; onSignIn: () => void }) {
  const apply = useApply();
  const { notify } = useActivity();
  const [adding, setAdding] = useState(false);
  const verdict = report.verdict;
  const look = verdict && verdict.status in verdictLook ? verdictLook[verdict.status as keyof typeof verdictLook] : null;
  const latest = [...report.steps].reverse().find((s) => s.status !== "pending" && s.status !== "running");
  const certificate = verdict?.inspection?.certificate ?? null;
  const trust = async () => {
    if (!certificate) return;
    setAdding(true);
    try {
      apply(await networkApi.trustCertificate(certificate.fingerprint));
      notify({ tone: "ok", title: `Added ${certificate.subject}`, description: "Test again to check the connection." }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't add the certificate", description: toEngineError(e).message }, "failure");
    } finally {
      setAdding(false);
    }
  };
  return (
    <div className="trace-result network-result">
      <p className="visually-hidden" role="status">
        {verdict ? `${look?.word ?? ""}. ${verdict.summary}` : latest ? `${latest.title}: ${stepLamp[latest.status].label}. ${latest.summary}` : "Testing the connection"}
      </p>
      {verdict && look && (
        <Banner
          tone={look.tone}
          icon={look.icon}
          title={`${look.word}: ${verdict.summary}`}
          quiet
          actions={
            (verdict.action === "signIn" && (
              <Button size="sm" variant="primary" icon={KeyRound} onPress={onSignIn}>
                Sign In to Proxy…
              </Button>
            )) ||
            (verdict.action === "trustCertificate" && certificate && (
              <Button size="sm" variant="primary" icon={ShieldCheck} isPending={adding} onPress={() => void trust()}>
                Add This Certificate
              </Button>
            )) ||
            (verdict.action === "useRelay" && (
              <Button size="sm" icon={BookOpen} onPress={() => void openUrl(`${DOCS_URL}troubleshooting#behind-a-corporate-proxy`)}>
                Read About Relays
              </Button>
            )) ||
            undefined
          }
        >
          {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
          {certificate && (
            <p className="trace-fix">
              {certificate.subject}, SHA-256 <span className="mono">{formatFingerprint(certificate.fingerprint, 8)}</span>
            </p>
          )}
          {report.draft && <p className="trace-fix">These settings aren't saved yet.</p>}
        </Banner>
      )}
      <ol className="steps trace-steps" aria-label="Connection test steps" aria-busy={running || undefined}>
        {report.steps.map((step, i) => (
          <li key={step.id} className="step trace-step" data-status={step.status}>
            <div className="step-row">
              <Lamp spec={stepLamp[step.status]} hideLabel />
              <span className="step-index num">{i + 1}</span>
              <span className="trace-step-text">
                <span className="trace-step-title">{step.title}</span>
                {step.summary && <span className="trace-step-summary">{step.summary}</span>}
                {step.detail && step.detail !== verdict?.fix && <span className="trace-step-summary">{step.detail}</span>}
              </span>
              <span className="step-time num">{elapsed(step.elapsedMs)}</span>
            </div>
          </li>
        ))}
      </ol>
    </div>
  );
}

/** Test: find the proxy for three addresses and connect to each, as a step timeline with a verdict. */
export function NetworkTest({ status, draft, onSignIn }: { status: NetworkStatus; draft: NetworkSettings; onSignIn: () => void }) {
  const [report, setReport] = useState<TestReport | null>(null);
  const [running, setRunning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const unsaved = !sameSettings(draft, status.settings) && !missingField(draft);
  const run = async () => {
    const jobId = crypto.randomUUID();
    setRunning(jobId);
    setError(null);
    setReport(null);
    try {
      setReport(await networkApi.test(unsaved ? draft : null, jobId, setReport));
    } catch (e) {
      const err = toEngineError(e);
      if (err.code !== "cancelled") setError(err.message);
    } finally {
      setRunning(null);
    }
  };
  return (
    <div className="network-test">
      <div className="network-actions">
        {running ? (
          <Button size="sm" icon={CircleX} onPress={() => void api.cancelJob(running)}>
            Cancel Test
          </Button>
        ) : (
          <Button size="sm" icon={PlugZap} onPress={() => void run()}>
            {unsaved ? "Test These Settings" : "Test"}
          </Button>
        )}
      </div>
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
      {report && <TestResult report={report} running={!!running} onSignIn={onSignIn} />}
    </div>
  );
}

function CertificateRow({ cert, onRemove }: { cert: CertificateInfo; onRemove: () => void }) {
  const state = expiry(cert);
  return (
    <li className="network-cert">
      <Lamp spec={{ tone: state.tone, label: state.label, icon: state.tone === "ok" ? CircleCheck : state.tone === "warn" ? TriangleExclamationPoint : CircleX }} hideLabel />
      <span className="network-cert-text">
        <span className="network-cert-name">{cert.subject}</span>
        <span className="subtle">
          {cert.selfSigned ? "Root" : `Issued by ${cert.issuer}`} · {state.detail}
        </span>
        <span className="subtle network-fingerprint" translate="no">
          SHA-256 <span className="mono">{formatFingerprint(cert.fingerprint, 8)}</span>
        </span>
      </span>
      <span className="network-cert-actions">
        <CopyButton value={formatFingerprint(cert.fingerprint)} label={`Copy ${cert.subject}'s fingerprint`} />
        {cert.managed ? <LockNote>Added by your organization</LockNote> : <IconButton label={`Remove ${cert.subject}`} icon={Trash2} onPress={onRemove} />}
      </span>
    </li>
  );
}

/** The added certificates, each with its dates as a lamp, and Add Certificate…. */
export function Certificates({ status }: { status: NetworkStatus }) {
  const apply = useApply();
  const { notify } = useActivity();
  const [removing, setRemoving] = useState<CertificateInfo | null>(null);
  const [adding, setAdding] = useState(false);
  const add = async () => {
    const path = await open({ multiple: false, directory: false, title: "Add a certificate", filters: [{ name: "Certificates", extensions: ["pem", "crt", "cer", "der"] }] });
    if (typeof path !== "string") return;
    setAdding(true);
    try {
      const fresh = await networkApi.addCertificate(path);
      apply(fresh);
      notify({ tone: "ok", title: "Certificate added", description: "Quayside and the tools it runs trust it now." }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't add the certificate", description: toEngineError(e).message }, "failure");
    } finally {
      setAdding(false);
    }
  };
  const remove = (cert: CertificateInfo) =>
    void networkApi
      .removeCertificate(cert.fingerprint)
      .then(apply)
      .catch((e) => notify({ tone: "danger", title: "Couldn't remove the certificate", description: toEngineError(e).message }, "failure"));
  return (
    <div className="network-certs">
      {status.certificates.length > 0 && (
        <ul className="network-cert-list" aria-label="Added certificates">
          {status.certificates.map((c) => (
            <CertificateRow key={c.fingerprint} cert={c} onRemove={() => setRemoving(c)} />
          ))}
        </ul>
      )}
      <div className="network-actions">
        <Button size="sm" icon={FilePlus2} isPending={adding} onPress={() => void add()}>
          Add Certificate…
        </Button>
      </div>
      <ConfirmDialog
        isOpen={!!removing}
        onOpenChange={(isOpen) => !isOpen && setRemoving(null)}
        options={
          removing && {
            title: `Remove ${removing.subject}?`,
            body: "Quayside and the tools it runs stop trusting it, so connections it signs fail. You can add it again later.",
            confirmLabel: "Remove",
          }
        }
        onConfirm={() => removing && remove(removing)}
      />
    </div>
  );
}

/** The inspection row's hint, or null when there's nothing to say. */
export function inspectionHint(inspection: Inspection | undefined): string | null {
  if (!inspection || !inspection.issuer) return null;
  const host = inspection.host === "registry-1.docker.io" ? "Docker Hub" : inspection.host;
  if (inspection.state === "untrusted") return `Something on your network signs HTTPS for ${host} as ${inspection.issuer}, which this computer doesn't trust, so pulls and Explore fail. Add its certificate to trust it.`;
  if (inspection.state === "trusted") return `Something on your network signs HTTPS for ${host} as ${inspection.issuer}, which this computer trusts.${inspection.added ? "" : " Add it here too, so the tools Quayside runs on Linux trust it."}`;
  return null;
}

export function InspectionAction({ inspection }: { inspection: Inspection }) {
  const apply = useApply();
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  const cert = inspection.certificate;
  if (!cert) return null;
  if (inspection.added) return <Lamp spec={{ tone: "ok", label: "Added", icon: CircleCheck }} />;
  const trust = async () => {
    setBusy(true);
    try {
      apply(await networkApi.trustCertificate(cert.fingerprint));
      notify({ tone: "ok", title: `Added ${cert.subject}`, description: "Quayside and the tools it runs trust it now." }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't add the certificate", description: toEngineError(e).message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Button size="sm" variant={inspection.state === "untrusted" ? "primary" : "default"} icon={ShieldCheck} isPending={busy} onPress={() => void trust()}>
      Add This Certificate
    </Button>
  );
}
