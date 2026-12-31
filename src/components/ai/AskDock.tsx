import { useQueryClient } from "@tanstack/react-query";
import { ChevronsLeftRight, ChevronsRightLeft, MessageSquarePlus, Maximize2, Minimize2, MoveHorizontal, RotateCcw, Sparkles, X } from "lucide-react";
import { memo, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type MutableRefObject, type PointerEvent } from "react";
import { useLocation } from "react-router";
import { type AskContext, type AskSubject, type AssistInput } from "../../lib/ai";
import { buildName } from "../../lib/aiAssist";
import { closeAsk, useAsk } from "../../lib/ask";
import { askContext, contextLabel, followUpText, starterQuestions } from "../../lib/askContext";
import { clampDockWidth, DOCK_DEFAULT_REM, DOCK_MIN_REM, DOCK_STEP_REM, saveDockLayout, savedDockLayout, type AskDockLayout } from "../../lib/askDock";
import type { BuildRecord, Container, EngineKind } from "../../lib/api";
import { useActiveKind } from "../../lib/engine";
import { T, useT } from "../../lib/i18n";
import { shortcutText } from "../../lib/platform";
import { ActionMenu, Button, IconButton } from "../ui";
import { AssistPanel } from "./AssistPanel";
import { Composer } from "./Composer";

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
  const t = useT();
  const engine = useActiveKind();
  const location = useLocation();
  const queryClient = useQueryClient();
  // t: the page's name is in the window's language.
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
  }, [engine, location.pathname, location.search, queryClient, t]);
}

/** Says what the next question will be about; it follows the page on its own. */
function AskingAbout() {
  const context = useAskContext();
  return (
    <T
      id="askDock.about"
      message="{{#label}}Asking about{{/label}} {{what}}"
      values={{
        label: (text) => <span className="ask-dock-about-label">{text}</span>,
        what: <span className="ask-dock-about-what">{contextLabel(context)}</span>,
      }}
    />
  );
}

/** The conversation, apart from the page, so moving between pages doesn't re-render it. */
const Docked = memo(function Docked({
  conversation,
  controller,
  decorate,
  onLost,
  composerSlot,
}: {
  conversation: Conversation;
  controller: MutableRefObject<((question: string) => boolean) | null>;
  decorate: (question: string) => string;
  onLost: (question: string) => void;
  composerSlot: HTMLElement | null;
}) {
  const t = useT();
  return (
    <AssistPanel
      title={t("askDock.title", "Ask Quayside")}
      subject={conversation.question}
      input={conversation.input}
      onClose={closeAsk}
      hideHeader
      firstQuestion={conversation.question}
      controller={controller}
      decorateFollowUp={decorate}
      onConversationLost={onLost}
      followUpHint={<AskingAbout />}
      composerSlot={composerSlot}
    />
  );
});

