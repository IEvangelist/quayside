import { FitAddon } from "@xterm/addon-fit";
import { Terminal as XTerm, type ITheme } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { Eraser, Plug, Unplug } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, type ContainerState, type TerminalEvent } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { shortcutText } from "../lib/platform";
import { Button, EmptyState, PlayIcon } from "./ui";

type SessionState = { kind: "idle" } | { kind: "connecting" } | { kind: "open" } | { kind: "closed"; code: number | null } | { kind: "error"; message: string };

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

/** Exit codes from `exec` that mean the image has no usable shell rather than the user leaving. */
const NO_SHELL = new Set([126, 127]);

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
}: {
  containerId: string;
  containerName: string;
  state: ContainerState;
  isVisible: boolean;
  onStart?: () => void;
  /** Opens a session somewhere other than the active engine, such as `kubectl exec` into a pod. */
  open?: (sessionId: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => Promise<void>;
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
  const [session, setSession] = useState<SessionState>({ kind: "idle" });
  const [attempt, setAttempt] = useState(0);
  const running = state === "running";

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

  const shouldConnect = running && (isVisible || sessionId.current !== null || attempt > 0);

  useEffect(() => {
    const t = term.current;
    if (!shouldConnect || !t) return;
    const id = crypto.randomUUID();
    let disposed = false;
    sessionId.current = id;
    setSession({ kind: "connecting" });
    fit.current?.fit();
    t.reset();
    const connect = open ?? ((session: string, cols: number, rows: number, onEvent: (event: TerminalEvent) => void) => api.terminalOpen(engine, containerId, session, cols, rows, onEvent));
    connect(id, t.cols, t.rows, (event) => {
      if (disposed) return;
      if (event.kind === "data") {
        t.write(event.data);
        setSession((s) => (s.kind === "connecting" ? { kind: "open" } : s));
      } else {
        sessionId.current = null;
        setSession({ kind: "closed", code: event.code });
      }
    })
      .then(() => {
        if (disposed) return;
        // Size changes during startup arrive before the session exists, so sync once it does.
        fit.current?.fit();
        void api.terminalResize(id, t.cols, t.rows).catch(() => undefined);
        if (isVisible) t.focus();
      })
      .catch((e: { message: string }) => {
        if (disposed) return;
        sessionId.current = null;
        setSession({ kind: "error", message: e.message });
      });
    return () => {
      disposed = true;
      sessionId.current = null;
      void api.terminalClose(id);
    };
    // isVisible only gates the first connection; toggling tabs must not reconnect.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shouldConnect, engine, containerId, attempt]);

  useEffect(() => {
    if (isVisible && session.kind === "open") term.current?.focus();
  }, [isVisible, session.kind]);

  const reconnect = useCallback(() => setAttempt((n) => n + 1), []);
  const disconnect = useCallback(() => {
    if (sessionId.current) void api.terminalClose(sessionId.current);
  }, []);

  const closed = session.kind === "closed";
  const noShell = closed && session.code !== null && NO_SHELL.has(session.code);
  const status =
    !running
      ? "Not running"
      : session.kind === "connecting"
        ? "Connecting…"
        : session.kind === "open"
          ? "Connected"
          : session.kind === "closed"
            ? noShell
              ? "This image has no shell to open."
              : `Session ended${session.code !== null ? ` (exit code ${session.code})` : ""}`
            : session.kind === "error"
              ? `Couldn't connect: ${session.message}`
              : "Ready";

  return (
    <div className="logs terminal" data-session={session.kind}>
      <div className="logs-toolbar" ref={toolbar}>
        <span className="terminal-title">
          <span className="terminal-dot" data-tone={session.kind === "open" ? "ok" : session.kind === "connecting" ? "busy" : "idle"} aria-hidden="true" />
          Shell in <strong>{containerName}</strong>
        </span>
        <span className="toolbar-spacer" />
        <Button size="sm" variant="quiet" icon={Eraser} isDisabled={session.kind !== "open"} onPress={() => term.current?.clear()}>
          Clear
        </Button>
        {session.kind === "open" || session.kind === "connecting" ? (
          <Button size="sm" variant="quiet" icon={Unplug} onPress={disconnect}>
            Disconnect
          </Button>
        ) : (
          <Button size="sm" icon={Plug} isDisabled={!running} onPress={reconnect}>
            {session.kind === "idle" ? "Connect" : "Reconnect"}
          </Button>
        )}
      </div>
      <div className="logs-body">
        <div ref={host} className="terminal-host" aria-label={`Terminal for ${containerName}`} hidden={!running} />
        {!running && (
          <div className="terminal-empty">
            <EmptyState
              title="Start the container to open a shell"
              actions={
                onStart && (
                  <Button variant="primary" icon={PlayIcon} onPress={onStart}>
                    Start
                  </Button>
                )
              }
            >
              A shell runs inside the container itself, so it has to be running first.
            </EmptyState>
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
