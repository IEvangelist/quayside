import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleCheck, CircleX, Copy, ExternalLink, FileText, Globe, KeyRound, Lock, RotateCw, ShieldCheck, ShieldOff, SquareTerminal, Trash2, TriangleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useNavigate } from "react-router";
import { useActivity } from "../lib/activity";
import { toEngineError } from "../lib/api";
import { pluralize } from "../lib/format";
import { DOMAINS_KEY, domainsApi, setupSteps, setupVerdict, type DomainCheck, type DomainHosts, type DomainRoute, type DomainsStatus, type TrustPlan, type TrustStep } from "../lib/localDomains";
import { StepRow } from "./NetDiag";
import { WaitingNames } from "./RemotePorts";
import { Snippet } from "./Snippet";
import { openPort } from "./status";
import { Banner, Button } from "./ui";

/** Where the authority's key is kept, as each system calls it. */
export const KEY_STORE = { windows: "Windows Credential Manager", macos: "your Keychain", linux: "the Secret Service (GNOME Keyring or KWallet)" } as const;

const VERDICT_ICON = { ok: CircleCheck, warn: TriangleExclamationPoint, danger: CircleX } as const;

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
      notify({ tone: "danger", title: "Couldn't check local domains", description: toEngineError(e).message }, "failure");
    } finally {
      setChecking(false);
    }
  };
  const makeOne = async () => {
    setMaking(true);
    try {
      setStatus(await domainsApi.createAuthority());
      notify({ tone: "ok", title: "Made a new certificate authority" }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't make a certificate authority", description: toEngineError(e).message }, "failure");
    } finally {
      setMaking(false);
    }
  };

  const primary = !status.authority ? (
    <Button size="sm" variant="primary" icon={KeyRound} isPending={making} onPress={() => void makeOne()}>
      Make One
    </Button>
  ) : !status.trusted && status.trust?.runs ? (
    <Button size="sm" variant="primary" icon={ShieldCheck} onPress={() => setTrusting(true)}>
      Trust…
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
              {check || linux ? "Check Again" : "Check"}
            </Button>
            {first?.url && (
              <Button size="sm" icon={ExternalLink} onPress={() => openPort(first.url!)}>
                Open {first.name}
              </Button>
            )}
          </>
        }
      >
        {verdict.body}
      </Banner>
      <p className="visually-hidden" role="status">
        {checking ? "Checking local domains" : check ? `${verdict.title}. ${steps[3].summary}` : ""}
      </p>
      <ol className="steps trace-steps" aria-label="Setting up local domains" aria-busy={checking || status.starting || undefined}>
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
  return (
    <ol className="engine-changes" aria-label={label}>
      {plan.steps.map((step, i) => (
        <li key={i} className="engine-change">
          <StepIcon step={step} />
          <span className="engine-change-text">
            {step.kind === "windowsStore" ? (
              <>
                <span className="engine-change-what">
                  <span className="engine-change-word">{step.add ? "Adds it to" : "Takes it out of"}</span> {step.shown}
                </span>
                <span className="subtle mono" translate="no">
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
                <Snippet text={step.command} label={`Copy the command to ${step.what.toLowerCase()}`} lang="shellscript" />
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
          ? { tone: "ok", title: "This computer trusts Quayside's certificate authority", description: "Names open over HTTPS without a warning. Restart a browser that was open to have it read the change." }
          : { tone: "warn", title: "It was added, but this computer doesn't trust it yet", description: "Check Again after a moment, or restart Quayside." },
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
                Trust Quayside's certificate authority?
              </Heading>
              <div className="dialog-body">
                <p>
                  <span className="mono" translate="no">
                    {authority.name}
                  </span>{" "}
                  signs only names under <span className="mono">.localhost</span>. Trusting it lets browsers open names such as{" "}
                  <span className="mono" translate="no">
                    {status.routes.find((r) => r.url)?.name ?? "web.shop.localhost"}
                  </span>{" "}
                  over HTTPS without a warning.
                </p>
                <PlanList plan={plan} label="What will change" />
                {plan.asks && (
                  <p className="domains-asks">
                    <Lock size={14} aria-hidden="true" /> {plan.asks}
                  </p>
                )}
                <p className="subtle">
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
                  Cancel
                </Button>
                <Button variant="primary" icon={ShieldCheck} isPending={busy} onPress={() => void trust(close)}>
                  Trust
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
      notify({ tone: "ok", title: `Removed ${authority.name}`, description: status.on ? "Names keep opening over HTTP. Make One starts HTTPS with a new one." : undefined }, "success");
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
                Remove {authority.name}?
              </Heading>
              <div className="dialog-body">
                {linux ? (
                  <p>Run these first, to take it out of the places you trusted it. Quayside can't change Linux's certificate stores itself.</p>
                ) : (
                  <p>Browsers stop trusting the names' certificates. {status.on ? "HTTPS stops until a new one is made; names keep opening over HTTP." : ""}</p>
                )}
                <PlanList plan={plan} label={linux ? "Run first" : "What will change"} />
                <ol className="engine-changes" aria-label="Then Quayside">
                  <li className="engine-change">
                    <KeyRound className="engine-change-icon" size={16} aria-hidden="true" />
                    <span className="engine-change-text">
                      <span className="engine-change-what">
                        <span className="engine-change-word">Deletes</span> its key from {KEY_STORE[status.os]}
                      </span>
                    </span>
                  </li>
                  <li className="engine-change">
                    <Trash2 className="engine-change-icon" size={16} aria-hidden="true" />
                    <span className="engine-change-text">
                      <span className="engine-change-what">
                        <span className="engine-change-word">Deletes</span> its certificate from Quayside's data folder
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
                  Cancel
                </Button>
                <Button variant="danger" icon={Trash2} isPending={busy} onPress={() => void remove(close)}>
                  Remove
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
  const { notify } = useActivity();
  const [removing, setRemoving] = useState(false);
  const authority = status.authority;
  if (!authority) return null;
  const copy = () => void navigator.clipboard.writeText(authority.certificate).then(() => notify({ tone: "ok", title: "Copied the certificate" }, "info"));
  return (
    <span className="domains-authority-actions">
      <Button size="sm" icon={Copy} onPress={copy}>
        Copy Certificate
      </Button>
      <Button size="sm" variant="quiet" icon={Trash2} onPress={() => setRemoving(true)}>
        Remove…
      </Button>
      <RemoveAuthorityDialog status={status} isOpen={removing} onOpenChange={setRemoving} />
    </span>
  );
}

export function AuthorityFacts({ status }: { status: DomainsStatus }) {
  const authority = status.authority;
  if (!authority) return null;
  const until = new Date(authority.notAfterMs).toLocaleDateString([], { year: "numeric", month: "short", day: "numeric" });
  return (
    <span className="domains-authority">
      <span className="mono" translate="no">
        {authority.name}
      </span>
      <span className="subtle">
        {status.on ? (status.trusted ? "Trusted here" : "Not trusted here yet") : "Turn on Local domains to use it"} · Lasts until {until}
      </span>
      <span className="subtle mono domains-fingerprint" translate="no" title={`SHA-256 ${authority.sha256}`}>
        SHA-256 {authority.sha256}
      </span>
    </span>
  );
}

/** What a name opens, in a few words: "shop-web-1, port 80". */
export function opensText(r: Pick<DomainRoute, "container" | "containerPort" | "app" | "service">): string {
  return r.app && r.service ? `${r.service} in ${r.app} (${r.container}, port ${r.containerPort})` : `${r.container}, port ${r.containerPort}`;
}

/** Names in order, each wildcard right after the name it covers: docs.localhost, then *.docs.localhost. */
function inOrder(routes: DomainRoute[]): DomainRoute[] {
  const base = (r: DomainRoute) => (r.name.startsWith("*.") ? r.name.slice(2) : r.name);
  return [...routes].sort((a, b) => base(a).localeCompare(base(b)) || Number(a.name.startsWith("*.")) - Number(b.name.startsWith("*.")));
}

/** Every name, each opening its container in the browser, and what got in the way of others. */
export function NamesList({ status }: { status: DomainsStatus }) {
  const navigate = useNavigate();
  const waiting = status.waiting ?? [];
  return (
    <div className="domains-names">
      {status.routes.length === 0 && waiting.length > 0 ? null : status.routes.length === 0 ? (
        <p className="subtle">
          No container has a name yet. A running container that publishes a web port gets one: <span className="mono">&lt;service&gt;.&lt;app&gt;.localhost</span> for a service in an
          app, <span className="mono">&lt;container&gt;.localhost</span> for any container, and the names in a <span className="mono">dev.quayside.domain</span> label.
        </p>
      ) : (
        <ul className="domains-name-list" aria-label="Names">
          {inOrder(status.routes).map((r) => (
            <li key={r.name} className="domains-name">
              <Globe size={14} className="domains-name-icon" aria-hidden="true" />
              {r.url ? (
                <Button variant="quiet" size="sm" className="domains-name-link mono" onPress={() => openPort(r.url!)} aria-label={`Open ${r.name}`}>
                  <span translate="no">{r.name}</span>
                </Button>
              ) : (
                <span className="mono domains-name-text" translate="no" title="Every name under it">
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
                <span className="mono" translate="no">
                  {c.name}
                </span>{" "}
                opens {c.keptFor}, so <span translate="no">{c.container}</span> doesn't get it.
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
          Show {pluralize(status.routes.length, "Name")} on the Ports Page
        </Button>
      )}
    </div>
  );
}

/** The hosts-file lines for programs that don't know .localhost, and the command that adds them. Quayside never edits the file. */
export function HostsDialog({ status, isOpen, onOpenChange }: { status: DomainsStatus; isOpen: boolean; onOpenChange: (open: boolean) => void }) {
  // Read each time it opens: someone may have just run the command.
  const read = useQuery({ queryKey: ["local-domains-hosts"], queryFn: domainsApi.hosts, enabled: isOpen, staleTime: 0, gcTime: 0, refetchOnWindowFocus: false });
  const hosts: DomainHosts | undefined = read.data;
  const error = read.error ? toEngineError(read.error).message : null;
  const admin = status.os === "windows" ? "Run this command in PowerShell opened as an administrator." : "Run this command in a terminal; sudo asks for your password.";
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={onOpenChange} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                Names for other programs
              </Heading>
              <div className="dialog-body">
                <p>
                  Browsers and curl find every <span className="mono">.localhost</span> name on their own. Programs that ask the system, such as most SDKs and command-line tools, need
                  the names in the hosts file. Changing it needs an administrator, so Quayside shows the lines and never edits the file.
                </p>
                {error && (
                  <p className="field-error" role="alert">
                    {error}
                  </p>
                )}
                {!hosts && !error && <p className="subtle">Reading the hosts file…</p>}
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
                          <span translate="no">{hosts.present.join(", ")}</span> {hosts.present.length === 1 ? "is" : "are"} already in{" "}
                          <span className="mono" translate="no">
                            {hosts.path}
                          </span>
                          .
                        </span>
                      </p>
                    )}
                    {hosts.command ? (
                      <>
                        <p>
                          {pluralize(hosts.missing.length, "name")} to add. {admin}
                        </p>
                        <Snippet text={hosts.command} label="Copy the command that adds them" lang={status.os === "windows" ? "powershell" : "shellscript"} />
                        <details className="domains-details">
                          <summary>The lines it adds</summary>
                          <pre className="detail-block mono" translate="no">
                            {hosts.lines.join("\n")}
                          </pre>
                        </details>
                      </>
                    ) : (
                      hosts.missing.length === 0 && hosts.present.length > 0 && <p className="subtle">Every name is in the hosts file.</p>
                    )}
                    {hosts.wildcards.length > 0 && (
                      <p className="subtle">
                        {hosts.wildcards.join(", ")} can't go in a hosts file, which holds whole names. Add each name under it that a program uses.
                      </p>
                    )}
                    <details className="domains-details">
                      <summary>Take the lines out again</summary>
                      <Snippet text={hosts.removeCommand} label="Copy the command that takes them out" lang={status.os === "windows" ? "powershell" : "shellscript"} />
                    </details>
                  </>
                )}
              </div>
              <div className="dialog-actions">
                <Button variant="primary" autoFocus onPress={close}>
                  Done
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
