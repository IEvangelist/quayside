import { useQueryClient } from "@tanstack/react-query";
import { Box, Check, CircleCheck, CircleDashed, CircleX, Cpu, FolderLock, FolderOpen, Globe, Info, KeyRound, MoreHorizontal, Plus, RefreshCw, ShieldCheck, SquareTerminal, Trash2, TriangleExclamationPoint, Unplug, X } from "lucide-react";
import { useState } from "react";
import { Checkbox, Dialog, Heading, Input, Label, Modal, ModalOverlay, Text, TextArea, TextField } from "react-aria-components";
import { useNavigate } from "react-router";
import { PageHeading } from "../components/PageHeading";
import { Section } from "../components/Section";
import { Snippet } from "../components/Snippet";
import { Lamp, type LampSpec } from "../components/status";
import { ActionMenu, Banner, Button, EmptyState, IconButton, PlayIcon, Segmented, SkeletonRows, StopIcon } from "../components/ui";
import { useActivity } from "../lib/activity";
import { api, engineNames, type EngineErrorPayload, type McpPolicyLevel, type Sandbox, type SandboxAgent, type SandboxIsolation } from "../lib/api";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatRelative, pluralize } from "../lib/format";
import { MCP_AGENTS, MCP_POLICIES_KEY, MCP_POLICY_LEVELS, mcpPolicyLevel, useMcpPolicies, useMcpStatus } from "../lib/mcp";
import { mcpDefault, usePolicy } from "../lib/policy";
import { platform } from "../lib/platform";
import { hostProblem, isolationKey, networkSummary, parseHosts, runtimeLabel, sandboxesKey, sandboxSnippet, useSandboxes, useSandboxIsolation } from "../lib/sandboxes";
import { useUi } from "../lib/ui";

const FOLDER_EXAMPLE = { windows: String.raw`C:\projects\app`, macos: "/Users/you/projects/app", linux: "/home/you/projects/app" }[platform];

function sandboxLamp(s: Sandbox): LampSpec {
  if (s.status === "otherEngine") return { tone: "idle", label: `On ${engineNames[s.engine]}`, icon: Unplug };
  if (s.needsReview) return { tone: "warn", label: "Needs review", icon: CircleDashed };
  if (s.status === "running") return { tone: "ok", label: "Running", icon: CircleCheck };
  if (s.status === "stopped") return { tone: "idle", label: "Stopped", icon: CircleDashed };
  return { tone: "idle", label: "Not started", icon: CircleDashed };
}

function useRefresh() {
  const client = useQueryClient();
  const engine = useActiveKind();
  return () => {
    void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
    void client.invalidateQueries({ queryKey: [engine, "containers"] });
  };
}

