import { getVersion } from "@tauri-apps/api/app";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, type EngineErrorPayload, type UpdateInfo, type UpdateSource } from "./api";
import { useActivity } from "./activity";
import { t, useT } from "./i18n";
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

/** How a copy that Quayside doesn't update itself gets updated, for Settings and the update dialog. */
export interface ManagedUpdate {
  /** How it was installed, as Settings labels it. */
  installed: string;
  /** What updates it: Flatpak or Scoop. */
  by: string;
  /** What to do about it, in a sentence or two. */
  how: string;
  /** The command that updates it, when there's a version to name or no version is needed. */
  command: string | null;
  shell: "shellscript" | "powershell";
  /** A Flatpak bundle's next bundle, on GitHub. */
  download: string | null;
  /** Why this copy checks the Stable channel whatever the setting says, or null when previews reach it. */
  stableOnly: string | null;
}

/**
 * Who updates this copy when Quayside doesn't (a Flatpak or Scoop install), or null when Quayside
 * does. `version` is the new version, once a check has found one.
 */
export function managedUpdate(source: UpdateSource | null, version: string | null): ManagedUpdate | null {
  if (!source || source.selfUpdates) return null;
  switch (source.kind) {
    case "flatpak-bundle": {
      const file = version ? `Quayside_${version}_${source.arch ?? "x86_64"}.flatpak` : null;
      return {
        installed: t("updates.managed.bundleInstalled", "Installed from a Flatpak bundle"),
        by: "Flatpak", // i18n-ignore: a product name
        how: file
          ? t("updates.managed.bundleDownload", "This copy is a Flatpak bundle, which can't update itself. Download the new bundle and open it, or install it with:")
          : t("updates.managed.bundleEachRelease", "This copy is a Flatpak bundle, which can't update itself. Install the bundle from each new release; Quayside tells you when one is out."),
        command: file && `flatpak install --user ${file}`, // i18n-ignore: a command
        shell: "shellscript",
        download: file && `${REPO}/releases/download/v${version}/${file}`,
        stableOnly: null,
      };
    }
    case "flatpak":
      return {
        installed: t("updates.managed.flatpakInstalled", "Installed with Flatpak"),
        by: "Flatpak", // i18n-ignore: a product name
        how: version
          ? t("updates.managed.flatpakRun", "Flatpak installs updates for this copy. Update Quayside from your software center, or run:")
          : t("updates.managed.flatpakLater", "Flatpak updates this copy, from your software center or with {{command}}. Quayside tells you when a new version is out.", { command: "flatpak update" }), // i18n-ignore: a command
        command: `flatpak update ${source.appId ?? "io.github.ievangelist.Quayside"}`, // i18n-ignore: a command
        shell: "shellscript",
        download: null,
        stableOnly: t("updates.managed.flathubStable", "Flathub has stable releases only, so this copy checks the Stable channel. Previews come as Flatpak bundles on the GitHub releases page."),
      };
    case "scoop":
      return {
        installed: t("updates.managed.scoopInstalled", "Installed with Scoop"),
        by: "Scoop", // i18n-ignore: a product name
        how: version
          ? t("updates.managed.scoopRun", "Scoop installs updates for this copy. Run:")
          : t("updates.managed.scoopLater", "Scoop updates this copy with {{command}}. Quayside tells you when a new version is out.", { command: "scoop update" }), // i18n-ignore: a command
        command: "scoop update quayside", // i18n-ignore: a command
        shell: "powershell",
        download: null,
        stableOnly: t("updates.managed.scoopStable", "Scoop's bucket has stable releases only, so this copy checks the Stable channel. Previews come as installers on the GitHub releases page."),
      };
    case "store":
      return {
        installed: t("updates.managed.storeInstalled", "Installed from the Microsoft Store"),
        by: "Microsoft Store", // i18n-ignore: a product name
        how: t("updates.managed.storeUpdates", "The Microsoft Store installs updates for this copy. Quayside tells you when a new version is out; the Store may take a day to offer it."),
        command: null,
        shell: "powershell",
        download: null,
        stableOnly: t("updates.managed.storeStable", "The Microsoft Store has stable releases only, so this copy checks the Stable channel. Previews come as installers on the GitHub releases page."),
      };
    default:
      return null;
  }
}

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
  /** How this copy was installed; null until Quayside has said. */
  source: UpdateSource | null;
  /** Who updates this copy when Quayside doesn't, for the version found if there is one. */
  managed: ManagedUpdate | null;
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
  // Renders again when the language changes, so `managed` below follows it.
  const translate = useT();
  const [status, setStatus] = useState<UpdateStatus>("idle");
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [progress, setProgress] = useState<UpdatesValue["progress"]>(null);
  const [error, setError] = useState<EngineErrorPayload | null>(null);
  const [stored, setStored] = useState<Stored>(readStored);
  const [currentVersion, setCurrentVersion] = useState<string | null>(null);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [source, setSource] = useState<UpdateSource | null>(null);
  const jobId = useRef<string | null>(null);
  const busy = useRef(false);
  const mode = preferences.updateMode;
  // Flathub and Scoop get stable releases only, so a preview would name a version they can't install.
  const channel = managedUpdate(source, null)?.stableOnly ? "stable" : preferences.updateChannel;

  useEffect(() => {
    void api.updateSource().then(setSource, () => setSource(null));
  }, []);
  // Flatpak and Scoop install their own updates, so Automatic only tells you about them.
  const selfUpdates = source?.selfUpdates ?? true;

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
            title: t("updates.toast.updated", "Updated to Quayside {{version}}", { version }),
            action: { label: t("updates.toast.whatsNew", "What's New"), run: () => void import("@tauri-apps/plugin-opener").then((o) => o.openUrl(releaseUrl(version))) },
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
        found = await api.updateCheck(channel, manual);
        writeStored({ lastChecked: Date.now() });
        setStored(readStored());
        setInfo(found);
        setStatus(found ? (found.downloaded ? "ready" : "available") : "current");
        if (found && !manual && (mode === "notify" || (mode === "auto" && !selfUpdates))) {
          notify(
            { tone: "info", title: t("updates.toast.available", "Quayside {{version}} is available", { version: found.version }), action: { label: t("updates.toast.viewUpdate", "View Update"), run: () => setDialogOpen(true) } },
            "info",
          );
        }
        if (!found && manual) notify({ tone: "ok", title: t("updates.toast.upToDate", "Quayside is up to date") }, "info");
      } catch (e) {
        setStatus(manual ? "error" : "idle");
        if (manual) setError(e as EngineErrorPayload);
      } finally {
        busy.current = false;
      }
      // Automatic mode fetches in the background, then asks for a restart.
      if (found && !found.downloaded && mode === "auto" && !manual && selfUpdates) await download();
    },
    [channel, mode, notify, download, selfUpdates],
  );

  // A finished background download asks once for a restart.
  const announced = useRef<string | null>(null);
  useEffect(() => {
    if (status !== "ready" || !info || dialogOpen || announced.current === info.version) return;
    announced.current = info.version;
    notify(
      {
        tone: "info",
        title: t("updates.toast.ready", "Quayside {{version}} is ready", { version: info.version }),
        description: t("updates.toast.restartToFinish", "Restart to finish updating."),
        action: { label: t("updates.toast.restart", "Restart"), run: () => setDialogOpen(true) },
      },
      "info",
    );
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
      source,
      managed: managedUpdate(source, info?.version ?? null),
      dialogOpen,
      setDialogOpen,
      check,
      download,
      cancelDownload,
      install,
    }),
    [status, info, progress, error, stored, currentVersion, source, dialogOpen, check, download, cancelDownload, install, translate],
  );
  return <UpdatesContext.Provider value={value}>{children}</UpdatesContext.Provider>;
}

export function useUpdates() {
  const value = useContext(UpdatesContext);
  if (!value) throw new Error("useUpdates needs UpdatesProvider");
  return value;
}
