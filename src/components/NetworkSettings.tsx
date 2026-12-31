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
import { T, t, useT } from "../lib/i18n";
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
import { Banner, Button, ConfirmDialog, IconButton } from "./ui";
import { FormDialog } from "./pageControls";

/** Shows a new status everywhere that reads it, and checks HTTPS inspection again under it. */
function useApply() {
  const client = useQueryClient();
  return (status: NetworkStatus) => {
    client.setQueryData(NETWORK_KEY, status);
    void client.invalidateQueries({ queryKey: INSPECTION_KEY });
  };
}

export function LockNote({ children }: { children?: string }) {
  const t = useT();
  return (
    <span className="network-lock">
      <Lock size={14} aria-hidden="true" /> {children ?? t("networkSettings.locked", "Set by your organization")}
    </span>
  );
}

/** The proxy row's hint: what the chosen mode does. */
export function proxyHint(status: NetworkStatus, mode: ProxyMode): string {
  switch (mode) {
    case "system": {
      const vars = status.system.variables;
      if (vars.length) {
        return t(
          "networkSettings.proxyHint.variables",
          { one: "{{names}} is set, so Quayside follows it.", other: "{{names}} are set, so Quayside follows them." },
          { count: vars.length, names: joinNames(vars) },
        );
      }
      return status.system.pac
        ? t("networkSettings.proxyHint.system", "Follows {{source}}, including automatic detection and auto-config scripts.", { source: status.system.source })
        : t("networkSettings.proxyHint.systemNoScripts", "Follows {{source}}. Auto-config scripts aren't supported on Linux yet.", { source: status.system.source });
    }
    case "manual":
      return t("networkSettings.proxyHint.manual", "Enter the proxy and the addresses that skip it. Addresses on this computer always connect directly.");
    case "pac":
      return t("networkSettings.proxyHint.pac", "Quayside runs the script for each address it connects to, as browsers do.");
    case "off":
      return t("networkSettings.proxyHint.off", "Quayside and the tools it runs connect directly, whatever the system or the proxy variables say.");
  }
}

const modes: ProxyMode[] = ["system", "manual", "pac", "off"];

