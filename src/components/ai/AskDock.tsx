import { useQueryClient } from "@tanstack/react-query";
import { MessageSquarePlus, SendHorizontal, Sparkles, X } from "lucide-react";
import { memo, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent, type MutableRefObject } from "react";
import { Input, TextField } from "react-aria-components";
import { useLocation } from "react-router";
import { buildName, type AskContext, type AskSubject, type AssistInput } from "../../lib/ai";
import { closeAsk, useAsk } from "../../lib/ask";
import { askContext, contextLabel, followUpText, starterQuestions } from "../../lib/askContext";
import type { BuildRecord, Container, EngineKind } from "../../lib/api";
import { useActiveKind } from "../../lib/engine";
import { shortcutText } from "../../lib/platform";
import { Button, IconButton } from "../ui";
import { AssistPanel } from "./AssistPanel";

/**
 * Ask Quayside's dock: one conversation with the assistant beside the page, kept while you move
 * around. Each question goes with the page it was asked on and the object in view; the assistant
 * investigates with Quayside's tools and asks before changing anything, as in every assist.
 */

interface Conversation {
  key: number;
  question: string;
  input: AssistInput;
}

/** The page in view as Ask sends it, with names for IDs where Quayside already has them. */
function useAskContext(): AskContext {
  const engine = useActiveKind();
  const location = useLocation();
  const queryClient = useQueryClient();
  return useMemo(() => {
    const name = (kind: AskSubject["kind"], id: string) => {
      if (kind === "container") return queryClient.getQueryData<Container[]>([engine, "containers"])?.find((c) => c.id === id || c.id.startsWith(id) || c.name === id)?.name;
      if (kind === "build") {
        const record = queryClient.getQueryData<BuildRecord>(["builds", "one", id]);
        return record ? buildName(record) : undefined;
      }
      return undefined;
    };
    return askContext(location.pathname, location.search, name);
  }, [engine, location.pathname, location.search, queryClient]);
}

/** Says what the next question will be about; it follows the page on its own. */
function AskingAbout() {
  const context = useAskContext();
  return (
    <>
      <span className="ask-dock-about-label">Asking about</span> <span className="ask-dock-about-what">{contextLabel(context)}</span>
    </>
  );
}

/** The conversation, apart from the page, so moving between pages doesn't re-render it. */
const Docked = memo(function Docked({
  conversation,
  controller,
  decorate,
  onLost,
}: {
  conversation: Conversation;
  controller: MutableRefObject<((question: string) => boolean) | null>;
  decorate: (question: string) => string;
  onLost: (question: string) => void;
}) {
  return (
    <AssistPanel
      title="Ask Quayside"
      subject={conversation.question}
      input={conversation.input}
      onClose={closeAsk}
      hideHeader
      firstQuestion={conversation.question}
      controller={controller}
      decorateFollowUp={decorate}
      onConversationLost={onLost}
      followUpHint={<AskingAbout />}
    />
  );
});

function Start({ context, onAsk, inputId }: { context: AskContext; onAsk: (question: string) => void; inputId: string }) {
  const [draft, setDraft] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!draft.trim()) return;
    onAsk(draft);
    setDraft("");
  };
  return (
    <div className="ask-dock-start">
      <p className="ask-dock-lead">
        Ask about anything here: why something is slow, what's using space, why one container can't reach another. Quayside looks into it with its own tools, and asks before changing
        anything.
      </p>
      <ul className="ask-dock-starters" aria-label="Suggested questions">
        {starterQuestions(context).map((q) => (
          <li key={q}>
            <Button size="sm" variant="quiet" icon={Sparkles} className="ask-dock-starter" onPress={() => onAsk(q)}>
              {q}
            </Button>
          </li>
        ))}
      </ul>
      <form className="ask-dock-form" onSubmit={submit}>
        <p className="assist-follow-hint">
          <AskingAbout />
        </p>
        <TextField className="assist-follow-field" aria-label="Ask Quayside" value={draft} onChange={setDraft} maxLength={4000}>
          <Input id={inputId} className="input" placeholder="Ask a question…" autoComplete="off" />
        </TextField>
        <Button size="sm" type="submit" variant="primary" icon={SendHorizontal} isDisabled={!draft.trim()}>
          Ask
        </Button>
      </form>
    </div>
  );
}

/** The narrowest page worth keeping beside the dock, in rem; below it the dock lays over the page instead. */
const MIN_PAGE_REM = 30;
const DOCK_REM = 26;