function Start({ context, onAsk }: { context: AskContext; onAsk: (question: string) => void }) {
  const t = useT();
  return (
    <div className="ask-dock-start">
      <p className="ask-dock-lead">
        {t(
          "askDock.start.lead",
          "Ask about anything here: why something is slow, what's using space, why one container can't reach another. Quayside looks into it with its own tools, and asks before changing anything.",
        )}
      </p>
      <ul className="ask-dock-starters" aria-label={t("askDock.start.suggestions", "Suggested questions")}>
        {starterQuestions(context).map((q) => (
          <li key={q}>
            <Button size="sm" variant="quiet" icon={Sparkles} className="ask-dock-starter" onPress={() => onAsk(q)}>
              {q}
            </Button>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** The narrowest page worth keeping beside the dock, in rem; below it the dock lays over the page instead. */
const MIN_PAGE_REM = 30;

const rootRem = () => parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;

interface Room {
  /** A column beside the page would leave it too little room (narrow window, large text), so the dock lays over it. */
  overlay: boolean;
  /** The widest the dock can be, in rem: up to the page's minimum beside it, or the whole window over it. */
  max: number;
}

function useRoom(dock: MutableRefObject<HTMLElement | null>): Room {
  const [room, setRoom] = useState<Room>({ overlay: false, max: Infinity });
  useLayoutEffect(() => {
    const shell = dock.current?.parentElement;
    if (!shell) return;
    const measure = () => {
      const rem = rootRem();
      const sidebar = shell.querySelector<HTMLElement>(":scope > .sidebar")?.offsetWidth ?? 0;
      const beside = (shell.clientWidth - sidebar) / rem - MIN_PAGE_REM;
      const overlay = beside < DOCK_DEFAULT_REM;
      const max = overlay ? shell.clientWidth / rem : beside;
      setRoom((r) => (r.overlay === overlay && r.max === max ? r : { overlay, max }));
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
  return room;
}

/** The dock's leading edge: drag it, or focus it and use the arrow keys, to change the dock's width. Double-click puts it back. */
function ResizeEdge({ width, max, onResize, onCommit }: { width: number; max: number; onResize: (rem: number) => void; onCommit: (rem: number) => void }) {
  const t = useT();
  const drag = useRef<{ x: number; width: number; rem: number; last: number } | null>(null);
  const [dragging, setDragging] = useState(false);
  const clamp = (rem: number) => clampDockWidth(rem, max);

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, width, rem: rootRem(), last: width };
    setDragging(true);
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    d.last = clamp(d.width + (d.x - e.clientX) / d.rem);
    onResize(d.last);
  };
  const onPointerEnd = () => {
    const d = drag.current;
    if (!d) return;
    drag.current = null;
    setDragging(false);
    onCommit(d.last);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.shiftKey ? DOCK_STEP_REM : 1;
    const next = { ArrowLeft: width + step, ArrowRight: width - step, Home: DOCK_MIN_REM, End: max }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    onCommit(clamp(next));
  };

  return (
    <div
      className="ask-dock-resize"
      role="separator"
      aria-orientation="vertical"
      aria-label={t("askDock.resize.label", "Resize Ask Quayside")}
      aria-valuemin={DOCK_MIN_REM}
      aria-valuemax={Math.max(DOCK_MIN_REM, Math.floor(max))}
      aria-valuenow={Math.round(width)}
      aria-valuetext={t("askDock.resize.value", { one: "{{count}} pixel wide", other: "{{count}} pixels wide" }, { count: Math.round(width * rootRem()) })}
      tabIndex={0}
      data-resizing={dragging || undefined}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onKeyDown={onKeyDown}
      onDoubleClick={() => onCommit(clamp(DOCK_DEFAULT_REM))}
    />
  );
}

export function AskDock() {
  const t = useT();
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
  const room = useRoom(dock);
  const [layout, setLayout] = useState(savedDockLayout);
  const width = clampDockWidth(layout.width, room.max);
  const commitLayout = useCallback((next: Partial<AskDockLayout>) => {
    setLayout((l) => {
      const updated = { ...l, ...next };
      saveDockLayout(updated);
      return updated;
    });
  }, []);
  const [composerSlot, setComposerSlot] = useState<HTMLElement | null>(null);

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
        // Someone who already pressed one of the dock's buttons keeps their place.
        if (el.contains(document.activeElement)) return;
        const field = el.querySelector<HTMLTextAreaElement>(".ask-composer textarea");
        (field ?? el).focus({ preventScroll: true });
      });
      return () => cancelAnimationFrame(id);
    }
    const active = document.activeElement;
    if (!active || active === document.body || el.contains(active)) (returnTo.current?.isConnected ? returnTo.current : document.getElementById("main"))?.focus({ preventScroll: true });
  }, [open]);

  // Full screen covers the sidebar and the page, so they leave the tab order until it's restored or closed.
  const full = open && layout.full;
  useEffect(() => {
    const shell = dock.current?.parentElement;
    if (!full || !shell) return;
    const covered = Array.from(shell.querySelectorAll<HTMLElement>(":scope > .sidebar, :scope > .main"));
    covered.forEach((el) => (el.inert = true));
    return () => covered.forEach((el) => (el.inert = false));
  }, [full]);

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
    <aside
      ref={dock}
      className="ask-dock"
      hidden={!open}
      data-overlay={room.overlay || undefined}
      data-full={layout.full || undefined}
      style={{ "--ask-dock-w": `${width}rem` } as CSSProperties}
      aria-labelledby={titleId}
      tabIndex={-1}
      onKeyDown={onKeyDown}
    >
      {!layout.full && <ResizeEdge width={width} max={room.max} onResize={(w) => setLayout((l) => ({ ...l, width: w }))} onCommit={(w) => commitLayout({ width: w })} />}
      <header className="ask-dock-head">
        <Sparkles size={16} aria-hidden="true" className="assist-icon" />
        <h2 className="ask-dock-title" id={titleId}>
          {t("askDock.title", "Ask Quayside")}
        </h2>
        <span className="ask-dock-tools">
          {conversation && (
            <IconButton
              size="sm"
              icon={MessageSquarePlus}
              label={t("askDock.newConversation.label", "New conversation")}
              tooltip={t("askDock.newConversation.tooltip", "New Conversation")}
              onPress={newConversation}
            />
          )}
          {!layout.full && (
            // The width with a click instead of a drag on the edge (WCAG 2.5.7).
            <ActionMenu
              label={t("askDock.width.label", "Dock width")}
              actions={[
                { id: "wider", label: t("askDock.width.wider", "Wider"), icon: ChevronsLeftRight, disabled: width >= room.max },
                { id: "narrower", label: t("askDock.width.narrower", "Narrower"), icon: ChevronsRightLeft, disabled: width <= DOCK_MIN_REM },
                { id: "default", label: t("askDock.width.default", "Default Width"), icon: RotateCcw, separatorBefore: true, disabled: width === clampDockWidth(DOCK_DEFAULT_REM, room.max) },
              ]}
              onAction={(id) =>
                commitLayout({ width: clampDockWidth(id === "default" ? DOCK_DEFAULT_REM : width + (id === "wider" ? DOCK_STEP_REM : -DOCK_STEP_REM), room.max) })
              }
              trigger={<IconButton size="sm" icon={MoveHorizontal} label={t("askDock.width.label", "Dock width")} tooltip={t("askDock.width.tooltip", "Width")} />}
            />
          )}
          {/* One button that turns into its opposite, so focus stays on it. */}
          <IconButton
            size="sm"
            icon={layout.full ? Minimize2 : Maximize2}
            label={layout.full ? t("askDock.exitFullScreen.label", "Exit full screen") : t("askDock.fullScreen.label", "Full screen")}
            tooltip={layout.full ? t("askDock.exitFullScreen.tooltip", "Exit Full Screen") : t("askDock.fullScreen.tooltip", "Full Screen")}
            onPress={() => commitLayout({ full: !layout.full })}
          />
          <IconButton
            size="sm"
            icon={X}
            label={t("askDock.close.label", "Close Ask Quayside")}
            tooltip={t("askDock.close.tooltip", "Close ({{key}})", { key: shortcutText("Ctrl+J") })}
            onPress={closeAsk}
          />
        </span>
      </header>
      <div className="ask-dock-body">
        {conversation ? <Docked key={conversation.key} conversation={conversation} controller={controller} decorate={decorate} onLost={start} composerSlot={composerSlot} /> : <Start context={context} onAsk={ask} />}
      </div>
      <footer className="ask-dock-composer" ref={setComposerSlot}>
        {!conversation && (
          <Composer
            label={t("askDock.title", "Ask Quayside")}
            placeholder={t("askDock.composer.placeholder", "Ask a question…")}
            hint={<AskingAbout />}
            inputId={inputId}
            onSubmit={(q) => ask(q)}
          />
        )}
      </footer>
    </aside>
  );
}
