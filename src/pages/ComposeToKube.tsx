import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  ArrowRightLeft,
  Ban,
  ChevronDown,
  CircleCheck,
  CircleX,
  FileCode,
  FolderDown,
  Hammer,
  LoaderCircle,
  Lock,
  PackageOpen,
  RefreshCw,
  Rocket,
  RotateCcw,
  RotateCw,
  ShipWheel,
  Timer,
  Trash,
  TriangleExclamationPoint,
  Upload,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  Button as AriaButton,
  Breadcrumb,
  Breadcrumbs,
  Dialog,
  Heading,
  Input,
  Label,
  Link,
  ListBox,
  ListBoxItem,
  Modal,
  ModalOverlay,
  Popover,
  Select,
  SelectValue,
  Tab,
  TabList,
  TabPanel,
  Tabs,
  Text,
  TextField,
  type Key,
} from "react-aria-components";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { CopyButton, DetailHeader, MetaItem } from "../components/DetailLayout";
import { CodeView } from "../components/FilePreview";
import { ObjectDiffs } from "../components/HelmDialogs";
import { Section, slug } from "../components/Section";
import { Lamp, type LampSpec } from "../components/status";
import { Banner, Button, EmptyState, SkeletonRows } from "../components/ui";
import { api } from "../lib/api";
import { useActivity } from "../lib/activity";
import {
  convertApi,
  defaultTarget,
  deployTargets,
  listOf,
  namespaceProblem,
  reportSummary,
  useConversion,
  withPick,
  type Conversion,
  type ConvertChoices,
  type ConvertedService,
  type DeployPlan,
  type DeployTarget,
  type Deployed,
  type ParityItem,
  type Verdict,
} from "../lib/convert";
import { useActiveKind } from "../lib/engine";
import { pluralize } from "../lib/format";
import { KUBE_CLUSTER_KEY, KUBE_STATUS_KEY, kubeApi, useKubeCluster, useKubeStatus } from "../lib/kube";
import { useUi } from "../lib/ui";

/**
 * Preview for Kubernetes… (docs/compose-to-kubernetes.md): a Compose app as Kubernetes objects. The
 * report says what changes on the way, each with a lamp, why and a choice; each service sits beside
 * the objects it becomes; Deploy shows a dry run's diff before anything changes; and Save as
 * Kustomize Folder writes the objects where you pick.
 */

const message = (e: unknown) => (e as { message?: string } | null)?.message ?? String(e);
const NO_CHOICES: ConvertChoices = { namespace: null, picks: {}, registry: null };

/** A report item's lamp: a shape and a word, as everywhere. */
const VERDICT_LAMP: Record<Verdict, LampSpec> = {
  check: { tone: "warn", label: "Check", icon: TriangleExclamationPoint },
  changed: { tone: "info", label: "Changes", icon: ArrowRightLeft },
  leftOut: { tone: "idle", label: "Left out", icon: Ban },
  kept: { tone: "ok", label: "Kept", icon: CircleCheck },
};

const GROUPS: { verdict: Verdict; title: string }[] = [
  { verdict: "check", title: "Check before deploying" },
  { verdict: "changed", title: "Works differently" },
  { verdict: "leftOut", title: "Left out" },
  { verdict: "kept", title: "Kept as it is" },
];

/** Workloads first, then what reaches them, then what they read. */
const KIND_ORDER = ["Deployment", "StatefulSet", "Job", "Service", "PersistentVolumeClaim", "ConfigMap", "Secret", "NetworkPolicy", "Namespace"];
const kindRank = (kind: string) => {
  const i = KIND_ORDER.indexOf(kind);
  return i < 0 ? KIND_ORDER.length : i;
};

const itemAnchor = (id: string) => `c2k-item-${slug(id)}`;

function reduced() {
  return document.documentElement.dataset.motion === "reduced" || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

function useDebounced<T>(value: T, ms: number) {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const t = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(t);
  }, [value, ms]);
  return settled;
}

function summaryLamp(c: Conversion | undefined, busy: boolean, failed: boolean): LampSpec {
  if (busy || (!c && !failed)) return { tone: "info", label: "Converting…", icon: LoaderCircle, spin: true };
  if (!c) return { tone: "danger", label: "Can't convert", icon: CircleX };
  if (c.summary.check > 0) return { tone: "warn", label: `${c.summary.check} to check`, icon: TriangleExclamationPoint };
  return { tone: "ok", label: "Ready to deploy", icon: CircleCheck };
}

/** Why Deploy can't start yet, or null when it can. */
function deployBlock(data: Conversion | undefined, target: DeployTarget | null, nsError: string | null, running: boolean): string | null {
  if (!data) return "Waiting for the conversion.";
  if (!target) return "There's no cluster to deploy to.";
  return target.blocked ?? nsError ?? (running ? "It's deploying." : null);
}

