import { FitAddon } from "@xterm/addon-fit";
import { Terminal as XTerm } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { api, type ExplorerKind, type ExploreTarget } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { focusIsStill } from "../lib/focus";
import { useT } from "../lib/i18n";
import { ProgressBar } from "./LayerBrowser";
import { terminalType, themeFrom } from "./Terminal";
import { Button, IconButton } from "./ui";

// i18n-ignore: product names.
export const EXPLORER_NAME: Record<ExplorerKind, string> = { dive: "Dive", dredge: "Dredge" };

type State = { kind: "preparing" } | { kind: "starting" } | { kind: "open" } | { kind: "closed"; code: number | null } | { kind: "error"; message: string };

/** Dive or Dredge running in Quayside's own terminal, over the page, until it quits or is closed. */
export default function ExplorerTerminal({ explorer, target, onClose }: { explorer: ExplorerKind; target: ExploreTarget; onClose: () => void }) {
  const t = useT();
  const engine = useActiveKind();
  const { notify } = useActivity();
  const name = EXPLORER_NAME[explorer];
  const host = useRef<HTMLDivElement>(null);
  const actions = useRef<HTMLDivElement>(null);
  const term = useRef<XTerm | null>(null);
  const fit = useRef<FitAddon | null>(null);
  const session = useRef<string | null>(null);
  const job = useRef<string | null>(null);
  // Dive reads a local image from an archive the engine saves first.
  const [state, setState] = useState<State>(explorer === "dive" ? { kind: "preparing" } : { kind: "starting" });

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const xterm = new XTerm({ fontFamily: getComputedStyle(el).getPropertyValue("--font-mono"), ...terminalType(el), scrollback: 1000, theme: themeFrom(el) });
    const f = new FitAddon();
    xterm.loadAddon(f);
    xterm.open(el);
    // Escape belongs to the tool; F6 is the way out to the dialog's buttons.
    xterm.attachCustomKeyEventHandler((e) => {
      if (e.type === "keydown" && e.key === "F6") {
        actions.current?.querySelector<HTMLElement>("button:not([disabled])")?.focus();
        return false;
      }
      return true;
    });
    const input = xterm.onData((data) => {
      if (session.current) void api.terminalWrite(session.current, data).catch(() => undefined);
    });
    term.current = xterm;
    fit.current = f;
    f.fit();

    const sessionId = crypto.randomUUID();
    const jobId = crypto.randomUUID();
    job.current = jobId;
    let disposed = false;
    // The dialog has focus by now; once the tool opens, focus moves into it unless the person has moved it meanwhile.
    const askedFrom = document.activeElement;
    api
      .explorerOpen(engine, explorer, target, jobId, sessionId, xterm.cols, xterm.rows, (event) => {
        if (disposed) return;
        if (event.kind === "data") {
          xterm.write(event.data);
          setState((s) => (s.kind === "starting" || s.kind === "preparing" ? { kind: "open" } : s));
        } else if (event.kind === "exit") {
          session.current = null;
          setState({ kind: "closed", code: event.code });
        }
      })
      .then((opened) => {
        job.current = null;
        if (disposed) return;
        if (opened.external) {
          notify(
            {
              tone: "ok",
              title: t("explorerTerminal.external.title", "Opened {{reference}} in {{name}}", { reference: target.reference, name }),
              description: t("explorerTerminal.external.description", "It's running in Windows Terminal."),
            },
            "success",
          );
          onClose();
          return;
        }
        session.current = sessionId;
        setState((s) => (s.kind === "preparing" ? { kind: "starting" } : s));
        f.fit();
        void api.terminalResize(sessionId, xterm.cols, xterm.rows).catch(() => undefined);
        if (focusIsStill({ from: askedFrom, within: [el] })) xterm.focus();
      })
      .catch((e: { message: string; code?: string }) => {
        job.current = null;
        if (disposed) return;
        if (e.code === "cancelled") onClose();
        else setState({ kind: "error", message: e.message });
      });

    const ro = new ResizeObserver(() => {
      if (el.clientWidth === 0 || el.clientHeight === 0) return;
      f.fit();
      if (session.current) void api.terminalResize(session.current, xterm.cols, xterm.rows).catch(() => undefined);
    });
    ro.observe(el);
    return () => {
      disposed = true;
      ro.disconnect();
      input.dispose();
      if (job.current) void api.cancelJob(job.current);
      // Closing ends the tool; its saved archive is removed when it exits.
      void api.terminalClose(sessionId);
      xterm.dispose();
      term.current = null;
    };
    // The dialog is opened once per tool and image.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const status =
    state.kind === "preparing"
      ? t("explorerTerminal.status.preparing", "Saving {{reference}} for {{name}}…", { reference: target.reference, name })
      : state.kind === "starting"
        ? t("explorerTerminal.status.starting", "Starting {{name}}…", { name })
        : state.kind === "open"
          ? t("explorerTerminal.status.open", "{{name}} is running. Quit it the way you usually do, or close this window.", { name })
          : state.kind === "closed"
            ? state.code
              ? t("explorerTerminal.status.exited", "{{name}} closed (exit code {{code}})", { name, code: String(state.code) })
              : t("explorerTerminal.status.closed", "{{name}} closed", { name })
            : t("explorerTerminal.status.failed", "Couldn't open {{name}}: {{message}}", { name, message: state.message });

  return (
    <ModalOverlay className="modal-overlay" isOpen isDismissable={false} isKeyboardDismissDisabled onOpenChange={(open) => !open && onClose()}>
      <Modal className="modal modal-full explorer-modal">
        <Dialog className="explorer-dialog" aria-label={t("explorerTerminal.label", "{{name}}: {{reference}}", { name, reference: target.reference })}>
          <header className="explorer-head">
            <span className="terminal-dot" data-tone={state.kind === "open" ? "ok" : state.kind === "preparing" || state.kind === "starting" ? "busy" : "idle"} aria-hidden="true" />
            <Heading slot="title" className="explorer-title">
              {name} <span className="mono subtle">{target.reference}</span>
            </Heading>
            <span className="toolbar-spacer" />
            <div ref={actions} className="explorer-actions">
              {state.kind === "preparing" && (
                <Button size="sm" onPress={() => job.current && void api.cancelJob(job.current)}>
                  {t("explorerTerminal.cancel", "Cancel")}
                </Button>
              )}
              <IconButton icon={X} label={t("explorerTerminal.close.label", "Close {{name}}", { name })} tooltip={t("explorerTerminal.close.tooltip", "Close (ends it)")} onPress={onClose} />
            </div>
          </header>
          <div className="explorer-body">
            <div ref={host} className="terminal-host explorer-host" aria-label={t("explorerTerminal.terminal", "{{name}} terminal", { name })} />
            {state.kind === "preparing" && (
              <div className="explorer-preparing">
                <ProgressBar progress={null} />
              </div>
            )}
          </div>
          <footer className="explorer-foot" role="status">
            <span>{status}</span>
            <span className="toolbar-spacer" />
            <span className="terminal-hint">{t("explorerTerminal.leave", "{{key}} to leave the terminal", { key: "F6" })}</span>
          </footer>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
