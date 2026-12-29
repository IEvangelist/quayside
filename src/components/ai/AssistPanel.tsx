import { useQueryClient } from "@tanstack/react-query";
import { Ban, Check, ChevronRight, CircleAlert, CircleCheck, CircleX, Copy, Hand, LoaderCircle, RotateCw, Sparkles, Square, TimerOff, Wand2, X, type LucideIcon } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useId, useLayoutEffect, useReducer, useRef, useState, type MutableRefObject, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Link } from "react-aria-components";
import { api, type EngineErrorPayload } from "../../lib/api";
import { useActivity } from "../../lib/activity";
import { aiApi, visibleAnswer, type AgentStep, type AssistAnswer, type AssistEvent, type AssistInput, type AssistPreview, type FixProposal } from "../../lib/ai";
import type { Refinement } from "../../lib/containerize";
import { recordExplanation } from "../../lib/aiHistory";
import { answerOwner, assistReducer, canFollowUp, initialSession, lastTurn, sentSummary, splitOffer, transcript, usageLine, type Approval, type TimelineItem, type Turn } from "../../lib/assistSession";
import { formatCount, pluralize } from "../../lib/format";
import { useUi } from "../../lib/ui";
import { HostAccess } from "../McpConfirm";
import { Button, IconButton } from "../ui";
import { Composer } from "./Composer";
import { DiffView, FileDiffs } from "./DiffView";
import { FILE_EDITS_KEY } from "./FileChanges";
import { HandOff } from "./HandOff";

const MarkdownView = lazy(() => import("../FilePreview").then((m) => ({ default: m.MarkdownView })));

/** Approve stays off this long after a card appears, so a click or key meant for something else can't answer it. */
const ARMING_MS = 800;

/** Images in an answer would be fetched from wherever the model points; show their text instead. */
function withoutImages(markdown: string) {
  return markdown.replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/<img\b[^>]*>/gi, "");
}

const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

/** The facts and instructions Quayside started the conversation with, as the first step of the first turn. */
function FactsStep({ preview, turns }: { preview: AssistPreview; turns: Turn[] }) {
  return (
    <li className="assist-step" data-status="done">
      <details className="assist-step-details">
        <summary className="assist-step-head">
          <ChevronRight size={14} aria-hidden="true" className="assist-step-chevron" />
          <CircleCheck size={14} aria-hidden="true" className="assist-step-icon" />
          <span className="assist-step-title">Started from what Quayside found</span>
          {preview.redactions > 0 && <span className="assist-step-aside">{pluralize(preview.redactions, "secret")} hidden</span>}
        </summary>
        <div className="assist-step-body">
          <p className="assist-step-tool">{sentSummary(preview, turns)}</p>
          <pre className="assist-text mono" translate="no" aria-label="Facts from Quayside">
            {preview.prompt}
          </pre>
          <details className="assist-part">
            <summary>Instructions</summary>
            <pre className="assist-text mono" translate="no">
              {preview.system}
            </pre>
          </details>
        </div>
      </details>
    </li>
  );
}

const STEP_ICON: Record<AgentStep["status"] | "waiting", { icon: LucideIcon; word: string; spin?: boolean }> = {
  running: { icon: LoaderCircle, word: "working", spin: true },
  waiting: { icon: Hand, word: "waiting for you" },
  done: { icon: CircleCheck, word: "done" },
  failed: { icon: CircleX, word: "didn't work" },
  denied: { icon: Ban, word: "you declined" },
  unanswered: { icon: TimerOff, word: "not answered" },
};