// ───────────── The page ─────────────

export function ComposeToKubePage() {
  const { name: raw = "" } = useParams();
  const name = decodeURIComponent(raw);
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const engine = useActiveKind();
  // The list the Apps page keeps fresh; this page reads it and polls nothing of its own.
  const apps = useQuery({ queryKey: [engine, "apps"], queryFn: () => api.apps(engine), staleTime: 30_000 });
  const app = apps.data?.find((a) => a.name === name && a.provider === "compose");
  const status = useKubeStatus();
  const cluster = useKubeCluster();
  const targets = useMemo(() => deployTargets(status.data, cluster.data), [status.data, cluster.data]);
  const target = targets.find((t) => t.id === params.get("context")) ?? defaultTarget(targets, status.data);
  const context = target?.id ?? null;
  const settled = !status.isPending && !cluster.isPending;

  const [choices, setChoices] = useState<ConvertChoices>(NO_CHOICES);
  const conversion = useConversion(engine, app?.file, choices, context, settled);
  const data = conversion.data;

  const [nsDraft, setNsDraft] = useState<string | null>(null);
  const nsSettled = useDebounced(nsDraft, 400);
  const nsError = nsDraft === null ? null : namespaceProblem(nsDraft);
  useEffect(() => {
    if (nsSettled === null || namespaceProblem(nsSettled)) return;
    setChoices((c) => (c.namespace === nsSettled ? c : { ...c, namespace: nsSettled }));
  }, [nsSettled]);
  const [registryDraft, setRegistryDraft] = useState<string | null>(null);
  const registrySettled = useDebounced(registryDraft, 500);
  useEffect(() => {
    if (registrySettled === null) return;
    const next = registrySettled.trim() || null;
    setChoices((c) => (c.registry === next ? c : { ...c, registry: next }));
  }, [registrySettled]);

  const [service, setService] = useState<string | null>(null);
  const [flash, setFlash] = useState<string | null>(null);
  useEffect(() => {
    if (!flash) return;
    const t = window.setTimeout(() => setFlash(null), 2000);
    return () => window.clearTimeout(t);
  }, [flash]);
  const [deploying, setDeploying] = useState(false);
  const { jobs } = useActivity();
  const running = jobs.find((j) => j.status === "running" && j.title.startsWith(`Deploy ${name} to `));
  const save = useSaveFolder(name, app?.dir ?? null);

  if (apps.isPending) {
    return (
      <div className="page">
        <SkeletonRows rows={3} label="Loading app" />
      </div>
    );
  }
  if (!app) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title="This app isn't here anymore"
          actions={
            <Button variant="primary" onPress={() => navigate("/apps")}>
              Back to Apps
            </Button>
          }
        >
          Quayside converts the Compose apps on the Apps page. Open the app's compose file again to bring it back.
        </EmptyState>
      </div>
    );
  }
  if (!app.file) {
    return (
      <div className="page">
        <EmptyState
          art={<ContainerArt />}
          title={`Quayside doesn't know where ${name}'s compose file is`}
          actions={
            <Button variant="primary" onPress={() => navigate(`/apps/${encodeURIComponent(name)}`)}>
              Open {name}
            </Button>
          }
        >
          Its containers don't say where the file is, and the conversion reads it. Open the file from the app's page, then come back.
        </EmptyState>
      </div>
    );
  }

  const file = app.file;
  const pickContext = (id: string) => setParams((p) => (p.set("context", id), p), { replace: true });
  const choose = (item: string, option: string) => setChoices((c) => withPick(c, item, option));
  const picked = Object.keys(choices.picks).length > 0;
  const showService = (svc: string) => {
    setService(svc);
    document.getElementById("c2k-services")?.scrollIntoView({ block: "start", behavior: reduced() ? "auto" : "smooth" });
    window.setTimeout(() => [...document.querySelectorAll<HTMLElement>("#c2k-services [role=tab]")].find((t) => t.textContent?.trim() === svc)?.focus({ preventScroll: true }), 0);
  };
  const showItem = (id: string) => {
    setFlash(id);
    const el = document.getElementById(itemAnchor(id));
    el?.scrollIntoView({ block: "center", behavior: reduced() ? "auto" : "smooth" });
    el?.focus({ preventScroll: true });
  };

  const lamp = summaryLamp(data, conversion.isFetching, !!conversion.error);
  const blocked = deployBlock(data, target, nsError, !!running);
  // The lamp says how many to check, so the line beside it says the rest of the report.
  const onlyChecks = !!data && data.summary.check > 0 && data.summary.changed + data.summary.leftOut + data.summary.kept === 0;

  return (
    <div className="page c2k-page">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/apps">Apps</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link href={`/apps/${encodeURIComponent(name)}`}>{name}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">Kubernetes</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <DetailHeader
        title={`${name} for Kubernetes`}
        status={
          <>
            <span role="status" className="c2k-lamp">
              <Lamp spec={running ? { tone: "info", label: "Deploying…", icon: LoaderCircle, spin: true } : lamp} />
            </span>
            {data && <MetaItem>{pluralize(data.summary.objects, "object")}</MetaItem>}
            {data && !onlyChecks && <MetaItem>{reportSummary({ ...data.summary, check: 0 })}</MetaItem>}
            {data && (
              <MetaItem title="The namespace the objects go in">
                <span className="mono" translate="no">
                  {data.namespace}
                </span>
              </MetaItem>
            )}
          </>
        }
        actions={
          <>
            <Button icon={FolderDown} isDisabled={!data || !!nsError} isPending={save.busy} onPress={() => void save.run(engine, file, choices, context)}>
              Save as Kustomize Folder…
            </Button>
            <Button variant="primary" icon={Rocket} isDisabled={!!blocked} onPress={() => setDeploying(true)}>
              {target ? `Deploy to ${target.label}…` : "Deploy…"}
            </Button>
          </>
        }
      />

      <TargetBar targets={targets} target={target} onPick={pickContext} namespace={nsDraft ?? data?.namespace ?? ""} nsError={nsError} onNamespace={setNsDraft} />

      {!targets.length && settled && (
        <Banner
          tone="info"
          icon={ShipWheel}
          title="No cluster to deploy to"
          actions={
            <Button size="sm" icon={ShipWheel} onPress={() => navigate("/settings?section=kubernetes")}>
              Set Up Quayside's Cluster
            </Button>
          }
        >
          {status.data?.problem ?? "Your kubeconfig has no contexts and Quayside's cluster isn't set up."} The preview and Save as Kustomize Folder work without one.
        </Banner>
      )}
      {target?.blocked &&
        (target.own && cluster.data?.state === "stopped" ? (
          <StartCluster />
        ) : (
          <Banner tone="warn" icon={TriangleExclamationPoint} title={`Quayside can't deploy to ${target.label} yet`}>
            {target.blocked}
          </Banner>
        ))}

      {conversion.error && !data ? (
        <Banner
          tone="danger"
          icon={CircleX}
          title={`Quayside can't convert ${name}`}
          actions={
            <Button size="sm" icon={RefreshCw} onPress={() => void conversion.refetch()}>
              Try Again
            </Button>
          }
        >
          <span className="c2k-error">{message(conversion.error)}</span>
        </Banner>
      ) : !data ? (
        <SkeletonRows rows={6} label="Converting" />
      ) : (
        <div className="c2k-body" data-stale={conversion.isFetching || undefined}>
          {conversion.error && (
            <Banner tone="warn" icon={TriangleExclamationPoint} title="Those choices didn't convert">
              <span className="c2k-error">{message(conversion.error)}</span> The page shows the last conversion that worked.
            </Banner>
          )}
          <Section
            id="c2k-report"
            title="What changes"
            count={data.report.length}
            actions={
              picked ? (
                <Button size="sm" variant="quiet" icon={RotateCcw} onPress={() => setChoices((c) => ({ ...c, picks: {} }))}>
                  Use Quayside's Choices
                </Button>
              ) : undefined
            }
          >
            <ParityReport conversion={data} registry={registryDraft ?? choices.registry ?? ""} onRegistry={setRegistryDraft} onChoose={choose} onService={showService} flash={flash} />
          </Section>
          <Section id="c2k-services" elementId="c2k-services" title="Services and their objects" count={data.services.length}>
            <ServicesView conversion={data} selected={service} onSelect={setService} onItem={showItem} />
          </Section>
          <Section id="c2k-folder" title="Kustomize folder" count={data.files.length}>
            <FolderView conversion={data} />
          </Section>
        </div>
      )}

      {deploying && data && target && (
        <DeployDialog conversion={data} file={file} choices={choices} target={target} onItem={showItem} onClose={() => setDeploying(false)} />
      )}
    </div>
  );
}