/** Whether the dock should lay over the page: in a narrow window, or with large text, a column beside it would leave the page too little room. */
function useOverlay(dock: MutableRefObject<HTMLElement | null>) {
  const [overlay, setOverlay] = useState(false);
  useLayoutEffect(() => {
    const shell = dock.current?.parentElement;
    if (!shell) return;
    const measure = () => {
      const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
      const sidebar = shell.querySelector<HTMLElement>(":scope > .sidebar")?.offsetWidth ?? 0;
      setOverlay(shell.clientWidth - sidebar - DOCK_REM * rem < MIN_PAGE_REM * rem);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(shell);
    const sidebar = shell.querySelector(":scope > .sidebar");
    if (sidebar) observer.observe(sidebar);
    // Text size changes the root font size without resizing the shell.
    const scale = new MutationObserver(measure);
    scale.observe(document.documentElement, { attributes: true, attributeFilter: ["data-scale", "style"] });
    return () => {
      observer.disconnect();
      scale.disconnect();
    };
  }, [dock]);
  return overlay;
}

export function AskDock() {
  const { open, request } = useAsk();
  const engine: EngineKind = useActiveKind();
  const context = useAskContext();
  const [conversation, setConversation] = useState<Conversation | null>(null);
  const controller = useRef<((question: string) => boolean) | null>(null);
  const contextNow = useRef(context);
  contextNow.current = context;
  /** Where the last question was asked, so a follow-up from elsewhere says where it's from. */
  const askedFrom = useRef<AskContext | null>(null);
  const handled = useRef(0);
  const dock = useRef<HTMLElement>(null);
  const returnTo = useRef<HTMLElement | null>(null);
  const titleId = useId();
  const inputId = useId();
  const overlay = useOverlay(dock);

  const start = useCallback(
    (question: string) => {
      const asked = contextNow.current;
      askedFrom.current = asked;
      controller.current = null;
      setConversation({ key: Date.now(), question, input: { assist: "ask", engine, question, context: asked } });
    },
    [engine],
  );

  const decorate = useCallback((question: string) => {
    const text = followUpText(question, contextNow.current, askedFrom.current);
    askedFrom.current = contextNow.current;
    return text;
  }, []);

  const ask = useCallback(
    (question: string, fresh = false) => {
      const q = question.trim();
      if (!q) return;
      if (!fresh && controller.current?.(q)) return;
      start(q);
    },
    [start],
  );

  // Questions from the title bar, the command palette and the AI page arrive through the store.
  useEffect(() => {
    if (!request || request.id === handled.current) return;
    handled.current = request.id;
    ask(request.question, request.fresh);
  }, [request, ask]);

  // Opening moves focus into the dock's field; closing returns it to where it was.
  useEffect(() => {
    const el = dock.current;
    if (!el) return;
    if (open) {
      const active = document.activeElement;
      returnTo.current = active instanceof HTMLElement && !el.contains(active) ? active : null;
      const id = requestAnimationFrame(() => {
        const field = el.querySelector<HTMLInputElement>(".ask-dock-form input, .assist-follow input");
        (field ?? el).focus({ preventScroll: true });
      });
      return () => cancelAnimationFrame(id);
    }
    const active = document.activeElement;
    if (!active || active === document.body || el.contains(active)) (returnTo.current?.isConnected ? returnTo.current : document.getElementById("main"))?.focus({ preventScroll: true });
  }, [open]);

  const newConversation = () => {
    setConversation(null);
    askedFrom.current = null;
    controller.current = null;
    requestAnimationFrame(() => document.getElementById(inputId)?.focus());
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape" && !event.defaultPrevented) {
      event.preventDefault();
      closeAsk();
    }
  };

  return (
    <aside ref={dock} className="ask-dock" hidden={!open} data-overlay={overlay || undefined} aria-labelledby={titleId} tabIndex={-1} onKeyDown={onKeyDown}>
      <header className="ask-dock-head">
        <Sparkles size={16} aria-hidden="true" className="assist-icon" />
        <h2 className="ask-dock-title" id={titleId}>
          Ask Quayside
        </h2>
        <span className="ask-dock-tools">
          {conversation && <IconButton size="sm" icon={MessageSquarePlus} label="New conversation" tooltip="New Conversation" onPress={newConversation} />}
          <IconButton size="sm" icon={X} label="Close Ask Quayside" tooltip={`Close (${shortcutText("Ctrl+J")})`} onPress={closeAsk} />
        </span>
      </header>
      <div className="ask-dock-body">
        {conversation ? <Docked key={conversation.key} conversation={conversation} controller={controller} decorate={decorate} onLost={start} /> : <Start context={context} onAsk={ask} inputId={inputId} />}
      </div>
    </aside>
  );
}
