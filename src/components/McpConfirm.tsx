import { listen } from "@tauri-apps/api/event";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { Bot, ShieldExclamationPoint } from "lucide-react";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { api, engineNames, type McpDecision, type McpPrompt, type McpPromptServer } from "../lib/api";
import { bindListener } from "../lib/listen";
import { mcpPromptNotice } from "../lib/mcp";
import { T, useT } from "../lib/i18n";
import { usePreferences } from "../lib/preferences";
import { Button } from "./ui";

/** Only file edits show a diff, so it loads when one does. */
const DiffView = lazy(() => import("./ai/DiffView").then((m) => ({ default: m.DiffView })));
const FileDiffs = lazy(() => import("./ai/DiffView").then((m) => ({ default: m.FileDiffs })));

/** Allow stays off this long after a request appears, so a click or key meant for something else can't answer it. */
const ARMING_MS = 800;

/** Each setting in an agent's request that reaches this computer past its containers. */
export function HostAccess({ items }: { items: string[] }) {
  const t = useT();
  const label = t("mcp.confirm.host.label", "Reaches this computer");
  return (
    <div className="mcp-host" role="group" aria-label={label}>
      <p className="mcp-host-title">
        <ShieldExclamationPoint size={14} aria-hidden="true" />
        <span>{label}</span>
      </p>
      <ul className="mcp-host-list">
        {items.map((item) => (
          <li key={item}>{item}</li>
        ))}
      </ul>
    </div>
  );
}

/** A gateway tool's request: whose tool it is, where it runs, and exactly what it will be sent. */
function McpConfirmServer({ server, tool }: { server: McpPromptServer; tool: string }) {
  const t = useT();
  return (
    <div className="mcp-confirm-server">
      <p className="mcp-confirm-server-who">
        {server.local ? (
          <span className="labs-chip stencil">{t("mcp.confirm.server.sandbox", "Sandbox")}</span>
        ) : (
          <span className="labs-chip stencil remote-chip">{t("mcp.confirm.server.remote", "Remote")}</span>
        )}
        <span>
          <T
            id="mcp.confirm.server.who"
            message="{{tool}} from {{server}}, published by {{publisher}}"
            values={{
              tool: (
                <span className="mono" translate="no">
                  {tool}
                </span>
              ),
              server: server.title,
              publisher: <span translate="no">{server.publisher}</span>,
            }}
          />
        </span>
      </p>
      <pre className="mcp-confirm-args mono" aria-label={t("mcp.confirm.server.arguments", "Arguments it will be sent")} tabIndex={0}>
        {server.arguments}
      </pre>
    </div>
  );
}

/**
 * Asks before an agent changes anything through Quayside's MCP server: who's asking, exactly what
 * will happen, and Allow or Deny. Deny has focus and Escape denies; destructive actions, and those
 * that reach this computer past the containers, never offer "Allow for This Session". Mounted once
 * for the whole app.
 */