// ───────────── Where it goes ─────────────

function TargetBar({
  targets,
  target,
  onPick,
  namespace,
  nsError,
  onNamespace,
}: {
  targets: DeployTarget[];
  target: DeployTarget | null;
  onPick: (id: string) => void;
  namespace: string;
  nsError: string | null;
  onNamespace: (ns: string) => void;
}) {
  return (
    <div className="c2k-target" role="group" aria-label="Where the app goes">
      {targets.length > 0 && (
        <Select className="field c2k-cluster" selectedKey={target?.id ?? null} onSelectionChange={(k: Key | null) => k != null && onPick(String(k))}>
          <Label className="field-label">Cluster</Label>
          <AriaButton className="input select-trigger">
            <SelectValue>{({ selectedText }) => <span className={target?.own ? "truncate" : "truncate mono"}>{selectedText}</span>}</SelectValue>
            <ChevronDown size={14} aria-hidden="true" className="subtle" />
          </AriaButton>
          <Popover className="popover" placement="bottom start">
            <ListBox className="menu" items={targets}>
              {(t) => (
                <ListBoxItem id={t.id} className="menu-item" textValue={t.label}>
                  <span className={t.own ? "menu-item-label" : "menu-item-label mono"} translate={t.own ? undefined : "no"}>
                    {t.label}
                  </span>
                  {t.hint && <span className={t.own ? "menu-item-hint" : "menu-item-hint mono"}>{t.hint}</span>}
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
        </Select>
      )}
      <TextField className="field c2k-namespace" value={namespace} onChange={onNamespace} isInvalid={!!nsError}>
        <Label className="field-label">Namespace</Label>
        <Input className="input mono" autoComplete="off" spellCheck={false} />
        {nsError && (
          <Text slot="errorMessage" className="field-error">
            {nsError}
          </Text>
        )}
      </TextField>
      <p className="c2k-target-note subtle">
        {target?.own
          ? "Images built here are copied into Quayside's cluster, with no registry."
          : target
            ? "The cluster pulls every image, so images built here need a registry it reaches."
            : "Every object goes in this namespace."}
      </p>
    </div>
  );
}

/** Quayside's cluster is set up but stopped: start it from here, as Settings would. */
function StartCluster() {
  const { runTask } = useActivity();
  const engine = useActiveKind();
  const client = useQueryClient();
  return (
    <Banner
      tone="info"
      icon={ShipWheel}
      title="Quayside's cluster is stopped"
      actions={
        <Button
          size="sm"
          icon={ShipWheel}
          onPress={() =>
            runTask(engine, "Start Quayside's cluster", (id, out) => kubeApi.clusterStart(id, out), {
              title: "Quayside's cluster is running",
              invalidate: [],
              after: () => void client.invalidateQueries({ queryKey: KUBE_CLUSTER_KEY }),
            })
          }
        >
          Start Cluster
        </Button>
      }
    >
      Start it to deploy there. The preview and Save as Kustomize Folder don't need it.
    </Banner>
  );
}

// ───────────── The report ─────────────

function ParityReport({
  conversion,
  registry,
  onRegistry,
  onChoose,
  onService,
  flash,
}: {
  conversion: Conversion;
  registry: string;
  onRegistry: (r: string) => void;
  onChoose: (item: string, option: string) => void;
  onService: (svc: string) => void;
  flash: string | null;
}) {
  if (!conversion.report.length) {
    return <p className="subtle">Everything in this compose file means the same in Kubernetes.</p>;
  }
  return (
    <div className="c2k-report">
      {GROUPS.map((g) => {
        const items = conversion.report.filter((i) => i.verdict === g.verdict);
        if (!items.length) return null;
        return (
          <section key={g.verdict} className="c2k-group" aria-labelledby={`c2k-group-${g.verdict}`}>
            <h3 id={`c2k-group-${g.verdict}`} className="c2k-group-title">
              {g.title} <span className="summary-count num">{items.length}</span>
            </h3>
            <ul className="c2k-items">
              {items.map((item) => (
                <ParityRow key={item.id} item={item} registry={registry} onRegistry={onRegistry} onChoose={onChoose} onService={onService} flash={flash === item.id} />
              ))}
            </ul>
          </section>
        );
      })}
    </div>
  );
}

function ParityRow({
  item,
  registry,
  onRegistry,
  onChoose,
  onService,
  flash,
}: {
  item: ParityItem;
  registry: string;
  onRegistry: (r: string) => void;
  onChoose: (item: string, option: string) => void;
  onService: (svc: string) => void;
  flash: boolean;
}) {
  const titleId = `${itemAnchor(item.id)}-title`;
  const disabled = item.options.filter((o) => o.unavailable).map((o) => o.id);
  return (
    <li id={itemAnchor(item.id)} className="c2k-item" data-verdict={item.verdict} data-flash={flash || undefined} tabIndex={-1} aria-labelledby={titleId}>
      <span className="c2k-item-lamp">
        <Lamp spec={VERDICT_LAMP[item.verdict]} />
      </span>
      <div className="c2k-item-text">
        <div className="c2k-item-head">
          <h4 id={titleId} className="c2k-item-title">
            {item.title}
          </h4>
          {item.feature !== item.title && <span className="tag">{item.feature}</span>}
        </div>
        <p className="c2k-item-detail">{item.detail}</p>
        {item.services.length > 0 && (
          <p className="c2k-item-services">
            <span className="visually-hidden">Services: </span>
            {item.services.map((s) => (
              <AriaButton key={s} className="c2k-chip mono" onPress={() => onService(s)} aria-label={`Show ${s} beside its objects`}>
                {s}
              </AriaButton>
            ))}
          </p>
        )}
        {item.id === "builds" && item.chosen === "push" && (
          <TextField className="field c2k-registry" value={registry} onChange={onRegistry}>
            <Label className="field-label">Registry</Label>
            <Input className="input mono" placeholder="ghcr.io/you" autoComplete="off" spellCheck={false} />
            <Text slot="description" className="field-description">
              Deploying tags each image for it and pushes it there. Sign in to it first.
            </Text>
          </TextField>
        )}
      </div>
      {item.options.length > 0 && (
        <Select
          className="field c2k-item-choice"
          aria-label={`What to do: ${item.title}`}
          selectedKey={item.chosen}
          disabledKeys={disabled}
          onSelectionChange={(k: Key | null) => k != null && String(k) !== item.chosen && onChoose(item.id, String(k))}
        >
          <AriaButton className="input select-trigger">
            <SelectValue>{({ selectedText }) => <span className="truncate">{selectedText}</span>}</SelectValue>
            <ChevronDown size={14} aria-hidden="true" className="subtle" />
          </AriaButton>
          <Popover className="popover c2k-choice-popover" placement="bottom end">
            <ListBox className="menu" items={item.options}>
              {(o) => (
                <ListBoxItem id={o.id} className="menu-item c2k-option" textValue={o.label}>
                  <span className="c2k-option-text">
                    <span className="menu-item-label">{o.label}</span>
                    {(o.unavailable ?? o.hint) && <span className="menu-item-hint">{o.unavailable ?? o.hint}</span>}
                  </span>
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
        </Select>
      )}
    </li>
  );
}

// ───────────── Services beside their objects ─────────────

function ServicesView({ conversion, selected, onSelect, onItem }: { conversion: Conversion; selected: string | null; onSelect: (svc: string) => void; onItem: (id: string) => void }) {
  const services = conversion.services;
  const current = services.find((s) => s.name === selected) ?? services[0];
  if (!current) return <p className="subtle">This compose file has no services.</p>;
  return (
    <Tabs className="c2k-services" selectedKey={current.name} onSelectionChange={(k: Key) => onSelect(String(k))}>
      <TabList className="tab-list c2k-service-tabs" aria-label="Services" items={services}>
        {(s) => (
          <Tab id={s.name} className="tab">
            <span className="mono" translate="no">
              {s.name}
            </span>
            {s.leftOut && <Ban size={12} aria-label="left out" className="c2k-tab-mark" />}
          </Tab>
        )}
      </TabList>
      {services.map((s) => (
        <TabPanel key={s.name} id={s.name} className="c2k-service-panel">
          <ServicePanel conversion={conversion} service={s} onItem={onItem} />
        </TabPanel>
      ))}
    </Tabs>
  );
}

function roleLine(s: ConvertedService): string | null {
  if (s.role === "init") return `Runs to completion before ${listOf(s.runsIn)} starts, as an init container in its pod.`;
  if (s.role === "sidecar") return `Runs beside ${listOf(s.runsIn)}, as a container in the same pod.`;
  return null;
}

function ServicePanel({ conversion, service, onItem }: { conversion: Conversion; service: ConvertedService; onItem: (id: string) => void }) {
  const objects = useMemo(() => [...service.objects].sort((a, b) => kindRank(a.kind) - kindRank(b.kind) || a.name.localeCompare(b.name)), [service.objects]);
  const [shown, setShown] = useState<string | null>(null);
  const key = (o: { kind: string; name: string }) => `${o.kind}/${o.name}`;
  const current = objects.find((o) => key(o) === shown) ?? objects[0];
  const object = current && conversion.objects.find((o) => o.kind === current.kind && o.name === current.name);
  const items = service.items.map((id) => conversion.report.find((i) => i.id === id)).filter((i): i is ParityItem => !!i);
  const role = roleLine(service);
  return (
    <div className="c2k-service">
      <div className="c2k-service-head">
        <span className="mono subtle truncate" translate="no" title={service.image}>
          {service.image}
        </span>
        {service.build && <span className="tag">Built here</span>}
        {service.k8sName !== service.name && (
          <span className="subtle">
            named <span className="mono">{service.k8sName}</span> in the cluster
          </span>
        )}
        {role && <span className="subtle">{role}</span>}
      </div>
      {items.length > 0 && (
        <ul className="c2k-service-notes" aria-label={`What changes for ${service.name}`}>
          {items.map((i) => (
            <li key={i.id}>
              <AriaButton className="c2k-note" onPress={() => onItem(i.id)}>
                <Lamp spec={{ ...VERDICT_LAMP[i.verdict], label: i.title }} />
              </AriaButton>
            </li>
          ))}
        </ul>
      )}
      <div className="c2k-crosswalk">
        <section className="c2k-pane" aria-labelledby={`c2k-compose-${slug(service.name)}`}>
          <h3 id={`c2k-compose-${slug(service.name)}`} className="c2k-pane-title">
            <FileCode size={14} aria-hidden="true" /> In compose.yaml
          </h3>
          {service.written ? (
            <div className="c2k-code" tabIndex={0} role="region" aria-label={`${service.name} as compose.yaml writes it`}>
              <CodeView text={service.written.replace(/\r?\n$/, "")} lang="yaml" />
            </div>
          ) : (
            <p className="subtle">It comes from a file compose.yaml includes.</p>
          )}
        </section>
        <section className="c2k-pane" aria-labelledby={`c2k-kube-${slug(service.name)}`}>
          <h3 id={`c2k-kube-${slug(service.name)}`} className="c2k-pane-title">
            <ShipWheel size={14} aria-hidden="true" /> In Kubernetes
          </h3>
          {service.leftOut ? (
            <p className="c2k-left-out">
              <Ban size={14} aria-hidden="true" /> {service.leftOut}
            </p>
          ) : objects.length === 0 ? (
            <p className="subtle">It becomes part of {listOf(service.runsIn)}: see {listOf(service.runsIn)}'s objects.</p>
          ) : (
            <Tabs className="c2k-objects" selectedKey={current ? key(current) : undefined} onSelectionChange={(k: Key) => setShown(String(k))}>
              <TabList className="c2k-object-tabs" aria-label={`${service.name}'s objects`} items={objects.map((o) => ({ ...o, id: key(o) }))}>
                {(o) => (
                  <Tab id={o.id} className="c2k-object-tab">
                    <span className="c2k-object-kind">{o.kind}</span>{" "}
                    <span className="mono" translate="no">
                      {o.name}
                    </span>
                  </Tab>
                )}
              </TabList>
              {current && (
                <TabPanel id={key(current)} className="c2k-object-panel">
                  {object && (
                    <>
                      <p className="c2k-object-file subtle">
                        In <span className="mono">{object.file}</span>
                        {object.services.length > 1 && <> · for {listOf(object.services)}</>}
                      </p>
                      <div className="c2k-code" tabIndex={0} role="region" aria-label={`${object.kind} ${object.name} as YAML`}>
                        <CodeView text={object.yaml.replace(/\r?\n$/, "")} lang="yaml" />
                      </div>
                    </>
                  )}
                </TabPanel>
              )}
            </Tabs>
          )}
        </section>
      </div>
    </div>
  );
}

// ───────────── The folder ─────────────

function FolderView({ conversion }: { conversion: Conversion }) {
  const command = "kubectl apply -k .";
  return (
    <div className="c2k-folder">
      <ul className="c2k-files" aria-label="Files in the folder">
        {conversion.files.map((f) => (
          <li key={f.path} className="c2k-file">
            <span className="c2k-file-icon" aria-hidden="true">
              {f.secret ? <Lock size={14} /> : <FileCode size={14} />}
            </span>
            <span className="mono c2k-file-name" translate="no">
              {f.path}
            </span>
            <span className="c2k-file-what subtle">{fileWhat(f.path, f.objects)}</span>
            {f.secret && <span className="tag">Kept out of git</span>}
          </li>
        ))}
      </ul>
      <p className="c2k-apply subtle">
        From the saved folder, <code className="mono">{command}</code> applies it, as Deploy does.
        <CopyButton value={command} label="Copy the kubectl command" />
      </p>
    </div>
  );
}

function fileWhat(path: string, objects: { kind: string; name: string }[]): string {
  if (path === "kustomization.yaml") return "Lists the files below and sets the namespace";
  if (path === ".gitignore") return "Keeps secrets.yaml out of git";
  if (path === "README.md") return "What changes on the way, as this page says it";
  if (!objects.length) return "";
  return objects.map((o) => `${o.kind} ${o.name}`).join(", ");
}

function useSaveFolder(app: string, dir: string | null) {
  const { notify } = useActivity();
  const { confirm } = useUi();
  const [busy, setBusy] = useState(false);
  const run = async (engine: ReturnType<typeof useActiveKind>, file: string, choices: ConvertChoices, context: string | null) => {
    const folder = await open({ directory: true, title: `Save ${app} as a Kustomize folder`, defaultPath: dir ?? undefined });
    if (typeof folder !== "string") return;
    setBusy(true);
    try {
      let saved = await convertApi.save(engine, file, choices, context, folder, false);
      if (saved.held.length) {
        const ok = await confirm({
          title: `Replace ${pluralize(saved.held.length, "file")} in ${folder.split(/[\\/]/).pop() || folder}?`,
          body: (
            <>
              <p>These files are there already and differ from what Quayside would write. Replacing them loses any changes made to them.</p>
              <ul className="c2k-held">
                {saved.held.map((f) => (
                  <li key={f} className="mono">
                    {f}
                  </li>
                ))}
              </ul>
            </>
          ),
          confirmLabel: "Replace Files",
        });
        if (!ok) return;
        saved = await convertApi.save(engine, file, choices, context, folder, true);
      }
      const sep = folder.includes("\\") ? "\\" : "/";
      notify(
        {
          tone: "ok",
          title: saved.written.length ? `Saved ${app} as a Kustomize folder` : `The folder already matches ${app}`,
          description: saved.written.length ? `${pluralize(saved.written.length, "file")} written to ${folder}.` : undefined,
          action: { label: "Show in Folder", run: () => void revealItemInDir(`${folder.replace(/[\\/]$/, "")}${sep}kustomization.yaml`) },
        },
        "success",
      );
    } catch (e) {
      notify({ tone: "danger", title: "Quayside couldn't save the folder", description: message(e) }, "failure");
    } finally {
      setBusy(false);
    }
  };
  return { busy, run };
}

// ───────────── Deploying ─────────────

type PlanRun = { status: "running" } | { status: "done"; plan: DeployPlan } | { status: "failed"; error: string };

/** Asks the cluster what deploying would do, as a job of its own that closing the dialog cancels. */
function usePlan(start: (jobId: string) => Promise<DeployPlan>) {
  const [run, setRun] = useState<PlanRun>({ status: "running" });
  const current = useRef<string | null>(null);
  const begin = () => {
    const jobId = crypto.randomUUID();
    current.current = jobId;
    setRun({ status: "running" });
    start(jobId).then(
      (plan) => current.current === jobId && (setRun({ status: "done", plan }), (current.current = null)),
      (e: { code?: string }) => current.current === jobId && e?.code !== "cancelled" && (setRun({ status: "failed", error: message(e) }), (current.current = null)),
    );
  };
  useEffect(() => {
    begin();
    return () => {
      if (current.current) void api.cancelJob(current.current);
      current.current = null;
    };
    // The plan is made once when the dialog opens; Try Again makes another.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return { run, retry: begin };
}

interface Step {
  icon: LucideIcon;
  text: ReactNode;
}

/** What deploying does, in the order it does it. */
function stepsOf(plan: DeployPlan, target: DeployTarget, conversion: Conversion): Step[] {
  const steps: Step[] = [];
  const builds = plan.images.filter((i) => i.buildFirst);
  if (builds.length) steps.push({ icon: Hammer, text: <>Build {listOf(builds.map((i) => i.local))} first: the engine doesn't have {builds.length === 1 ? "it" : "them"} yet.</> });
  const imports = plan.images.filter((i) => i.how === "import");
  if (imports.length) steps.push({ icon: PackageOpen, text: <>Copy {listOf(imports.map((i) => i.local))} from the engine into Quayside's cluster.</> });
  const pushes = plan.images.filter((i) => i.how === "push");
  if (pushes.length) steps.push({ icon: Upload, text: <>Tag and push {listOf(pushes.map((i) => i.image))}.</> });
  for (const job of plan.replaces) steps.push({ icon: RefreshCw, text: <>Delete the Job {job} and make it again: a Job can't change once it's made.</> });
  const applied = plan.objects.filter((o) => o.change !== "removed");
  steps.push({ icon: ShipWheel, text: <>Apply {pluralize(applied.length, "object")} to {plan.namespace} on {target.own ? "Quayside's cluster" : target.label}, with a server-side apply.</> });
  const removed = plan.objects.filter((o) => o.change === "removed");
  if (removed.length) steps.push({ icon: Trash, text: <>Delete what an earlier deploy made that {conversion.app} no longer has: {listOf(removed.map((o) => `${o.kind} ${o.name}`))}.</> });
  if (plan.restarts.length) steps.push({ icon: RotateCw, text: <>Restart {listOf(plan.restarts)} so {plan.restarts.length === 1 ? "it runs" : "they run"} the new image.</> });
  const order = conversion.services.map((s) => s.k8sName);
  const workloads = applied
    .filter((o) => o.kind === "Deployment" || o.kind === "StatefulSet")
    .map((o) => o.name)
    .sort((a, b) => order.indexOf(a) - order.indexOf(b));
  if (workloads.length) steps.push({ icon: Timer, text: <>Wait up to 3 minutes for {listOf(workloads)} to be ready.</> });
  return steps;
}

function DeployDialog({
  conversion,
  file,
  choices,
  target,
  onItem,
  onClose,
}: {
  conversion: Conversion;
  file: string;
  choices: ConvertChoices;
  target: DeployTarget;
  onItem: (id: string) => void;
  onClose: () => void;
}) {
  const engine = useActiveKind();
  const navigate = useNavigate();
  const client = useQueryClient();
  const { runTask, notify } = useActivity();
  const { run, retry } = usePlan((jobId) => convertApi.plan(engine, file, choices, target.id, jobId));
  const where = target.own ? "Quayside's cluster" : target.label;
  const checks = conversion.report.filter((i) => i.verdict === "check");
  const app = conversion.app;

  const deploy = (plan: DeployPlan) => {
    let result: Deployed | null = null;
    const href = `/apps/k8s/${encodeURIComponent(plan.namespace)}/${encodeURIComponent(app)}`;
    // The app's page shows the context the Apps page has picked, so View App picks this one first.
    const view = () =>
      void (async () => {
        const status = client.getQueryData<{ context: string | null }>(KUBE_STATUS_KEY);
        if (status?.context !== plan.context) {
          await kubeApi.select(plan.context, null).catch(() => undefined);
          await client.invalidateQueries({ queryKey: KUBE_STATUS_KEY });
        }
        navigate(href);
      })();
    runTask(
      engine,
      `Deploy ${app} to ${where}`,
      (id, out) =>
        convertApi.deploy(plan.id, id, out).then((d) => {
          result = d;
        }),
      {
        title: `Deployed ${app} to ${where}`,
        action: { label: "View App", run: view },
        invalidate: [],
        quiet: () => !!result && !result.ready,
        after: () => {
          void client.invalidateQueries({ queryKey: ["kube"] });
          if (result && !result.ready) {
            notify(
              {
                tone: "warn",
                title: `${app} is on ${where}, and ${pluralize(result.waiting.length, "workload")} ${result.waiting.length === 1 ? "is" : "are"} still starting`,
                description: `${listOf(result.waiting)} ${result.waiting.length === 1 ? "wasn't" : "weren't"} ready after 3 minutes. Their pods and events say why.`,
                action: { label: "View App", run: view },
              },
              "success",
            );
          }
        },
      },
    );
    onClose();
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide c2k-modal">
        <Dialog className="dialog" aria-label={`Deploy ${app} to ${where}`}>
          <div className="run-form">
            <div>
              <Heading slot="title" className="dialog-title">
                Deploy {app} to {where}
              </Heading>
              <p className="muted">
                {run.status === "done"
                  ? run.plan.checked === "server"
                    ? `The API server checked every object with a dry run in ${run.plan.namespace}. Nothing has changed yet.`
                    : `${run.plan.namespace} isn't on ${where} yet, so this is every object as Quayside wrote it. Deploying makes the namespace, and the API server checks each object then.`
                  : `Into ${conversion.namespace}, with the choices on the page.`}
              </p>
            </div>
            {run.status === "running" && (
              <div className="helm-preview-wait" role="status">
                <LoaderCircle className="lamp-spin" size={16} aria-hidden="true" />
                <span>Asking {where} what deploying would change…</span>
              </div>
            )}
            {run.status === "failed" && (
              <Banner
                tone="danger"
                icon={CircleX}
                title={`${where} didn't answer the dry run`}
                actions={
                  <Button size="sm" icon={RefreshCw} onPress={retry}>
                    Try Again
                  </Button>
                }
              >
                <span className="c2k-error">{run.error}</span>
              </Banner>
            )}
            {run.status === "done" && (
              <>
                {checks.length > 0 && (
                  <Banner tone="warn" icon={TriangleExclamationPoint} title={`${pluralize(checks.length, "thing")} to check first`}>
                    <ul className="c2k-checks">
                      {checks.map((i) => (
                        <li key={i.id}>
                          <AriaButton
                            className="c2k-link"
                            onPress={() => {
                              onClose();
                              window.setTimeout(() => onItem(i.id), 0);
                            }}
                          >
                            {i.title}
                          </AriaButton>
                        </li>
                      ))}
                    </ul>
                  </Banner>
                )}
                <section aria-labelledby="c2k-steps-title" className="c2k-steps-wrap">
                  <h3 id="c2k-steps-title" className="c2k-pane-title">
                    What deploying does
                  </h3>
                  <ol className="steps c2k-steps">
                    {stepsOf(run.plan, target, conversion).map((s, i) => (
                      <li key={i} className="step">
                        <div className="step-row">
                          <span className="step-index num">{i + 1}</span>
                          <s.icon size={14} aria-hidden="true" className="c2k-step-icon" />
                          <span className="step-instruction">{s.text}</span>
                        </div>
                      </li>
                    ))}
                  </ol>
                </section>
                <ObjectDiffs objects={run.plan.objects} label={`What deploying changes on ${where}`} />
              </>
            )}
            <div className="dialog-actions">
              <Button onPress={onClose}>Cancel</Button>
              <Button variant="primary" icon={Rocket} isDisabled={run.status !== "done"} onPress={() => run.status === "done" && deploy(run.plan)}>
                Deploy to {where}
              </Button>
            </div>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
