import { openUrl } from "@tauri-apps/plugin-opener";
import {
  Activity as ActivityIcon,
  Archive,
  Ban,
  ChartLine,
  Check,
  Circle,
  CircleCheck,
  CircleDashed,
  CircleX,
  Cloud,
  CloudCog,
  Copy,
  Database,
  ExternalLink,
  Eye,
  EyeOff,
  Globe,
  KeyRound,
  Layers,
  LayoutDashboard,
  Leaf,
  LoaderCircle,
  Lock,
  Logs,
  Mail,
  Rabbit,
  RadioTower,
  Server,
  TriangleExclamationPoint,
  Zap,
  type LucideIcon,
} from "lucide-react";
import { useState } from "react";
import { LayerBlocks } from "./Activity";
import { Lamp, type LampSpec } from "./status";
import { Button, IconButton } from "./ui";
import { useActivity, type Job } from "../lib/activity";
import { engineNames, type EngineErrorPayload, type EngineKind } from "../lib/api";
import { formatProbeTime } from "../lib/netdiag";
import { credentialStore } from "../lib/platform";
import { shownStatus, templatesApi, type Flight, type Launch, type LaunchState, type Revealed, type Step, type TemplateIcon } from "../lib/templates";

export const TEMPLATE_ICONS: Record<TemplateIcon, LucideIcon> = {
  database: Database,
  server: Server,
  leaf: Leaf,
  zap: Zap,
  rabbit: Rabbit,
  logs: Logs,
  "radio-tower": RadioTower,
  mail: Mail,
  archive: Archive,
  key: KeyRound,
  cloud: Cloud,
  "cloud-cog": CloudCog,
  dashboard: LayoutDashboard,
  activity: ActivityIcon,
  chart: ChartLine,
  layers: Layers,
};

export function TemplateIconWell({ icon }: { icon: TemplateIcon }) {
  const Icon = TEMPLATE_ICONS[icon] ?? Layers;
  return (
    <span className="fact-icon tpl-icon" aria-hidden="true">
      <Icon size={16} />
    </span>
  );
}

const LAUNCH_LAMPS: Record<LaunchState | "launching" | "failed", LampSpec> = {
  running: { tone: "ok", label: "Running", icon: Circle, filled: true },
  healthy: { tone: "ok", label: "Healthy", icon: CircleCheck },
  starting: { tone: "warn", label: "Starting", icon: LoaderCircle, spin: true },
  unhealthy: { tone: "danger", label: "Unhealthy", icon: TriangleExclamationPoint },
  partial: { tone: "warn", label: "Partly running", icon: CircleDashed },
  stopped: { tone: "idle", label: "Stopped", icon: Circle },
  gone: { tone: "idle", label: "Removed", icon: Ban },
  launching: { tone: "info", label: "Launching", icon: LoaderCircle, spin: true },
  failed: { tone: "danger", label: "Didn't launch", icon: CircleX },
};

export function launchLamp(state: LaunchState | "launching" | "failed"): LampSpec {
  return LAUNCH_LAMPS[state];
}

const STEP_LAMPS: Record<Step["status"] | "cancelled", LampSpec> = {
  waiting: { tone: "idle", label: "Waiting", icon: Circle },
  running: { tone: "info", label: "Running", icon: LoaderCircle, spin: true },
  done: { tone: "ok", label: "Done", icon: CircleCheck },
  warn: { tone: "warn", label: "Not confirmed", icon: TriangleExclamationPoint },
  failed: { tone: "danger", label: "Failed", icon: CircleX },
  skipped: { tone: "idle", label: "Skipped", icon: CircleDashed },
  cancelled: { tone: "idle", label: "Cancelled", icon: Ban },
};

/** The steps of a launch as they happen: a lamp, the step, what came of it and how long it took. */
export function LaunchSteps({ flight }: { flight: Flight }) {
  const running = flight.status === "running";
  const current = flight.steps.find((s) => s.status === "running");
  const latest = [...flight.steps].reverse().find((s) => s.status !== "waiting" && s.status !== "running");
  const said = current ? `${current.title}…` : latest ? `${latest.title}: ${STEP_LAMPS[latest.status].label}${latest.summary ? `. ${latest.summary}` : ""}` : `Getting ${flight.name} ready`;
  if (flight.steps.length === 0) {
    return (
      <div className="tpl-steps-wait">
        {running && <LoaderCircle className="lamp-spin" size={14} aria-hidden="true" />}
        <span>{running ? "Checking the name, ports and images…" : "It stopped before its first step."}</span>
      </div>
    );
  }
  return (
    <div className="tpl-steps">
      <p className="visually-hidden" role="status">
        {running ? said : ""}
      </p>
      <ol className="steps" aria-label={`Steps launching ${flight.name}`} aria-busy={running || undefined}>
        {flight.steps.map((s, i) => {
          const progress = flight.pulls[s.id];
          const status = shownStatus(s, flight);
          const detail = s.summary ?? (status === "running" ? s.last : null);
          return (
            <li key={s.id} className="step trace-step" data-status={status === "failed" ? "fail" : status === "waiting" ? "pending" : status}>
              <div className="step-row">
                <Lamp spec={STEP_LAMPS[status]} hideLabel />
                <span className="step-index num">{i + 1}</span>
                <span className="trace-step-text">
                  <span className="trace-step-title">{s.title}</span>
                  {detail && <span className="trace-step-summary">{detail}</span>}
                </span>
                <span className="step-time num">{formatProbeTime(s.elapsedMs)}</span>
              </div>
              {status === "running" && progress && (
                <div className="tpl-step-progress">
                  <LayerBlocks job={{ id: s.id, kind: "pull", title: s.title, engine: flight.engine, status: "running", output: [], startedAt: flight.startedAt, progress } satisfies Job} />
                </div>
              )}
            </li>
          );
        })}
      </ol>
    </div>
  );
}

