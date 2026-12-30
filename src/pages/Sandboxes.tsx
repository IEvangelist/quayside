import { useQueryClient } from "@tanstack/react-query";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Box, Camera, Check, ChevronRight, CircleCheck, CircleDashed, CircleDot, CircleX, Cpu, FileCode, FlaskConical, FolderOpen, Info, KeyRound, MoreHorizontal, Plus, RefreshCw, ServerCog, ShieldCheck, Sparkles, SquareTerminal, Trash2, TriangleExclamationPoint, Unplug, X } from "lucide-react";
import { useId, useState } from "react";
import { Button as AriaButton, Checkbox, Dialog, Heading, Input, Label, Link, Modal, ModalOverlay, Radio, RadioGroup, Text, TextArea, TextField } from "react-aria-components";
import { useNavigate } from "react-router";
import { PageHeading } from "../components/PageHeading";
import { MicrovmSection } from "../components/MicrovmSetup";
import { EgressCards, KeyRow } from "../components/SandboxParts";
import { ReviewDialog, useStartSandbox, useStopSandbox } from "../components/SandboxStart";
import { Section } from "../components/Section";
import { Snippet } from "../components/Snippet";
import { Lamp, type LampSpec } from "../components/status";
import { ActionMenu, Banner, Button, DialogBody, EmptyState, IconButton, PlayIcon, Segmented, SkeletonRows, StopIcon } from "../components/ui";
import { useActivity } from "../lib/activity";
import { api, engineNames, type EngineErrorPayload, type McpPolicyLevel, type NewSandbox, type Sandbox, type SandboxAgent, type SandboxIsolation, type SandboxLimits } from "../lib/api";
import { useActiveKind, useEngine } from "../lib/engine";
import { useFeature } from "../lib/features";
import { formatRelative } from "../lib/format";
import { T, t, useT } from "../lib/i18n";
import { MCP_AGENTS, MCP_POLICIES_KEY, MCP_POLICY_LEVELS, mcpPolicyLevel, useMcpPolicies, useMcpStatus } from "../lib/mcp";
import { isMicrovm, machineSummary, MICROVM_DEFAULTS, useMicrovmSetup, type MicrovmSetup } from "../lib/microvm";
import { mcpDefault, usePolicy } from "../lib/policy";
import { platform } from "../lib/platform";
import { useUi } from "../lib/ui";
import {
  CHOOSE_DEVCONTAINER,
  CHOOSE_PROJECT,
  devcontainerSandbox,
  freeName,
  hostProblem,
  installHosts,
  isolationKey,
  keysRefusal,
  limitsFor,
  limitsProblem,
  MICROVM_CPUS,
  microvmProblem,
  networkSummary,
  parseHosts,
  portProblem,
  portsRefusal,
  presetSandbox,
  runtimeLabel,
  sandboxApi,
  sandboxesKey,
  sandboxSnippet,
  useEgressRequests,
  useSandboxes,
  useSandboxIsolation,
  useSandboxPresets,
  WORKSPACE,
  type DevcontainerPlan,
  type SandboxPreset,
} from "../lib/sandboxes";
import { MAIN_LIST } from "../lib/queryDefaults";

const FOLDER_EXAMPLE = { windows: String.raw`C:\projects\app`, macos: "/Users/you/projects/app", linux: "/home/you/projects/app" }[platform];

/** "A or B or C" and "A and B", with the word in the window's language. */
const orList = (items: string[]) => (items.length ? items.reduce((a, b) => t("sandboxes.join.or", "{{a}} or {{b}}", { a, b })) : "");
const andList = (items: string[]) => (items.length ? items.reduce((a, b) => t("sandboxes.join.and", "{{a}} and {{b}}", { a, b })) : "");