/** The runtimes that give containers their own kernel on this engine, each checked by starting one. */
function IsolationSection({ isolation, loading }: { isolation: SandboxIsolation | undefined; loading: boolean }) {
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [checking, setChecking] = useState<string | null>(null);
  const check = async (runtime: string | null) => {
    setChecking(runtime ?? "");
    try {
      client.setQueryData(isolationKey(engine), await api.sandboxCheck(engine, runtime));
    } catch (e) {
      notify({ tone: "danger", title: "The isolation check didn't run", description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setChecking(null);
    }
  };
  return (
    <Section title="Isolation" count={isolation?.runtimes.length}>
      {loading ? (
        <SkeletonRows rows={1} label="Reading the engine's runtimes" />
      ) : !isolation || isolation.reason ? (
        <Banner tone="info" icon={Info} title={`${engineNames[engine]} can't run sandboxes here`}>
          {isolation?.reason ?? "Quayside couldn't read the engine's runtimes."}
        </Banner>
      ) : (
        <ul className="storage-rows" aria-label="Runtimes that give containers their own kernel">
          {isolation.runtimes.map((r) => {
            const lamp: LampSpec = !r.check
              ? { tone: "idle", label: "Not checked", icon: CircleDashed }
              : r.check.ok
                ? { tone: "ok", label: "Own kernel", icon: CircleCheck }
                : { tone: "danger", label: "Didn't isolate", icon: CircleX };
            return (
              <li key={r.name ?? r.kind} className="storage-row">
                <span className="fact-icon" aria-hidden="true">
                  <Cpu size={16} />
                </span>
                <span className="storage-row-text">
                  <span className="storage-row-title">{runtimeLabel(r.kind, r.name)}</span>
                  <span className="subtle">{r.check?.message ?? "Check starts one small container with it and one without, and compares their kernels."}</span>
                </span>
                <Lamp spec={lamp} />
                <Button size="sm" variant="quiet" icon={ShieldCheck} isPending={checking === (r.name ?? "")} isDisabled={checking !== null} onPress={() => void check(r.name)}>
                  {r.check ? "Check Again" : "Check"}
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </Section>
  );
}

type ShareRow = { id: number; host: string; target: string; writable: boolean };
let nextRow = 1;

/** Describes a new sandbox. Saving it opens the review; nothing runs before that. */
function NewSandboxDialog({ isolation, onClose, onCreated }: { isolation: SandboxIsolation; onClose: () => void; onCreated: (s: Sandbox) => void }) {
  const engine = useActiveKind();
  const verified = isolation.runtimes.filter((r) => r.check?.ok);
  const [name, setName] = useState("");
  const [image, setImage] = useState("ubuntu:24.04");
  const [runtime, setRuntime] = useState(verified[0]?.name ?? "");
  const [mode, setMode] = useState<"off" | "allow">("off");
  const [hosts, setHosts] = useState("");
  const [shares, setShares] = useState<ShareRow[]>([]);
  const [submitted, setSubmitted] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const hostList = parseHosts(hosts);
  const hostErrors = hostList.map(hostProblem).filter(Boolean) as string[];
  const nameProblem = /^[A-Za-z0-9][A-Za-z0-9 _.-]{0,39}$/.test(name.trim()) ? null : "Use up to 40 letters, numbers, spaces, _ . or -, starting with a letter or number.";
  const networkProblem = mode === "allow" && hostList.length === 0 ? "List at least one host, or turn the network off." : hostErrors[0] ?? null;
  const shareProblem = (row: ShareRow) => (!row.host.trim() ? "Choose a folder on this computer." : !row.target.trim().startsWith("/") || row.target.trim() === "/" ? "Use a full path in the sandbox, like /work." : null);
  const problems = [nameProblem, networkProblem, image.trim() ? null : "Enter an image.", ...shares.map(shareProblem)].filter(Boolean);

  const submit = async () => {
    setSubmitted(true);
    if (problems.length) return;
    setPending(true);
    setError(null);
    try {
      const made = await api.sandboxCreate(engine, {
        name: name.trim(),
        image: image.trim(),
        runtime: engine === "apple" ? null : runtime,
        network: mode === "off" ? { mode: "off" } : { mode: "allow", hosts: hostList },
        shares: shares.map((s) => ({ host: s.host.trim(), target: s.target.trim(), writable: s.writable })),
      });
      onCreated(made);
    } catch (e) {
      setError((e as EngineErrorPayload).message);
    } finally {
      setPending(false);
    }
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && !pending && onClose()} isDismissable={!pending}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form
            className="run-form"
            onSubmit={(event) => {
              event.preventDefault();
              void submit();
            }}
          >
            <div>
              <Heading slot="title" className="dialog-title">
                New Sandbox
              </Heading>
              <p className="muted">On {engineNames[engine]}. You review what it can reach before it starts.</p>
            </div>
            {error && (
              <Banner tone="danger" icon={TriangleExclamationPoint} title="The sandbox wasn't saved">
                {error}
              </Banner>
            )}
            <TextField className="field" value={name} onChange={setName} name="sandbox-name" autoFocus>
              <Label className="field-label">Name</Label>
              <Input className="input" placeholder="web-dev…" spellCheck={false} autoComplete="off" />
              {submitted && nameProblem && <Text slot="errorMessage" className="field-error">{nameProblem}</Text>}
            </TextField>
            <TextField className="field" value={image} onChange={setImage} name="sandbox-image">
              <Label className="field-label">Image</Label>
              <Input className="input mono" spellCheck={false} autoComplete="off" />
              <Text slot="description" className="field-description">
                Any image with /bin/sh. The sandbox keeps its own disk until you delete it.
              </Text>
            </TextField>
            {engine !== "apple" && (
              <div className="field">
                <span className="field-label">Kernel</span>
                <Segmented label="Runtime" value={runtime} onChange={setRuntime} options={verified.map((r) => ({ id: r.name ?? "", label: runtimeLabel(r.kind, r.name) }))} />
              </div>
            )}
            <fieldset className="run-section">
              <legend className="field-label">Network</legend>
              <Segmented<"off" | "allow">
                label="Network"
                value={mode}
                onChange={setMode}
                options={[
                  { id: "off", label: "Off" },
                  { id: "allow", label: "Only Listed Hosts" },
                ]}
              />
              {mode === "allow" && (
                <TextField className="field" value={hosts} onChange={setHosts} name="sandbox-hosts">
                  <Label className="field-label-sm">Allowed hosts</Label>
                  <TextArea className="input mono" rows={4} placeholder={"github.com\n*.npmjs.org\n140.82.112.0/20"} spellCheck={false} />
                  <Text slot="description" className="field-description">
                    One per line: a host name, *.domain for it and every name under it, an address or a range. Only ports 80 and 443, through Quayside's egress gateway.
                  </Text>
                </TextField>
              )}
              {(submitted || hosts) && networkProblem && <p className="field-error">{networkProblem}</p>}
            </fieldset>
            <fieldset className="run-section">
              <legend className="field-label">Folders</legend>
              <Text className="field-description">Share a folder like {FOLDER_EXAMPLE}. It's read-only unless you mark it writable.</Text>
              {shares.map((row) => {
                const problem = submitted || row.host || row.target ? shareProblem(row) : null;
                const update = (patch: Partial<ShareRow>) => setShares((list) => list.map((s) => (s.id === row.id ? { ...s, ...patch } : s)));
                return (
                  <div key={row.id} className="run-row-wrap">
                    <div className="run-row run-row-volume">
                      <Input className="input mono" aria-label="Folder on this computer" placeholder="Folder…" value={row.host} onChange={(e) => update({ host: e.target.value })} spellCheck={false} />
                      <span className="subtle" aria-hidden="true">
                        →
                      </span>
                      <Input className="input mono" aria-label="Path in the sandbox" placeholder="/work…" value={row.target} onChange={(e) => update({ target: e.target.value })} spellCheck={false} />
                      <Checkbox className="checkbox" isSelected={row.writable} onChange={(writable) => update({ writable })}>
                        {({ isSelected }) => (
                          <>
                            <span className="checkbox-box" aria-hidden="true">
                              {isSelected && <Check size={12} strokeWidth={3} />}
                            </span>
                            Writable
                          </>
                        )}
                      </Checkbox>
                      <IconButton size="sm" label="Remove folder" icon={X} onPress={() => setShares((list) => list.filter((s) => s.id !== row.id))} />
                    </div>
                    {problem && <p className="field-error">{problem}</p>}
                  </div>
                );
              })}
              <Button size="sm" variant="quiet" icon={Plus} onPress={() => setShares((list) => [...list, { id: nextRow++, host: "", target: "", writable: false }])}>
                Add Folder
              </Button>
            </fieldset>
            <div className="dialog-actions">
              <Button onPress={onClose} isDisabled={pending}>
                Cancel
              </Button>
              <Button type="submit" variant="primary" isPending={pending}>
                Review
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Everything the sandbox can reach and change, approved as one policy before it first starts. */
function ReviewDialog({ sandbox, onClose }: { sandbox: Sandbox; onClose: () => void }) {
  const engine = useActiveKind();
  const refresh = useRefresh();
  const { notify } = useActivity();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const approve = async () => {
    setPending(true);
    setError(null);
    try {
      await api.sandboxStart(engine, sandbox.id, sandbox.fingerprint);
      notify({ tone: "ok", title: `Started the sandbox ${sandbox.name}` }, "success");
      refresh();
      onClose();
    } catch (e) {
      setError((e as EngineErrorPayload).message);
      refresh();
    } finally {
      setPending(false);
    }
  };
  const icons = [Cpu, Globe, ...(sandbox.shares.length ? sandbox.shares.map((s) => (s.writable ? FolderOpen : FolderLock)) : [FolderLock]), KeyRound];
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && !pending && onClose()} isDismissable={!pending}>
      <Modal className="modal">
        <Dialog className="dialog">
          <Heading slot="title" className="dialog-title">
            {sandbox.needsReview ? `Review ${sandbox.name}` : `What ${sandbox.name} Can Reach`}
          </Heading>
          <div className="dialog-body">
            <p className="muted">
              <span className="mono">{sandbox.image}</span> on {engineNames[sandbox.engine]}. This is everything it can reach and change:
            </p>
            <ul className="sandbox-reach">
              {sandbox.reach.map((line, i) => {
                const Icon = icons[i] ?? Info;
                return (
                  <li key={line}>
                    <Icon size={16} aria-hidden="true" className="subtle" />
                    <span>{line}</span>
                  </li>
                );
              })}
            </ul>
            {error && (
              <Banner tone="danger" icon={TriangleExclamationPoint} title="The sandbox didn't start">
                {error}
              </Banner>
            )}
          </div>
          <div className="dialog-actions">
            {sandbox.needsReview ? (
              <>
                <Button onPress={onClose} isDisabled={pending}>
                  Cancel
                </Button>
                <Button variant="primary" icon={PlayIcon} isPending={pending} onPress={() => void approve()}>
                  Approve and Start
                </Button>
              </>
            ) : (
              <Button onPress={onClose}>Close</Button>
            )}
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Gives one agent a key to this sandbox, and only this sandbox. */
function HandOffDialog({ sandbox, onClose }: { sandbox: Sandbox; onClose: () => void }) {
  const engine = useActiveKind();
  const client = useQueryClient();
  const refresh = useRefresh();
  const status = useMcpStatus();
  const policies = useMcpPolicies();
  const managed = usePolicy();
  const { notify } = useActivity();
  const [agent, setAgent] = useState<SandboxAgent>(sandbox.agent?.agent ?? "vscode");
  const [key, setKey] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const target = { kind: "sandbox" as const, id: sandbox.id };
  const level = mcpPolicyLevel(policies.data ?? [], target, mcpDefault(managed, "sandbox") ?? "ask");
  const command = status.data?.command ?? "quayside";
  const where = MCP_AGENTS.find((a) => a.id === agent)?.where;

  const create = async () => {
    setPending(true);
    try {
      const handed = await api.sandboxHandOff(engine, sandbox.id, agent);
      setKey(handed.key);
      void client.invalidateQueries({ queryKey: MCP_POLICIES_KEY });
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't hand ${sandbox.name} to an agent`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setPending(false);
    }
  };
  const revoke = async () => {
    try {
      await api.sandboxRevoke(engine, sandbox.id);
      setKey(null);
      notify({ tone: "ok", title: `Revoked the agent's access to ${sandbox.name}` }, "success");
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: "Access wasn't revoked", description: (e as EngineErrorPayload).message }, "failure");
    }
  };
  const setLevel = async (next: McpPolicyLevel) => {
    try {
      client.setQueryData(MCP_POLICIES_KEY, await api.mcpSetPolicy(target, next));
    } catch (e) {
      notify({ tone: "danger", title: "The policy wasn't changed", description: (e as EngineErrorPayload).message }, "failure");
    }
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <Heading slot="title" className="dialog-title">
            Hand {sandbox.name} to an Agent
          </Heading>
          <div className="dialog-body sandbox-handoff">
            <p className="muted">
              The agent gets four tools for this sandbox (read it, start it, stop it, run commands in it) and nothing else in Quayside. Its key replaces any earlier one.
            </p>
            {!status.data?.enabled && (
              <Banner tone="warn" icon={Info} title="The MCP server is off">
                Turn it on on the AI page, or the agent can't connect.
              </Banner>
            )}
            <div className="field">
              <span className="field-label">Agent</span>
              <Segmented<SandboxAgent>
                label="Agent"
                value={agent}
                onChange={(a) => {
                  setAgent(a);
                  setKey(null);
                }}
                options={MCP_AGENTS.map((a) => ({ id: a.id, label: a.label }))}
              />
            </div>
            {key ? (
              <>
                <Snippet text={sandboxSnippet(agent, command, sandbox, key)} label="Copy configuration" ariaLabel={`${sandbox.name} configuration`} />
                <p className="field-description">
                  {where} The configuration holds a key, shown only now: keep it in your private settings, and don't commit it or paste it into a prompt.
                </p>
              </>
            ) : (
              <Button variant="primary" icon={KeyRound} isDisabled={pending} onPress={() => void create()}>
                {sandbox.agent ? "Make a New Key" : "Make a Key"}
              </Button>
            )}
            <div className="field">
              <span className="field-label">Changes inside it</span>
              <Segmented<McpPolicyLevel> label={`Agents in ${sandbox.name}`} value={level} options={MCP_POLICY_LEVELS} onChange={(l) => void setLevel(l)} />
              <Text className="field-description">Allow Changes lets the agent start, stop and run commands without a dialog. It applies to this sandbox only.</Text>
            </div>
          </div>
          <div className="dialog-actions">
            {sandbox.agent && (
              <Button variant="danger" onPress={() => void revoke()}>
                Revoke Access
              </Button>
            )}
            <Button onPress={onClose}>Done</Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function SandboxRow({ sandbox, onReview, onHandOff }: { sandbox: Sandbox; onReview: () => void; onHandOff: () => void }) {
  const engine = useActiveKind();
  const refresh = useRefresh();
  const navigate = useNavigate();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [pending, setPending] = useState(false);
  const here = sandbox.status !== "otherEngine";
  const running = sandbox.status === "running";

  const run = async (verb: string, action: () => Promise<unknown>) => {
    setPending(true);
    try {
      await action();
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't ${verb} ${sandbox.name}`, description: (e as EngineErrorPayload).message }, "failure");
      refresh();
    } finally {
      setPending(false);
    }
  };
  const remove = async () => {
    const ok = await confirm({
      title: `Delete ${sandbox.name}?`,
      body: "Its container, its disk and everything on it are deleted, and any agent's key stops working. Shared folders on this computer are left as they are.",
      confirmLabel: "Delete Sandbox",
    });
    if (ok) await run("delete", () => api.sandboxRemove(engine, sandbox.id));
  };

  return (
    <li className="storage-row sandbox-row">
      <span className="fact-icon" aria-hidden="true">
        <Box size={16} />
      </span>
      <span className="storage-row-text">
        <span className="storage-row-title">{sandbox.name}</span>
        <span className="sandbox-tags">
          <span className="mono subtle" translate="no">
            {sandbox.image}
          </span>
          <span className="tag">{runtimeLabel(sandbox.isolation, sandbox.runtime)}</span>
          <span className="tag">{networkSummary(sandbox.network)}</span>
          <span className="tag">{sandbox.shares.length ? pluralize(sandbox.shares.length, "folder") : "No folders"}</span>
          {sandbox.agent && <span className="tag" data-tone="warn">{`Handed to an agent ${formatRelative(sandbox.agent.sinceMs / 1000)}`}</span>}
        </span>
      </span>
      <Lamp spec={sandboxLamp(sandbox)} />
      {here &&
        (sandbox.needsReview ? (
          <Button size="sm" variant="primary" icon={ShieldCheck} onPress={onReview}>
            Review and Start
          </Button>
        ) : running ? (
          <Button size="sm" icon={StopIcon} isPending={pending} onPress={() => void run("stop", () => api.sandboxStop(engine, sandbox.id))}>
            Stop
          </Button>
        ) : (
          <Button size="sm" icon={PlayIcon} isPending={pending} onPress={() => void run("start", () => api.sandboxStart(engine, sandbox.id))}>
            Start
          </Button>
        ))}
      <ActionMenu
        label={`${sandbox.name} actions`}
        actions={[
          { id: "terminal", label: "Open Terminal", icon: SquareTerminal, disabled: !running },
          { id: "review", label: "What It Can Reach", icon: ShieldCheck },
          { id: "agent", label: "Hand to Agent", icon: KeyRound, disabled: !here || sandbox.needsReview },
          { id: "delete", label: "Delete Sandbox", icon: Trash2, danger: true, disabled: !here, separatorBefore: true },
        ]}
        onAction={(id) => {
          if (id === "terminal") navigate(`/containers/${encodeURIComponent(sandbox.container)}?tab=terminal`);
          else if (id === "review") onReview();
          else if (id === "agent") onHandOff();
          else if (id === "delete") void remove();
        }}
        trigger={<IconButton size="sm" icon={MoreHorizontal} label={`More actions for ${sandbox.name}`} />}
      />
    </li>
  );
}

export function SandboxesPage() {
  const { active } = useEngine();
  const sandboxes = useSandboxes();
  const isolation = useSandboxIsolation(active?.kind ?? null);
  const refresh = useRefresh();
  const [creating, setCreating] = useState(false);
  const [reviewing, setReviewing] = useState<Sandbox | null>(null);
  const [handing, setHanding] = useState<Sandbox | null>(null);
  const canCreate = !!isolation.data && !isolation.data.reason && isolation.data.runtimes.some((r) => r.check?.ok);
  const list = sandboxes.data ?? [];
  const current = (s: Sandbox | null) => (s ? (list.find((x) => x.id === s.id) ?? s) : null);

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>Sandboxes</PageHeading>
          {sandboxes.data && <span className="page-meta">{pluralize(list.length, "sandbox", "sandboxes")}</span>}
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={RefreshCw} isPending={sandboxes.isRefetching} onPress={() => void sandboxes.refetch()}>
            Refresh
          </Button>
          <Button variant="primary" icon={Plus} isDisabled={!canCreate} onPress={() => setCreating(true)}>
            New Sandbox
          </Button>
        </div>
      </header>
      <p className="muted page-lede">
        A sandbox is a container on its own kernel, with no network unless you list hosts, and only the folders you name. You approve what it can reach before it starts, and you can hand it to one agent.
      </p>

      <IsolationSection isolation={isolation.data} loading={isolation.isPending} />
      {!canCreate && isolation.data && !isolation.data.reason && <p className="setting-hint">Check a runtime above before making a sandbox with it.</p>}

      <Section title="Sandboxes" count={sandboxes.data ? list.length : undefined}>
        {sandboxes.isPending ? (
          <SkeletonRows rows={2} label="Loading sandboxes" />
        ) : sandboxes.error ? (
          <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't list sandboxes" actions={<Button size="sm" onPress={() => void refresh()}>Try Again</Button>}>
            {sandboxes.error.message}
          </Banner>
        ) : list.length === 0 ? (
          <EmptyState title="No sandboxes yet">{canCreate ? "Make one with New Sandbox." : "Sandboxes need a runtime that gives containers their own kernel."}</EmptyState>
        ) : (
          <ul className="storage-rows" aria-label="Sandboxes">
            {list.map((s) => (
              <SandboxRow key={s.id} sandbox={s} onReview={() => setReviewing(s)} onHandOff={() => setHanding(s)} />
            ))}
          </ul>
        )}
      </Section>

      {creating && isolation.data && (
        <NewSandboxDialog
          isolation={isolation.data}
          onClose={() => setCreating(false)}
          onCreated={(s) => {
            setCreating(false);
            refresh();
            setReviewing(s);
          }}
        />
      )}
      {reviewing && <ReviewDialog sandbox={current(reviewing)!} onClose={() => setReviewing(null)} />}
      {handing && <HandOffDialog sandbox={current(handing)!} onClose={() => setHanding(null)} />}
    </div>
  );
}
