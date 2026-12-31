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
import { useMemo, useState, type ComponentType } from "react";
import { LayerBlocks } from "./ActivityPanel";
import { Lamp, type LampSpec } from "./status";
import { Button, IconButton } from "./ui";
import { useActivity, type Job } from "../lib/activity";
import { engineNames, type EngineErrorPayload, type EngineKind } from "../lib/api";
import { t as translate, useT, type Translate } from "../lib/i18n";
import { formatProbeTime } from "../lib/netdiag";
import { credentialStore } from "../lib/platform";
import { shownStatus, templatesApi, type Flight, type Launch, type LaunchState, type Revealed, type Step, type TemplateIcon } from "../lib/templates";

export const TEMPLATE_ICONS: Record<TemplateIcon, LucideIcon | ComponentType<{ size?: number }>> = {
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
  aspire: AspireMark,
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

const launchLamps = (t: Translate): Record<LaunchState | "launching" | "failed", LampSpec> => ({
  running: { tone: "ok", label: t("templateParts.launchLamp.running", "Running"), icon: Circle, filled: true },
  healthy: { tone: "ok", label: t("templateParts.launchLamp.healthy", "Healthy"), icon: CircleCheck },
  starting: { tone: "warn", label: t("templateParts.launchLamp.starting", "Starting"), icon: LoaderCircle, spin: true },
  unhealthy: { tone: "danger", label: t("templateParts.launchLamp.unhealthy", "Unhealthy"), icon: TriangleExclamationPoint },
  partial: { tone: "warn", label: t("templateParts.launchLamp.partial", "Partly running"), icon: CircleDashed },
  stopped: { tone: "idle", label: t("templateParts.launchLamp.stopped", "Stopped"), icon: Circle },
  gone: { tone: "idle", label: t("templateParts.launchLamp.gone", "Removed"), icon: Ban },
  launching: { tone: "info", label: t("templateParts.launchLamp.launching", "Launching"), icon: LoaderCircle, spin: true },
  failed: { tone: "danger", label: t("templateParts.launchLamp.failed", "Didn't launch"), icon: CircleX },
});

export function launchLamp(state: LaunchState | "launching" | "failed", t: Translate = translate): LampSpec {
  return launchLamps(t)[state];
}

const stepLamps = (t: Translate): Record<Step["status"] | "cancelled", LampSpec> => ({
  waiting: { tone: "idle", label: t("templateParts.stepLamp.waiting", "Waiting"), icon: Circle },
  running: { tone: "info", label: t("templateParts.stepLamp.running", "Running"), icon: LoaderCircle, spin: true },
  done: { tone: "ok", label: t("templateParts.stepLamp.done", "Done"), icon: CircleCheck },
  warn: { tone: "warn", label: t("templateParts.stepLamp.warn", "Not confirmed"), icon: TriangleExclamationPoint },
  failed: { tone: "danger", label: t("templateParts.stepLamp.failed", "Failed"), icon: CircleX },
  skipped: { tone: "idle", label: t("templateParts.stepLamp.skipped", "Skipped"), icon: CircleDashed },
  cancelled: { tone: "idle", label: t("templateParts.stepLamp.cancelled", "Cancelled"), icon: Ban },
});

/** The steps of a launch as they happen: a lamp, the step, what came of it and how long it took. */
export function LaunchSteps({ flight }: { flight: Flight }) {
  const t = useT();
  const lamps = useMemo(() => stepLamps(t), [t]);
  const running = flight.status === "running";
  const current = flight.steps.find((s) => s.status === "running");
  const latest = [...flight.steps].reverse().find((s) => s.status !== "waiting" && s.status !== "running");
  const said = current ? `${current.title}…` : latest ? (latest.summary ? t("templateParts.steps.saidSummary", "{{step}}: {{status}}. {{summary}}", { step: latest.title, status: lamps[latest.status].label, summary: latest.summary }) : t("templateParts.steps.said", "{{step}}: {{status}}", { step: latest.title, status: lamps[latest.status].label })) : t("templateParts.steps.gettingReady", "Getting {{name}} ready", { name: flight.name });
  if (flight.steps.length === 0) {
    return (
      <div className="tpl-steps-wait">
        {running && <LoaderCircle className="lamp-spin" size={14} aria-hidden="true" />}
        <span>{running ? t("templateParts.steps.checking", "Checking the name, ports and images…") : t("templateParts.steps.stoppedEarly", "It stopped before its first step.")}</span>
      </div>
    );
  }
  return (
    <div className="tpl-steps">
      <p className="visually-hidden" role="status">
        {running ? said : ""}
      </p>
      <ol className="steps" aria-label={t("templateParts.steps.label", "Steps launching {{name}}", { name: flight.name })} aria-busy={running || undefined}>
        {flight.steps.map((s, i) => {
          const progress = flight.pulls[s.id];
          const status = shownStatus(s, flight);
          const detail = s.summary ?? (status === "running" ? s.last : null);
          return (
            <li key={s.id} className="step trace-step" data-status={status === "failed" ? "fail" : status === "waiting" ? "pending" : status}>
              <div className="step-row">
                <Lamp spec={lamps[status]} hideLabel />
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
const spoken = (text: string, t: Translate) => text.replaceAll("••••••••", ` ${t("templateParts.connection.hiddenSpoken", "(hidden)")} `);

/**
 * Where a launch is and how to connect to it: each connection string, masked until Show, with
 * Copy; its values; and what can reach it. Secrets come from the credential store only on Show,
 * Copy or Open in Browser.
 */
export function ConnectionPanel({ launch, engine }: { launch: Launch; engine: EngineKind }) {
  const t = useT();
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
      notify({ tone: "danger", title: t("templateParts.connection.revealFailed", "Couldn't read {{name}}'s passwords", { name: launch.name }), description: (e as EngineErrorPayload).message }, "failure");
      return null;
    }
  };
  const copy = async (key: string, title: string, masked: string, secret: boolean, pick: (r: Revealed) => string | undefined) => {
    const value = secret ? await reveal().then((r) => (r ? pick(r) : undefined)) : masked;
    if (value == null) return;
    await navigator.clipboard.writeText(value);
    setCopied(key);
    window.setTimeout(() => setCopied((k) => (k === key ? null : k)), 1400);
    notify({ tone: "ok", title }, "info");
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
        <h3 className="tpl-connection-title">{t("templateParts.connection.title", "Connect to {{name}}", { name: launch.name })}</h3>
        {anySecret && (
          <Button size="sm" variant="quiet" icon={shown ? EyeOff : Eye} onPress={() => void toggle()}>
            {shown ? t("templateParts.connection.hide", "Hide Passwords") : t("templateParts.connection.show", "Show Passwords")}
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
                  <code className="mono" translate="no" aria-label={spoken(text, t)}>
                    {text}
                  </code>
                  <IconButton
                    size="sm"
                    icon={copied === `c:${c.label}` ? Check : Copy}
                    label={t("templateParts.connection.copyString", "Copy the {{label}} connection string", { label: c.label })}
                    tooltip={t("templateParts.connection.copy", "Copy")}
                    onPress={() => void copy(`c:${c.label}`, t("templateParts.connection.copiedString", "Copied the {{label}} connection string", { label: c.label }), c.value, c.secret, (r) => r.connections.find((x) => x.key === c.label)?.value)}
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
                  <code className="mono" translate="no" aria-label={v.secret && !shown ? t("templateParts.connection.hidden", "hidden") : undefined}>
                    {text}
                  </code>
                  <IconButton
                    size="sm"
                    icon={copied === `v:${v.id}` ? Check : Copy}
                    label={t("templateParts.connection.copyValue", "Copy {{label}}", { label: v.label.toLowerCase() })}
                    tooltip={t("templateParts.connection.copy", "Copy")}
                    onPress={() => void copy(`v:${v.id}`, t("templateParts.connection.copiedValue", "Copied {{label}}", { label: v.label.toLowerCase() }), v.value ?? "", v.secret, (r) => r.values.find((x) => x.key === v.id)?.value)}
                  />
                </dd>
              </div>
            );
          })}
        </dl>
      )}
      <ul className="tpl-ports" aria-label={t("templateParts.connection.ports", "Ports {{name}} publishes", { name: launch.name })}>
        {launch.ports.map((p) => (
          <li key={p.id} className="port" title={t("templateParts.connection.portTitle", "{{label}}: host port {{host}} to container port {{container}}/{{protocol}}", { label: p.label, host: String(p.host), container: String(p.container), protocol: p.protocol })}>
            {/* i18n-ignore: an address */}
            {p.label} <span className="mono">localhost:{p.host}</span>
            <span aria-hidden="true"> → </span>
            <span className="visually-hidden"> {t("templateParts.connection.toContainerPort", "to container port")} </span>
            {p.container}/{p.protocol}
          </li>
        ))}
      </ul>
      <p className="tpl-reach" data-tone={exposed ? "warn" : undefined}>
        {exposed ? <Globe size={14} aria-hidden="true" /> : <Lock size={14} aria-hidden="true" />}
        {exposed
          ? launch.auth
            ? t("templateParts.reach.exposed", "Reachable from other devices on your network.")
            : t("templateParts.reach.exposedOpen", "Reachable from other devices on your network. {{template}} doesn't ask them for a password.", { template: launch.templateName })
          : t("templateParts.reach.local", "Only this computer can connect. Its passwords stay in {{store}}.", { store: credentialStore })}
      </p>
      {launch.open && (
        <div className="tpl-open">
          <Button
            icon={ExternalLink}
            onPress={() =>
              void (launch.open!.secret ? reveal().then((r) => (r?.open ? openUrl(r.open) : undefined)) : openUrl(launch.open!.url)).catch((e: unknown) =>
                notify({ tone: "danger", title: t("templateParts.connection.openFailed", "Couldn't open the browser"), description: String(e) }, "failure"),
              )
            }
          >
            {t("templateParts.connection.open", "Open in Browser")}
          </Button>
        </div>
      )}
      <p className="visually-hidden">{t("templateParts.connection.engine", "On {{engine}}.", { engine: engineNames[launch.engine] })}</p>
    </div>
  );
}

/**
 * Aspire's line developer icon (microsoft/aspire-brand, logo/developer-tools/aspire-line.svg) in one
 * ink, as its developer-icon permission allows; the docs site's StackMap draws the same artwork.
 */
export function AspireMark({ size = 16 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 128 128" fill="currentColor" aria-hidden="true">
      <path d="M63.953 6.617l.001.005c4.77.302 6.756 2.923 9.059 5.24 17.528 30.207 34.935 60.486 52.417 90.721 5.43 8.541 2.032 18.096-8.086 18.707-24.748.116-49.498.098-74.247.08h-.17c-10.542-.007-21.085-.015-31.627-.012-10.085-.106-14.109-9.2-9.236-18.016 16.798-29.22 33.717-58.369 50.537-87.574 2.595-5.65 6.074-8.385 11.352-9.151zM51.21 41.965q2.096 1.152 3.37 3.31l11.933 20.664 3.262 5.668H97.58L84.201 48.466l-.158-.237-.078-.17-17.167-29.74q-.947-1.64-2.842-1.64-1.894 0-2.841 1.639L48.116 40.824q1.59.263 3.093 1.141zm15.15 35.552l-.002-.004H37.58l11.41 18.633 5.35 8.714q.257.323.412.684 1.07 1.977 1.07 4.314 0 1.818-.36 3.276h25.812q3.273-.001 3.273-3.276 0-.825-.454-1.673L66.797 78.237l-.422-.72zm24.096 32.34q0 1.82-.36 3.277h25.768q3.242 0 3.276-3.208v-.069q0-.901-.435-1.639l-17.708-30.701H73.203l16.045 27.78.018.033q1.19 2.183 1.19 4.528zm-40.541 0q0-.821-.35-1.485l-5.61-9.14-12.333-20.138q-.951-1.55-2.726-1.58l-.053-.001h-.019q-1.88 0-2.851 1.656L9.19 108.246q-.42.71-.42 1.612 0 3.276 3.276 3.276h34.595q3.274-.001 3.274-3.276zm13.004-38.25h.04l-1.562-2.712-11.916-20.636q-.442-.748-1.133-1.123l-.05-.026-.047-.029q-1.138-.673-2.437-.323-.983.265-1.62.992v.006l-.61.915-13.256 22.936z" />
    </svg>
  );
}
