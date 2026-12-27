import { Building2, RefreshCw, TriangleAlert } from "lucide-react";
import { useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { loadPolicy, policyGroups, policyValue, scopeText, usePolicy, type PolicyIssue } from "../lib/policy";
import { Button } from "./ui";

const plural = (n: number, noun: string) => `${n} ${noun}${n === 1 ? "" : "s"}`;

function Skipped({ issues }: { issues: PolicyIssue[] }) {
  return (
    <section className="policy-group" aria-labelledby="policy-skipped">
      <h3 id="policy-skipped" className="policy-group-title">
        Skipped
      </h3>
      <p className="policy-note">Quayside doesn't apply these. Nothing else in the policy is affected.</p>
      <ul className="policy-skipped">
        {issues.map((i) => (
          <li key={`${i.source}|${i.key}|${i.problem}`}>
            <TriangleAlert size={14} className="policy-skipped-icon" aria-hidden="true" />
            <span>
              {i.key ? (
                <code className="mono" translate="no">
                  {i.key}
                </code>
              ) : (
                <span className="mono policy-where" translate="no">
                  {i.source}
                </span>
              )}{" "}
              {i.problem}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** The policy in effect: every key with where it's set, secrets masked, then anything skipped. */
export function PolicyDialog({ isOpen, onOpenChange }: { isOpen: boolean; onOpenChange: (open: boolean) => void }) {
  const policy = usePolicy();
  const [reading, setReading] = useState(false);
  const readAgain = async () => {
    setReading(true);
    await loadPolicy(true);
    setReading(false);
  };
  const skipped = policy ? [...policy.unknown, ...policy.issues] : [];
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={onOpenChange} isDismissable>
      <Modal className="modal modal-wide policy-modal">
        <Dialog className="dialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                Managed settings
              </Heading>
              <div className="dialog-body policy-body" tabIndex={0} role="region" aria-label="Policy keys">
                {!policy || !policy.managed ? (
                  <p>Your organization hasn't set a policy for Quayside on this computer.</p>
                ) : (
                  <>
                    <p>Your organization set these for Quayside. Settings it locks show a lock and can't be changed here. Secret values stay masked.</p>
                    <ul className="policy-sources" aria-label="Where the policy comes from">
                      {policy.sources
                        .filter((s) => s.keys > 0)
                        .map((s) => (
                          <li key={s.location}>
                            <Building2 size={14} aria-hidden="true" />
                            <span className="mono policy-where" translate="no" title={s.location}>
                              {s.location}
                            </span>
                            <span className="subtle">
                              {scopeText(s.scope)} · {plural(s.keys, "key")}
                            </span>
                          </li>
                        ))}
                    </ul>
                    {(() => {
                      // One place sets everything on most computers; only name it per key when there are more.
                      const several = policy.sources.filter((s) => s.keys > 0).length > 1;
                      return (
                        <table className="policy-table" aria-label="Keys in the policy">
                          <thead>
                            <tr>
                              <th scope="col">Key</th>
                              <th scope="col">Value</th>
                              {several && <th scope="col">Set in</th>}
                            </tr>
                          </thead>
                          {policyGroups(policy.entries).map((g) => (
                            <tbody key={g.group}>
                              <tr className="policy-table-group">
                                <th scope="rowgroup" colSpan={several ? 3 : 2}>
                                  {g.title}
                                </th>
                              </tr>
                              {g.entries.map((e) => (
                                <tr key={e.key}>
                                  <th scope="row" className="mono" translate="no">
                                    {e.key}
                                  </th>
                                  <td>
                                    <span className="mono" translate="no">
                                      {policyValue(e.value)}
                                    </span>
                                    {e.secret && <span className="tag policy-masked">Masked</span>}
                                  </td>
                                  {several && (
                                    <td className="policy-where-cell">
                                      <span className="mono policy-where truncate" translate="no" title={e.source}>
                                        {e.source}
                                      </span>
                                    </td>
                                  )}
                                </tr>
                              ))}
                            </tbody>
                          ))}
                        </table>
                      );
                    })()}
                  </>
                )}
                {skipped.length > 0 && <Skipped issues={skipped} />}
                {policy && policy.sources.length > 0 && <p className="policy-note">Read in {policy.readMs < 0.1 ? "under 0.1" : policy.readMs.toFixed(1)} ms. Quayside reads it again when it starts.</p>}
              </div>
              <div className="dialog-actions">
                <Button icon={RefreshCw} isPending={reading} onPress={() => void readAgain()}>
                  Read Again
                </Button>
                <Button variant="primary" autoFocus onPress={close}>
                  Close
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Settings > About's row when a policy is in effect: View Policy opens the dialog. */
export function ViewPolicy() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size="sm" icon={Building2} onPress={() => setOpen(true)}>
        View Policy
      </Button>
      <PolicyDialog isOpen={open} onOpenChange={setOpen} />
    </>
  );
}