/** A masked value as a screen reader should hear it. */
const spoken = (text: string) => text.replaceAll("••••••••", " (hidden) ");

/**
 * Where a launch is and how to connect to it: each connection string, masked until Show, with
 * Copy; its values; and what can reach it. Secrets come from the credential store only on Show,
 * Copy or Open in Browser.
 */
export function ConnectionPanel({ launch, engine }: { launch: Launch; engine: EngineKind }) {
  const { notify } = useActivity();
  const [revealed, setRevealed] = useState<Revealed | null>(null);
  const [shown, setShown] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const anySecret = launch.connections.some((c) => c.secret) || launch.values.some((v) => v.secret);

  const reveal = async (): Promise<Revealed | null> => {
    if (revealed) return revealed;
    try {
      const got = await templatesApi.reveal(engine, launch.id);
      setRevealed(got);
      return got;
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't read ${launch.name}'s passwords`, description: (e as EngineErrorPayload).message }, "failure");
      return null;
    }
  };
  const copy = async (key: string, label: string, masked: string, secret: boolean, pick: (r: Revealed) => string | undefined) => {
    const value = secret ? await reveal().then((r) => (r ? pick(r) : undefined)) : masked;
    if (value == null) return;
    await navigator.clipboard.writeText(value);
    setCopied(key);
    window.setTimeout(() => setCopied((k) => (k === key ? null : k)), 1400);
    notify({ tone: "ok", title: `Copied ${label}` }, "info");
  };
  const toggle = async () => {
    if (shown) return setShown(false);
    if (await reveal()) setShown(true);
  };
  const realConnection = (label: string) => revealed?.connections.find((c) => c.key === label)?.value;
  const realValue = (id: string) => revealed?.values.find((v) => v.key === id)?.value;
  const exposed = launch.bind !== "127.0.0.1";

  return (
    <div className="tpl-connection">
      <div className="tpl-connection-head">
        <h3 className="tpl-connection-title">Connect to {launch.name}</h3>
        {anySecret && (
          <Button size="sm" variant="quiet" icon={shown ? EyeOff : Eye} onPress={() => void toggle()}>
            {shown ? "Hide Passwords" : "Show Passwords"}
          </Button>
        )}
      </div>
      {launch.connections.length > 0 && (
        <dl className="tpl-strings">
          {launch.connections.map((c) => {
            const text = shown && c.secret ? (realConnection(c.label) ?? c.value) : c.value;
            return (
              <div key={c.label} className="tpl-string">
                <dt className="tpl-string-label">{c.label}</dt>
                <dd className="tpl-string-value">
                  <code className="mono" translate="no" aria-label={spoken(text)}>
                    {text}
                  </code>
                  <IconButton
                    size="sm"
                    icon={copied === `c:${c.label}` ? Check : Copy}
                    label={`Copy the ${c.label} connection string`}
                    tooltip="Copy"
                    onPress={() => void copy(`c:${c.label}`, `the ${c.label} connection string`, c.value, c.secret, (r) => r.connections.find((x) => x.key === c.label)?.value)}
                  />
                </dd>
              </div>
            );
          })}
        </dl>
      )}
      {launch.values.length > 0 && (
        <dl className="tpl-values">
          {launch.values.map((v) => {
            const text = v.secret ? (shown ? (realValue(v.id) ?? "••••••••") : "••••••••") : (v.value ?? "");
            return (
              <div key={v.id} className="tpl-value">
                <dt>{v.label}</dt>
                <dd>
                  <code className="mono" translate="no" aria-label={v.secret && !shown ? "hidden" : undefined}>
                    {text}
                  </code>
                  <IconButton
                    size="sm"
                    icon={copied === `v:${v.id}` ? Check : Copy}
                    label={`Copy ${v.label.toLowerCase()}`}
                    tooltip="Copy"
                    onPress={() => void copy(`v:${v.id}`, v.label.toLowerCase(), v.value ?? "", v.secret, (r) => r.values.find((x) => x.key === v.id)?.value)}
                  />
                </dd>
              </div>
            );
          })}
        </dl>
      )}
      <ul className="tpl-ports" aria-label={`Ports ${launch.name} publishes`}>
        {launch.ports.map((p) => (
          <li key={p.id} className="port" title={`${p.label}: host port ${p.host} to container port ${p.container}/${p.protocol}`}>
            {p.label} <span className="mono">localhost:{p.host}</span>
            <span aria-hidden="true"> → </span>
            <span className="visually-hidden"> to container port </span>
            {p.container}/{p.protocol}
          </li>
        ))}
      </ul>
      <p className="tpl-reach" data-tone={exposed ? "warn" : undefined}>
        {exposed ? <Globe size={14} aria-hidden="true" /> : <Lock size={14} aria-hidden="true" />}
        {exposed
          ? `Reachable from other devices on your network.${launch.auth ? "" : ` ${launch.templateName} doesn't ask them for a password.`}`
          : "Only this computer can connect. Its passwords stay in " + credentialStore + "."}
      </p>
      {launch.open && (
        <div className="tpl-open">
          <Button
            icon={ExternalLink}
            onPress={() =>
              void (launch.open!.secret ? reveal().then((r) => (r?.open ? openUrl(r.open) : undefined)) : openUrl(launch.open!.url)).catch((e: unknown) =>
                notify({ tone: "danger", title: "Couldn't open the browser", description: String(e) }, "failure"),
              )
            }
          >
            Open in Browser
          </Button>
        </div>
      )}
      <p className="visually-hidden">On {engineNames[launch.engine]}.</p>
    </div>
  );
}
