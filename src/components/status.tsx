import { openUrl } from "@tauri-apps/plugin-opener";
import { Ban, Circle, CircleCheck, CircleDashed, CircleX, ExternalLink, LoaderCircle, Pause, TriangleExclamationPoint, Unplug, type LucideIcon } from "lucide-react";
import type { Container, EngineState, PortBinding } from "../lib/api";
import { shortId } from "../lib/format";
import { forwardedPort, portHost, portsAreRemote, useForwardedPorts } from "../lib/remoteEngines";

export type Tone = "ok" | "warn" | "danger" | "info" | "idle";

export interface LampSpec {
  tone: Tone;
  label: string;
  icon: LucideIcon;
  filled?: boolean;
  spin?: boolean;
}

/** Status text without the health suffix, which the lamp already shows. */
export function statusText(status: string): string {
  return status.replace(/\s*\((?:healthy|unhealthy|health:[^)]*)\)\s*$/i, "");
}

export function containerLamp(c: Pick<Container, "state" | "health">): LampSpec {
  if (c.state === "running" && c.health === "unhealthy") return { tone: "danger", label: "Unhealthy", icon: TriangleExclamationPoint };
  if (c.state === "running" && c.health === "starting") return { tone: "warn", label: "Starting", icon: LoaderCircle, spin: true };
  switch (c.state) {
    case "running":
      return { tone: "ok", label: c.health === "healthy" ? "Healthy" : "Running", icon: c.health === "healthy" ? CircleCheck : Circle, filled: c.health !== "healthy" };
    case "paused":
      return { tone: "warn", label: "Paused", icon: Pause };
    case "restarting":
      return { tone: "warn", label: "Restarting", icon: LoaderCircle, spin: true };
    case "removing":
      return { tone: "warn", label: "Removing", icon: LoaderCircle, spin: true };
    case "created":
      return { tone: "idle", label: "Created", icon: CircleDashed };
    case "dead":
      return { tone: "danger", label: "Dead", icon: CircleX };
    case "exited":
      return { tone: "idle", label: "Exited", icon: Circle };
    default:
      return { tone: "idle", label: "Unknown", icon: CircleDashed };
  }
}

export function engineLamp(state: EngineState | undefined, connected = true): LampSpec {
  if (!state) return { tone: "idle", label: "Checking…", icon: LoaderCircle, spin: true };
  if (state.kind === "ready" && !connected) return { tone: "warn", label: "Reconnecting…", icon: Unplug };
  switch (state.kind) {
    case "ready":
      return { tone: "ok", label: "Ready", icon: Circle, filled: true };
    case "stopped":
      return { tone: "idle", label: "Stopped", icon: Circle };
    case "setupRequired":
      return { tone: "warn", label: "Setup needed", icon: CircleDashed };
    case "outdated":
      return { tone: "warn", label: "Update needed", icon: TriangleExclamationPoint };
    case "missing":
      return { tone: "idle", label: "Not installed", icon: CircleDashed };
    case "unreachable":
      return { tone: "danger", label: "Not responding", icon: CircleX };
  }
}

/** An engine Quayside supports that this computer can't run. */
export const elsewhereLamp: LampSpec = { tone: "idle", label: "Not available", icon: Ban };

export function Lamp({ spec, hideLabel = false, size = 14 }: { spec: LampSpec; hideLabel?: boolean; size?: number }) {
  const Icon = spec.icon;
  return (
    <span className="lamp" data-tone={spec.tone}>
      <Icon
        className={spec.spin ? "lamp-icon lamp-spin" : "lamp-icon"}
        size={size}
        strokeWidth={2.25}
        fill={spec.filled ? "currentColor" : "none"}
        aria-hidden="true"
      />
      <span className={hideLabel ? "visually-hidden" : undefined}>{spec.label}</span>
    </span>
  );
}

/** Renders an ID in grouped blocks of four, the way container numbers are stenciled. */
export function IdCode({ id, length = 12 }: { id: string; length?: number }) {
  const short = shortId(id).slice(0, length);
  const groups = short.match(/.{1,4}/g) ?? [short];
  return (
    <span className="code" translate="no">
      <span className="visually-hidden">{short}</span>
      {groups.map((g, i) => (
        <span key={i} className="code-group" aria-hidden="true">
          {g}
        </span>
      ))}
    </span>
  );
}

function hostFor(p: PortBinding): string | null {
  if (portsAreRemote()) return forwardedPort(p.hostIp, p.hostPort) != null ? "localhost" : portHost(p.hostIp);
  if (!p.hostIp || p.hostIp === "0.0.0.0" || p.hostIp === "::" || p.hostIp === "127.0.0.1") return "localhost";
  return p.hostIp.includes(":") ? `[${p.hostIp}]` : p.hostIp;
}

/** The port a link opens: a remote engine's port forwarded here opens at its port on this computer. */
function linkPort(p: PortBinding): number | null {
  return forwardedPort(p.hostIp, p.hostPort) ?? p.hostPort;
}

/** The browser URL for a published TCP port, or null when the port can't be opened in a browser. */
export function portUrl(p: PortBinding): string | null {
  const host = hostFor(p);
  const port = linkPort(p);
  return host && port != null && p.protocol === "tcp" ? `http://${host}:${port}` : null;
}

export function openPort(url: string) {
  void openUrl(url);
}

/**
 * Published ports as links to `localhost`. Only a running container gets links; a stopped one
 * lists its ports as plain text because nothing is listening.
 */
export function Ports({ ports, max = 3, running = true }: { ports: PortBinding[]; max?: number; running?: boolean }) {
  useForwardedPorts();
  if (ports.length === 0) return <span className="subtle">—</span>;
  const shown = ports.slice(0, max);
  const rest = ports.length - shown.length;
  return (
    <span className="port-list">
      {shown.map((p) => {
        const key = `${p.hostPort}-${p.containerPort}-${p.protocol}`;
        if (p.hostPort == null) {
          return (
            <span key={key} className="port port-unpublished" title={`Port ${p.containerPort}/${p.protocol} is exposed but not published to Windows`}>
              {p.containerPort}/{p.protocol}
            </span>
          );
        }
        const url = portUrl(p);
        const host = `${hostFor(p)}:${linkPort(p)}`;
        const target = `${p.containerPort}/${p.protocol}`;
        if (!url || !running) {
          const elsewhere = portsAreRemote() && !hostFor(p);
          return (
            <span key={key} className="port" title={elsewhere ? `Published on the remote host's loopback (${p.hostIp}), so only that computer reaches port ${p.hostPort}` : `Host port ${p.hostPort} → container port ${target}`}>
              {`${p.hostPort}:${p.containerPort}${p.protocol === "tcp" ? "" : `/${p.protocol}`}`}
            </span>
          );
        }
        return (
          <a
            key={key}
            className="port port-link"
            href={url}
            onClick={(event) => {
              event.preventDefault();
              openPort(url);
            }}
            aria-label={`Open ${url} in your browser (container port ${p.containerPort})`}
            title={`Open ${url} (container port ${target})`}
          >
            <span>{host}</span>
            <ExternalLink size={12} aria-hidden="true" />
          </a>
        );
      })}
      {rest > 0 && <span className="subtle num">+{rest}</span>}
    </span>
  );
}
