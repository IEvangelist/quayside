import { FitAddon } from "@xterm/addon-fit";
import { Terminal as XTerm, type ITheme } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { Bug, Eraser, Plug, Unplug } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, type ContainerState, type TerminalEvent } from "../lib/api";
import { useActivity } from "../lib/activity";
import { debugApi, NO_SHELL, type DebugRequest, type DebugSession } from "../lib/debugShell";
import { useActiveKind } from "../lib/engine";
import { shortcutText } from "../lib/platform";
import { DebugChip, DebugChooser, DebugTools, DebugWhere } from "./DebugShell";
import { Button, EmptyState, PlayIcon } from "./ui";

type SessionState = { kind: "idle" } | { kind: "connecting" } | { kind: "open" } | { kind: "closed"; code: number | null; cancelled?: boolean } | { kind: "error"; message: string };

/** The container's own shell, the choice of a debug shell, or a debug shell. */
type Mode = { kind: "shell" } | { kind: "choose"; noShell: boolean } | { kind: "debug"; request: DebugRequest; noShell: boolean };

/** Custom properties hold raw `light-dark()` text; resolving through `color` yields a concrete value. */
export function themeFrom(el: HTMLElement): ITheme {
  const probe = document.createElement("span");
  probe.style.display = "none";
  el.appendChild(probe);
  const v = (name: string) => {
    probe.style.color = `var(${name})`;
    return getComputedStyle(probe).color;
  };
  const theme = {
    background: v("--term-bg"),
    foreground: v("--term-fg"),
    cursor: v("--accent-2"),
    cursorAccent: v("--term-bg"),
    selectionBackground: v("--term-selection"),
  };
  probe.remove();
  return theme;
}

