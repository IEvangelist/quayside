import { Bot, ShieldExclamationPoint } from "lucide-react";
import { lazy, Suspense, useEffect, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { api, engineNames, type McpDecision, type McpPrompt, type McpPromptServer } from "../lib/api";
import { T, useT } from "../lib/i18n";
import { timeLimitsApi, type TimeLimit } from "../lib/timeLimits";
import { TimeLimitWarning } from "./TimeLimit";
import { Button, DialogBody } from "./ui";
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
 * The request at the front of the queue McpConfirm keeps: who's asking, exactly what will happen,
 * and Allow or Deny. Deny has focus and Escape denies; destructive actions, and those that reach
 * this computer past the containers, never offer "Allow for This Session". McpConfirm loads this
 * after startup, so the first paint carries only its listener.
 */
export function McpConfirmDialog({
  queue,
  onDone,
  onMoreTime,
}: {
  queue: (McpPrompt & TimeLimit)[];
  onDone: (id: number) => void;
  /** More Time moved `id`'s deadline to `next`; McpConfirm keeps the queue and its deadlines. */
  onMoreTime: (id: number, next: TimeLimit) => void;
}) {
  const t = useT();
  const [armed, setArmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const current = queue[0];
  const reaching = !!current?.host?.length;

  const id = current?.id;
  useEffect(() => {
    if (id === undefined) return;
    setArmed(false);
    const arm = window.setTimeout(() => setArmed(true), ARMING_MS);
    return () => window.clearTimeout(arm);
  }, [id]);

  const moreTime = async () => {
    const asked = current!.id;
    const next = await timeLimitsApi.mcp(asked);
    onMoreTime(asked, next);
    return next;
  };

  const answer = async (decision: McpDecision) => {
    if (!current || busy) return;
    setBusy(true);
    try {
      await api.mcpRespond(current.id, decision);
    } catch {
      // Already answered, withdrawn or expired: the agent has its answer either way.
    } finally {
      setBusy(false);
      onDone(current.id);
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
              <DialogBody>
                <p className="mcp-confirm-who">
                  <Bot size={16} aria-hidden="true" />
                  <span>
                    <T id="mcp.confirm.who" message="{{client}} is asking through Quayside's MCP server." values={{ client: <strong>{current.client}</strong> }} />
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
                    ? t("mcp.confirm.note.destructive", "Quayside asks every time an agent wants to delete or overwrite something.")
                    : reaching
                      ? t("mcp.confirm.note.reaching", "Quayside asks every time an agent wants to reach this computer past its containers.")
                      : t("mcp.confirm.note.session", "Allow for This Session lets {{client}} do this again without asking until it disconnects.", { client: current.client })}{" "}
                  {t("mcp.confirm.note.expiry", "Unanswered requests are denied after 2 minutes.")}{" "}
                  {current.server ? (
                    t("mcp.confirm.note.server", "Set {{tool}} to Allow or Off on the server's page to stop being asked.", { tool: current.tool })
                  ) : (
                    t("mcp.confirm.note.engine", "Engine: {{engine}}.", { engine: engineNames[current.engine] })
                  )}
                </p>
                {queue.length > 1 && (
                  <p className="mcp-confirm-note">{t("mcp.confirm.waiting", { one: "{{count}} more waiting after this one.", other: "{{count}} more waiting after this one." }, { count: queue.length - 1 })}</p>
                )}
              </DialogBody>
              <TimeLimitWarning limit={current} onMoreTime={moreTime} />
              <div className="dialog-actions">
                <Button autoFocus isDisabled={busy} onPress={() => void answer("deny")}>
                  {t("mcp.confirm.deny", "Deny")}
                </Button>
                {!current.destructive && !reaching && (
                  <Button isDisabled={!armed || busy} onPress={() => void answer("allowSession")}>
                    {t("mcp.confirm.allowSession", "Allow for This Session")}
                  </Button>
                )}
                <Button variant={current.destructive && !current.diff?.length && !current.files?.length ? "danger" : "primary"} isDisabled={!armed || busy} onPress={() => void answer("allow")}>
                  {t("mcp.confirm.allow", "Allow")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