function StepRow({ step, waiting }: { step: AgentStep; waiting: boolean }) {
  const state = waiting && step.status === "running" ? "waiting" : step.status;
  const spec = STEP_ICON[state];
  const Icon = spec.icon;
  const head = (
    <>
      <Icon size={14} aria-hidden="true" className={spec.spin ? "assist-step-icon lamp-spin" : "assist-step-icon"} />
      <span className="assist-step-title">{step.title}</span>
      <span className="visually-hidden">, {spec.word}</span>
    </>
  );
  return (
    <li className="assist-step" data-status={state} data-effect={step.effect}>
      {step.evidence ? (
        <details className="assist-step-details">
          <summary className="assist-step-head">
            <ChevronRight size={14} aria-hidden="true" className="assist-step-chevron" />
            {head}
          </summary>
          <div className="assist-step-body">
            <p className="assist-step-tool mono" translate="no">
              {step.tool}
            </p>
            <pre className="assist-text mono" translate="no" aria-label={`What ${step.title.toLowerCase()} returned`}>
              {step.evidence}
            </pre>
          </div>
        </details>
      ) : (
        <span className="assist-step-head">
          <span className="assist-step-chevron" aria-hidden="true" />
          {head}
        </span>
      )}
    </li>
  );
}

/** Asks before the assistant changes anything: exactly what will happen, then Approve or Deny. */
function ApprovalCard({ approval, onDecide }: { approval: Approval; onDecide: (approval: Approval, approve: boolean) => void }) {
  const titleId = useId();
  const ref = useRef<HTMLDivElement>(null);
  const [armed, setArmed] = useState(false);
  const { prompt } = approval;
  // An edit shows exactly what it changes, so it reads as a normal change, not a deletion.
  const danger = prompt.destructive && !prompt.diff?.length && !prompt.files?.length;
  useEffect(() => {
    // The assistant is waiting on this, so it takes focus; Deny comes first in tab order.
    ref.current?.focus();
    const arm = window.setTimeout(() => setArmed(true), ARMING_MS);
    return () => window.clearTimeout(arm);
  }, []);
  return (
    <div ref={ref} className="assist-approval" role="group" aria-labelledby={titleId} aria-describedby={`${titleId}-detail`} tabIndex={-1} data-destructive={danger || undefined}>
      <p className="assist-approval-title" id={titleId}>
        {prompt.title}
      </p>
      <p className="assist-approval-detail" id={`${titleId}-detail`}>
        {prompt.detail}
      </p>
      {prompt.diff && prompt.diff.length > 0 && <DiffView file={prompt.title.replace(/^(?:Change|Create|Delete|Undo the change to) (.*)\?$/, "$1")} diff={prompt.diff} />}
      {prompt.files && prompt.files.length > 0 && <FileDiffs files={prompt.files} />}
      {prompt.host && prompt.host.length > 0 && <HostAccess items={prompt.host} />}
      <p className="assist-disclaimer">Nothing changes unless you approve. Left unanswered for 2 minutes, it counts as no.</p>
      <div className="assist-actions">
        <Button size="sm" isDisabled={approval.deciding} onPress={() => onDecide(approval, false)}>
          Deny
        </Button>
        <Button size="sm" variant={danger ? "danger" : "primary"} isDisabled={!armed || approval.deciding} onPress={() => onDecide(approval, true)}>
          Approve
        </Button>
      </div>
    </div>
  );
}

/** What the assistant did this turn, in order, with each approval card under the step asking. */
function Timeline({ turn, facts, onDecide }: { turn: Turn; facts?: ReactNode; onDecide: (approval: Approval, approve: boolean) => void }) {
  if (!facts && turn.timeline.length === 0 && turn.approvals.length === 0) return null;
  const steps = new Set(turn.timeline.flatMap((i) => (i.kind === "step" ? [i.step.id] : [])));
  const loose = turn.approvals.filter((a) => !steps.has(a.step));
  const card = (a: Approval) => (
    <li key={`a${a.prompt.id}`} className="assist-step-card">
      <ApprovalCard approval={a} onDecide={onDecide} />
    </li>
  );
  const row = (item: TimelineItem, i: number) => {
    if (item.kind === "note") {
      return (
        <li key={`n${i}`} className="assist-step-note">
          {item.text}
        </li>
      );
    }
    if (item.kind === "limit") {
      return (
        <li key={`l${i}`} className="assist-step-note" data-tone="warn">
          <CircleAlert size={14} aria-hidden="true" /> {item.text}
        </li>
      );
    }
    const asking = turn.approvals.filter((a) => a.step === item.step.id);
    return [<StepRow key={`s${item.step.id}`} step={item.step} waiting={asking.length > 0} />, ...asking.map(card)];
  };
  return (
    <ol className="assist-steps" aria-label="What the assistant did">
      {facts}
      {turn.timeline.map(row)}
      {loose.map(card)}
    </ol>
  );
}