/** The proxy mode and, for Manual and PAC Script, its fields. A mode that needs nothing typed saves at once. */
export function ProxySettings({ status, draft, onDraft }: { status: NetworkStatus; draft: NetworkSettings; onDraft: (next: NetworkSettings) => void }) {
  const t = useT();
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
        <RadioGroup className="segmented choice" aria-label={t("networkSettings.proxy.mode", "Proxy")} value={draft.mode} onChange={(v) => choose(v as ProxyMode)} orientation="horizontal" isDisabled={locks.mode || busy}>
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
          {field("httpProxy", t("networkSettings.proxy.http.label", "HTTP proxy"), "http://proxy.contoso.com:8080")}
          {field(
            "httpsProxy",
            t("networkSettings.proxy.https.label", "HTTPS proxy"),
            t("networkSettings.proxy.https.placeholder", "Same as HTTP"),
            t("networkSettings.proxy.https.description", "For {{scheme}} addresses. Most proxies use one address for both.", { scheme: "https://" }),
          )}
          <TextField className="field network-bypass" value={draft.bypass} onChange={(bypass) => onDraft({ ...draft, bypass })} isDisabled={busy} isReadOnly={locks.bypass}>
            <Label className="field-label">{t("networkSettings.proxy.bypass.label", "Skip the proxy for")}</Label>
            {/* i18n-ignore: an example of what the field takes, in its own syntax */}
            <TextArea className="input mono network-textarea" rows={2} placeholder=".contoso.com, 10.0.0.0/8, <local>" spellCheck={false} />
            <Text slot="description" className="field-description">
              {locks.bypass ? (
                <LockNote />
              ) : (
                t("networkSettings.proxy.bypass.description", "Hosts, domains such as {{domain}}, addresses and networks, separated by commas. {{local}} covers names without a dot.", {
                  domain: ".contoso.com",
                  local: "<local>",
                })
              )}
            </Text>
          </TextField>
        </div>
      )}
      {draft.mode === "pac" && status.system.pac && <div className="network-fields">{field("pacUrl", t("networkSettings.proxy.pac.label", "Script address"), "http://wpad.contoso.com/wpad.dat")}</div>}
      {(draft.mode === "manual" || draft.mode === "pac") && changed && (
        <div className="network-actions">
          <Button size="sm" variant="primary" icon={Save} isDisabled={!!missing || busy} onPress={() => void save(draft)}>
            {t("networkSettings.proxy.save", "Save Proxy")}
          </Button>
          <Button size="sm" variant="quiet" icon={Undo2} isDisabled={busy} onPress={() => onDraft(saved)}>
            {t("networkSettings.proxy.undo", "Undo Changes")}
          </Button>
          {missing ? <span className="setting-hint">{missing}</span> : <span className="setting-hint">{t("networkSettings.proxy.unsaved", "Not saved yet. Test them first if you like.")}</span>}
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
  useT();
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
  const t = useT();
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
      title={t("networkSettings.signIn.title", "Proxy Sign-In")}
      submitLabel={t("networkSettings.signIn.save", "Save")}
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
      <p className="muted">{t("networkSettings.signIn.intro", "For proxies that ask for a user name and password. The password goes to the credential store, never to Quayside's settings file.")}</p>
      <TextField className="field" value={user} onChange={setUser} isRequired autoFocus>
        <Label className="field-label">{t("networkSettings.signIn.user", "User name")}</Label>
        <Input className="input" autoComplete="username" spellCheck={false} />
      </TextField>
      <TextField className="field" value={password} onChange={setPassword} isRequired type="password">
        <Label className="field-label">{t("networkSettings.signIn.password", "Password")}</Label>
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
  const t = useT();
  const apply = useApply();
  const { notify } = useActivity();
  if (!status.signedIn) {
    return (
      <Button size="sm" icon={KeyRound} isDisabled={!status.credentialStore} onPress={onSignIn}>
        {t("networkSettings.signIn.open", "Sign In to Proxy…")}
      </Button>
    );
  }
  const signOut = () =>
    void networkApi
      .signOut()
      .then(apply)
      .catch((e) => notify({ tone: "danger", title: t("networkSettings.signOut.failed", "Couldn't sign out of the proxy"), description: toEngineError(e).message }, "failure"));
  return (
    <div className="network-actions">
      <Button size="sm" icon={KeyRound} onPress={onSignIn}>
        {t("networkSettings.signIn.change", "Change Sign-In…")}
      </Button>
      <Button size="sm" variant="quiet" icon={LogOut} onPress={signOut}>
        {t("networkSettings.signOut.label", "Sign Out of Proxy")}
      </Button>
    </div>
  );
}

const stepLamp: Record<TestStepStatus, LampSpec> = {
  pending: {
    tone: "idle",
    icon: Circle,
    get label() {
      return t("networkSettings.test.step.pending", "Waiting");
    },
  },
  running: {
    tone: "info",
    icon: LoaderCircle,
    spin: true,
    get label() {
      return t("networkSettings.test.step.running", "Running");
    },
  },
  pass: {
    tone: "ok",
    icon: CircleCheck,
    get label() {
      return t("networkSettings.test.step.pass", "Passed");
    },
  },
  warn: {
    tone: "warn",
    icon: TriangleExclamationPoint,
    get label() {
      return t("networkSettings.test.step.warn", "Warning");
    },
  },
  fail: {
    tone: "danger",
    icon: CircleX,
    get label() {
      return t("networkSettings.test.step.fail", "Failed");
    },
  },
};

const verdictLook = {
  pass: {
    tone: "ok",
    icon: CircleCheck,
    get word() {
      return t("networkSettings.test.verdict.pass", "Connected");
    },
  },
  warn: {
    tone: "warn",
    icon: TriangleExclamationPoint,
    get word() {
      return t("networkSettings.test.verdict.warn", "Connected, with a warning");
    },
  },
  fail: {
    tone: "danger",
    icon: CircleX,
    get word() {
      return t("networkSettings.test.verdict.fail", "Couldn't connect");
    },
  },
} as const;

function elapsed(ms: number | null): string {
  if (ms == null) return "";
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
}

function TestResult({ report, running, onSignIn }: { report: TestReport; running: boolean; onSignIn: () => void }) {
  const t = useT();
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
      notify({ tone: "ok", title: t("networkSettings.certificate.added", "Added {{name}}", { name: certificate.subject }), description: t("networkSettings.test.testAgain", "Test again to check the connection.") }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("networkSettings.certificate.addFailed", "Couldn't add the certificate"), description: toEngineError(e).message }, "failure");
    } finally {
      setAdding(false);
    }
  };
  return (
    <div className="trace-result network-result">
      <p className="visually-hidden" role="status">
        {verdict
          ? t("networkSettings.test.status.verdict", "{{verdict}}. {{summary}}", { verdict: look?.word ?? "", summary: verdict.summary })
          : latest
            ? t("networkSettings.test.status.step", "{{step}}: {{status}}. {{summary}}", { step: latest.title, status: stepLamp[latest.status].label, summary: latest.summary })
            : t("networkSettings.test.status.testing", "Testing the connection")}
      </p>
      {verdict && look && (
        <Banner
          tone={look.tone}
          icon={look.icon}
          title={t("networkSettings.test.verdict.title", "{{verdict}}: {{summary}}", { verdict: look.word, summary: verdict.summary })}
          quiet
          actions={
            (verdict.action === "signIn" && (
              <Button size="sm" variant="primary" icon={KeyRound} onPress={onSignIn}>
                {t("networkSettings.signIn.open", "Sign In to Proxy…")}
              </Button>
            )) ||
            (verdict.action === "trustCertificate" && certificate && (
              <Button size="sm" variant="primary" icon={ShieldCheck} isPending={adding} onPress={() => void trust()}>
                {t("networkSettings.certificate.addThis", "Add This Certificate")}
              </Button>
            )) ||
            (verdict.action === "useRelay" && (
              <Button size="sm" icon={BookOpen} onPress={() => void openUrl(`${DOCS_URL}troubleshooting#behind-a-corporate-proxy`)}>
                {t("networkSettings.test.relays", "Read About Relays")}
              </Button>
            )) ||
            undefined
          }
        >
          {verdict.fix && <p className="trace-fix">{verdict.fix}</p>}
          {certificate && (
            <p className="trace-fix">
              <T
                id="networkSettings.test.certificate"
                message="{{name}}, SHA-256 {{fingerprint}}"
                values={{ name: certificate.subject, fingerprint: <span className="mono">{formatFingerprint(certificate.fingerprint, 8)}</span> }}
              />
            </p>
          )}
          {report.draft && <p className="trace-fix">{t("networkSettings.test.draft", "These settings aren't saved yet.")}</p>}
        </Banner>
      )}
      <ol className="steps trace-steps" aria-label={t("networkSettings.test.steps", "Connection test steps")} aria-busy={running || undefined}>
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
  const t = useT();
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
            {t("networkSettings.test.cancel", "Cancel Test")}
          </Button>
        ) : (
          <Button size="sm" icon={PlugZap} onPress={() => void run()}>
            {unsaved ? t("networkSettings.test.runDraft", "Test These Settings") : t("networkSettings.test.run", "Test")}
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
  const t = useT();
  const state = expiry(cert);
  return (
    <li className="network-cert">
      <Lamp spec={{ tone: state.tone, label: state.label, icon: state.tone === "ok" ? CircleCheck : state.tone === "warn" ? TriangleExclamationPoint : CircleX }} hideLabel />
      <span className="network-cert-text">
        <span className="network-cert-name">{cert.subject}</span>
        <span className="subtle">
          {cert.selfSigned ? t("networkSettings.certificate.root", "Root") : t("networkSettings.certificate.issuedBy", "Issued by {{issuer}}", { issuer: cert.issuer })} · {state.detail}
        </span>
        <span className="subtle network-fingerprint" translate="no">
          {/* i18n-ignore: the hash's name, before the fingerprint */}
          SHA-256 <span className="mono">{formatFingerprint(cert.fingerprint, 8)}</span>
        </span>
      </span>
      <span className="network-cert-actions">
        <CopyButton value={formatFingerprint(cert.fingerprint)} label={t("networkSettings.certificate.copy", "Copy {{name}}'s fingerprint", { name: cert.subject })} />
        {cert.managed ? (
          <LockNote>{t("networkSettings.certificate.managed", "Added by your organization")}</LockNote>
        ) : (
          <IconButton label={t("networkSettings.certificate.remove", "Remove {{name}}", { name: cert.subject })} icon={Trash2} onPress={onRemove} />
        )}
      </span>
    </li>
  );
}

