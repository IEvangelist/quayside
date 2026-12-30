import { listen } from "@tauri-apps/api/event";
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, engineNames, type ActiveEngine, type ConnectionChange, type EngineEvent, type EngineInfo, type EngineKind, type EngineErrorPayload } from "./api";
import { FEATURES_EVENT } from "./features";
import { t } from "./i18n";
import { bindListener } from "./listen";
import { liveUpdatesPaused, onLiveUpdatesResume } from "./liveUpdates";
import { remoteApi, setPortHost, useRemoteEngines, REMOTE_KEY, type RemoteRef, type RemoteView } from "./remoteEngines";

type Phase = "loading" | "ready" | "error";

interface EngineContextValue {
  phase: Phase;
  bootError: EngineErrorPayload | null;
  engines: EngineInfo[];
  /** Startup used the engine in use as soon as it answered; the other engines are still being looked for, so `engines` lists only some. */
  detecting: boolean;
  active: ActiveEngine | null;
  activeInfo: EngineInfo | undefined;
  /** The remote engine in use, when the engine is on another computer. */
  remote: RemoteRef | null;
  /** Remote engines added in Quayside, with their state. */
  remotes: RemoteView[];
  connected: boolean;
  disconnectReason: string | null;
  /** The disconnect error's code, such as "sessionStuck". */
  disconnectCode: string | null;
  /** True while Quayside itself is restarting the engine, so losing contact is expected. */
  restarting: boolean;
  select: (kind: EngineKind) => Promise<void>;
  /** Switches to a remote engine. */
  selectRemote: (id: string) => Promise<void>;
  /** Reconnects to the active engine now instead of waiting for the next automatic retry. */
  reconnect: () => Promise<void>;
  /** Restarts the active engine and reconnects once it answers. */
  restart: () => Promise<void>;
  refresh: () => Promise<EngineInfo[]>;
  retryBoot: () => void;
  replaceInfo: (info: EngineInfo) => void;
}

const EngineContext = createContext<EngineContextValue | null>(null);

/** Which lists an engine event makes stale. Only creating or removing a container changes what
 * images, volumes and networks show (in use, anonymous volumes, members); starts, stops and health
 * changes only touch containers and the apps built from them. */
export function staleKeys(objectType: string, action: string): string[] {
  const verb = action.split(/[: ]/, 1)[0];
  switch (objectType) {
    case "container":
      // A container starting or stopping changes its pod's status (Podman); elsewhere nothing reads "pods".
      return ["create", "destroy", "remove", "rename"].includes(verb) ? ["containers", "apps", "pods", "images", "volumes", "networks"] : ["containers", "apps", "pods"];
    case "pod":
      return ["pods", "containers"];
    case "secret":
      return ["secrets"];
    case "image":
      return ["images", "containers"];
    case "volume":
      return ["volumes"];
    case "network":
      return ["networks", "containers"];
    default:
      return [];
  }
}

/**
 * Marks each key's queries stale, except ones already fetching: restarting those would leave the
 * old CLI call running beside the new one. Returns the keys that had a fetch in flight, to be
 * invalidated again once it ends, since it may have started before the change it was told about.
 */
export function invalidateIdle(queryClient: QueryClient, engine: EngineKind | undefined, keys: Iterable<string>): string[] {
  const busy: string[] = [];
  for (const key of keys) {
    const queryKey = [engine, key];
    if (queryClient.isFetching({ queryKey })) busy.push(key);
    void queryClient.invalidateQueries({ queryKey, predicate: (q) => q.state.fetchStatus !== "fetching" });
  }
  return busy;
}