/** The assistant's closing offer, asked as a question: Do It sends the go-ahead; each change still asks first. */
function OfferCard({ offer, onAccept, onDecline }: { offer: string; onAccept: () => void; onDecline: () => void }) {
  const id = useId();
  return (
    <div className="assist-offer" role="group" aria-labelledby={id}>
      <Wand2 size={16} aria-hidden="true" className="assist-offer-icon" />
      <div className="assist-offer-text">
        <p className="assist-offer-title" id={id}>
          Want Quayside to do this? {offer}.
        </p>
        <p className="assist-disclaimer">Each change shows exactly what happens and waits for you to approve it.</p>
      </div>
      <div className="assist-actions">
        <Button size="sm" variant="quiet" onPress={onDecline}>
          No Thanks
        </Button>
        <Button size="sm" variant="primary" onPress={onAccept}>
          Do It
        </Button>
      </div>
    </div>
  );
}

function TurnView({
  turn,
  assist,
  facts,
  offerable,
  onDecide,
  onRetry,
  onStop,
  onCopy,
  onOffer,
}: {
  turn: Turn;
  assist: AssistInput["assist"];
  facts?: ReactNode;
  /** The latest turn, with the conversation open: its offer can be answered. */
  offerable: boolean;
  onDecide: (approval: Approval, approve: boolean) => void;
  onRetry: () => void;
  onStop: () => void;
  onCopy: (text: string) => void;
  onOffer: (offer: string) => void;
}) {
  const answering = turn.state === "answering";
  const visible = visibleAnswer(turn.text, assist);
  const { text: shownText, offer } = splitOffer(visible.text, answering);
  const shown = { ...visible, text: shownText };
  const waiting = turn.approvals.length > 0;
  const usage = usageLine(turn.answer?.usage);
  const [declined, setDeclined] = useState(false);
  return (
    <div className="assist-turn">
      {turn.question && (
        <p className="assist-question">
          <span className="visually-hidden">You asked: </span>
          {turn.question}
        </p>
      )}
      <Timeline turn={turn} facts={facts} onDecide={onDecide} />
      {shown.text && (
        <div className="assist-answer" aria-live="polite" aria-busy={answering}>
          <Suspense fallback={<p className="assist-plain">{shown.text}</p>}>
            <MarkdownView text={withoutImages(shown.text)} />
          </Suspense>
        </div>
      )}
      {turn.state === "done" && (usage || shown.text) && (
        <div className="assist-meta">
          {usage && <p className="assist-usage">{usage}</p>}
          {shown.text && <IconButton size="sm" icon={Copy} label="Copy the answer" tooltip="Copy" onPress={() => onCopy(shown.text)} />}
        </div>
      )}
      {turn.state === "done" && offer && offerable && !declined && <OfferCard offer={offer} onAccept={() => onOffer(offer)} onDecline={() => setDeclined(true)} />}
      {answering && (
        <div className="assist-status-row">
          <p className="assist-status">
            {waiting ? (
              <>
                <Hand size={14} aria-hidden="true" /> Waiting for you to approve or deny
              </>
            ) : (
              <>
                <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> {shown.editing ? "Writing the change…" : turn.text ? "Answering…" : turn.status}
              </>
            )}
          </p>
          <Button size="sm" variant="quiet" icon={Square} onPress={onStop}>
            Stop
          </Button>
        </div>
      )}
      {turn.state === "stopped" && <p className="assist-status">Stopped.{turn.text ? " The answer above is incomplete." : ""}</p>}
      {turn.state === "error" && turn.error && (
        <div className="assist-error" role="alert">
          <p className="assist-error-title">{turn.error.message}</p>
          {turn.error.detail && <p className="assist-error-detail mono">{turn.error.detail}</p>}
          <div className="assist-actions">
            {(turn.error.code === "invalidInput" || turn.error.message.includes("AI page")) && (
              <Link className="btn btn-sm btn-quiet" href="/ai">
                <span className="btn-label">Open AI Setup</span>
              </Link>
            )}
            <Button size="sm" icon={RotateCw} onPress={onRetry}>
              Try Again
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

/** What a host can add to the panel: Ask Quayside docks it, with its own header and the first question shown. */
export interface AssistPanelOptions {
  /** The host draws its own header (title, close). */
  hideHeader?: boolean;
  /** Shown as the first turn's question; the first turn otherwise starts from Quayside's facts. */
  firstQuestion?: string | null;
  /** Set to a function that asks a follow-up, returning false when one can't be asked now. */
  controller?: MutableRefObject<((question: string) => boolean) | null>;
  /** The follow-up as sent, for a question that needs more context than its words. */
  decorateFollowUp?: (question: string) => string;
  /** A follow-up found the conversation already over (it ended on its own); the host can start again with it. */
  onConversationLost?: (question: string) => void;
  /** A line above the follow-up field. */
  followUpHint?: ReactNode;
  /** Where the follow-up field goes instead of under the answer: Ask Quayside's pinned footer. */
  composerSlot?: HTMLElement | null;
  /** Refine with AI: the page takes the drafts with the answer's changes made. */
  onRefine?: (refinement: Refinement) => void;
}

/**
 * The assistant, next to the facts it starts from: it investigates with Quayside's tools (each
 * shown as a step), asks inline before changing anything, streams its answer, and takes follow-up
 * questions in the same conversation. With "Show each request before sending" on, it first shows
 * the request and waits for Send.
 */
export function AssistPanel({
  title,
  subject,
  input,
  onClose,
  hideHeader,
  firstQuestion,
  controller,
  decorateFollowUp,
  onConversationLost,
  followUpHint,
  composerSlot,
  onRefine,
}: { title: string; subject: string; input: AssistInput; onClose: () => void } & AssistPanelOptions) {
  const titleId = useId();
  const [session, dispatch] = useReducer(assistReducer, initialSession);
  const [applied, setApplied] = useState(false);
  const [usedFor, setUsedFor] = useState<string | null>(null);
  const jobId = useRef<string | null>(null);
  const conversation = useRef<string | null>(null);
  const pending = useRef("");
  const frame = useRef(0);
  const sendRef = useRef<HTMLDivElement>(null);
  const turnsRef = useRef<HTMLDivElement>(null);
  const recorded = useRef(0);
  const [owner] = useState(() => answerOwner((c) => void aiApi.end(c).catch(() => undefined)));
  const { notify } = useActivity();
  const { confirm } = useUi();
  const queryClient = useQueryClient();

  const flush = useCallback(() => {
    cancelAnimationFrame(frame.current);
    frame.current = 0;
    if (pending.current) {
      const text = pending.current;
      pending.current = "";
      dispatch({ type: "event", event: { kind: "delta", text } });
    }
  }, []);

  /** After an approved change, what the page around the panel shows may be out of date. */
  const refresh = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: [input.engine] });
    void queryClient.invalidateQueries({ queryKey: ["compose"] });
    void queryClient.invalidateQueries({ queryKey: ["builds", input.engine] });
    void queryClient.invalidateQueries({ queryKey: FILE_EDITS_KEY });
  }, [queryClient, input.engine]);

  const onEvent = useCallback(
    (event: AssistEvent) => {
      if (event.kind === "delta") {
        pending.current += event.text;
        frame.current ||= requestAnimationFrame(flush);
        return;
      }
      flush();
      dispatch({ type: "event", event });
      if (event.kind === "step" && event.step.status === "done" && event.step.effect !== "read") refresh();
    },
    [flush, refresh],
  );

  const settle = useCallback(
    (running: Promise<AssistAnswer>) => {
      const token = owner.current();
      running
        .then((answer) => {
          // Closed, or started over, while it answered: end its conversation rather than adopt it.
          if (!owner.accept(token, answer.conversation)) return;
          flush();
          conversation.current = answer.conversation ?? conversation.current;
          dispatch({ type: "answered", answer });
        })
        .catch((error: EngineErrorPayload) => {
          if (!owner.accept(token, null)) return;
          flush();
          dispatch({ type: "failed", error });
        })
        .finally(() => {
          if (owner.accept(token, null)) jobId.current = null;
        });
    },
    [flush, owner],
  );

  const run = useCallback(
    (preview: AssistPreview, id: string) => {
      jobId.current = id;
      pending.current = "";
      settle(aiApi.run(preview.id, id, onEvent));
    },
    [onEvent, settle],
  );

  const endConversation = useCallback(() => {
    if (conversation.current) void aiApi.end(conversation.current).catch(() => undefined);
    conversation.current = null;
  }, []);

  const start = useCallback(() => {
    if (jobId.current) void api.cancelJob(jobId.current);
    jobId.current = null;
    owner.restart();
    endConversation();
    recorded.current = 0;
    setApplied(false);
    dispatch({ type: "prepare" });
    const token = owner.current();
    aiApi
      .prepare(input)
      .then((preview) => {
        if (!owner.accept(token, null)) return;
        const id = crypto.randomUUID();
        dispatch({ type: "prepared", preview, jobId: id });
        if (!preview.confirm) run(preview, id);
      })
      .catch((error: EngineErrorPayload) => owner.accept(token, null) && dispatch({ type: "prepareFailed", error }));
  }, [input, run, endConversation, owner]);

  useEffect(() => {
    owner.open();
    start();
    return () => {
      owner.close();
      cancelAnimationFrame(frame.current);
      if (jobId.current) void api.cancelJob(jobId.current);
      endConversation();
    };
    // Runs once per panel; Try Again calls start itself.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (session.phase === "preview") sendRef.current?.querySelector<HTMLButtonElement>(".btn-primary")?.focus();
  }, [session.phase]);

  const turn = lastTurn(session);

  // In the dock and the dialog, the conversation follows what the assistant writes while you're at the bottom.
  const following = useRef(true);
  const scroller = useCallback(() => turnsRef.current?.closest<HTMLElement>(".ask-dock-body, .assist-dialog .assist-body") ?? null, []);
  const talking = session.phase === "talking";
  useEffect(() => {
    const el = scroller();
    if (!el) return;
    const onScroll = () => {
      following.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  }, [talking, scroller]);
  const turnCount = talking ? session.turns.length : 0;
  useLayoutEffect(() => {
    const el = scroller();
    if (el && following.current) el.scrollTop = el.scrollHeight;
  }, [turn?.text, turn?.timeline.length, turn?.approvals.length, turn?.state, turnCount, scroller]);

  // Each finished turn updates the conversation in Recent sessions.
  const finished = session.phase === "talking" ? session.turns.filter((t) => t.state === "done").length : 0;
  useEffect(() => {
    if (session.phase !== "talking" || finished === 0 || finished === recorded.current) return;
    recorded.current = finished;
    recordExplanation({ title, subject, provider: session.preview.provider, model: session.preview.model, text: visibleAnswer(transcript(session.turns), input.assist).text, input });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [finished]);

  const send = (p: AssistPreview) => {
    const id = crypto.randomUUID();
    dispatch({ type: "send", jobId: id });
    run(p, id);
  };

  const stop = () => {
    if (jobId.current) void api.cancelJob(jobId.current);
  };

  const decide = (approval: Approval, approve: boolean) => {
    if (!turn) return;
    dispatch({ type: "deciding", promptId: approval.prompt.id });
    aiApi
      .decide(turn.jobId, approval.prompt.id, approve)
      .catch(() => dispatch({ type: "event", event: { kind: "approvalClosed", promptId: approval.prompt.id } }))
      .finally(() => turnsRef.current?.focus({ preventScroll: true }));
  };

  /** Asks a follow-up in this conversation; false when it can't be asked now (nothing open, or a turn is running). `sent` replaces what the model reads. */
  const askFollowUp = (q: string, sent?: string): boolean => {
    const asked = q.trim();
    if (!asked || !conversation.current || !canFollowUp(session)) return false;
    const id = crypto.randomUUID();
    jobId.current = id;
    pending.current = "";
    dispatch({ type: "followUp", question: asked, jobId: id });
    following.current = true;
    const running = aiApi.followUp(conversation.current, sent ?? (decorateFollowUp ? decorateFollowUp(asked) : asked), id, onEvent);
    settle(
      onConversationLost
        ? running.catch((error: EngineErrorPayload) => {
            // The runtime stops after a few idle minutes and its conversations end with it.
            if (error.code === "invalidInput" && /conversation has ended/i.test(error.message)) onConversationLost(asked);
            throw error;
          })
        : running,
    );
    return true;
  };
  if (controller) controller.current = askFollowUp;

  const acceptOffer = (offer: string) =>
    askFollowUp("Yes, do it.", `Yes, go ahead: ${offer}. Make the changes through Quayside's tools, one at a time, then check that it worked.`);

  const fix = turn?.answer?.fix ?? null;
  const refine = turn?.answer?.refine ?? null;
  const apply = async (proposal: FixProposal) => {
    const name = fileName(proposal.file);
    const ok = await confirm({
      title: `Apply this change to ${name}?`,
      body: `Quayside saves ${name} with the change shown, and leaves everything else in the file as it is, comments included. Undo it in your editor if you change your mind.`,
      confirmLabel: "Apply Change",
      tone: "primary",
    });
    if (!ok) return;
    try {
      await aiApi.applyFix(proposal.file, proposal.hash, proposal.patched);
      setApplied(true);
      notify({ tone: "ok", title: `Changed ${name}`, description: "Quayside is checking the app again." }, "success");
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: [input.engine, "preflight"] }),
        queryClient.invalidateQueries({ queryKey: ["compose", proposal.file] }),
        queryClient.invalidateQueries({ queryKey: [input.engine, "apps"] }),
      ]);
    } catch (e) {
      const error = e as EngineErrorPayload;
      notify({ tone: "danger", title: `Couldn't change ${name}`, description: error.message }, "failure");
    }
  };

  const copy = (text: string) => {
    void navigator.clipboard.writeText(text).then(() => notify({ tone: "ok", title: "Copied the answer" }, "info"));
  };

  /** The follow-up field, under the conversation or in the host's pinned footer. */
  const composer =
    session.phase === "talking" ? (
      <Composer label={`Ask a follow-up about ${subject}`} placeholder="Ask a follow-up…" hint={followUpHint} canSubmit={canFollowUp(session)} onSubmit={(q) => askFollowUp(q)} />
    ) : null;
  const announce =
    turn?.state === "done" ? `${title}: the answer is ready.` : turn?.state === "stopped" ? "Stopped." : turn?.approvals.length ? "The assistant is waiting for you to approve or deny a change." : "";

  return (
    <section className="assist" aria-labelledby={titleId} data-docked={hideHeader || undefined}>
      <header className="assist-head" hidden={hideHeader}>
        <Sparkles size={14} aria-hidden="true" className="assist-icon" />
        <h3 className="assist-title" id={titleId}>
          {title}
          <span className="visually-hidden">: {subject}</span>
        </h3>
        <IconButton size="sm" label={`Close ${title}`} tooltip="Close" icon={X} onPress={onClose} />
      </header>

      <div className="assist-body">
        {session.phase === "preparing" && (
          <p className="assist-status" role="status">
            <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> Gathering the facts…
          </p>
        )}

        {session.phase === "preview" && (
          <>
            <p className="assist-note">
              This is what Quayside will send to {session.preview.provider} to start, with the current date and time. The assistant may then read more through Quayside's tools, with secrets hidden
              the same way, and it asks you before changing anything.{" "}
              {session.preview.redactions > 0 ? `${formatCount(session.preview.redactions)} hidden as [redacted].` : "Nothing in it looked secret."}
            </p>
            <div className="assist-request">
              <details className="assist-part" open>
                <summary>Facts from Quayside</summary>
                <pre className="assist-text mono" translate="no">
                  {session.preview.prompt}
                </pre>
              </details>
              <details className="assist-part">
                <summary>Instructions</summary>
                <pre className="assist-text mono" translate="no">
                  {session.preview.system}
                </pre>
              </details>
            </div>
            <div className="assist-actions" ref={sendRef}>
              <Button size="sm" variant="quiet" onPress={onClose}>
                Cancel
              </Button>
              <Button size="sm" variant="primary" onPress={() => send(session.preview)}>
                Send
              </Button>
            </div>
          </>
        )}

        {session.phase === "failed" && (
          <div className="assist-error" role="alert">
            <p className="assist-error-title">{session.error.message}</p>
            {session.error.detail && <p className="assist-error-detail mono">{session.error.detail}</p>}
            <div className="assist-actions">
              {(session.error.code === "invalidInput" || session.error.message.includes("AI page")) && (
                <Link className="btn btn-sm btn-quiet" href="/ai">
                  <span className="btn-label">Open AI Setup</span>
                </Link>
              )}
              <Button size="sm" icon={RotateCw} onPress={start}>
                Try Again
              </Button>
            </div>
          </div>
        )}

        {session.phase === "talking" && (
          <div className="assist-turns" ref={turnsRef} tabIndex={-1}>
            {session.turns.map((t, i) => (
              <TurnView
                key={t.jobId}
                turn={i === 0 && !t.question && firstQuestion ? { ...t, question: firstQuestion } : t}
                assist={input.assist}
                facts={i === 0 ? <FactsStep preview={session.preview} turns={session.turns} /> : undefined}
                offerable={i === session.turns.length - 1 && canFollowUp(session)}
                onDecide={decide}
                onRetry={start}
                onStop={stop}
                onCopy={copy}
                onOffer={acceptOffer}
              />
            ))}
          </div>
        )}

        {session.phase === "talking" && finished > 0 && (
          <div className="assist-actions">
            <HandOff
              handoff={() => ({
                title,
                subject,
                engine: input.engine,
                question: input.assist === "ask" ? input.question : undefined,
                answer: visibleAnswer(transcript(session.turns), input.assist).text,
              })}
            />
          </div>
        )}

        {fix && (
          <div className="assist-fix">
            {fix.diff.length > 0 && <DiffView file={fix.file} diff={fix.diff} />}
            {fix.note && (
              <p className="assist-note" data-tone={fix.resolves === true ? "ok" : fix.canApply ? undefined : "warn"}>
                {fix.resolves === true && <Check size={14} aria-hidden="true" />} {fix.note}
              </p>
            )}
            {fix.canApply && (
              <div className="assist-actions">
                <Button size="sm" variant="primary" isDisabled={applied} onPress={() => void apply(fix)}>
                  {applied ? `Applied to ${fileName(fix.file)}` : `Apply to ${fileName(fix.file)}`}
                </Button>
              </div>
            )}
          </div>
        )}

        {refine && turn && (
          <div className="assist-fix">
            {refine.files.map((f) => (
              <DiffView key={f.name} file={f.name} diff={f.diff} />
            ))}
            {refine.skipped.length > 0 && (
              <div className="assist-note" data-tone="warn">
                <p>{pluralize(refine.skipped.length, "change")} left out:</p>
                <ul className="reset-list">
                  {refine.skipped.map((s) => (
                    <li key={s}>{s}</li>
                  ))}
                </ul>
              </div>
            )}
            {refine.files.length > 0 && (
              <p className="assist-note" data-tone={refine.problems ? "warn" : "ok"}>
                {refine.problems + refine.warnings === 0 ? (
                  <>
                    <Check size={14} aria-hidden="true" /> Quayside's checks find no problems or warnings in the Dockerfile with these changes.
                  </>
                ) : (
                  `Quayside's checks find ${[refine.problems && pluralize(refine.problems, "problem"), refine.warnings && pluralize(refine.warnings, "warning")].filter(Boolean).join(" and ")} in the Dockerfile with these changes.`
                )}
              </p>
            )}
            {onRefine && refine.files.length > 0 && (
              <div className="assist-actions">
                <Button
                  size="sm"
                  variant="primary"
                  isDisabled={usedFor === turn.jobId}
                  onPress={() => {
                    onRefine(refine);
                    setUsedFor(turn.jobId);
                  }}
                >
                  {usedFor === turn.jobId ? "Using These Changes" : "Use These Changes"}
                </Button>
              </div>
            )}
          </div>
        )}
      </div>

      {composer && (composerSlot ? createPortal(composer, composerSlot) : <div className="assist-compose">{composer}</div>)}
      <p className="visually-hidden" role="status">
        {announce}
      </p>
    </section>
  );
}