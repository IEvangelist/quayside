import { getVersion } from "@tauri-apps/api/app";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, type EngineErrorPayload, type UpdateInfo } from "./api";
import { useActivity } from "./activity";
import { usePreferences } from "./preferences";
import { isRecord, readJson, writeJson } from "./storage";

export type UpdateStatus = "idle" | "checking" | "current" | "available" | "downloading" | "ready" | "installing" | "error";

export interface UpdateHistoryEntry {
  from: string;
  to: string;
  at: number;
}

interface Stored {
  lastVersion?: string;
  lastChecked?: number;
  history: UpdateHistoryEntry[];
}

const STORAGE_KEY = "quayside.updates.v1";
/** How long after launch the first automatic check waits, so startup stays quick. */
const FIRST_CHECK_MS = 10_000;
const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;

const isHistoryEntry = (e: unknown): e is UpdateHistoryEntry => isRecord(e) && typeof e.from === "string" && typeof e.to === "string" && typeof e.at === "number";

function readStored(): Stored {
  const saved = readJson<Record<string, unknown>>(STORAGE_KEY, {});
  return {
    lastVersion: typeof saved.lastVersion === "string" ? saved.lastVersion : undefined,
    lastChecked: typeof saved.lastChecked === "number" ? saved.lastChecked : undefined,
    history: Array.isArray(saved.history) ? saved.history.filter(isHistoryEntry) : [],
  };
}

function writeStored(patch: Partial<Stored>) {
  writeJson(STORAGE_KEY, { ...readStored(), ...patch });
}

const REPO = "https://github.com/IEvangelist/quayside";

/** The GitHub release page for a version, with its notes and downloads. */
export const releaseUrl = (version: string) => `${REPO}/releases/tag/v${version}`;

/** Every change between two versions, on GitHub. */
export const compareUrl = (from: string, to: string) => `${REPO}/compare/v${from}...v${to}`;

/** Numeric comparison of dotted versions, ignoring any prerelease suffix. */
export function newerThan(a: string, b: string) {
  const parts = (v: string) => v.split(/[-+]/)[0].split(".").map((n) => Number.parseInt(n, 10) || 0);
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0);
  return false;
}

interface UpdatesValue {
  status: UpdateStatus;
  info: UpdateInfo | null;
  progress: { downloaded: number; total: number | null } | null;
  error: EngineErrorPayload | null;
  lastChecked: number | null;
  history: UpdateHistoryEntry[];
  currentVersion: string | null;
  dialogOpen: boolean;
  setDialogOpen: (open: boolean) => void;
  /** Checks now; a manual check reports "up to date" and errors, an automatic one stays quiet. */
  check: (manual?: boolean) => Promise<void>;
  download: () => Promise<void>;
  cancelDownload: () => void;
  install: () => Promise<void>;
}

const UpdatesContext = createContext<UpdatesValue | null>(null);