export function EngineProvider({ children, onDisconnect }: { children: ReactNode; onDisconnect?: (engine: EngineKind, reason: string | null) => void }) {
  const queryClient = useQueryClient();
  const [phase, setPhase] = useState<Phase>("loading");
  const [bootError, setBootError] = useState<EngineErrorPayload | null>(null);
  const [engines, setEngines] = useState<EngineInfo[]>([]);
  const [detecting, setDetecting] = useState(false);
  const [active, setActiveState] = useState<ActiveEngine | null>(null);
  const [connected, setConnected] = useState(true);
  const [disconnectReason, setDisconnectReason] = useState<string | null>(null);
  const [disconnectCode, setDisconnectCode] = useState<string | null>(null);
  const [restarting, setRestarting] = useState(false);
  const restartingRef = useRef(false);
  const [bootAttempt, setBootAttempt] = useState(0);
  const activeRef = useRef<ActiveEngine | null>(null);
  activeRef.current = active;
  const connectedRef = useRef(true);
  const onDisconnectRef = useRef(onDisconnect);
  onDisconnectRef.current = onDisconnect;
  const remoteEngines = useRemoteEngines();
  const remotes = useMemo(() => remoteEngines.data?.engines ?? [], [remoteEngines.data]);
  // Port links go to the remote engine's host while it's in use, set before the new engine's pages
  // render. Moving between two engines of one kind (Docker here and Docker on build-box) keeps
  // their lists' keys, so what the last one listed goes rather than show for the new one.
  const setActive = useCallback(
    (next: ActiveEngine | null) => {
      const previous = activeRef.current;
      setPortHost(next?.remote?.host ?? null);
      if (previous && next && previous.kind === next.kind && (previous.remote?.id ?? null) !== (next.remote?.id ?? null)) {
        queryClient.removeQueries({ queryKey: [next.kind] });
      }
      activeRef.current = next;
      setActiveState(next);
    },
    [queryClient],
  );

  useEffect(() => {
    let cancelled = false;
    setPhase("loading");
    api
      .bootstrap()
      .then((result) => {
        if (cancelled) return;
        setEngines(result.engines);
        setActive(result.active);
        setPhase("ready");
        if (!result.detecting) return;
        // The engine in use answered first; the others join the list once they've answered too.
        setDetecting(true);
        void api
          .enginesFound()
          .catch(api.detect)
          .then(
            (all) => {
              if (!cancelled) setEngines(all);
            },
            () => undefined,
          )
          .finally(() => {
            if (!cancelled) setDetecting(false);
          });
      })
      .catch((error: EngineErrorPayload) => {
        if (cancelled) return;
        setBootError(error);
        setPhase("error");
      });
    return () => {
      cancelled = true;
    };
  }, [bootAttempt]);

  useEffect(() => {
    const pending = new Set<string>();
    let timer: number | undefined;
    const flush = () => {
      // While live updates are paused, what engine events changed waits here for Resume.
      if (liveUpdatesPaused()) return void (timer = undefined);
      const busy = invalidateIdle(queryClient, activeRef.current?.kind, pending);
      pending.clear();
      for (const key of busy) pending.add(key);
      timer = busy.length ? window.setTimeout(flush, 150) : undefined;
    };

    const unlisteners = [
      onLiveUpdatesResume(() => {
        window.clearTimeout(timer);
        timer = undefined;
        if (pending.size) flush();
      }),
      bindListener(
        listen<ActiveEngine>("engine://active", ({ payload }) => {
          setActive(payload);
          connectedRef.current = true;
          setConnected(true);
          setDisconnectReason(null);
        }),
        "engine://active",
      ),
      bindListener(
        listen<ConnectionChange>("engine://connection", ({ payload }) => {
          const current = activeRef.current;
          if (!current || payload.engine !== current.kind || payload.generation !== current.generation) return;
          const was = connectedRef.current;
          connectedRef.current = payload.connected;
          if (was && !payload.connected && !restartingRef.current) onDisconnectRef.current?.(payload.engine, payload.reason);
          if (!was && payload.connected) void queryClient.invalidateQueries({ queryKey: [payload.engine] });
          setConnected(payload.connected);
          setDisconnectReason(payload.connected ? null : payload.reason);
          setDisconnectCode(payload.connected ? null : payload.code);
        }),
        "engine://connection",
      ),
      bindListener(
        listen<EngineEvent>("engine://event", ({ payload }) => {
          const current = activeRef.current;
          if (!current || payload.engine !== current.kind || payload.generation !== current.generation) return;
          for (const key of staleKeys(payload.objectType, payload.action)) pending.add(key);
          timer ??= window.setTimeout(flush, 150);
        }),
        "engine://event",
      ),
    ];
    return () => {
      window.clearTimeout(timer);
      for (const unlisten of unlisteners) unlisten();
    };
  }, [queryClient]);

  const refresh = useCallback(async () => {
    const next = await api.detect();
    setEngines(next);
    return next;
  }, []);

  // Turning Windows containers on or off in Labs adds or drops them from the engines. Work on
  // them stops when they go off, so Quayside asks which engine to use rather than pick one.
  useEffect(
    () =>
      bindListener(
        listen(FEATURES_EVENT, () => {
          void refresh().then((next) => {
            if (activeRef.current?.kind === "windows" && !next.some((e) => e.kind === "windows")) setActive(null);
          });
        }),
        FEATURES_EVENT,
      ),
    [refresh, setActive],
  );

  const select = useCallback(
    async (kind: EngineKind) => {
      let next: ActiveEngine;
      try {
        next = await api.select(kind);
      } catch (e) {
        // An engine that failed to answer now reads as not responding, with the engine's reason.
        void refresh();
        throw e;
      }
      setActive(next);
      connectedRef.current = true;
      setConnected(true);
      setDisconnectReason(null);
      setDisconnectCode(null);
      void refresh();
    },
    [refresh],
  );

  const selectRemote = useCallback(
    async (id: string) => {
      let next: ActiveEngine;
      try {
        next = await remoteApi.select(id);
      } finally {
        void queryClient.invalidateQueries({ queryKey: REMOTE_KEY });
      }
      setActive(next);
      connectedRef.current = true;
      setConnected(true);
      setDisconnectReason(null);
      setDisconnectCode(null);
    },
    [queryClient],
  );

  const reconnect = useCallback(async () => {
    const current = activeRef.current;
    if (current?.remote) await selectRemote(current.remote.id);
    else if (current) await select(current.kind);
  }, [select, selectRemote]);

  const restart = useCallback(async () => {
    const current = activeRef.current;
    if (!current) return;
    restartingRef.current = true;
    setRestarting(true);
    try {
      await api.engineRestart(current.kind);
      // A fresh generation re-attaches the event stream right away rather than after its backoff.
      await select(current.kind);
      await queryClient.invalidateQueries();
    } finally {
      restartingRef.current = false;
      setRestarting(false);
    }
  }, [select, queryClient]);

  const replaceInfo = useCallback((info: EngineInfo) => {
    setEngines((list) => list.map((e) => (e.kind === info.kind ? info : e)));
  }, []);

  const value = useMemo<EngineContextValue>(
    () => ({
      phase,
      bootError,
      engines,
      detecting,
      active,
      activeInfo: active?.remote ? remotes.find((r) => r.id === active.remote?.id)?.info : engines.find((e) => e.kind === active?.kind),
      remote: active?.remote ?? null,
      remotes,
      connected,
      disconnectReason,
      disconnectCode,
      restarting,
      select,
      selectRemote,
      reconnect,
      restart,
      refresh,
      retryBoot: () => setBootAttempt((n) => n + 1),
      replaceInfo,
    }),
    [phase, bootError, engines, detecting, active, remotes, connected, disconnectReason, disconnectCode, restarting, select, selectRemote, reconnect, restart, refresh, replaceInfo],
  );

  return <EngineContext.Provider value={value}>{children}</EngineContext.Provider>;
}