/** xterm takes numbers, so read the terminal's size and leading from the type tokens (--text-sm, --leading-tight). */
export function terminalType(el: HTMLElement) {
  const probe = document.createElement("span");
  probe.style.cssText = "position:absolute;visibility:hidden;font-size:var(--text-sm);line-height:var(--leading-tight)";
  el.appendChild(probe);
  const style = getComputedStyle(probe);
  const fontSize = parseFloat(style.fontSize) || 13;
  const lineHeight = parseFloat(style.lineHeight) / fontSize || 1.25;
  probe.remove();
  return { fontSize, lineHeight };
}
export function ContainerTerminal({
  containerId,
  containerName,
  state,
  isVisible,
  onStart,
  open,
  debug = false,
  onDebugSeen,
  noun = "container",
}: {
  containerId: string;
  containerName: string;
  state: ContainerState;
  isVisible: boolean;
  onStart?: () => void;
  /** Opens a session somewhere other than the active engine, such as `kubectl exec` into a pod. */
  open?: (sessionId: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => Promise<void>;
  /** Asks for a debug shell (`?debug=1`, from a row's menu or the palette) instead of the container's own. */
  debug?: boolean;
  /** The ask for a debug shell was seen, so it can be cleared. */
  onDebugSeen?: () => void;
  /** What the shell runs in, for the words while it isn't running: a Linux machine's is "machine". */
  noun?: string;
}) {
  const engine = useActiveKind();
  const { notify } = useActivity();
  const notifyRef = useRef(notify);
  notifyRef.current = notify;
  const host = useRef<HTMLDivElement>(null);
  const toolbar = useRef<HTMLDivElement>(null);
  const term = useRef<XTerm | null>(null);
  const fit = useRef<FitAddon | null>(null);
  const sessionId = useRef<string | null>(null);
  /** The job getting a debug shell ready, until it's open, so Disconnect can stop it. */
  const preparing = useRef<string | null>(null);
  const [session, setSession] = useState<SessionState>({ kind: "idle" });
  const [attempt, setAttempt] = useState(0);
  // Debug shells reach containers on the active engine; a pod's terminal (`open`) has no debug shell.
  const debuggable = !open;
  const [mode, setMode] = useState<Mode>(() => (debug && debuggable ? { kind: "choose", noShell: false } : { kind: "shell" }));
  const [debugInfo, setDebugInfo] = useState<DebugSession | null>(null);
  const [preparation, setPreparation] = useState<string | null>(null);
  const running = state === "running";

  useEffect(() => {
    if (!debug) return;
    if (debuggable) setMode((m) => (m.kind === "debug" ? m : { kind: "choose", noShell: false }));
    onDebugSeen?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [debug]);

  // One xterm instance for the lifetime of the panel; sessions attach and detach from it.
  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const t = new XTerm({
      fontFamily: getComputedStyle(el).getPropertyValue("--font-mono"),
      ...terminalType(el),
      cursorBlink: !matchMedia("(prefers-reduced-motion: reduce)").matches,
      scrollback: 5000,
      screenReaderMode: true,
      allowProposedApi: false,
      theme: themeFrom(el),
    });
    const f = new FitAddon();
    t.loadAddon(f);
    t.open(el);
    t.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      if (e.key === "F6") {
        toolbar.current?.querySelector<HTMLElement>("button:not([disabled])")?.focus();
        return false;
      }
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.code === "KeyC") {
        const text = t.getSelection();
        if (text) void navigator.clipboard.writeText(text).catch(() => notifyRef.current({ tone: "danger", title: "Couldn't copy the selection" }, "info"));
        return false;
      }
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.code === "KeyV") {
        navigator.clipboard.readText().then(
          (text) => {
            if (text && sessionId.current) void api.terminalWrite(sessionId.current, text).catch(() => undefined);
          },
          () => notifyRef.current({ tone: "danger", title: "Couldn't paste", description: "Quayside couldn't read the clipboard." }, "info"),
        );
        return false;
      }
      return true;
    });
    const input = t.onData((data) => {
      if (sessionId.current) void api.terminalWrite(sessionId.current, data).catch(() => undefined);
    });
    term.current = t;
    fit.current = f;

    const retheme = () => (t.options.theme = themeFrom(el));
    const scheme = matchMedia("(prefers-color-scheme: dark)");
    scheme.addEventListener("change", retheme);
    const observer = new MutationObserver(retheme);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-accent"] });

    return () => {
      scheme.removeEventListener("change", retheme);
      observer.disconnect();
      input.dispose();
      t.dispose();
      term.current = null;
    };
  }, []);

  // Keep the pseudo-console the same size as the visible grid.
  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      if (el.clientWidth === 0 || el.clientHeight === 0 || !fit.current || !term.current) return;
      fit.current.fit();
      if (sessionId.current) void api.terminalResize(sessionId.current, term.current.cols, term.current.rows).catch(() => undefined);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const shouldConnect = running && mode.kind !== "choose" && (isVisible || sessionId.current !== null || attempt > 0 || mode.kind === "debug");
  const debugKey = mode.kind === "debug" ? `${mode.request.strategy}:${mode.request.toolbox}` : mode.kind;

  useEffect(() => {
    const t = term.current;
    if (!shouldConnect || !t) return;
    const id = crypto.randomUUID();
    const jobId = `debug-${id}`;
    let disposed = false;
    sessionId.current = id;
    setSession({ kind: "connecting" });
    setPreparation(null);
    setDebugInfo(null);
    fit.current?.fit();
    t.reset();
    const onEvent = (event: TerminalEvent) => {
      if (disposed) return;
      if (event.kind === "data") {
        t.write(event.data);
        setSession((s) => (s.kind === "connecting" ? { kind: "open" } : s));
      } else if (event.kind === "status") {
        setPreparation(event.text);
      } else {
        sessionId.current = null;
        setSession({ kind: "closed", code: event.code });
        // The image has no shell: offer a debug shell in its place.
        if (debuggable && mode.kind === "shell" && event.code !== null && NO_SHELL.has(event.code)) setMode({ kind: "choose", noShell: true });
      }
    };
    let connecting: Promise<unknown>;
    if (mode.kind === "debug") {
      preparing.current = jobId;
      connecting = debugApi.open(engine, containerId, mode.request, jobId, id, t.cols, t.rows, onEvent).then((info) => {
        if (preparing.current === jobId) preparing.current = null;
        if (disposed) return;
        setDebugInfo(info);
        setPreparation(null);
      });
    } else {
      const connect = open ?? ((session: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => api.terminalOpen(engine, containerId, session, cols, rows, onEvent));
      connecting = connect(id, t.cols, t.rows, onEvent);
    }
    connecting
      .then(() => {
        if (disposed) return;
        // Size changes during startup arrive before the session exists, so sync once it does.
        fit.current?.fit();
        void api.terminalResize(id, t.cols, t.rows).catch(() => undefined);
        if (isVisible) t.focus();
      })
      .catch((e: { message: string; code?: string }) => {
        if (preparing.current === jobId) preparing.current = null;
        if (disposed) return;
        sessionId.current = null;
        setPreparation(null);
        setSession(e.code === "cancelled" ? { kind: "closed", code: null, cancelled: true } : { kind: "error", message: e.message });
      });
    return () => {
      disposed = true;
      sessionId.current = null;
      if (preparing.current === jobId) {
        preparing.current = null;
        void api.cancelJob(jobId).catch(() => undefined);
      }
      void api.terminalClose(id);
    };
    // isVisible only gates the first connection; toggling tabs must not reconnect.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shouldConnect, engine, containerId, attempt, debugKey]);

  useEffect(() => {
    if (isVisible && session.kind === "open") term.current?.focus();
  }, [isVisible, session.kind]);

  const reconnect = useCallback(() => setAttempt((n) => n + 1), []);
  const disconnect = useCallback(() => {
    if (preparing.current) void api.cancelJob(preparing.current).catch(() => undefined);
    if (sessionId.current) void api.terminalClose(sessionId.current);
  }, []);
  const noShellAll = mode.kind !== "shell" && mode.noShell;
  const chooseDebug = useCallback(() => setMode({ kind: "choose", noShell: noShellAll }), [noShellAll]);

  const inDebug = mode.kind === "debug";
  const closed = session.kind === "closed";
  const noShell = closed && session.code !== null && NO_SHELL.has(session.code);
  const status =
    !running
      ? "Not running"
      : mode.kind === "choose"
        ? mode.noShell
          ? "This image has no shell. Open a debug shell to look inside it."
          : "Choose how to open a debug shell."
        : session.kind === "connecting"
          ? (preparation ?? (inDebug ? "Starting a debug shell…" : "Connecting…"))
          : session.kind === "open"
            ? debugInfo
              ? `Connected to a debug shell with ${debugInfo.tools}`
              : "Connected"
            : session.kind === "closed"
              ? session.cancelled
                ? "Debug shell cancelled"
                : noShell && !inDebug
                  ? "This image has no shell to open."
                  : `${inDebug ? "Debug shell" : "Session"} ended${session.code !== null ? ` (exit code ${session.code})` : ""}`
              : session.kind === "error"
                ? `Couldn't ${inDebug ? "open a debug shell" : "connect"}: ${session.message}`
                : "Ready";
  const live = session.kind === "open" || session.kind === "connecting";

  return (
    <div className="logs terminal" data-session={mode.kind === "choose" ? "choose" : session.kind} data-debug={inDebug || undefined}>
      <div className="logs-toolbar" ref={toolbar}>
        <span className="terminal-title">
          <span className="terminal-dot" data-tone={mode.kind === "choose" ? "idle" : session.kind === "open" ? "ok" : session.kind === "connecting" ? "busy" : "idle"} aria-hidden="true" />
          {inDebug && <DebugChip />}
          <span>
            Shell in <strong>{containerName}</strong>
          </span>
        </span>
        {inDebug && debugInfo && session.kind === "open" && <DebugWhere session={debugInfo} />}
        <span className="toolbar-spacer" />
        {inDebug && debugInfo && <DebugTools session={debugInfo} />}
        {debuggable && mode.kind === "shell" && (
          <Button size="sm" variant="quiet" icon={Bug} isDisabled={!running} onPress={chooseDebug}>
            Debug Shell…
          </Button>
        )}
        {inDebug && !live && (
          <Button size="sm" variant="quiet" icon={Bug} onPress={chooseDebug}>
            Change…
          </Button>
        )}
        {mode.kind !== "choose" && (
          <Button size="sm" variant="quiet" icon={Eraser} isDisabled={session.kind !== "open"} onPress={() => term.current?.clear()}>
            Clear
          </Button>
        )}
        {mode.kind !== "choose" &&
          (live ? (
            <Button size="sm" variant="quiet" icon={Unplug} onPress={disconnect}>
              {session.kind === "connecting" && inDebug ? "Cancel" : "Disconnect"}
            </Button>
          ) : (
            <Button size="sm" icon={Plug} isDisabled={!running} onPress={reconnect}>
              {session.kind === "idle" ? "Connect" : "Reconnect"}
            </Button>
          ))}
      </div>
      <div className="logs-body">
        <div ref={host} className="terminal-host" aria-label={`${inDebug ? "Debug shell" : "Terminal"} for ${containerName}`} hidden={!running || mode.kind === "choose"} />
        {!running && (
          <div className="terminal-empty">
            <EmptyState
              title={`Start the ${noun} to open a shell`}
              actions={
                onStart && (
                  <Button variant="primary" icon={PlayIcon} onPress={onStart}>
                    Start
                  </Button>
                )
              }
            >
              A shell runs inside the {noun} itself, so it has to be running first.
            </EmptyState>
          </div>
        )}
        {running && mode.kind === "choose" && engine && (
          <div className="terminal-empty terminal-choose">
            <DebugChooser
              engine={engine}
              containerId={containerId}
              containerName={containerName}
              noShell={mode.noShell}
              isVisible={isVisible}
              initial={null}
              onOpen={(request) => setMode({ kind: "debug", request, noShell: mode.noShell })}
              onUseShell={mode.noShell ? undefined : () => setMode({ kind: "shell" })}
            />
          </div>
        )}
      </div>
      <div className="logs-foot" role="status">
        <span>{status}</span>
        <span className="toolbar-spacer" />
        <span className="terminal-hint">{`${shortcutText("Ctrl+Shift+C")} to copy · ${shortcutText("Ctrl+Shift+V")} to paste · F6 to leave the terminal`}</span>
      </div>
    </div>
  );
}
