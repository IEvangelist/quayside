import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleCheck, CircleX, Copy, ExternalLink, FileText, Globe, KeyRound, Lock, RotateCw, ShieldCheck, ShieldOff, SquareTerminal, Trash2, TriangleExclamationPoint } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useNavigate } from "react-router";
import { useActivity } from "../lib/activity";
import { toEngineError } from "../lib/api";
import { T, t, useT } from "../lib/i18n";
import { DOMAINS_KEY, domainsApi, setupSteps, setupVerdict, type DomainCheck, type DomainHosts, type DomainRoute, type DomainsStatus, type TrustPlan, type TrustStep } from "../lib/localDomains";
import { formatLocale } from "../lib/locale";
import { StepRow } from "./NetDiag";
import { WaitingNames } from "./RemotePorts";
import { Snippet } from "./Snippet";
import { openPort } from "./status";
import { Banner, Button } from "./ui";

/** Where the authority's key is kept, as each system calls it. */
export const KEY_STORE = {
  get windows() {
    return t("localDomainsPanel.keyStore.windows", "Windows Credential Manager");
  },
  get macos() {
    return t("localDomainsPanel.keyStore.macos", "your Keychain");
  },
  get linux() {
    return t("localDomainsPanel.keyStore.linux", "the Secret Service (GNOME Keyring or KWallet)");
  },
} as const;

const VERDICT_ICON = { ok: CircleCheck, warn: TriangleExclamationPoint, danger: CircleX } as const;

/** The verb that leads a "What will change" row. */
const changeWord = (text: ReactNode) => <span className="engine-change-word">{text}</span>;

/** Keeps every view of the status in step after an action. */
function useSetStatus() {
  const client = useQueryClient();
  return (status: DomainsStatus) => client.setQueryData(DOMAINS_KEY, status);
}

/**
 * The setup checklist: listening, the certificate authority, trusting it, and opening a name, as
 * Trace a Request lays out its steps, with the verdict and the next action above them.
 */
export function DomainsSetup({ status }: { status: DomainsStatus }) {
  const t = useT();
  const setStatus = useSetStatus();
  const { notify } = useActivity();
  const [check, setCheck] = useState<DomainCheck | null>(null);
  const [checking, setChecking] = useState(false);
  const [making, setMaking] = useState(false);
  const [trusting, setTrusting] = useState(false);
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  const steps = setupSteps(status, check, checking);
  const verdict = setupVerdict(status);
  const first = status.routes.find((r) => r.url);
  const linux = status.os === "linux";

  const runCheck = async () => {
    setChecking(true);
    try {
      const fresh = await domainsApi.status(true);
      setStatus(fresh);
      setCheck(fresh.routes.some((r) => r.url) ? await domainsApi.check() : null);
    } catch (e) {
      notify({ tone: "danger", title: t("localDomainsPanel.setup.checkFailed", "Couldn't check local domains"), description: toEngineError(e).message }, "failure");
    } finally {
      setChecking(false);
    }
  };
  const makeOne = async () => {
    setMaking(true);
    try {
      setStatus(await domainsApi.createAuthority());
      notify({ tone: "ok", title: t("localDomainsPanel.setup.made", "Made a new certificate authority") }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("localDomainsPanel.setup.makeFailed", "Couldn't make a certificate authority"), description: toEngineError(e).message }, "failure");
    } finally {
      setMaking(false);
    }
  };

  const primary = !status.authority ? (
    <Button size="sm" variant="primary" icon={KeyRound} isPending={making} onPress={() => void makeOne()}>
      {t("localDomainsPanel.setup.makeOne", "Make One")}
    </Button>
  ) : !status.trusted && status.trust?.runs ? (
    <Button size="sm" variant="primary" icon={ShieldCheck} onPress={() => setTrusting(true)}>
      {t("localDomainsPanel.setup.trust", "Trust…")}
    </Button>
  ) : null;

  return (
    <div className="domains-setup">
      <Banner
        tone={verdict.tone}
        icon={VERDICT_ICON[verdict.tone]}
        title={verdict.title}
        quiet
        actions={
          <>
            {primary}
            <Button size="sm" icon={RotateCw} isPending={checking} isDisabled={status.starting} onPress={() => void runCheck()}>
              {check || linux ? t("localDomainsPanel.setup.checkAgain", "Check Again") : t("localDomainsPanel.setup.check", "Check")}
            </Button>
            {first?.url && (
              <Button size="sm" icon={ExternalLink} onPress={() => openPort(first.url!)}>
                {t("localDomainsPanel.openName", "Open {{name}}", { name: first.name })}
              </Button>
            )}
          </>
        }
      >
        {verdict.body}
      </Banner>
      <p className="visually-hidden" role="status">
        {checking
          ? t("localDomainsPanel.setup.checking", "Checking local domains")
          : check
            ? t("localDomainsPanel.setup.checked", "{{verdict}}. {{summary}}", { verdict: verdict.title, summary: steps[3].summary })
            : ""}
      </p>
      <ol className="steps trace-steps" aria-label={t("localDomainsPanel.setup.steps", "Setting up local domains")} aria-busy={checking || status.starting || undefined}>
        {steps.map((step, i) => {
          const open = toggled[step.id] ?? (step.status === "fail" || (linux && step.id === "trust" && step.status === "warn") || (step.id === "listen" && !!status.capability));
          return <StepRow key={step.id} step={step} index={i + 1} open={open} onToggle={() => setToggled((t) => ({ ...t, [step.id]: !open }))} />;
        })}
      </ol>
      {status.trust && status.authority && <TrustDialog status={status} plan={status.trust} isOpen={trusting} onOpenChange={setTrusting} />}
    </div>
  );
}