function sandboxLamp(s: Sandbox): LampSpec {
  if (s.status === "otherEngine") return { tone: "idle", label: t("sandboxes.lamp.otherEngine", "On {{engine}}", { engine: engineNames[s.engine] }), icon: Unplug };
  if (s.needsReview) return { tone: "warn", label: t("sandboxes.lamp.needsReview", "Needs review"), icon: CircleDashed };
  if (s.status === "running") return { tone: "ok", label: t("sandboxes.lamp.running", "Running"), icon: CircleCheck };
  if (s.status === "stopped") return { tone: "idle", label: t("sandboxes.lamp.stopped", "Stopped"), icon: CircleDashed };
  return { tone: "idle", label: t("sandboxes.lamp.notStarted", "Not started"), icon: CircleDashed };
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
  const t = useT();
  const engine = useActiveKind();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [checking, setChecking] = useState<string | null>(null);
  const check = async (runtime: string | null) => {
    setChecking(runtime ?? "");
    try {
      client.setQueryData(isolationKey(engine), await api.sandboxCheck(engine, runtime));
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxes.isolation.checkFailed", "The isolation check didn't run"), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setChecking(null);
    }
  };
  return (
    <Section title={t("sandboxes.isolation.title", "Isolation")} count={isolation?.runtimes.length}>
      {loading ? (
        <SkeletonRows rows={1} label={t("sandboxes.isolation.loading", "Reading the engine's runtimes")} />
      ) : !isolation || isolation.reason ? (
        <Banner tone="info" icon={Info} title={t("sandboxes.isolation.unavailable", "{{engine}} can't run sandboxes here", { engine: engineNames[engine] })}>
          {isolation?.reason ?? t("sandboxes.isolation.unread", "Quayside couldn't read the engine's runtimes.")}
        </Banner>
      ) : (
        <ul className="storage-rows" aria-label={t("sandboxes.isolation.list", "Runtimes that give containers their own kernel")}>
          {isolation.runtimes.map((r) => {
            const lamp: LampSpec = !r.check
              ? { tone: "idle", label: t("sandboxes.isolation.notChecked", "Not checked"), icon: CircleDashed }
              : r.check.ok
                ? { tone: "ok", label: t("sandboxes.isolation.ownKernel", "Own kernel"), icon: CircleCheck }
                : { tone: "danger", label: t("sandboxes.isolation.notIsolated", "Didn't isolate"), icon: CircleX };
            return (
              <li key={r.name ?? r.kind} className="storage-row">
                <span className="fact-icon" aria-hidden="true">
                  <Cpu size={16} />
                </span>
                <span className="storage-row-text">
                  <span className="storage-row-title">{runtimeLabel(r.kind, r.name)}</span>
                  <span className="subtle">{r.check?.message ?? t("sandboxes.isolation.checkHint", "Check starts one small container with it and one without, and compares their kernels.")}</span>
                </span>
                <Lamp spec={lamp} />
                <Button size="sm" variant="quiet" icon={ShieldCheck} isPending={checking === (r.name ?? "")} isDisabled={checking !== null} onPress={() => void check(r.name)}>
                  {r.check ? t("sandboxes.isolation.checkAgain", "Check Again") : t("sandboxes.isolation.check", "Check")}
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
type PortRow = { id: number; port: string; hostPort: string };
let nextRow = 1;

/** Where a new sandbox starts from: nothing, an agent preset or a devcontainer.json. */
type Start = { kind: "blank" } | { kind: "preset"; preset: SandboxPreset } | { kind: "devcontainer" };

function startLine(p: SandboxPreset) {
  const [first = "", ...rest] = p.hosts;
  return t(
    "sandboxes.start.preset",
    {
      "=0": "{{vendor}}. Reaches {{host}}; reads {{keys}}.",
      one: "{{vendor}}. Reaches {{host}} and {{count}} more host; reads {{keys}}.",
      other: "{{vendor}}. Reaches {{host}} and {{count}} more hosts; reads {{keys}}.",
    },
    { count: rest.length, vendor: p.vendor, host: first, keys: orList(p.keys) },
  );
}

/** Step one: what the sandbox starts from, as choice cards. */
function StartPicker({ value, onChange, presets }: { value: string; onChange: (v: string) => void; presets: SandboxPreset[] }) {
  const t = useT();
  return (
    <RadioGroup className="choice-list sandbox-starts" value={value} onChange={onChange} aria-label={t("sandboxes.start.label", "Start from")}>
      <Radio value="blank" className="choice">
        <span className="choice-mark" aria-hidden="true" />
        <span className="choice-text">
          <span className="choice-title">{t("sandboxes.start.blank", "An empty sandbox")}</span>
          <span className="subtle">{t("sandboxes.start.blankHint", "Ubuntu 24.04 with no network and no folders, for code you don't trust.")}</span>
        </span>
      </Radio>
      {presets.map((p) => (
        <Radio key={p.id} value={p.id} className="choice">
          <span className="choice-mark" aria-hidden="true" />
          <span className="choice-text">
            <span className="choice-title">{p.name}</span>
            <span className="subtle">{startLine(p)}</span>
          </span>
        </Radio>
      ))}
      <Radio value="devcontainer" className="choice">
        <span className="choice-mark" aria-hidden="true" />
        <span className="choice-text">
          <span className="choice-title">{t("sandboxes.start.devcontainer", "From a devcontainer.json")}</span>
          <span className="subtle">{t("sandboxes.start.devcontainerHint", "A project's Dev Container: its image or Dockerfile, ports and post-create command.")}</span>
        </span>
      </Radio>
    </RadioGroup>
  );
}

/** What Quayside read from a devcontainer.json, and what it leaves out. */
function PlanSummary({ plan }: { plan: DevcontainerPlan }) {
  const t = useT();
  const guessed = installHosts(plan.install);
  const facts = [
    plan.dockerfile
      ? t("sandboxes.plan.builds", "Builds {{file}}", { file: plan.dockerfile.split(/[\\/]/).slice(-2).join("/") })
      : t("sandboxes.plan.image", "Starts from {{image}}", { image: plan.image ?? "" }),
    plan.ports.length ? t("sandboxes.plan.ports", { one: "opens port {{ports}}", other: "opens ports {{ports}}" }, { count: plan.ports.length, ports: plan.ports.join(", ") }) : null,
    plan.env.length ? t("sandboxes.plan.variables", { one: "sets {{count}} variable", other: "sets {{count}} variables" }, { count: plan.env.length }) : null,
    plan.install ? t("sandboxes.plan.install", "runs {{command}} once", { command: plan.install }) : null,
  ].filter(Boolean);
  return (
    <div className="devcontainer-plan">
      <p className="devcontainer-plan-line">
        <FileCode size={14} aria-hidden="true" className="subtle" />
        <span>
          <T
            id="sandboxes.plan.summary"
            message="{{name}}: {{facts}}. The project folder appears at {{path}}."
            values={{
              name: <span className="mono">{plan.name ?? plan.file.split(/[\\/]/).slice(-2).join("/")}</span>,
              facts: facts.join(", "),
              path: <span className="mono">{plan.workspace}</span>,
            }}
          />
        </span>
      </p>
      {guessed.length > 0 && (
        <p className="field-description">
          {t("sandboxes.plan.hosts", "Network lists {{hosts}}, where {{command}} downloads from. Add any other host it needs.", { hosts: andList(guessed), command: plan.install ?? "" })}
        </p>
      )}
      {plan.features.length > 0 && (
        <Banner tone="warn" icon={TriangleExclamationPoint} title={t("sandboxes.plan.featuresTitle", "Features aren't installed yet")}>
          {t("sandboxes.plan.features", "It asks for {{features}}. Sandboxes don't install Dev Container features yet, so it starts without them.", { features: plan.features.join(", ") })}
        </Banner>
      )}
      {plan.skipped.length > 0 && <p className="field-description">{t("sandboxes.plan.skipped", "Also left out: {{items}}.", { items: plan.skipped.join("; ") })}</p>}
    </div>
  );
}

const numberOrUndefined = (v: string) => (v.trim() === "" ? undefined : Number(v));

/** The Kernel choice that runs a sandbox in a microVM rather than through an engine's runtime. */
const VM = "quayside:microvm";

/** Why a microVM can't run what's chosen, or null when it can. */
function microvmRefusal(start: Start): string | null {
  if (start.kind === "devcontainer") return t("sandboxes.microvm.noDevcontainer", "A microVM starts from NVX's Ubuntu, so it can't use a devcontainer.json's image or Dockerfile.");
  if (start.kind === "preset" && !start.preset.microvmInstall) return t("sandboxes.microvm.noPython", "{{agent}} installs with pip, and a microVM's Ubuntu has no Python.", { agent: start.preset.name });
  return null;
}

/** Describes a new sandbox. Saving it opens the review; nothing runs before that. */
function NewSandboxDialog({
  isolation,
  microvm,
  taken,
  onClose,
  onCreated,
}: {
  isolation: SandboxIsolation | undefined;
  microvm: MicrovmSetup | null;
  taken: string[];
  onClose: () => void;
  onCreated: (s: Sandbox) => void;
}) {
  const t = useT();
  const engine = useActiveKind();
  const { active } = useEngine();
  const client = useQueryClient();
  const presets = useSandboxPresets();
  const verified = isolation && !isolation.reason ? isolation.runtimes.filter((r) => r.check?.ok) : [];
  const apple = engine === "apple";
  const [step, setStep] = useState<"pick" | "details">("pick");
  const [choice, setChoice] = useState("blank");
  const [start, setStart] = useState<Start>({ kind: "blank" });
  const [name, setName] = useState("");
  const [image, setImage] = useState("ubuntu:24.04");
  const [runtime, setRuntime] = useState(verified[0]?.name ?? (microvm?.ready ? VM : ""));
  const [mode, setMode] = useState<"off" | "allow">("off");
  const [hosts, setHosts] = useState("");
  const [folder, setFolder] = useState("");
  const [install, setInstall] = useState("");
  const [plan, setPlan] = useState<DevcontainerPlan | null>(null);
  const [planError, setPlanError] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const [shares, setShares] = useState<ShareRow[]>([]);
  const [ports, setPorts] = useState<PortRow[]>([]);
  const [limits, setLimits] = useState({ cpus: "", memory: "", swap: "", pids: "" });
  const [disk, setDisk] = useState("");
  const [more, setMore] = useState(false);
  const [submitted, setSubmitted] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const moreId = useId();

  const preset = start.kind === "preset" ? (presets.data?.find((p) => p.id === start.preset.id) ?? start.preset) : null;
  const vmRefused = microvm?.ready ? microvmRefusal(start) : null;
  const vmOffered = !!microvm?.ready && !vmRefused;
  const inVm = runtime === VM && vmOffered;
  const kernels = [...verified.map((r) => ({ id: r.name ?? "", label: runtimeLabel(r.kind, r.name) })), ...(vmOffered ? [{ id: VM, label: runtimeLabel("microVm", null) }] : [])];
  const refusedKeys = inVm ? null : keysRefusal(engine, !!active?.remote);
  const refusedPorts = inVm ? null : portsRefusal(engine);
  const built = !inVm && start.kind === "devcontainer" && !!plan?.dockerfile;
  const hostList = parseHosts(hosts);
  const hostErrors = hostList.map(hostProblem).filter(Boolean) as string[];
  const nameProblem = /^[A-Za-z0-9][A-Za-z0-9 _.-]{0,39}$/.test(name.trim()) ? null : t("sandboxes.new.nameProblem", "Use up to 40 letters, numbers, spaces, _ . or -, starting with a letter or number.");
  const networkProblem = mode === "allow" && hostList.length === 0 ? t("sandboxes.new.noHosts", "List at least one host, or turn the network off.") : (hostErrors[0] ?? null);
  const shareProblem = (row: ShareRow) =>
    !row.host.trim()
      ? t("sandboxes.new.noFolder", "Choose a folder on this computer.")
      : !row.target.trim().startsWith("/") || row.target.trim() === "/"
        ? t("sandboxes.new.notFullPath", "Use a full path in the sandbox, like {{path}}.", { path: "/work" })
        : null;
  const portRows = ports.map((p) => ({ port: Number(p.port), hostPort: p.hostPort.trim() ? Number(p.hostPort) : Number(p.port) }));
  const portRowProblem = (row: PortRow, i: number) => (row.port.trim() ? portProblem(portRows[i].port, portRows[i].hostPort, portRows.filter((_, j) => j !== i)) : t("sandboxes.new.noPort", "Give the port a program in the sandbox listens on."));
  const limitValues: SandboxLimits = inVm
    ? { cpus: numberOrUndefined(limits.cpus), memoryMb: numberOrUndefined(limits.memory) }
    : { cpus: numberOrUndefined(limits.cpus), memoryMb: numberOrUndefined(limits.memory), swapMb: numberOrUndefined(limits.swap), pids: numberOrUndefined(limits.pids) };
  const diskGb = numberOrUndefined(disk) ?? null;
  const limitProblem = inVm ? microvmProblem(limitValues, diskGb) : limitsProblem(limitValues);
  const folderProblem = start.kind === "devcontainer" && !plan ? t("sandboxes.new.noDevcontainer", "Choose a folder with a devcontainer.json.") : null;
  const kernelProblem = kernels.length === 0 ? (vmRefused ?? t("sandboxes.new.noKernel", "Nothing here gives this sandbox its own kernel.")) : null;
  const problems = [
    nameProblem,
    networkProblem,
    inVm || built || image.trim() ? null : t("sandboxes.new.noImage", "Enter an image."),
    folderProblem,
    kernelProblem,
    limitProblem,
    ...shares.map(shareProblem),
    ...ports.map(portRowProblem),
  ].filter(Boolean);

  /** Switching between an engine's runtime and a microVM swaps a preset's install command and hosts, unless they were edited. */
  const chooseKernel = (next: string) => {
    if (preset && (next === VM) !== (runtime === VM)) {
      const [from, to] = next === VM ? [preset.install, preset.microvmInstall ?? ""] : [preset.microvmInstall ?? "", preset.install];
      if (install === from) setInstall(to);
      const [fromHosts, toHosts] = next === VM ? [preset.hosts, [...preset.hosts, ...preset.microvmHosts]] : [[...preset.hosts, ...preset.microvmHosts], preset.hosts];
      if (parseHosts(hosts).join("\n") === [...new Set(fromHosts)].join("\n")) setHosts([...new Set(toHosts)].join("\n"));
    }
    setRuntime(next);
  };

  const pick = () => {
    const p = presets.data?.find((x) => x.id === choice);
    const next: Start = p ? { kind: "preset", preset: p } : choice === "devcontainer" ? { kind: "devcontainer" } : { kind: "blank" };
    setStart(next);
    setName(freeName(p ? p.id : choice === "devcontainer" ? "devcontainer" : "sandbox", taken));
    // A microVM can't take every start: fall back to an engine's runtime when there's one.
    const vm = runtime === VM && !!microvm?.ready && !microvmRefusal(next);
    if (runtime === VM && !vm && verified[0]) setRuntime(verified[0].name ?? "");
    if (next.kind === "preset") {
      setImage(next.preset.image);
      setMode("allow");
      setHosts((vm ? [...new Set([...next.preset.hosts, ...next.preset.microvmHosts])] : next.preset.hosts).join("\n"));
      setInstall((vm ? next.preset.microvmInstall : next.preset.install) ?? "");
      const l = limitsFor(engine, next.preset.limits);
      setLimits({ cpus: vm ? "" : (l.cpus?.toString() ?? ""), memory: l.memoryMb?.toString() ?? "", swap: l.swapMb?.toString() ?? "", pids: l.pids?.toString() ?? "" });
    } else if (next.kind === "blank") {
      setImage("ubuntu:24.04");
      setMode("off");
      setHosts("");
      setInstall("");
      setLimits({ cpus: "", memory: "", swap: "", pids: "" });
    } else {
      setMode("off");
      setHosts("");
    }
    setStep("details");
  };

  const readPlan = async (path: string) => {
    setReading(true);
    setPlanError(null);
    try {
      const read = await sandboxApi.devcontainer(path);
      const guessed = installHosts(read.install);
      setPlan(read);
      setFolder(read.folder);
      setImage(read.image ?? "");
      setInstall(read.install ?? "");
      setPorts(refusedPorts ? [] : read.ports.map((port) => ({ id: nextRow++, port: String(port), hostPort: "" })));
      if (guessed.length) {
        setMode("allow");
        setHosts(guessed.join("\n"));
      }
      if (!taken.length || name.startsWith("devcontainer")) setName(freeName(read.name ?? read.folder.split(/[\\/]/).pop() ?? "devcontainer", taken));
    } catch (e) {
      setPlan(null);
      setPlanError((e as EngineErrorPayload).message);
    } finally {
      setReading(false);
    }
  };

  const chooseFolder = async () => {
    const devcontainer = start.kind === "devcontainer";
    const path = await openDialog({ title: devcontainer ? CHOOSE_DEVCONTAINER : CHOOSE_PROJECT, directory: true });
    if (typeof path !== "string") return;
    if (devcontainer) void readPlan(path);
    else setFolder(path);
  };

  const submit = async () => {
    setSubmitted(true);
    if (problems.length) return;
    setPending(true);
    setError(null);
    try {
      const network = mode === "off" ? ({ mode: "off" } as const) : ({ mode: "allow", hosts: hostList } as const);
      const chosenRuntime = engine === "apple" || inVm ? null : runtime;
      const vm = inVm ? { diskGb } : undefined;
      let spec: NewSandbox =
        start.kind === "preset"
          ? presetSandbox(start.preset, name.trim(), chosenRuntime, folder, vm)
          : start.kind === "devcontainer" && plan
            ? devcontainerSandbox(plan, name.trim(), chosenRuntime, hostList)
            : { name: name.trim(), image: image.trim(), runtime: chosenRuntime, network, shares: [], microvm: vm ?? null };
      spec = {
        ...spec,
        image: built || inVm ? "" : image.trim(),
        network,
        keys: refusedKeys ? [] : spec.keys,
        install: install.trim() || null,
        shares: [...spec.shares, ...shares.map((s) => ({ host: s.host.trim(), target: s.target.trim(), writable: s.writable }))],
        ports: refusedPorts ? [] : ports.map((p, i) => ({ port: portRows[i].port, hostPort: p.hostPort.trim() ? portRows[i].hostPort : null })),
        limits: inVm ? limitValues : limitsFor(engine, limitValues),
      };
      onCreated(await api.sandboxCreate(engine, spec));
      void client.invalidateQueries({ queryKey: sandboxesKey(engine) });
    } catch (e) {
      setError((e as EngineErrorPayload).message);
    } finally {
      setPending(false);
    }
  };

  const title =
    step === "pick"
      ? t("sandboxes.new.title", "New Sandbox")
      : preset
        ? t("sandboxes.new.titlePreset", "New {{agent}} Sandbox", { agent: preset.name })
        : start.kind === "devcontainer"
          ? t("sandboxes.new.titleDevcontainer", "New Sandbox from devcontainer.json")
          : t("sandboxes.new.title", "New Sandbox");
  const folderLabel = start.kind === "devcontainer" ? t("sandboxes.new.devcontainerFolder", "Project with a devcontainer.json") : t("sandboxes.new.projectFolder", "Project folder");
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && !pending && onClose()} isDismissable={!pending}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form
            className="run-form"
            onSubmit={(event) => {
              event.preventDefault();
              if (step === "pick") pick();
              else void submit();
            }}
          >
            <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {title}
              </Heading>
              <p className="muted">
                {inVm && step === "details" ? t("sandboxes.new.inVm", "In a microVM on this PC.") : t("sandboxes.new.onEngine", "On {{engine}}.", { engine: engineNames[engine] })}{" "}
                {step === "pick" ? t("sandboxes.new.pickHint", "Start from an agent, a devcontainer.json or nothing.") : t("sandboxes.new.reviewHint", "You review what it can reach before it starts.")}
              </p>
            </div>
            <DialogBody>
            {step === "pick" ? (
              presets.isPending ? (
                <SkeletonRows rows={3} label={t("sandboxes.new.loadingPresets", "Reading the agent presets")} />
              ) : (
                <StartPicker value={choice} onChange={setChoice} presets={presets.data ?? []} />
              )
            ) : (
              <>
                {error && (
                  <Banner tone="danger" icon={TriangleExclamationPoint} title={t("sandboxes.new.saveFailed", "The sandbox wasn't saved")}>
                    {error}
                  </Banner>
                )}
                <TextField className="field" value={name} onChange={setName} name="sandbox-name" autoFocus>
                  <Label className="field-label">{t("sandboxes.new.name", "Name")}</Label>
                  {/* i18n-ignore: an example name */}
                  <Input className="input" placeholder="web-dev…" spellCheck={false} autoComplete="off" />
                  {submitted && nameProblem && <Text slot="errorMessage" className="field-error">{nameProblem}</Text>}
                </TextField>
                {start.kind !== "blank" && (
                  <div className="field">
                    <span className="field-label">{folderLabel}</span>
                    <div className="folder-pick">
                      <Input className="input mono" aria-label={folderLabel} value={folder} onChange={(e) => setFolder(e.target.value)} placeholder={`${FOLDER_EXAMPLE}…`} spellCheck={false} />
                      <Button icon={FolderOpen} isPending={reading} onPress={() => void chooseFolder()}>
                        {t("sandboxes.new.choose", "Choose…")}
                      </Button>
                      {start.kind === "devcontainer" && (
                        <Button variant="quiet" isDisabled={!folder.trim() || reading} onPress={() => void readPlan(folder.trim())}>
                          {t("sandboxes.new.read", "Read")}
                        </Button>
                      )}
                    </div>
                    <Text className="field-description">
                      {start.kind === "devcontainer"
                        ? t("sandboxes.new.devcontainerHint", "Quayside reads its {{file}}. The folder is shared read-write.", { file: ".devcontainer/devcontainer.json" })
                        : preset
                          ? t("sandboxes.new.folderHint", "Shared read-write at {{path}}, where {{agent}} starts. Leave it empty to share nothing.", { path: WORKSPACE, agent: preset.name })
                          : t("sandboxes.new.folderHintAgent", "Shared read-write at {{path}}, where the agent starts. Leave it empty to share nothing.", { path: WORKSPACE })}
                    </Text>
                    {planError && <p className="field-error">{planError}</p>}
                    {submitted && folderProblem && !planError && <p className="field-error">{folderProblem}</p>}
                  </div>
                )}
                {plan && start.kind === "devcontainer" && <PlanSummary plan={plan} />}
                {engine !== "apple" && (
                  <div className="field">
                    <span className="field-label">{t("sandboxes.new.kernel", "Kernel")}</span>
                    {kernels.length > 0 && <Segmented label={t("sandboxes.new.runtime", "Runtime")} value={inVm ? VM : runtime} onChange={chooseKernel} options={kernels} />}
                    {inVm ? (
                      <Text className="field-description">{t("sandboxes.new.vmKernel", "A small VM of its own on Windows Hypervisor Platform, with its own disk and no container engine.")}</Text>
                    ) : vmRefused ? (
                      <Text className="field-description">{t("sandboxes.new.vmRefused", "{{kernel}} isn't offered: {{reason}}", { kernel: runtimeLabel("microVm", null), reason: vmRefused })}</Text>
                    ) : null}
                    {submitted && kernelProblem && <p className="field-error">{kernelProblem}</p>}
                  </div>
                )}
                {inVm ? (
                  <TextField className="field" value={microvm?.runtime.image ?? ""} name="sandbox-image" isReadOnly>
                    <Label className="field-label">{t("sandboxes.new.image", "Image")}</Label>
                    <Input className="input mono" spellCheck={false} autoComplete="off" />
                    <Text slot="description" className="field-description">
                      {t("sandboxes.new.vmImage", "A microVM starts from NVX's {{userland}} with {{kernel}}, and keeps what it writes on a disk of its own.", {
                        userland: microvm?.runtime.userland ?? "",
                        kernel: microvm?.runtime.kernel ?? "",
                      })}
                    </Text>
                  </TextField>
                ) : (
                  !built && (
                    <TextField className="field" value={image} onChange={setImage} name="sandbox-image">
                      <Label className="field-label">{t("sandboxes.new.image", "Image")}</Label>
                      <Input className="input mono" spellCheck={false} autoComplete="off" />
                      <Text slot="description" className="field-description">
                        {t("sandboxes.new.imageHint", "Any image with /bin/sh. The sandbox keeps its own disk until you delete it.")}
                      </Text>
                    </TextField>
                  )
                )}
                <fieldset className="run-section">
                  <legend className="field-label">{t("sandboxes.new.network", "Network")}</legend>
                  <Segmented<"off" | "allow">
                    label={t("sandboxes.new.network", "Network")}
                    value={mode}
                    onChange={setMode}
                    options={[
                      { id: "off", label: t("sandboxes.new.networkOff", "Off") },
                      { id: "allow", label: t("sandboxes.new.networkAllow", "Only Listed Hosts") },
                    ]}
                  />
                  {mode === "allow" && (
                    <TextField className="field" value={hosts} onChange={setHosts} name="sandbox-hosts">
                      <Label className="field-label-sm">{t("sandboxes.new.allowedHosts", "Allowed hosts")}</Label>
                      {/* i18n-ignore: example hosts, typed as they are */}
                      <TextArea className="input mono" rows={4} placeholder={"github.com\n*.npmjs.org\n140.82.112.0/20"} spellCheck={false} />
                      <Text slot="description" className="field-description">
                        {inVm
                          ? t("sandboxes.new.hostsVm", "One per line: a host name, *.domain for it and every name under it, an address or a range. Only ports 80 and 443, through Quayside's proxy on this computer. A host it tries and can't reach asks you while it runs.")
                          : t("sandboxes.new.hostsGateway", "One per line: a host name, *.domain for it and every name under it, an address or a range. Only ports 80 and 443, through Quayside's egress gateway. A host it tries and can't reach asks you while it runs.")}
                      </Text>
                    </TextField>
                  )}
                  {(submitted || hosts) && networkProblem && <p className="field-error">{networkProblem}</p>}
                </fieldset>
                {preset && preset.saved.length > 0 && (
                  <fieldset className="run-section">
                    <legend className="field-label">{t("sandboxes.new.keys", "Keys")}</legend>
                    {refusedKeys ? (
                      <Banner tone="info" icon={KeyRound} title={t("sandboxes.new.keysRefused", "{{agent}} signs in inside the sandbox here", { agent: preset.name })}>
                        {refusedKeys}
                      </Banner>
                    ) : (
                      <>
                        <Text className="field-description">
                          {t(
                            "sandboxes.new.keysHint",
                            "{{agent}} reads {{keys}} from its environment. A key you save here stays in your credential store and reaches the sandbox when it starts. Without one, {{agent}} asks you to sign in.",
                            { agent: preset.name, keys: orList(preset.keys) },
                          )}
                        </Text>
                        <ul className="key-rows-plain" aria-label={t("sandboxes.new.keysList", "Keys it reads")}>
                          {preset.saved.map((k) => (
                            <KeyRow key={k.name} name={k.name} saved={k.saved} />
                          ))}
                        </ul>
                      </>
                    )}
                  </fieldset>
                )}
                {start.kind !== "blank" && (
                  <TextField className="field" value={install} onChange={setInstall} name="sandbox-install">
                    <Label className="field-label">{t("sandboxes.new.install", "Install command")}</Label>
                    <Input className="input mono" spellCheck={false} autoComplete="off" />
                    <Text slot="description" className="field-description">
                      {t("sandboxes.new.installHint", "Runs once inside the sandbox, the first time it starts, through its network.")}
                    </Text>
                  </TextField>
                )}
                <div className="run-more">
                  <AriaButton className="netc-disclosure" aria-expanded={more} aria-controls={more ? moreId : undefined} onPress={() => setMore((m) => !m)}>
                    <ChevronRight size={14} aria-hidden="true" className="netc-chevron" />
                    {inVm ? t("sandboxes.new.moreVm", "More: ports, its machine and folders") : t("sandboxes.new.more", "More: ports, limits and folders")}
                  </AriaButton>
                  {more && (
                    <div id={moreId} className="run-more-panel">
                      <fieldset className="run-section">
                        <legend className="field-label">{t("sandboxes.new.ports", "Ports on 127.0.0.1")}</legend>
                        {refusedPorts && <Text className="field-description">{refusedPorts}</Text>}
                        {!refusedPorts &&
                          ports.map((row, i) => {
                          const problem = submitted || row.port ? portRowProblem(row, i) : null;
                          const update = (patch: Partial<PortRow>) => setPorts((list) => list.map((p) => (p.id === row.id ? { ...p, ...patch } : p)));
                          return (
                            <div key={row.id} className="run-row-wrap">
                              <div className="run-row sandbox-port-row">
                                <Input className="input mono" aria-label={t("sandboxes.new.sandboxPort", "Port in the sandbox")} placeholder="5173" inputMode="numeric" value={row.port} onChange={(e) => update({ port: e.target.value })} />
                                <span className="subtle" aria-hidden="true">
                                  {t("sandboxes.new.portAt", "at 127.0.0.1:")}
                                </span>
                                <Input className="input mono" aria-label={t("sandboxes.new.hostPort", "Port on this computer")} placeholder={row.port || t("sandboxes.new.hostPortSame", "Same")} inputMode="numeric" value={row.hostPort} onChange={(e) => update({ hostPort: e.target.value })} />
                                <IconButton size="sm" label={t("sandboxes.new.removePort", "Remove port")} icon={X} onPress={() => setPorts((list) => list.filter((p) => p.id !== row.id))} />
                              </div>
                              {problem && <p className="field-error">{problem}</p>}
                            </div>
                          );
                        })}
                        {!refusedPorts && (
                          <Button size="sm" variant="quiet" icon={Plus} onPress={() => setPorts((list) => [...list, { id: nextRow++, port: "", hostPort: "" }])}>
                            {t("sandboxes.new.addPort", "Add Port")}
                          </Button>
                        )}
                      </fieldset>
                      <fieldset className="run-section">
                        <legend className="field-label">{inVm ? t("sandboxes.new.machine", "Its machine") : t("sandboxes.new.limits", "Limits")}</legend>
                        {inVm ? (
                          <div className="sandbox-limits">
                            <div className="field">
                              <span className="field-label-sm">{t("sandboxes.limits.cpus", "CPUs")}</span>
                              <Segmented<string>
                                label={t("sandboxes.limits.cpus", "CPUs")}
                                value={limits.cpus || String(MICROVM_DEFAULTS.processors)}
                                onChange={(v) => setLimits((l) => ({ ...l, cpus: v }))}
                                options={MICROVM_CPUS.map((n) => ({ id: String(n), label: String(n) }))}
                              />
                            </div>
                            <TextField className="field" value={limits.memory} onChange={(v) => setLimits((l) => ({ ...l, memory: v }))} name="sandbox-limit-memory">
                              <Label className="field-label-sm">{t("sandboxes.limits.memory", "Memory (MB)")}</Label>
                              <Input className="input mono" inputMode="numeric" placeholder={String(MICROVM_DEFAULTS.memoryMb)} />
                              <Text slot="description" className="field-description">
                                {t("sandboxes.new.memoryRange", "From 256 to 65536")}
                              </Text>
                            </TextField>
                            <TextField className="field" value={disk} onChange={setDisk} name="sandbox-disk">
                              <Label className="field-label-sm">{t("sandboxes.new.disk", "Disk (GB)")}</Label>
                              <Input className="input mono" inputMode="numeric" placeholder={String(MICROVM_DEFAULTS.diskGb)} />
                              <Text slot="description" className="field-description">
                                {t("sandboxes.new.diskHint", "Takes only what's written")}
                              </Text>
                            </TextField>
                          </div>
                        ) : (
                          <div className="sandbox-limits">
                            {(
                              [
                                ["cpus", t("sandboxes.limits.cpus", "CPUs"), t("sandboxes.limits.cpusHint", "Like 2")],
                                ["memory", t("sandboxes.limits.memory", "Memory (MB)"), t("sandboxes.limits.memoryHint", "Like 4096")],
                                ["swap", t("sandboxes.limits.swap", "Swap (MB)"), t("sandboxes.limits.swapHint", "0 for none")],
                                ["pids", t("sandboxes.limits.pids", "Processes"), t("sandboxes.limits.pidsHint", "Like 2048")],
                              ] as const
                            )
                              .filter(([key]) => !apple || key === "cpus" || key === "memory")
                              .map(([key, label, hint]) => (
                                <TextField key={key} className="field" value={limits[key]} onChange={(v) => setLimits((l) => ({ ...l, [key]: v }))} name={`sandbox-limit-${key}`}>
                                  <Label className="field-label-sm">{label}</Label>
                                  <Input className="input mono" inputMode="decimal" placeholder={t("sandboxes.limits.none", "No limit")} />
                                  <Text slot="description" className="field-description">
                                    {hint}
                                  </Text>
                                </TextField>
                              ))}
                          </div>
                        )}
                        {limitProblem && <p className="field-error">{limitProblem}</p>}
                      </fieldset>
                      <fieldset className="run-section">
                        <legend className="field-label">{t("sandboxes.new.folders", "More folders")}</legend>
                        <Text className="field-description">{t("sandboxes.new.foldersHint", "Share a folder like {{path}}. It's read-only unless you mark it writable.", { path: FOLDER_EXAMPLE })}</Text>
                        {shares.map((row) => {
                          const problem = submitted || row.host || row.target ? shareProblem(row) : null;
                          const update = (patch: Partial<ShareRow>) => setShares((list) => list.map((s) => (s.id === row.id ? { ...s, ...patch } : s)));
                          return (
                            <div key={row.id} className="run-row-wrap">
                              <div className="run-row run-row-volume">
                                <Input className="input mono" aria-label={t("sandboxes.new.shareHost", "Folder on this computer")} placeholder={t("sandboxes.new.shareHostPlaceholder", "Folder…")} value={row.host} onChange={(e) => update({ host: e.target.value })} spellCheck={false} />
                                <span className="subtle" aria-hidden="true">
                                  →
                                </span>
                                {/* i18n-ignore: an example path */}
                                <Input className="input mono" aria-label={t("sandboxes.new.shareTarget", "Path in the sandbox")} placeholder="/work…" value={row.target} onChange={(e) => update({ target: e.target.value })} spellCheck={false} />
                                <Checkbox className="checkbox" isSelected={row.writable} onChange={(writable) => update({ writable })}>
                                  {({ isSelected }) => (
                                    <>
                                      <span className="checkbox-box" aria-hidden="true">
                                        {isSelected && <Check size={12} strokeWidth={3} />}
                                      </span>
                                      {t("sandboxes.new.writable", "Writable")}
                                    </>
                                  )}
                                </Checkbox>
                                <IconButton size="sm" label={t("sandboxes.new.removeFolder", "Remove folder")} icon={X} onPress={() => setShares((list) => list.filter((s) => s.id !== row.id))} />
                              </div>
                              {problem && <p className="field-error">{problem}</p>}
                            </div>
                          );
                        })}
                        <Button size="sm" variant="quiet" icon={Plus} onPress={() => setShares((list) => [...list, { id: nextRow++, host: "", target: "", writable: false }])}>
                          {t("sandboxes.new.addFolder", "Add Folder")}
                        </Button>
                      </fieldset>
                    </div>
                  )}
                </div>
                {submitted && problems.length > 0 && !more && (limitProblem || ports.some((p, i) => portRowProblem(p, i)) || shares.some(shareProblem)) && (
                  <p className="field-error">{t("sandboxes.new.checkMore", "Check More: something there needs fixing.")}</p>
                )}
              </>
            )}
            </DialogBody>
            <div className="dialog-actions">
              {step === "details" && (
                <Button variant="quiet" onPress={() => setStep("pick")} isDisabled={pending}>
                  {t("sandboxes.new.back", "Back")}
                </Button>
              )}
              <Button onPress={onClose} isDisabled={pending}>
                {t("sandboxes.new.cancel", "Cancel")}
              </Button>
              <Button type="submit" variant="primary" isPending={pending} isDisabled={step === "pick" && presets.isPending}>
                {step === "pick" ? t("sandboxes.new.next", "Next") : t("sandboxes.new.review", "Review")}
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Gives one agent a key to this sandbox, and only this sandbox. */
function HandOffDialog({ sandbox, onClose }: { sandbox: Sandbox; onClose: () => void }) {
  const t = useT();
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
      notify({ tone: "danger", title: t("sandboxes.handOff.failed", "Couldn't hand {{name}} to an agent", { name: sandbox.name }), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setPending(false);
    }
  };
  const revoke = async () => {
    try {
      await api.sandboxRevoke(engine, sandbox.id);
      setKey(null);
      notify({ tone: "ok", title: t("sandboxes.handOff.revoked", "Revoked the agent's access to {{name}}", { name: sandbox.name }) }, "success");
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxes.handOff.revokeFailed", "Access wasn't revoked"), description: (e as EngineErrorPayload).message }, "failure");
    }
  };
  const setLevel = async (next: McpPolicyLevel) => {
    try {
      client.setQueryData(MCP_POLICIES_KEY, await api.mcpSetPolicy(target, next));
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxes.handOff.policyFailed", "The policy wasn't changed"), description: (e as EngineErrorPayload).message }, "failure");
    }
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <Heading slot="title" className="dialog-title">
            {t("sandboxes.handOff.title", "Hand {{name}} to an Agent", { name: sandbox.name })}
          </Heading>
          <DialogBody className="sandbox-handoff">
            <p className="muted">
              {t(
                "sandboxes.handOff.intro",
                "The agent gets six tools for this sandbox (read it, start it, stop it, run commands in it, open its ports and read its flight record) and nothing else in Quayside. Its key replaces any earlier one.",
              )}
            </p>
            {!status.data?.enabled && (
              <Banner tone="warn" icon={Info} title={t("sandboxes.handOff.serverOff", "The MCP server is off")}>
                {t("sandboxes.handOff.serverOffHint", "Turn it on on the AI page, or the agent can't connect.")}
              </Banner>
            )}
            <div className="field">
              <span className="field-label">{t("sandboxes.handOff.agent", "Agent")}</span>
              <Segmented<SandboxAgent>
                label={t("sandboxes.handOff.agent", "Agent")}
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
                <Snippet
                  text={sandboxSnippet(agent, command, sandbox, key)}
                  label={t("sandboxes.handOff.copy", "Copy configuration")}
                  ariaLabel={t("sandboxes.handOff.configuration", "{{name}} configuration", { name: sandbox.name })}
                />
                <p className="field-description">
                  {t("sandboxes.handOff.keyHint", "{{where}} The configuration holds a key, shown only now: keep it in your private settings, and don't commit it or paste it into a prompt.", {
                    where: where ?? "",
                  })}
                </p>
              </>
            ) : (
              <Button variant="primary" icon={KeyRound} isDisabled={pending} onPress={() => void create()}>
                {sandbox.agent ? t("sandboxes.handOff.newKey", "Make a New Key") : t("sandboxes.handOff.makeKey", "Make a Key")}
              </Button>
            )}
            <div className="field">
              <span className="field-label">{t("sandboxes.handOff.changes", "Changes inside it")}</span>
              <Segmented<McpPolicyLevel> label={t("sandboxes.handOff.changesLabel", "Agents in {{name}}", { name: sandbox.name })} value={level} options={MCP_POLICY_LEVELS} onChange={(l) => void setLevel(l)} />
              <Text className="field-description">
                {t("sandboxes.handOff.changesHint", "Allow Changes lets the agent start, stop, open ports and run commands without a dialog. It applies to this sandbox only.")}
              </Text>
            </div>
          </DialogBody>
          <div className="dialog-actions">
            {sandbox.agent && (
              <Button variant="danger" onPress={() => void revoke()}>
                {t("sandboxes.handOff.revoke", "Revoke Access")}
              </Button>
            )}
            <Button onPress={onClose}>{t("sandboxes.handOff.done", "Done")}</Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function SandboxRow({
  sandbox,
  asking,
  agentName,
  vmBlocked,
  onReview,
  onHandOff,
}: {
  sandbox: Sandbox;
  asking: string[];
  agentName: string | null;
  /** Why microVM sandboxes can't start now, when they can't. */
  vmBlocked: string | null;
  onReview: () => void;
  onHandOff: () => void;
}) {
  const t = useT();
  const engine = useActiveKind();
  const refresh = useRefresh();
  const navigate = useNavigate();
  const start = useStartSandbox();
  const stop = useStopSandbox();
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [pending, setPending] = useState(false);
  const here = sandbox.status !== "otherEngine";
  const running = sandbox.status === "running";
  const href = `/sandboxes/${encodeURIComponent(sandbox.id)}`;
  const serverHref = sandbox.server ? `/ai/mcp/${encodeURIComponent(sandbox.server)}` : null;

  const act = async (work: () => Promise<void>) => {
    setPending(true);
    try {
      await work();
    } finally {
      setPending(false);
    }
  };
  const remove = async () => {
    const ok = await confirm({
      title: t("sandboxes.delete.title", "Delete {{name}}?", { name: sandbox.name }),
      body: isMicrovm(sandbox)
        ? t("sandboxes.delete.vm", "Its VM, its disk, its snapshots and its flight record are deleted, and any agent's key stops working. Shared folders on this computer are left as they are.")
        : t("sandboxes.delete.container", "Its container, its disk, its snapshots and its flight record are deleted, and any agent's key stops working. Shared folders on this computer are left as they are."),
      confirmLabel: t("sandboxes.delete.confirm", "Delete Sandbox"),
    });
    if (!ok) return;
    try {
      await api.sandboxRemove(engine, sandbox.id);
    } catch (e) {
      notify({ tone: "danger", title: t("sandboxes.delete.failed", "Couldn't delete {{name}}", { name: sandbox.name }), description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      refresh();
    }
  };

  return (
    <li className="storage-row sandbox-row">
      <span className="fact-icon" aria-hidden="true">
        {agentName ? <Sparkles size={16} /> : <Box size={16} />}
      </span>
      <span className="storage-row-text">
        <Link className="storage-row-title sandbox-link" href={href}>
          {sandbox.name}
        </Link>
        <span className="sandbox-tags">
          {agentName && <span className="agent-chip">{agentName}</span>}
          {sandbox.server && <span className="labs-chip stencil">{t("sandboxes.row.serverChip", "MCP server")}</span>}
          <span className="mono subtle truncate sandbox-image" translate="no" title={sandbox.image}>
            {sandbox.image}
          </span>
          <span className="tag">{runtimeLabel(sandbox.isolation, sandbox.runtime)}</span>
          {sandbox.vm && <span className="tag">{machineSummary(sandbox.vm)}</span>}
          <span className="tag">{networkSummary(sandbox.network)}</span>
          <span className="tag">{t("sandboxes.row.folders", { "=0": "No folders", one: "{{count}} folder", other: "{{count}} folders" }, { count: sandbox.shares.length })}</span>
          {sandbox.ports.map((p) => (
            <span key={p.port} className="tag mono">{`127.0.0.1:${p.hostPort}`}</span>
          ))}
          {sandbox.agent && (
            <span className="tag" data-tone="warn">
              {t("sandboxes.row.handedOff", "Handed to an agent {{when}}", { when: formatRelative(sandbox.agent.sinceMs / 1000) })}
            </span>
          )}
          {isMicrovm(sandbox) && !running && vmBlocked && (
            <span className="tag" data-tone="warn">
              {vmBlocked}
            </span>
          )}
          {asking.length > 0 && (
            <span className="tag" data-tone="warn">
              {asking.length === 1
                ? t("sandboxes.row.askingHost", "Asking for {{host}}", { host: asking[0] })
                : t("sandboxes.row.askingHosts", { one: "Asking for {{count}} host", other: "Asking for {{count}} hosts" }, { count: asking.length })}
            </span>
          )}
        </span>
      </span>
      {running && sandbox.recording && <Lamp spec={{ tone: "ok", label: t("sandboxes.row.recording", "Recording"), icon: CircleDot }} />}
      <Lamp spec={sandboxLamp(sandbox)} />
      {here &&
        !sandbox.server &&
        (sandbox.needsReview ? (
          <Button size="sm" variant="primary" icon={ShieldCheck} onPress={onReview}>
            {t("sandboxes.row.reviewStart", "Review and Start")}
          </Button>
        ) : running ? (
          <Button size="sm" icon={StopIcon} isPending={pending} onPress={() => void act(() => stop(sandbox))}>
            {t("sandboxes.row.stop", "Stop")}
          </Button>
        ) : (
          <Button size="sm" icon={PlayIcon} isPending={pending} onPress={() => void act(() => start(sandbox))}>
            {t("sandboxes.row.start", "Start")}
          </Button>
        ))}
      {serverHref && (
        <Link className="btn btn-sm" href={serverHref}>
          <ServerCog size={14} aria-hidden="true" />
          <span className="btn-label">{t("sandboxes.row.openServer", "Open MCP Server")}</span>
        </Link>
      )}
      <ActionMenu
        label={t("sandboxes.row.actions", "{{name}} actions", { name: sandbox.name })}
        actions={[
          { id: "open", label: t("sandboxes.row.open", "Open Sandbox"), icon: Box },
          ...(serverHref ? [{ id: "server", label: t("sandboxes.row.openServer", "Open MCP Server"), icon: ServerCog }] : []),
          { id: "terminal", label: agentName ? t("sandboxes.row.runAgent", "Run {{agent}}", { agent: agentName }) : t("sandboxes.row.terminal", "Open Terminal"), icon: SquareTerminal, disabled: !running },
          { id: "snapshots", label: t("sandboxes.row.snapshots", "Snapshots"), icon: Camera, disabled: !here },
          { id: "review", label: t("sandboxes.row.reach", "What It Can Reach"), icon: ShieldCheck },
          { id: "agent", label: t("sandboxes.row.handOff", "Hand to Agent"), icon: KeyRound, disabled: !here || sandbox.needsReview },
          { id: "delete", label: t("sandboxes.row.delete", "Delete Sandbox"), icon: Trash2, danger: true, disabled: !here, separatorBefore: true },
        ].filter((a) => !serverHref || !["snapshots", "agent", "delete"].includes(a.id) /* the gateway's to snapshot, hand over and delete */)}
        onAction={(id) => {
          if (id === "open") navigate(href);
          else if (id === "server" && serverHref) navigate(serverHref);
          else if (id === "terminal") navigate(agentName ? `${href}?tab=terminal&run=agent` : `${href}?tab=terminal`);
          else if (id === "snapshots") navigate(`${href}?tab=snapshots`);
          else if (id === "review") onReview();
          else if (id === "agent") onHandOff();
          else if (id === "delete") void remove();
        }}
        trigger={<IconButton size="sm" icon={MoreHorizontal} label={t("sandboxes.row.more", "More actions for {{name}}", { name: sandbox.name })} />}
      />
    </li>
  );
}

export function SandboxesPage() {
  const t = useT();
  const { active } = useEngine();
  const sandboxes = useSandboxes(MAIN_LIST);
  const isolation = useSandboxIsolation(active?.kind ?? null);
  const presets = useSandboxPresets();
  const egress = useEgressRequests();
  const microvmOn = useFeature("microvm-sandboxes");
  const microvm = useMicrovmSetup(microvmOn);
  const refresh = useRefresh();
  const [creating, setCreating] = useState(false);
  const [reviewing, setReviewing] = useState<Sandbox | null>(null);
  const [handing, setHanding] = useState<Sandbox | null>(null);
  const vmSetup = microvmOn && microvm.data?.enabled && microvm.data.supported ? microvm.data : null;
  const engineReady = !!isolation.data && !isolation.data.reason && isolation.data.runtimes.some((r) => r.check?.ok);
  const canCreate = engineReady || !!vmSetup?.ready;
  const vmBlocked = !microvmOn ? t("sandboxes.microvm.blockedOff", "Turn on microVM sandboxes in Labs") : vmSetup && !vmSetup.ready ? t("sandboxes.microvm.blockedSetup", "Finish microVM setup") : null;
  const list = sandboxes.data ?? [];
  const offMicrovms = microvmOn ? [] : list.filter(isMicrovm);
  const navigate = useNavigate();
  const current = (s: Sandbox | null) => (s ? (list.find((x) => x.id === s.id) ?? s) : null);
  const requests = (egress.data ?? []).filter((r) => list.some((s) => s.id === r.sandbox));
  const agentName = (s: Sandbox) => (s.preset ? (presets.data?.find((p) => p.id === s.preset)?.name ?? null) : null);

  return (
    <div className="page">
      <header className="page-header">
        <div className="page-title">
          <PageHeading>{t("sandboxes.page.title", "Sandboxes")}</PageHeading>
          {sandboxes.data && <span className="page-meta">{t("sandboxes.page.count", { one: "{{count}} sandbox", other: "{{count}} sandboxes" }, { count: list.length })}</span>}
        </div>
        <div className="header-actions">
          <Button variant="quiet" icon={RefreshCw} isPending={sandboxes.isRefetching} onPress={() => void sandboxes.refetch()}>
            {t("sandboxes.page.refresh", "Refresh")}
          </Button>
          <Button variant="primary" icon={Plus} isDisabled={!canCreate} onPress={() => setCreating(true)}>
            {t("sandboxes.page.new", "New Sandbox")}
          </Button>
        </div>
      </header>
      <p className="muted page-lede">
        {vmSetup
          ? t("sandboxes.lede.withVms", "A sandbox is a container on its own kernel, or a microVM of its own, with no network unless you list hosts, and only the folders you name. Start one for a coding agent, review what it can reach, and its flight recorder keeps what happens in it.")
          : t("sandboxes.lede.containers", "A sandbox is a container on its own kernel, with no network unless you list hosts, and only the folders you name. Start one for a coding agent, review what it can reach, and its flight recorder keeps what happens in it.")}
      </p>

      <EgressCards requests={requests} />
      <IsolationSection isolation={isolation.data} loading={isolation.isPending} />
      {!canCreate && isolation.data && !isolation.data.reason && <p className="setting-hint">{t("sandboxes.page.checkFirst", "Check a runtime above before making a sandbox with it.")}</p>}
      {!microvmOn && platform === "windows" && (isolation.data?.reason || offMicrovms.length > 0) && (
        <Banner
          tone="info"
          icon={FlaskConical}
          title={offMicrovms.length ? t("sandboxes.microvm.offTitle", "microVM sandboxes are off") : t("sandboxes.microvm.offerTitle", "Run sandboxes in microVMs")}
          actions={
            <Button size="sm" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=microvm-sandboxes")}>
              {t("sandboxes.microvm.turnOn", "Turn On in Labs")}
            </Button>
          }
        >
          {offMicrovms.length
            ? t(
                "sandboxes.microvm.off",
                { one: "{{names}} runs in a microVM of its own, which starts again once microVM sandboxes are on.", other: "{{names}} run in microVMs of their own, which start again once microVM sandboxes are on." },
                { count: offMicrovms.length, names: offMicrovms.map((s) => s.name).join(", ") },
              )
            : t("sandboxes.microvm.offer", "On Windows, a sandbox can run in a small VM of its own, with its own Linux kernel and no container engine.")}
        </Banner>
      )}
      {vmSetup && <MicrovmSection setup={vmSetup} />}

      <Section title={t("sandboxes.list.title", "Sandboxes")} count={sandboxes.data ? list.length : undefined}>
        {sandboxes.isPending ? (
          <SkeletonRows rows={2} label={t("sandboxes.list.loading", "Loading sandboxes")} />
        ) : sandboxes.error ? (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={t("sandboxes.list.failed", "Couldn't list sandboxes")}
            actions={
              <Button size="sm" onPress={() => void refresh()}>
                {t("sandboxes.list.retry", "Try Again")}
              </Button>
            }
          >
            {sandboxes.error.message}
          </Banner>
        ) : list.length === 0 ? (
          <EmptyState title={t("sandboxes.empty.title", "No sandboxes yet")}>
            {canCreate
              ? t("sandboxes.empty.make", "Make one with New Sandbox: for Claude Code, Codex CLI, GitHub Copilot CLI, OpenCode, Gemini CLI or Aider, from a devcontainer.json, or empty.")
              : vmSetup
                ? t("sandboxes.empty.needsVm", "Sandboxes need a runtime that gives containers their own kernel, or microVMs set up above.")
                : t("sandboxes.empty.needs", "Sandboxes need a runtime that gives containers their own kernel.")}
          </EmptyState>
        ) : (
          <ul className="storage-rows" aria-label={t("sandboxes.list.label", "Sandboxes")}>
            {list.map((s) => (
              <SandboxRow
                key={s.id}
                sandbox={s}
                agentName={agentName(s)}
                vmBlocked={vmBlocked}
                asking={requests.filter((r) => r.sandbox === s.id).map((r) => r.host)}
                onReview={() => setReviewing(s)}
                onHandOff={() => setHanding(s)}
              />
            ))}
          </ul>
        )}
      </Section>

      {creating && (isolation.data || vmSetup?.ready) && (
        <NewSandboxDialog
          isolation={isolation.data}
          microvm={vmSetup?.ready ? vmSetup : null}
          taken={list.map((s) => s.name)}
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