export function UpdatesProvider({ children }: { children: ReactNode }) {
  const { preferences } = usePreferences();
  const { notify } = useActivity();
  const [status, setStatus] = useState<UpdateStatus>("idle");
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [progress, setProgress] = useState<UpdatesValue["progress"]>(null);
  const [error, setError] = useState<EngineErrorPayload | null>(null);
  const [stored, setStored] = useState<Stored>(readStored);
  const [currentVersion, setCurrentVersion] = useState<string | null>(null);
  const [dialogOpen, setDialogOpen] = useState(false);
  const jobId = useRef<string | null>(null);
  const busy = useRef(false);
  const mode = preferences.updateMode;
  const channel = preferences.updateChannel;

  // After an update, say so once and remember it in the history.
  useEffect(() => {
    void getVersion().then((version) => {
      setCurrentVersion(version);
      const s = readStored();
      if (s.lastVersion && s.lastVersion !== version && newerThan(version, s.lastVersion)) {
        const history = [{ from: s.lastVersion, to: version, at: Date.now() }, ...s.history].slice(0, 20);
        writeStored({ lastVersion: version, history });
        setStored(readStored());
        notify(
          {
            tone: "ok",
            title: `Updated to Quayside ${version}`,
            action: { label: "What's New", run: () => void import("@tauri-apps/plugin-opener").then((o) => o.openUrl(releaseUrl(version))) },
          },
          "success",
        );
      } else if (s.lastVersion !== version) {
        writeStored({ lastVersion: version });
        setStored(readStored());
      }
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const download = useCallback(async () => {
    if (busy.current) return;
    busy.current = true;
    setStatus("downloading");
    setError(null);
    setProgress({ downloaded: 0, total: null });
    const id = `update-${Date.now()}`;
    jobId.current = id;
    try {
      await api.updateDownload(id, (p) => setProgress(p));
      setStatus("ready");
      setInfo((i) => (i ? { ...i, downloaded: true } : i));
    } catch (e) {
      const err = e as EngineErrorPayload;
      setStatus(err.code === "cancelled" ? "available" : "error");
      if (err.code !== "cancelled") setError(err);
    } finally {
      jobId.current = null;
      busy.current = false;
    }
  }, []);

  const check = useCallback(
    async (manual = false) => {
      if (busy.current) return;
      busy.current = true;
      setStatus("checking");
      setError(null);
      let found: UpdateInfo | null = null;
      try {
        found = await api.updateCheck(channel);
        writeStored({ lastChecked: Date.now() });
        setStored(readStored());
        setInfo(found);
        setStatus(found ? (found.downloaded ? "ready" : "available") : "current");
        if (found && !manual && mode === "notify") {
          notify({ tone: "info", title: `Quayside ${found.version} is available`, action: { label: "View Update", run: () => setDialogOpen(true) } }, "info");
        }
        if (!found && manual) notify({ tone: "ok", title: "Quayside is up to date" }, "info");
      } catch (e) {
        setStatus(manual ? "error" : "idle");
        if (manual) setError(e as EngineErrorPayload);
      } finally {
        busy.current = false;
      }
      // Automatic mode fetches in the background, then asks for a restart.
      if (found && !found.downloaded && mode === "auto" && !manual) await download();
    },
    [channel, mode, notify, download],
  );

  // A finished background download asks once for a restart.
  const announced = useRef<string | null>(null);
  useEffect(() => {
    if (status !== "ready" || !info || dialogOpen || announced.current === info.version) return;
    announced.current = info.version;
    notify({ tone: "info", title: `Quayside ${info.version} is ready`, description: "Restart to finish updating.", action: { label: "Restart", run: () => setDialogOpen(true) } }, "info");
  }, [status, info, dialogOpen, notify]);

  useEffect(() => {
    if (mode === "manual") return;
    const first = window.setTimeout(() => void check(false), FIRST_CHECK_MS);
    const every = window.setInterval(() => void check(false), CHECK_EVERY_MS);
    return () => {
      window.clearTimeout(first);
      window.clearInterval(every);
    };
  }, [mode, check]);

  // A different channel can offer a different version; forget what the old one found.
  const firstChannel = useRef(true);
  useEffect(() => {
    if (firstChannel.current) {
      firstChannel.current = false;
      return;
    }
    setInfo(null);
    setStatus("idle");
  }, [channel]);

  const cancelDownload = useCallback(() => {
    if (jobId.current) void api.cancelJob(jobId.current);
  }, []);

  const install = useCallback(async () => {
    setStatus("installing");
    setError(null);
    try {
      await api.updateInstall();
    } catch (e) {
      setStatus("error");
      setError(e as EngineErrorPayload);
    }
  }, []);

  const value = useMemo<UpdatesValue>(
    () => ({
      status,
      info,
      progress,
      error,
      lastChecked: stored.lastChecked ?? null,
      history: stored.history,
      currentVersion,
      dialogOpen,
      setDialogOpen,
      check,
      download,
      cancelDownload,
      install,
    }),
    [status, info, progress, error, stored, currentVersion, dialogOpen, check, download, cancelDownload, install],
  );
  return <UpdatesContext.Provider value={value}>{children}</UpdatesContext.Provider>;
}

export function useUpdates() {
  const value = useContext(UpdatesContext);
  if (!value) throw new Error("useUpdates needs UpdatesProvider");
  return value;
}