export function McpConfirm() {
  const t = useT();
  const { preferences } = usePreferences();
  const notifyRef = useRef(preferences.desktopNotifications);
  notifyRef.current = preferences.desktopNotifications;
  const [queue, setQueue] = useState<McpPrompt[]>([]);
  const [armed, setArmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const current = queue[0];
  const reaching = !!current?.host?.length;

  useEffect(() => {
    const add = (prompt: McpPrompt) => setQueue((q) => (q.some((p) => p.id === prompt.id) ? q : [...q, prompt]));
    const remove = (id: number) => setQueue((q) => q.filter((p) => p.id !== id));
    void api.mcpPrompts().then((list) => list.forEach(add), () => undefined);
    const offs = [
      bindListener(
        listen<McpPrompt>("mcp://confirm", ({ payload }) => {
          add(payload);
          // The window may be behind the editor that asked; the decision itself stays in this window.
          if (notifyRef.current && !document.hasFocus()) {
            void (async () => {
              let granted = await isPermissionGranted();
              if (!granted) granted = (await requestPermission()) === "granted";
              if (granted) sendNotification(mcpPromptNotice(payload));
            })();
          }
        }),
        "mcp://confirm",
      ),
      bindListener(
        listen<number>("mcp://confirm-closed", ({ payload }) => remove(payload)),
        "mcp://confirm-closed",
      ),
    ];
    return () => offs.forEach((off) => off());
  }, []);

  const id = current?.id;
  useEffect(() => {
    if (id === undefined) return;
    setArmed(false);
    const arm = window.setTimeout(() => setArmed(true), ARMING_MS);
    // Past the deadline the agent has already been told no; the prompt goes away on its own.
    const expire = window.setTimeout(() => setQueue((q) => q.filter((p) => p.id !== id)), Math.max(0, (current?.expiresMs ?? 0) - Date.now()));
    return () => {
      window.clearTimeout(arm);
      window.clearTimeout(expire);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);

  const answer = async (decision: McpDecision) => {
    if (!current || busy) return;
    setBusy(true);
    try {
      await api.mcpRespond(current.id, decision);
    } catch {
      // Already answered, withdrawn or expired: the agent has its answer either way.
    } finally {
      setBusy(false);
      setQueue((q) => q.filter((p) => p.id !== current.id));
    }
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen={!!current} onOpenChange={(open) => !open && void answer("deny")}>
      <Modal className="modal">
        <Dialog key={current?.id} className="dialog mcp-confirm" role="alertdialog" aria-describedby={current ? `mcp-confirm-detail-${current.id}` : undefined}>
          {current && (
            <>
              <Heading slot="title" className="dialog-title">
                {current.title}
              </Heading>
              <div className="dialog-body">
                <p className="mcp-confirm-who">
                  <Bot size={16} aria-hidden="true" />
                  <span>
                    <strong>{current.client}</strong> is asking through Quayside's MCP server.
                  </span>
                </p>
                <p id={`mcp-confirm-detail-${current.id}`}>{current.detail}</p>
                {current.server && <McpConfirmServer server={current.server} tool={current.tool} />}
                {current.diff && current.diff.length > 0 && (
                  <Suspense fallback={null}>
                    <DiffView file={current.title.replace(/^(?:Change|Create|Delete|Undo the change to) (.*)\?$/, "$1")} diff={current.diff} />
                  </Suspense>
                )}
                {current.files && current.files.length > 0 && (
                  <Suspense fallback={null}>
                    <FileDiffs files={current.files} />
                  </Suspense>
                )}
                {reaching && <HostAccess items={current.host!} />}
                <p className="mcp-confirm-note">
                  {current.destructive
                    ? "Quayside asks every time an agent wants to delete or overwrite something."
                    : reaching
                      ? t("mcp.confirm.note.reaching", "Quayside asks every time an agent wants to reach this computer past its containers.")
                      : `Allow for This Session lets ${current.client} do this again without asking until it disconnects.`}{" "}
                  Unanswered requests are denied after 2 minutes.{" "}
                  {current.server ? (
                    t("mcp.confirm.note.server", "Set {{tool}} to Allow or Off on the server's page to stop being asked.", { tool: current.tool })
                  ) : (
                    t("mcp.confirm.note.engine", "Engine: {{engine}}.", { engine: engineNames[current.engine] })
                  )}
                </p>
                {queue.length > 1 && <p className="mcp-confirm-note">{queue.length - 1} more waiting after this one.</p>}
              </div>
              <div className="dialog-actions">
                <Button autoFocus isDisabled={busy} onPress={() => void answer("deny")}>
                  Deny
                </Button>
                {!current.destructive && !reaching && (
                  <Button isDisabled={!armed || busy} onPress={() => void answer("allowSession")}>
                    Allow for This Session
                  </Button>
                )}
                <Button variant={current.destructive && !current.diff?.length && !current.files?.length ? "danger" : "primary"} isDisabled={!armed || busy} onPress={() => void answer("allow")}>
                  Allow
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
