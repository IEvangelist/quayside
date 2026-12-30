import { useQueryClient } from "@tanstack/react-query";
import {
  Box,
  ChevronDown,
  Circle,
  CircleCheck,
  CircleX,
  Copy,
  Earth,
  FilePen,
  Info,
  Laptop,
  Network as NetworkIcon,
  Plug,
  RotateCw,
  Server,
  ShieldCheck,
  SquareTerminal,
  Stethoscope,
  ToggleRight,
  TriangleExclamationPoint,
  Waypoints,
  Wrench,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import {
  Button as AriaButton,
  ComboBox,
  Dialog,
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
  type Key,
} from "react-aria-components";
import { useNavigate } from "react-router";
import { useActivity } from "../lib/activity";
import { engineNames, supportOf, toEngineError, type EngineKind } from "../lib/api";
import {
  DEFAULT_TARGET,
  HOPS,
  SOURCE_CAPABILITY,
  doctorApi,
  doctorMarkdown,
  hopHeading,
  useDoctor,
  useDoctorContext,
  verdictTitle,
  type DoctorFix,
  type DoctorReport,
  type FixKind,
  type Hop,
} from "../lib/doctor";
import { useEngine } from "../lib/engine";
import { CONTAINERS_NETWORK_KEY, engineNetworkApi, engineNetworkKey, rowAction, useEngineNetwork, type EngineNetwork } from "../lib/engineNetwork";
import { formatDateTime } from "../lib/format";
import { T, t, useT } from "../lib/i18n";
import { stepStatusLabel } from "../lib/netdiag";
import { useContainers } from "../lib/queries";
import { CopyButton } from "./DetailLayout";
import { EngineApplyDialog } from "./EngineNetwork";
import { StepRow, stepLamp } from "./NetDiag";
import { Snippet } from "./Snippet";
import { Lamp } from "./status";
import { Banner, Button, DialogBody, SkeletonRows } from "./ui";

/** A container the doctor can start from. */
export interface DoctorSource {
  id: string;
  name: string;
  running: boolean;
  /** Its networks, or why it can't be chosen. */
  hint?: string;
}

const NEW = "new";

interface CommonHost {
  value: string;
  hint: string;
}

/** Hosts people check most, offered under the field. */
const commonHosts = (): CommonHost[] => [
  { value: DEFAULT_TARGET, hint: t("networkDoctor.to.dockerHub", "Docker Hub's registry") },
  // i18n-ignore-start: registries' names
  { value: "ghcr.io", hint: "GitHub Container Registry" },
  { value: "mcr.microsoft.com", hint: "Microsoft Artifact Registry" },
  { value: "quay.io", hint: "Quay" },
  // i18n-ignore-end
];

const HOP_ICON: Record<Hop, LucideIcon> = { container: Box, engine: Server, host: Laptop, proxy: Waypoints, target: Earth };

const FIX_ICON: Record<FixKind, LucideIcon> = {
  applyProxy: Wrench,
  passProxy: Waypoints,
  trustCertificate: ShieldCheck,
  changeSubnet: NetworkIcon,
  setDns: Server,
  freePort: Plug,
  manual: SquareTerminal,
};

const verdictLook = {
  pass: { tone: "ok", icon: CircleCheck },
  warn: { tone: "warn", icon: TriangleExclamationPoint },
  fail: { tone: "danger", icon: CircleX },
} as const;

/** Checks Network Doctor's own copy against the backend's: no loopback, no UDP. */
function targetProblem(text: string): string | null {
  const host = text
    .trim()
    .replace(/^https?:\/\//i, "")
    .split(/[/?#]/)[0]
    .replace(/:\d+$/, "")
    .replace(/^\[|\]$/g, "")
    .toLowerCase();
  if (/\/(udp|tcp)$/i.test(text.trim())) return t("networkDoctor.to.problem.protocol", "Network Doctor checks TCP: enter a host, host:port or URL without {{udp}} or {{tcp}}.", { udp: "/udp", tcp: "/tcp" });
  if (host === "localhost" || host.endsWith(".localhost") || host === "::1" || host.startsWith("127.")) {
    return t("networkDoctor.to.problem.local", "Network Doctor checks the way out of this computer. For something on this computer, trace between containers instead.");
  }
  return null;
}

/**
 * Network Doctor: pick where to start (a new container or a running one) and a host on the
 * internet, then follow the way out hop by hop. Runs are Activity jobs keyed by `panelKey`, so
 * leaving doesn't stop them and coming back shows the latest.
 */
export default function NetworkDoctorPanel({
  panelKey,
  href,
  source: fixed,
  sources,
  initialTarget,
  initialSource,
  autoRun,
  onAutoRun,
}: {
  panelKey: string;
  href: string;
  /** Fixed on a container's own page. */
  source?: { id: string; name: string };
  /** The containers to choose from; every running one when left out. */
  sources?: DoctorSource[];
  initialTarget?: string | null;
  initialSource?: string | null;
  /** Start at once when the helper is already on the engine (Run Network Doctor elsewhere in the app). */
  autoRun?: boolean;
  onAutoRun?: () => void;
}) {
  const t = useT();
  const idBase = useId();
  const { activeInfo } = useEngine();
  const engine = activeInfo?.kind;
  const context = useDoctorContext(!!engine);
  const { state, start, cancel } = useDoctor(panelKey, href);
  const report = "report" in state ? state.report : null;
  const listed = useContainers();
  const support = supportOf(activeInfo, SOURCE_CAPABILITY);
  const canJoin = support?.support !== "unsupported";
  const choices: DoctorSource[] = useMemo(
    () =>
      sources ??
      (listed.data ?? []).map((c) => ({ id: c.id, name: c.name, running: c.state === "running", hint: c.state === "running" ? (c.networks ?? []).join(", ") : t("networkDoctor.from.stopped", "Stopped") })),
    [sources, listed.data, t],
  );
  const hosts = useMemo(() => commonHosts(), [t]);
  const pick = (wanted: string | null | undefined) => (wanted ? choices.find((c) => c.running && (c.id === wanted || c.name === wanted))?.id : undefined);
  const [chosen, setChosen] = useState<string>(() => pick(initialSource) ?? pick(report?.source) ?? NEW);
  const [target, setTarget] = useState(initialTarget || report?.target || "");
  const [error, setError] = useState<string | null>(null);
  const running = state.phase === "running";
  const helper = context.data;
  const sourceId = fixed?.id ?? (chosen === NEW || !canJoin ? null : chosen);
  const sourceName = fixed?.name ?? choices.find((c) => c.id === sourceId)?.name ?? null;

  useEffect(() => setError(null), [target, chosen]);
  // A container chosen on a link arrives with the list.
  useEffect(() => {
    const found = pick(initialSource);
    if (found) setChosen(found);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialSource, choices.length]);

  const run = (allowPull: boolean, id: string | null = sourceId) => {
    const to = target.trim() || DEFAULT_TARGET;
    const problem = targetProblem(to);
    if (problem) return setError(problem);
    const from = fixed?.name ?? choices.find((c) => c.id === id)?.name ?? t("networkDoctor.job.newContainer", "a new container");
    start({ source: id, target: to, allowPull }, { from, to });
  };

  const submit = (event?: FormEvent) => {
    event?.preventDefault();
    if (running || !helper) return;
    run(!helper.helperInstalled);
  };

  // A link's container is looked up in the list, so an automatic run waits for it.
  const waiting = !!initialSource && !fixed && !sources && listed.isPending;
  const asked = useRef(false);
  useEffect(() => {
    if (!autoRun || asked.current || !helper || running || waiting) return;
    asked.current = true;
    if (helper.helperInstalled) run(false, fixed?.id ?? (canJoin ? (pick(initialSource) ?? null) : null));
    onAutoRun?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoRun, helper, running, waiting]);

  // English writes "api's network" but "WSL Containers' network": a select form for each.
  const engineName = engineNames[engine ?? "docker"];
  const fromHint = !canJoin
    ? support?.support === "unsupported"
      ? support.reason
      : null
    : sourceId
      ? sourceName !== null
        ? t(
            "networkDoctor.from.hint.inside",
            {
              endsInS: "The checks run inside {{name}}' network, so they see its DNS server, proxy variables and routes.",
              other: "The checks run inside {{name}}'s network, so they see its DNS server, proxy variables and routes.",
            },
            { select: sourceName.endsWith("s") ? "endsInS" : "other", name: sourceName },
          )
        : t("networkDoctor.from.hint.insideUnnamed", "The checks run inside the container's network, so they see its DNS server, proxy variables and routes.")
      : t(
          "networkDoctor.from.hint.new",
          {
            endsInS: "A new container on {{engine}}' default network, as any container you run starts.",
            other: "A new container on {{engine}}'s default network, as any container you run starts.",
          },
          { select: engineName.endsWith("s") ? "endsInS" : "other", engine: engineName },
        );

  return (
    <div className="trace doctor">
      <form className="trace-form doctor-form" onSubmit={submit} aria-label={t("networkDoctor.run", "Run Network Doctor")}>
        {!fixed && (
          <Select className="field trace-source" selectedKey={canJoin ? chosen : NEW} onSelectionChange={(k: Key | null) => setChosen(k == null ? NEW : String(k))} isDisabled={running}>
            <Label className="field-label">{t("networkDoctor.from.label", "From")}</Label>
            <AriaButton className="input select-trigger">
              <SelectValue>{({ selectedText }) => <span className="truncate">{selectedText}</span>}</SelectValue>
              <ChevronDown size={14} aria-hidden="true" className="subtle" />
            </AriaButton>
            <Popover className="popover" placement="bottom start">
              <ListBox
                className="menu"
                items={[{ id: NEW, name: t("networkDoctor.from.newContainer", "A new container"), running: true, hint: t("networkDoctor.from.defaultNetwork", "Default network") }, ...choices]}
              >
                {(c: DoctorSource) => (
                  <ListBoxItem id={c.id} className="menu-item" textValue={c.name} isDisabled={c.id !== NEW && (!c.running || !canJoin)}>
                    {c.id === NEW ? (
                      <Box size={12} aria-hidden="true" className="subtle" />
                    ) : (
                      <Lamp
                        spec={{ tone: c.running ? "ok" : "idle", label: c.running ? t("networkDoctor.from.running", "Running") : t("networkDoctor.from.stopped", "Stopped"), icon: Circle, filled: c.running }}
                        hideLabel
                        size={12}
                      />
                    )}
                    <span className="menu-item-label">{c.name}</span>
                    {c.hint && <span className="menu-item-hint">{c.hint}</span>}
                  </ListBoxItem>
                )}
              </ListBox>
            </Popover>
          </Select>
        )}
        <ComboBox
          className="field trace-target"
          allowsCustomValue
          inputValue={target}
          onInputChange={setTarget}
          onSelectionChange={(k) => {
            if (k != null) setTarget(String(k));
          }}
          menuTrigger="focus"
          items={hosts}
          isDisabled={running}
          aria-describedby={`${idBase}-hint`}
        >
          <Label className="field-label">{t("networkDoctor.to.label", "To")}</Label>
          <div className="combo">
            <Input className="input mono" placeholder={DEFAULT_TARGET} spellCheck={false} autoComplete="off" />
            <AriaButton className="btn btn-icon btn-quiet btn-sm combo-toggle" aria-label={t("networkDoctor.to.showHosts", "Show common hosts")}>
              <ChevronDown size={14} aria-hidden="true" />
            </AriaButton>
          </div>
          <Popover className="popover combo-popover" placement="bottom start">
            <ListBox className="menu">
              {(host: CommonHost) => (
                <ListBoxItem id={host.value} className="menu-item" textValue={host.value}>
                  <Earth size={12} aria-hidden="true" className="subtle" />
                  <span className="menu-item-label mono">{host.value}</span>
                  <span className="menu-item-hint">{host.hint}</span>
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
        </ComboBox>
        <div className="trace-buttons">
          {/* Keys keep Cancel and Run apart: a cancel that lands at once must not turn the same
              button into the submit button before its click event fires. */}
          {running ? (
            <Button key="cancel" onPress={cancel}>
              {t("networkDoctor.cancel", "Cancel")}
            </Button>
          ) : (
            <Button key="run" type="submit" variant="primary" icon={Stethoscope} isDisabled={!helper}>
              {helper && !helper.helperInstalled ? t("networkDoctor.pullAndRun", "Pull Helper and Run") : t("networkDoctor.run", "Run Network Doctor")}
            </Button>
          )}
        </div>
        <p id={`${idBase}-hint`} className="field-description trace-hint">
          {t("networkDoctor.to.hint", "A host, host:port or URL on the internet. Left empty, it checks {{target}}, where most pulls start.", { target: DEFAULT_TARGET })}
          {fromHint && ` ${fromHint}`}
        </p>
        {error && (
          <p className="field-error trace-error" role="alert">
            {error}
          </p>
        )}
      </form>

      {helper && !helper.helperInstalled && state.phase === "idle" && (
        <p className="trace-note">
          <Info size={14} aria-hidden="true" />
          <span>
            <T
              id="networkDoctor.helper.note"
              message="The container checks run in a small helper container, so they work with any image. The first run pulls {{image}} (about 2 MB); helpers are removed when the run ends."
              values={{ image: <span className="mono">{helper.helperImage}</span> }}
            />
          </span>
        </p>
      )}
      {context.error && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("networkDoctor.helper.failed", "Couldn't ask the engine about its helper image")}>
          {toEngineError(context.error).message}
        </Banner>
      )}
      {state.phase === "error" && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("networkDoctor.failed", "Couldn't run Network Doctor")}>
          {state.error.message}
        </Banner>
      )}
      {state.phase === "cancelled" && <p className="trace-note subtle">{t("networkDoctor.cancelled", "Network Doctor stopped. Its helpers were removed.")}</p>}
      {running && !report && <SkeletonRows rows={3} label={t("networkDoctor.starting", "Starting Network Doctor")} />}
      {report && <DoctorResult report={report} running={running} onRunAgain={() => run(false)} />}
    </div>
  );
}

/** The way out as five stations: each hop's lamp and word, and where it breaks. Pressing one jumps to its steps. */
function PathStrip({ report, groupId }: { report: DoctorReport; groupId: (hop: Hop) => string }) {
  const t = useT();
  const broken = report.verdict?.status === "fail" ? report.verdict.hop : null;
  const at = broken ? report.hops.findIndex((h) => h.hop === broken) : -1;
  return (
    <ol className="doctor-path" aria-label={t("networkDoctor.path.label", "The way out")}>
      {report.hops.map((h, i) => {
        const Icon = HOP_ICON[h.hop];
        return (
          <li key={h.hop} className="doctor-hop" data-status={h.status} data-break={i === at || undefined} data-beyond={(at >= 0 && i > at) || undefined}>
            <AriaButton className="doctor-hop-button" onPress={() => document.getElementById(groupId(h.hop))?.focus()}>
              <span className="doctor-hop-station" aria-hidden="true">
                <Icon size={18} />
              </span>
              <span className="doctor-hop-text">
                <span className="visually-hidden">{hopHeading(h.hop, report)}: </span>
                <span className="doctor-hop-label truncate" title={h.label}>
                  {h.label}
                </span>
                <Lamp spec={stepLamp[h.status]} size={12} />
                {i === at && <span className="doctor-hop-break">{t("networkDoctor.path.breaks", "Breaks here")}</span>}
              </span>
            </AriaButton>
          </li>
        );
      })}
    </ol>
  );
}

/** The path, the verdict with its fixes, then every step grouped by hop. */
export function DoctorResult({ report, running, onRunAgain }: { report: DoctorReport; running: boolean; onRunAgain: () => void }) {
  const t = useT();
  const idBase = useId();
  const { notify } = useActivity();
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  useEffect(() => setToggled({}), [report.startedMs]);
  const verdict = report.verdict;
  const look = verdict && verdict.status in verdictLook ? verdictLook[verdict.status as keyof typeof verdictLook] : null;
  const latest = [...report.steps].reverse().find((s) => s.status !== "pending" && s.status !== "running");
  const groupId = (hop: Hop) => `${idBase}-${hop}`;
  const copy = () => void navigator.clipboard.writeText(doctorMarkdown(report)).then(() => notify({ tone: "ok", title: t("networkDoctor.result.copied", "Copied the Network Doctor report") }, "info"));
  let index = 0;
  return (
    <div className="trace-result doctor-result">
      <p className="visually-hidden" role="status">
        {verdict
          ? verdictTitle(verdict)
          : latest
            ? t("networkDoctor.result.status", "{{step}}: {{status}}. {{summary}}", { step: latest.title, status: stepStatusLabel[latest.status], summary: latest.summary })
            : t("networkDoctor.starting", "Starting Network Doctor")}
      </p>
      <PathStrip report={report} groupId={groupId} />
      {verdict && look && (
        <Banner
          tone={look.tone}
          icon={look.icon}
          title={verdictTitle(verdict)}
          quiet
          actions={
            <>
              <Button size="sm" icon={RotateCw} isDisabled={running} onPress={onRunAgain}>
                {t("networkDoctor.result.runAgain", "Run Again")}
              </Button>
              <Button size="sm" icon={Copy} onPress={copy}>
                {t("networkDoctor.result.copy", "Copy Report")}
              </Button>
            </>
          }
        >
          {report.elapsedMs != null && (
            <span className="doctor-meta num">
              {t("networkDoctor.result.checked", "Checked {{when}}, in {{seconds}} s", { when: formatDateTime(report.startedMs / 1000), seconds: (report.elapsedMs / 1000).toFixed(1) })}
            </span>
          )}
        </Banner>
      )}
      {verdict && verdict.fixes.length > 0 && (
        <ul className="doctor-fixes" aria-label={t("networkDoctor.result.fixes", "Fixes")}>
          {verdict.fixes.map((fix) => (
            <FixItem key={`${fix.kind}:${fix.title}`} fix={fix} report={report} />
          ))}
        </ul>
      )}
      {HOPS.map((hop) => {
        const steps = report.steps.filter((s) => s.hop === hop);
        if (!steps.length) return null;
        const view = report.hops.find((h) => h.hop === hop);
        const heading = hopHeading(hop, report);
        return (
          <section key={hop} className="doctor-group" aria-labelledby={groupId(hop)}>
            <h3 id={groupId(hop)} className="doctor-group-title" tabIndex={-1}>
              {view && <Lamp spec={stepLamp[view.status]} hideLabel size={12} />}
              <span className="truncate">{heading}</span>
            </h3>
            <ol className="steps trace-steps" aria-label={t("networkDoctor.result.steps", "Steps for {{hop}}", { hop: heading })} aria-busy={running || undefined}>
              {steps.map((step) => {
                index += 1;
                const open = toggled[step.id] ?? (step.status === "fail" || step.status === "warn");
                return <StepRow key={step.id} step={step} index={index} open={open} onToggle={() => setToggled((prev) => ({ ...prev, [step.id]: !open }))} />;
              })}
            </ol>
          </section>
        );
      })}
    </div>
  );
}

/** One fix: what to do, why, a snippet to copy, and the action when Quayside can take it. */
function FixItem({ fix, report }: { fix: DoctorFix; report: DoctorReport }) {
  const t = useT();
  const Icon = FIX_ICON[fix.kind];
  return (
    <li className="doctor-fix" data-kind={fix.kind}>
      <Icon className="doctor-fix-icon" size={16} aria-hidden="true" />
      <div className="doctor-fix-body">
        <p className="doctor-fix-title">{fix.title}</p>
        <p className="doctor-fix-detail">{fix.detail}</p>
        {fix.subnet && (
          <p className="doctor-fix-subnet">
            <T id="networkDoctor.fix.subnet" message="Free here: {{subnet}}" values={{ subnet: <span className="mono">{fix.subnet}</span> }} />{" "}
            <CopyButton value={fix.subnet} label={t("networkDoctor.fix.copySubnet", "Copy the subnet")} />
          </p>
        )}
        {fix.snippet && <Snippet text={fix.snippet} label={t("networkDoctor.fix.copySnippet", "Copy")} />}
      </div>
      <div className="doctor-fix-actions">
        <FixAction fix={fix} report={report} />
      </div>
    </li>
  );
}

function FixAction({ fix, report }: { fix: DoctorFix; report: DoctorReport }) {
  const t = useT();
  const navigate = useNavigate();
  const engine = fix.engine ?? report.engine;
  switch (fix.kind) {
    case "applyProxy":
      return <ApplyProxyAction engine={engine} />;
    case "passProxy":
      return <PassProxyAction proxy={report.proxy} />;
    case "trustCertificate":
      return fix.certificate ? <TrustAction fix={fix} engine={engine} /> : null;
    case "changeSubnet":
      return (
        <Button size="sm" icon={NetworkIcon} onPress={() => navigate(fix.href ?? "/networks?create=1")}>
          {t("networkDoctor.fix.createNetwork", "Create a Network…")}
        </Button>
      );
    case "freePort":
      return (
        <Button size="sm" icon={Plug} onPress={() => navigate(fix.href ?? "/ports")}>
          {t("networkDoctor.fix.openPorts", "Open Ports")}
        </Button>
      );
    default:
      return null;
  }
}

/** Settings > Network's own Apply, with its "What will change" dialog; the settings themselves when there's nothing to apply here. */
function ApplyProxyAction({ engine }: { engine: EngineKind }) {
  const t = useT();
  const navigate = useNavigate();
  const row = useEngineNetwork(engine);
  const [open, setOpen] = useState(false);
  if (!row.data)
    return (
      <Button size="sm" icon={Wrench} isPending={row.isPending} isDisabled>
        {t("networkDoctor.fix.apply", "Apply…")}
      </Button>
    );
  if (rowAction(row.data) !== "apply")
    return (
      <Button size="sm" icon={Wrench} onPress={() => navigate("/settings?section=network")}>
        {t("networkDoctor.fix.openSettings", "Open Network Settings")}
      </Button>
    );
  return (
    <>
      <Button size="sm" icon={Wrench} onPress={() => setOpen(true)}>
        {t("networkDoctor.fix.apply", "Apply…")}
      </Button>
      <EngineApplyDialog row={row.data} isOpen={open} onOpenChange={setOpen} />
    </>
  );
}

interface Change {
  /** Tells the changes apart. */
  id: string;
  icon: LucideIcon;
  /** The change as a phrase: its verb set apart with `changeWord`, then what it changes. */
  what: ReactNode;
  detail: string;
}

/** A change's verb, set apart from what it changes. */
const changeWord = (text: ReactNode) => <span className="engine-change-word">{text}</span>;

/** "What will change", then Approve: the approval card the AI assists and engine Apply use. */
function ApprovalDialog({
  isOpen,
  onOpenChange,
  title,
  intro,
  changes,
  approveLabel,
  approveIcon,
  onApprove,
  children,
}: {
  isOpen: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  intro: string;
  changes: Change[];
  approveLabel: string;
  approveIcon: LucideIcon;
  onApprove: () => Promise<void>;
  children?: ReactNode;
}) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const approve = async (close: () => void) => {
    setBusy(true);
    setError(null);
    try {
      await onApprove();
      close();
    } catch (e) {
      setError(toEngineError(e).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(o) => !busy && onOpenChange(o)} isDismissable={!busy}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog engine-apply">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {title}
              </Heading>
              <DialogBody>
                <p className="muted">{t("networkDoctor.approval.intro", "{{intro}} Nothing changes until you approve.", { intro })}</p>
                {children}
                <ol className="engine-changes" aria-label={t("networkDoctor.approval.changes", "What will change")}>
                  {changes.map((c) => (
                    <li key={c.id} className="engine-change">
                      <c.icon className="engine-change-icon" size={16} aria-hidden="true" />
                      <span className="engine-change-text">
                        <span className="engine-change-what">{c.what}</span>
                        <span className="subtle">{c.detail}</span>
                      </span>
                    </li>
                  ))}
                </ol>
                {error && (
                  <p className="field-error" role="alert">
                    {error}
                  </p>
                )}
              </DialogBody>
              <div className="dialog-actions">
                <Button autoFocus onPress={close} isDisabled={busy}>
                  {t("networkDoctor.cancel", "Cancel")}
                </Button>
                <Button variant="primary" icon={approveIcon} isPending={busy} onPress={() => void approve(close)}>
                  {approveLabel}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function PassProxyAction({ proxy }: { proxy: string | null }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size="sm" icon={ToggleRight} onPress={() => setOpen(true)}>
        {t("networkDoctor.passProxy.open", "Turn On…")}
      </Button>
      <ApprovalDialog
        isOpen={open}
        onOpenChange={setOpen}
        title={t("networkDoctor.passProxy.title", "Pass the proxy to new containers?")}
        intro={t("networkDoctor.passProxy.intro", "Quayside changes one setting in Settings > Network.")}
        changes={[
          {
            id: "setting",
            icon: ToggleRight,
            what: <T id="networkDoctor.change.turnsOn" message="{{#word}}Turns on{{/word}} {{setting}}" values={{ word: changeWord, setting: t("networkDoctor.passProxy.setting", "Pass the proxy to new containers") }} />,
            detail: proxy
              ? t("networkDoctor.passProxy.detail", "New containers get HTTP_PROXY, HTTPS_PROXY and NO_PROXY for {{proxy}}. Containers that exist keep what they have until you recreate them.", { proxy })
              : t("networkDoctor.passProxy.detailNoProxy", "New containers get HTTP_PROXY, HTTPS_PROXY and NO_PROXY. Containers that exist keep what they have until you recreate them."),
          },
        ]}
        approveLabel={t("networkDoctor.passProxy.approve", "Turn On")}
        approveIcon={ToggleRight}
        onApprove={async () => {
          client.setQueryData(CONTAINERS_NETWORK_KEY, await engineNetworkApi.saveContainers({ proxy: true }));
          notify({ tone: "ok", title: t("networkDoctor.passProxy.done", "New containers get the proxy"), description: t("networkDoctor.checkAgain", "Run Network Doctor again to check.") }, "success");
        }}
      />
    </>
  );
}

/** Groups a fingerprint in fours, the way Settings > Network shows them. */
const grouped = (fingerprint: string) => (fingerprint.match(/.{1,4}/g) ?? [fingerprint]).join(" ");

/**
 * Trust the authority the network signs HTTPS with: adds the certificate the run found, turns on
 * Trust added certificates in new containers, then opens the engine's Apply with what it writes.
 */
function TrustAction({ fix, engine }: { fix: DoctorFix; engine: EngineKind }) {
  const t = useT();
  const cert = fix.certificate!;
  const client = useQueryClient();
  const { notify } = useActivity();
  const [open, setOpen] = useState(false);
  const [row, setRow] = useState<EngineNetwork | null>(null);
  const current = useEngineNetwork(engine, open).data;
  const name = cert.subject || cert.issuer;
  const leaves = (target: string) => <T id="networkDoctor.change.leaves" message="{{#word}}Leaves{{/word}} {{name}}" values={{ word: changeWord, name: target }} />;
  // Where Quayside can't give the engine certificates, the last item says so instead of promising Apply.
  const apply: Change =
    current?.state === "unsupported"
      ? { id: "engine", icon: Info, what: leaves(current.name), detail: t("networkDoctor.trust.unsupported", "Quayside can't add certificates to it, so its own pulls still won't trust this one.") }
      : current?.state === "readOnly"
        ? {
            id: "engine",
            icon: Info,
            what: leaves(current.name),
            detail: current.elsewhere
              ? t("networkDoctor.trust.elsewhere", "It keeps its own certificates: add this one in {{place}}.", { place: current.elsewhere })
              : t("networkDoctor.trust.ownCertificates", "It keeps certificates of its own."),
          }
        : {
            id: "engine",
            icon: Wrench,
            what: (
              <T
                id="networkDoctor.change.thenShows"
                message="{{#word}}Then shows{{/word}} {{dialog}}"
                values={{ word: changeWord, dialog: t("networkDoctor.trust.applyTo", "Apply to {{engine}}", { engine: engineNames[engine] }) }}
              />
            ),
            detail: t("networkDoctor.trust.applyDetail", "Every file it writes, before anything changes there."),
          };
  return (
    <>
      <Button size="sm" icon={ShieldCheck} onPress={() => setOpen(true)}>
        {t("networkDoctor.trust.open", "Trust…")}
      </Button>
      <ApprovalDialog
        isOpen={open}
        onOpenChange={setOpen}
        title={t("networkDoctor.trust.title", "Trust {{name}}?", { name })}
        intro={t("networkDoctor.trust.intro", "Your network re-signs HTTPS with this certificate. Trust it only if it's your organization's.")}
        changes={[
          {
            id: "certificate",
            icon: FilePen,
            what: <T id="networkDoctor.change.adds" message="{{#word}}Adds{{/word}} {{name}}" values={{ word: changeWord, name }} />,
            detail: t("networkDoctor.trust.addsDetail", "To Quayside's certificates in Settings > Network, so Quayside's own HTTPS connections trust it."),
          },
          {
            id: "setting",
            icon: ToggleRight,
            what: <T id="networkDoctor.change.turnsOn" message="{{#word}}Turns on{{/word}} {{setting}}" values={{ word: changeWord, setting: t("networkDoctor.trust.setting", "Trust added certificates in new containers") }} />,
            detail: t("networkDoctor.trust.settingDetail", "New containers get a certificate bundle at {{path}}. Ones that exist keep theirs until recreated.", { path: "/etc/ssl/quayside" }),
          },
          apply,
        ]}
        approveLabel={t("networkDoctor.trust.approve", "Trust")}
        approveIcon={ShieldCheck}
        onApprove={async () => {
          await doctorApi.trust(cert.fingerprint);
          client.setQueryData(CONTAINERS_NETWORK_KEY, await engineNetworkApi.saveContainers({ certificates: true }));
          void client.invalidateQueries({ queryKey: ["network"] });
          const fresh = await engineNetworkApi.status(engine, true);
          client.setQueryData(engineNetworkKey(engine), fresh);
          notify({ tone: "ok", title: t("networkDoctor.trust.done", "Trusted {{name}}", { name }), description: t("networkDoctor.checkAgain", "Run Network Doctor again to check.") }, "success");
          if (rowAction(fresh) === "apply") setRow(fresh);
          else if (fresh.state !== "applied") notify({ tone: "info", title: fresh.name, description: fresh.summary }, "info");
        }}
      >
        <dl className="doctor-cert">
          <div>
            <dt>{t("networkDoctor.trust.certificate", "Certificate")}</dt>
            <dd>{cert.subject}</dd>
          </div>
          <div>
            <dt>{t("networkDoctor.trust.issuedBy", "Issued by")}</dt>
            <dd>{cert.selfSigned ? t("networkDoctor.trust.selfSigned", "Itself (a root)") : cert.issuer}</dd>
          </div>
          <div>
            <dt>{t("networkDoctor.trust.validUntil", "Valid until")}</dt>
            <dd>{formatDateTime(cert.notAfterMs / 1000)}</dd>
          </div>
          <div>
            {/* i18n-ignore: the hash's name */}
            <dt>SHA-256</dt>
            <dd className="mono doctor-cert-fingerprint" translate="no">
              {grouped(cert.fingerprint)}
            </dd>
          </div>
        </dl>
      </ApprovalDialog>
      {row && <EngineApplyDialog row={row} isOpen onOpenChange={(o) => !o && setRow(null)} />}
    </>
  );
}