function StepIcon({ step }: { step: TrustStep }) {
  const Icon = step.kind === "windowsStore" ? (step.add ? ShieldCheck : ShieldOff) : step.kind === "run" ? SquareTerminal : FileText;
  return <Icon className="engine-change-icon" size={16} aria-hidden="true" />;
}

/** A plan's steps as "What will change" rows: what each does, and the exact store or command. */
function PlanList({ plan, label }: { plan: TrustPlan; label: string }) {
  const t = useT();
  return (
    <ol className="engine-changes" aria-label={label}>
      {plan.steps.map((step, i) => (
        <li key={i} className="engine-change">
          <StepIcon step={step} />
          <span className="engine-change-text">
            {step.kind === "windowsStore" ? (
              <>
                <span className="engine-change-what">
                  {step.add ? (
                    <T id="localDomainsPanel.plan.addsTo" message="{{#word}}Adds it to{{/word}} {{store}}" values={{ word: changeWord, store: step.shown }} />
                  ) : (
                    <T id="localDomainsPanel.plan.takesOut" message="{{#word}}Takes it out of{{/word}} {{store}}" values={{ word: changeWord, store: step.shown }} />
                  )}
                </span>
                <span className="subtle mono" translate="no">
                  {/* i18n-ignore: a certificate store's path in PowerShell */}
                  Cert:\{step.location}\{step.store}
                </span>
              </>
            ) : step.kind === "run" ? (
              <>
                <span className="engine-change-what">{step.what}</span>
                <span className="subtle mono domains-command" translate="no">
                  {[step.program.split("/").pop(), ...step.args].join(" ")}
                </span>
              </>
            ) : (
              <>
                <span className="engine-change-what">{step.what}</span>
                <Snippet text={step.command} label={t("localDomainsPanel.plan.copyCommand", "Copy the command to {{what}}", { what: step.what.toLowerCase() })} lang="shellscript" />
              </>
            )}
          </span>
        </li>
      ))}
    </ol>
  );
}