export interface EngineElsewhere {
  kind: EngineKind;
  displayName: string;
  reason: string;
}

/** The engines this computer may lack, in the order they're listed. */
const ELSEWHERE: Exclude<EngineKind, "windows">[] = ["wslc", "docker", "podman", "apple"];

/** The engines Quayside supports that this computer can't run, from the ones the backend found
 * here. Empty until the backend has listed them all, and while it's still looking (`detecting`).
 * Windows containers aren't among them: they're a Labs feature you turn on, not an engine this
 * computer lacks. */
export function enginesElsewhere(here: EngineInfo[], detecting = false): EngineElsewhere[] {
  if (!here.length || detecting) return [];
  const found = new Set(here.map((e) => e.kind));
  return ELSEWHERE.filter((kind) => !found.has(kind)).map((kind) => ({
    kind,
    displayName: engineNames[kind],
    reason: t("engine.elsewhere.reason", { wslc: "Runs only on Windows.", apple: "Needs a Mac with Apple silicon.", other: "Isn't available on this computer." }, { select: kind }),
  }));
}

export function useEngine() {
  const context = useContext(EngineContext);
  if (!context) throw new Error("useEngine must be used inside EngineProvider"); // i18n-ignore: a developer's error
  return context;
}

/** The active engine kind; only call beneath a screen that renders when an engine is active. */
export function useActiveKind(): EngineKind {
  const { active } = useEngine();
  if (!active) throw new Error("No active engine"); // i18n-ignore: a developer's error
  return active.kind;
}

/** The active engine kind, or null with none, including outside the provider (a dialog's own tests). */
export function useActiveKindOrNull(): EngineKind | null {
  return useContext(EngineContext)?.active?.kind ?? null;
}
