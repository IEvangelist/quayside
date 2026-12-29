import { Ban, CircleX, Eye, EyeOff, FileUp, Hammer, LoaderCircle, RotateCw, SquareTerminal, TriangleExclamationPoint } from "lucide-react";
import type { LampSpec, Tone } from "../components/status";
import type { WatchAction, WatchEventKind, WatchStatus } from "./api";
import { t } from "./i18n";

export { hasWatchRules, isWatching, setWatching } from "./watching";

/** Reading watch sessions (Compose `develop.watch`) for the UI. */

export const WATCH_ACTION_LABEL: Record<WatchAction, string> = {
  get sync() { return t("watch.actionLabel.sync", "Sync"); },
  get rebuild() { return t("watch.actionLabel.rebuild", "Rebuild"); },
  get restart() { return t("watch.actionLabel.restart", "Restart"); },
  get "sync+restart"() { return t("watch.actionLabel.syncRestart", "Sync and Restart"); },
  get "sync+exec"() { return t("watch.actionLabel.syncExec", "Sync and Run"); },
};

/** The header lamp while an app is watched: what it's doing, or that it's waiting for a folder. */
export function watchLamp(status: WatchStatus | null | undefined): LampSpec | null {
  if (!status || status.state === "stopped") return null;
  switch (status.state) {
    case "working":
      return { tone: "info", label: status.activity ? t("watch.watchLamp.activity", "{{activity}}…", { activity: status.activity }) : t("watch.watchLamp.updating", "Updating…"), icon: LoaderCircle, spin: true };
    case "waiting":
      return { tone: "warn", label: t("watch.watchLamp.folderMissing", "Watching, a folder is missing"), icon: TriangleExclamationPoint };
    default:
      return { tone: "info", label: t("watch.watchLamp.watching", "Watching"), icon: Eye };
  }
}

/** Each event's lamp: a shape and a word, never color alone. */
export function eventLamp(kind: WatchEventKind): LampSpec {
  const lamps: Record<WatchEventKind, LampSpec> = {
    started: { tone: "info", label: t("watch.eventLamp.watching", "Watching"), icon: Eye },
    stopped: { tone: "idle", label: t("watch.eventLamp.stopped", "Stopped"), icon: EyeOff },
    synced: { tone: "ok", label: t("watch.eventLamp.synced", "Synced"), icon: FileUp },
    restarted: { tone: "ok", label: t("watch.eventLamp.restarted", "Restarted"), icon: RotateCw },
    ran: { tone: "ok", label: t("watch.eventLamp.ran", "Ran"), icon: SquareTerminal },
    rebuilding: { tone: "info", label: t("watch.eventLamp.rebuilding", "Rebuilding"), icon: Hammer },
    rebuilt: { tone: "ok", label: t("watch.eventLamp.rebuilt", "Rebuilt"), icon: Hammer },
    cancelled: { tone: "warn", label: t("watch.eventLamp.cancelled", "Cancelled"), icon: Ban },
    failed: { tone: "danger", label: t("watch.eventLamp.failed", "Failed"), icon: CircleX },
    waiting: { tone: "warn", label: t("watch.eventLamp.waiting", "Waiting"), icon: TriangleExclamationPoint },
    resumed: { tone: "info", label: t("watch.eventLamp.watching", "Watching"), icon: Eye },
  };
  return lamps[kind];
}

export function eventTone(kind: WatchEventKind): Tone {
  return eventLamp(kind).tone;
}

/** "38 ms", "4.2 s", "1 min 5 s". */
export function formatTook(ms: number | null | undefined): string | null {
  if (ms == null) return null;
  if (ms < 1000) return t("watch.formatTook.milliseconds", "{{ms}} ms", { ms: Math.round(ms) });
  if (ms < 60_000) return t("watch.formatTook.seconds", "{{seconds}} s", { seconds: (ms / 1000).toFixed(1) });
  const seconds = Math.round(ms / 1000);
  return t("watch.formatTook.minutes", "{{minutes}} min {{seconds}} s", { minutes: Math.floor(seconds / 60), seconds: seconds % 60 });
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