/** "What will change" before Trust: exactly which store gets the authority, and what the system asks. */
export function TrustDialog({ status, plan, isOpen, onOpenChange }: { status: DomainsStatus; plan: TrustPlan; isOpen: boolean; onOpenChange: (open: boolean) => void }) {
  const t = useT();
  const setStatus = useSetStatus();
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const authority = status.authority!;
  const trust = async (close: () => void) => {
    setBusy(true);
    setError(null);
    try {
      const fresh = await domainsApi.trust();
      setStatus(fresh);
      close();
      notify(
        fresh.trusted
          ? {
              tone: "ok",
              title: t("localDomainsPanel.trust.done", "This computer trusts Quayside's certificate authority"),
              description: t("localDomainsPanel.trust.doneHint", "Names open over HTTPS without a warning. Restart a browser that was open to have it read the change."),
            }
          : {
              tone: "warn",
              title: t("localDomainsPanel.trust.notYet", "It was added, but this computer doesn't trust it yet"),
              description: t("localDomainsPanel.trust.notYetHint", "Check Again after a moment, or restart Quayside."),
            },
        fresh.trusted ? "success" : "info",
      );
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(open) => !busy && onOpenChange(open)} isDismissable={!busy}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {t("localDomainsPanel.trust.title", "Trust Quayside's certificate authority?")}
              </Heading>
              <div className="dialog-body">
                <p>
                  <T
                    id="localDomainsPanel.trust.body"
                    message="{{authority}} signs only names under {{suffix}}. Trusting it lets browsers open names such as {{example}} over HTTPS without a warning."
                    values={{
                      authority: (
                        <span className="mono" translate="no">
                          {authority.name}
                        </span>
                      ),
                      // i18n-ignore: a domain suffix
                      suffix: <span className="mono">.localhost</span>,
                      example: (
                        <span className="mono" translate="no">
                          {status.routes.find((r) => r.url)?.name ?? "web.shop.localhost"}
                        </span>
                      ),
                    }}
                  />
                </p>
                <PlanList plan={plan} label={t("localDomainsPanel.plan.label", "What will change")} />
                {plan.asks && (
                  <p className="domains-asks">
                    <Lock size={14} aria-hidden="true" /> {plan.asks}
                  </p>
                )}
                <p className="subtle">
                  {/* i18n-ignore: the hash's name, before the fingerprint */}
                  SHA-256{" "}
                  <span className="mono domains-fingerprint" translate="no">
                    {authority.sha256}
                  </span>
                </p>
                {error && (
                  <p className="field-error" role="alert">
                    {error}
                  </p>
                )}
              </div>
              <div className="dialog-actions">
                <Button autoFocus onPress={close} isDisabled={busy}>
                  {t("localDomainsPanel.cancel", "Cancel")}
                </Button>
                <Button variant="primary" icon={ShieldCheck} isPending={busy} onPress={() => void trust(close)}>
                  {t("localDomainsPanel.trust.confirm", "Trust")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Remove: takes the authority out of this computer's trusted roots, then deletes its key and certificate. */
export function RemoveAuthorityDialog({ status, isOpen, onOpenChange }: { status: DomainsStatus; isOpen: boolean; onOpenChange: (open: boolean) => void }) {
  const t = useT();
  const setStatus = useSetStatus();
  const { notify } = useActivity();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const authority = status.authority;
  const plan = status.untrust;
  if (!authority || !plan) return null;
  const linux = !plan.runs;
  const remove = async (close: () => void) => {
    setBusy(true);
    setError(null);
    try {
      setStatus(await domainsApi.removeAuthority());
      close();
      notify(
        {
          tone: "ok",
          title: t("localDomainsPanel.remove.done", "Removed {{name}}", { name: authority.name }),
          description: status.on ? t("localDomainsPanel.remove.doneHint", "Names keep opening over HTTP. Make One starts HTTPS with a new one.") : undefined,
        },
        "success",
      );
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(open) => !busy && onOpenChange(open)} isDismissable={!busy}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog" role="alertdialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {t("localDomainsPanel.remove.title", "Remove {{name}}?", { name: authority.name })}
              </Heading>
              <div className="dialog-body">
                {linux ? (
                  <p>{t("localDomainsPanel.remove.linux", "Run these first, to take it out of the places you trusted it. Quayside can't change Linux's certificate stores itself.")}</p>
                ) : (
                  <p>
                    {t("localDomainsPanel.remove.browsers", "Browsers stop trusting the names' certificates.")}{" "}
                    {status.on ? t("localDomainsPanel.remove.https", "HTTPS stops until a new one is made; names keep opening over HTTP.") : ""}
                  </p>
                )}
                <PlanList plan={plan} label={linux ? t("localDomainsPanel.plan.runFirst", "Run first") : t("localDomainsPanel.plan.label", "What will change")} />
                <ol className="engine-changes" aria-label={t("localDomainsPanel.remove.then", "Then Quayside")}>
                  <li className="engine-change">
                    <KeyRound className="engine-change-icon" size={16} aria-hidden="true" />
                    <span className="engine-change-text">
                      <span className="engine-change-what">
                        <T
                          id="localDomainsPanel.remove.key"
                          message={{
                            windows: "{{#word}}Deletes{{/word}} its key from Windows Credential Manager",
                            macos: "{{#word}}Deletes{{/word}} its key from your Keychain",
                            other: "{{#word}}Deletes{{/word}} its key from the Secret Service (GNOME Keyring or KWallet)",
                          }}
                          values={{ select: status.os, word: changeWord }}
                        />
                      </span>
                    </span>
                  </li>
                  <li className="engine-change">
                    <Trash2 className="engine-change-icon" size={16} aria-hidden="true" />
                    <span className="engine-change-text">
                      <span className="engine-change-what">
                        <T id="localDomainsPanel.remove.certificate" message="{{#word}}Deletes{{/word}} its certificate from Quayside's data folder" values={{ word: changeWord }} />
                      </span>
                    </span>
                  </li>
                </ol>
                {plan.asks && (
                  <p className="domains-asks">
                    <Lock size={14} aria-hidden="true" /> {plan.asks}
                  </p>
                )}
                {error && (
                  <p className="field-error" role="alert">
                    {error}
                  </p>
                )}
              </div>
              <div className="dialog-actions">
                <Button autoFocus onPress={close} isDisabled={busy}>
                  {t("localDomainsPanel.cancel", "Cancel")}
                </Button>
                <Button variant="danger" icon={Trash2} isPending={busy} onPress={() => void remove(close)}>
                  {t("localDomainsPanel.remove.confirm", "Remove")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** The authority's name and fingerprint, with Copy Certificate and Remove…. */
export function AuthorityActions({ status }: { status: DomainsStatus }) {
  const t = useT();
  const { notify } = useActivity();
  const [removing, setRemoving] = useState(false);
  const authority = status.authority;
  if (!authority) return null;
  const copy = () => void navigator.clipboard.writeText(authority.certificate).then(() => notify({ tone: "ok", title: t("localDomainsPanel.authority.copied", "Copied the certificate") }, "info"));
  return (
    <span className="domains-authority-actions">
      <Button size="sm" icon={Copy} onPress={copy}>
        {t("localDomainsPanel.authority.copy", "Copy Certificate")}
      </Button>
      <Button size="sm" variant="quiet" icon={Trash2} onPress={() => setRemoving(true)}>
        {t("localDomainsPanel.authority.remove", "Remove…")}
      </Button>
      <RemoveAuthorityDialog status={status} isOpen={removing} onOpenChange={setRemoving} />
    </span>
  );
}

export function AuthorityFacts({ status }: { status: DomainsStatus }) {
  const t = useT();
  const authority = status.authority;
  if (!authority) return null;
  const until = new Date(authority.notAfterMs).toLocaleDateString(formatLocale(), { year: "numeric", month: "short", day: "numeric" });
  const state = status.on
    ? status.trusted
      ? t("localDomainsPanel.authority.trusted", "Trusted here")
      : t("localDomainsPanel.authority.notTrusted", "Not trusted here yet")
    : t("localDomainsPanel.authority.off", "Turn on Local domains to use it");
  return (
    <span className="domains-authority">
      <span className="mono" translate="no">
        {authority.name}
      </span>
      <span className="subtle">
        {state} · {t("localDomainsPanel.authority.lasts", "Lasts until {{date}}", { date: until })}
      </span>
      {/* i18n-ignore-start: the hash's name, before the fingerprint */}
      <span className="subtle mono domains-fingerprint" translate="no" title={`SHA-256 ${authority.sha256}`}>
        SHA-256 {authority.sha256}
      </span>
      {/* i18n-ignore-end */}
    </span>
  );
}

/** What a name opens, in a few words: "shop-web-1, port 80". */
export function opensText(r: Pick<DomainRoute, "container" | "containerPort" | "app" | "service">): string {
  const port = String(r.containerPort);
  return r.app && r.service
    ? t("localDomainsPanel.names.opensService", "{{service}} in {{app}} ({{container}}, port {{port}})", { service: r.service, app: r.app, container: r.container, port })
    : t("localDomainsPanel.names.opensContainer", "{{container}}, port {{port}}", { container: r.container, port });
}

/** Names in order, each wildcard right after the name it covers: docs.localhost, then *.docs.localhost. */
function inOrder(routes: DomainRoute[]): DomainRoute[] {
  const base = (r: DomainRoute) => (r.name.startsWith("*.") ? r.name.slice(2) : r.name);
  return [...routes].sort((a, b) => base(a).localeCompare(base(b)) || Number(a.name.startsWith("*.")) - Number(b.name.startsWith("*.")));
}

/** Every name, each opening its container in the browser, and what got in the way of others. */
export function NamesList({ status }: { status: DomainsStatus }) {
  const t = useT();
  const navigate = useNavigate();
  const waiting = status.waiting ?? [];
  return (
    <div className="domains-names">
      {status.routes.length === 0 && waiting.length > 0 ? null : status.routes.length === 0 ? (
        <p className="subtle">
          <T
            id="localDomainsPanel.names.empty"
            message="No container has a name yet. A running container that publishes a web port gets one: {{servicePattern}} for a service in an app, {{containerPattern}} for any container, and the names in a {{label}} label."
            values={{
              // i18n-ignore-start: the shapes names take, and a label's key
              servicePattern: <span className="mono">&lt;service&gt;.&lt;app&gt;.localhost</span>,
              containerPattern: <span className="mono">&lt;container&gt;.localhost</span>,
              label: <span className="mono">dev.quayside.domain</span>,
              // i18n-ignore-end
            }}
          />
        </p>
      ) : (
        <ul className="domains-name-list" aria-label={t("localDomainsPanel.names.label", "Names")}>
          {inOrder(status.routes).map((r) => (
            <li key={r.name} className="domains-name">
              <Globe size={14} className="domains-name-icon" aria-hidden="true" />
              {r.url ? (
                <Button variant="quiet" size="sm" className="domains-name-link mono" onPress={() => openPort(r.url!)} aria-label={t("localDomainsPanel.openName", "Open {{name}}", { name: r.name })}>
                  <span translate="no">{r.name}</span>
                </Button>
              ) : (
                <span className="mono domains-name-text" translate="no" title={t("localDomainsPanel.names.wildcard", "Every name under it")}>
                  {r.name}
                </span>
              )}
              <span className="subtle domains-name-to" translate="no">
                {opensText(r)}
              </span>
            </li>
          ))}
        </ul>
      )}
      <WaitingNames waiting={waiting} />
      {(status.conflicts.length > 0 || status.problems.length > 0) && (
        <ul className="domains-problems">
          {status.conflicts.map((c) => (
            <li key={`${c.name}:${c.container}`} className="field-warning">
              <TriangleExclamationPoint size={14} aria-hidden="true" />
              <span>
                <T
                  id="localDomainsPanel.names.conflict"
                  message="{{name}} opens {{keptFor}}, so {{container}} doesn't get it."
                  values={{
                    name: (
                      <span className="mono" translate="no">
                        {c.name}
                      </span>
                    ),
                    keptFor: c.keptFor,
                    container: <span translate="no">{c.container}</span>,
                  }}
                />
              </span>
            </li>
          ))}
          {status.problems.map((p, i) => (
            <li key={`${p.container}:${i}`} className="field-warning">
              <TriangleExclamationPoint size={14} aria-hidden="true" />
              <span>
                <span translate="no">{p.container}</span>: {p.text}
              </span>
            </li>
          ))}
        </ul>
      )}
      {status.routes.length > 0 && (
        <Button size="sm" variant="quiet" onPress={() => navigate("/ports")}>
          {t("localDomainsPanel.names.showOnPorts", { one: "Show {{count}} Name on the Ports Page", other: "Show {{count}} Names on the Ports Page" }, { count: status.routes.length })}
        </Button>
      )}
    </div>
  );
}

/** The hosts-file lines for programs that don't know .localhost, and the command that adds them. Quayside never edits the file. */
export function HostsDialog({ status, isOpen, onOpenChange }: { status: DomainsStatus; isOpen: boolean; onOpenChange: (open: boolean) => void }) {
  const t = useT();
  // Read each time it opens: someone may have just run the command.
  const read = useQuery({ queryKey: ["local-domains-hosts"], queryFn: domainsApi.hosts, enabled: isOpen, staleTime: 0, gcTime: 0, refetchOnWindowFocus: false });
  const hosts: DomainHosts | undefined = read.data;
  const error = read.error ? toEngineError(read.error).message : null;
  const admin = t(
    "localDomainsPanel.hosts.admin",
    { windows: "Run this command in PowerShell opened as an administrator.", other: "Run this command in a terminal; sudo asks for your password." },
    { select: status.os },
  );
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={onOpenChange} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {t("localDomainsPanel.hosts.title", "Names for other programs")}
              </Heading>
              <div className="dialog-body">
                <p>
                  <T
                    id="localDomainsPanel.hosts.intro"
                    message="Browsers and curl find every {{suffix}} name on their own. Programs that ask the system, such as most SDKs and command-line tools, need the names in the hosts file. Changing it needs an administrator, so Quayside shows the lines and never edits the file."
                    values={{
                      // i18n-ignore: a domain suffix
                      suffix: <span className="mono">.localhost</span>,
                    }}
                  />
                </p>
                {error && (
                  <p className="field-error" role="alert">
                    {error}
                  </p>
                )}
                {!hosts && !error && <p className="subtle">{t("localDomainsPanel.hosts.reading", "Reading the hosts file…")}</p>}
                {hosts && (
                  <>
                    {hosts.problem && (
                      <p className="field-warning">
                        <TriangleExclamationPoint size={14} aria-hidden="true" /> {hosts.problem}
                      </p>
                    )}
                    {hosts.present.length > 0 && (
                      <p className="domains-asks">
                        <CircleCheck size={14} aria-hidden="true" className="net-ok-icon" />
                        <span>
                          <T
                            id="localDomainsPanel.hosts.present"
                            message={{ one: "{{names}} is already in {{path}}.", other: "{{names}} are already in {{path}}." }}
                            values={{
                              count: hosts.present.length,
                              names: <span translate="no">{hosts.present.join(", ")}</span>,
                              path: (
                                <span className="mono" translate="no">
                                  {hosts.path}
                                </span>
                              ),
                            }}
                          />
                        </span>
                      </p>
                    )}
                    {hosts.command ? (
                      <>
                        <p>
                          {t("localDomainsPanel.hosts.missing", { one: "{{count}} name to add.", other: "{{count}} names to add." }, { count: hosts.missing.length })} {admin}
                        </p>
                        <Snippet text={hosts.command} label={t("localDomainsPanel.hosts.copyAdd", "Copy the command that adds them")} lang={status.os === "windows" ? "powershell" : "shellscript"} />
                        <details className="domains-details">
                          <summary>{t("localDomainsPanel.hosts.lines", "The lines it adds")}</summary>
                          <pre className="detail-block mono" translate="no">
                            {hosts.lines.join("\n")}
                          </pre>
                        </details>
                      </>
                    ) : (
                      hosts.missing.length === 0 && hosts.present.length > 0 && <p className="subtle">{t("localDomainsPanel.hosts.allPresent", "Every name is in the hosts file.")}</p>
                    )}
                    {hosts.wildcards.length > 0 && (
                      <p className="subtle">
                        {t("localDomainsPanel.hosts.wildcards", "{{names}} can't go in a hosts file, which holds whole names. Add each name under it that a program uses.", {
                          names: hosts.wildcards.join(", "),
                        })}
                      </p>
                    )}
                    <details className="domains-details">
                      <summary>{t("localDomainsPanel.hosts.remove", "Take the lines out again")}</summary>
                      <Snippet text={hosts.removeCommand} label={t("localDomainsPanel.hosts.copyRemove", "Copy the command that takes them out")} lang={status.os === "windows" ? "powershell" : "shellscript"} />
                    </details>
                  </>
                )}
              </div>
              <div className="dialog-actions">
                <Button variant="primary" autoFocus onPress={close}>
                  {t("localDomainsPanel.hosts.done", "Done")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
