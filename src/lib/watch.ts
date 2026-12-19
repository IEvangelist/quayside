import { Ban, CircleX, Eye, EyeOff, FileUp, Hammer, LoaderCircle, RotateCw, SquareTerminal, TriangleExclamationPoint } from "lucide-react";
import type { LampSpec, Tone } from "../components/status";
import type { WatchAction, WatchEventKind, WatchSpec, WatchStatus } from "./api";

/** Reading watch sessions (Compose `develop.watch`) for the UI. */

export const WATCH_ACTION_LABEL: Record<WatchAction, string> = {
  sync: "Sync",
  rebuild: "Rebuild",
  restart: "Restart",
  "sync+restart": "Sync and Restart",
  "sync+exec": "Sync and Run",
};

export function hasWatchRules(spec: WatchSpec | null | undefined): boolean {
  return !!spec && spec.workloads.some((w) => w.rules.length > 0);
}

export function isWatching(status: WatchStatus | null | undefined): boolean {
  return !!status && status.state !== "stopped";
}

/** The header lamp while an app is watched: what it's doing, or that it's waiting for a folder. */
export function watchLamp(status: WatchStatus | null | undefined): LampSpec | null {
  if (!status || status.state === "stopped") return null;
  switch (status.state) {
    case "working":
      return { tone: "info", label: status.activity ? `${status.activity}…` : "Updating…", icon: LoaderCircle, spin: true };
    case "waiting":
      return { tone: "warn", label: "Watching, a folder is missing", icon: TriangleExclamationPoint };
    default:
      return { tone: "info", label: "Watching", icon: Eye };
  }
}

/** Each event's lamp: a shape and a word, never color alone. */
export function eventLamp(kind: WatchEventKind): LampSpec {
  const lamps: Record<WatchEventKind, LampSpec> = {
    started: { tone: "info", label: "Watching", icon: Eye },
    stopped: { tone: "idle", label: "Stopped", icon: EyeOff },
    synced: { tone: "ok", label: "Synced", icon: FileUp },
    restarted: { tone: "ok", label: "Restarted", icon: RotateCw },
    ran: { tone: "ok", label: "Ran", icon: SquareTerminal },
    rebuilding: { tone: "info", label: "Rebuilding", icon: Hammer },
    rebuilt: { tone: "ok", label: "Rebuilt", icon: Hammer },
    cancelled: { tone: "warn", label: "Cancelled", icon: Ban },
    failed: { tone: "danger", label: "Failed", icon: CircleX },
    waiting: { tone: "warn", label: "Waiting", icon: TriangleExclamationPoint },
    resumed: { tone: "info", label: "Watching", icon: Eye },
  };
  return lamps[kind];
}

export function eventTone(kind: WatchEventKind): Tone {
  return eventLamp(kind).tone;
}

/** "38 ms", "4.2 s", "1 min 5 s". */
export function formatTook(ms: number | null | undefined): string | null {
  if (ms == null) return null;
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)} s`;
  const seconds = Math.round(ms / 1000);
  return `${Math.floor(seconds / 60)} min ${seconds % 60} s`;
}

/** A path on this PC as the compose file would write it: `./web/src` under the app's folder. */
export function shownPath(path: string, dir: string | null | undefined): string {
  if (dir) {
    const base = dir.replace(/[\\/]+$/, "");
    if (path.toLowerCase() === base.toLowerCase()) return ".";
    const prefix = `${base}\\`.toLowerCase();
    const prefixSlash = `${base}/`.toLowerCase();
    const lower = path.toLowerCase();
    if (lower.startsWith(prefix) || lower.startsWith(prefixSlash)) return `./${path.slice(base.length + 1).replace(/\\/g, "/")}`;
  }
  return path;
}