/** The added certificates, each with its dates as a lamp, and Add Certificate…. */
export function Certificates({ status }: { status: NetworkStatus }) {
  const t = useT();
  const apply = useApply();
  const { notify } = useActivity();
  const [removing, setRemoving] = useState<CertificateInfo | null>(null);
  const [adding, setAdding] = useState(false);
  const add = async () => {
    const path = await open({
      multiple: false,
      directory: false,
      title: t("networkSettings.certificates.choose", "Add a certificate"),
      filters: [{ name: t("networkSettings.certificates.files", "Certificates"), extensions: ["pem", "crt", "cer", "der"] }],
    });
    if (typeof path !== "string") return;
    setAdding(true);
    try {
      const fresh = await networkApi.addCertificate(path);
      apply(fresh);
      notify({ tone: "ok", title: t("networkSettings.certificates.fileAdded", "Certificate added"), description: t("networkSettings.certificate.trusted", "Quayside and the tools it runs trust it now.") }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("networkSettings.certificate.addFailed", "Couldn't add the certificate"), description: toEngineError(e).message }, "failure");
    } finally {
      setAdding(false);
    }
  };
  const remove = (cert: CertificateInfo) =>
    void networkApi
      .removeCertificate(cert.fingerprint)
      .then(apply)
      .catch((e) => notify({ tone: "danger", title: t("networkSettings.certificate.removeFailed", "Couldn't remove the certificate"), description: toEngineError(e).message }, "failure"));
  return (
    <div className="network-certs">
      {status.certificates.length > 0 && (
        <ul className="network-cert-list" aria-label={t("networkSettings.certificates.list", "Added certificates")}>
          {status.certificates.map((c) => (
            <CertificateRow key={c.fingerprint} cert={c} onRemove={() => setRemoving(c)} />
          ))}
        </ul>
      )}
      <div className="network-actions">
        <Button size="sm" icon={FilePlus2} isPending={adding} onPress={() => void add()}>
          {t("networkSettings.certificates.add", "Add Certificate…")}
        </Button>
      </div>
      <ConfirmDialog
        isOpen={!!removing}
        onOpenChange={(isOpen) => !isOpen && setRemoving(null)}
        options={
          removing && {
            title: t("networkSettings.certificates.removeConfirm.title", "Remove {{name}}?", { name: removing.subject }),
            body: t("networkSettings.certificates.removeConfirm.body", "Quayside and the tools it runs stop trusting it, so connections it signs fail. You can add it again later."),
            confirmLabel: t("networkSettings.certificates.removeConfirm.confirm", "Remove"),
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
  // i18n-ignore: a product's name
  const host = inspection.host === "registry-1.docker.io" ? "Docker Hub" : inspection.host;
  if (inspection.state === "untrusted") {
    return t(
      "networkSettings.inspectionHint.untrusted",
      "Something on your network signs HTTPS for {{host}} as {{issuer}}, which this computer doesn't trust, so pulls and Explore fail. Add its certificate to trust it.",
      { host, issuer: inspection.issuer },
    );
  }
  if (inspection.state === "trusted") {
    return inspection.added
      ? t("networkSettings.inspectionHint.trusted", "Something on your network signs HTTPS for {{host}} as {{issuer}}, which this computer trusts.", { host, issuer: inspection.issuer })
      : t("networkSettings.inspectionHint.trustedNotAdded", "Something on your network signs HTTPS for {{host}} as {{issuer}}, which this computer trusts. Add it here too, so the tools Quayside runs on Linux trust it.", {
          host,
          issuer: inspection.issuer,
        });
  }
  return null;
}

export function InspectionAction({ inspection }: { inspection: Inspection }) {
  const t = useT();
  const apply = useApply();
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  const cert = inspection.certificate;
  if (!cert) return null;
  if (inspection.added) return <Lamp spec={{ tone: "ok", label: t("networkSettings.inspection.added", "Added"), icon: CircleCheck }} />;
  const trust = async () => {
    setBusy(true);
    try {
      apply(await networkApi.trustCertificate(cert.fingerprint));
      notify({ tone: "ok", title: t("networkSettings.certificate.added", "Added {{name}}", { name: cert.subject }), description: t("networkSettings.certificate.trusted", "Quayside and the tools it runs trust it now.") }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("networkSettings.certificate.addFailed", "Couldn't add the certificate"), description: toEngineError(e).message }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Button size="sm" variant={inspection.state === "untrusted" ? "primary" : "default"} icon={ShieldCheck} isPending={busy} onPress={() => void trust()}>
      {t("networkSettings.certificate.addThis", "Add This Certificate")}
    </Button>
  );
}
