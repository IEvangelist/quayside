import { useQueryClient } from "@tanstack/react-query";
import { Check, Copy, FileCode, LoaderCircle, RotateCw, Sparkles, Square, X } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useId, useRef, useState } from "react";
import { Link } from "react-aria-components";
import { api, type EngineErrorPayload } from "../../lib/api";
import { useActivity } from "../../lib/activity";
import { aiApi, visibleAnswer, type AssistAnswer, type AssistInput, type AssistPreview, type DiffLine, type FixProposal } from "../../lib/ai";
import { recordExplanation } from "../../lib/aiHistory";
import { formatCount, pluralize } from "../../lib/format";
import { useUi } from "../../lib/ui";
import { Button, IconButton } from "../ui";

const MarkdownView = lazy(() => import("../FilePreview").then((m) => ({ default: m.MarkdownView })));

type Phase =
  | { kind: "preparing" }
  | { kind: "preview"; preview: AssistPreview }
  | { kind: "answering"; preview: AssistPreview; status: string }
  | { kind: "done"; preview: AssistPreview; answer: AssistAnswer }
  | { kind: "stopped"; preview: AssistPreview }
  | { kind: "error"; preview: AssistPreview | null; error: EngineErrorPayload };

/** Images in an answer would be fetched from wherever the model points; show their text instead. */
function withoutImages(markdown: string) {
  return markdown.replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/<img\b[^>]*>/gi, "");
}

const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

/** What the request will send, exactly, before it's sent. */
function RequestView({ preview }: { preview: AssistPreview }) {
  return (
    <div className="assist-request">
      <details className="assist-part">
        <summary>Instructions</summary>
        <pre className="assist-text mono" translate="no">
          {preview.system}
        </pre>
      </details>
      <details className="assist-part" open>
        <summary>Facts from Quayside</summary>
        <pre className="assist-text mono" translate="no">
          {preview.prompt}
        </pre>
      </details>
    </div>
  );
}

function DiffView({ proposal }: { proposal: FixProposal }) {
  const name = fileName(proposal.file);
  const label = (l: DiffLine) => (l.kind === "add" ? "Added: " : l.kind === "remove" ? "Removed: " : "");
  return (
    <figure className="assist-diff" aria-label={`Proposed change to ${name}`}>
      <figcaption className="assist-diff-head">
        <FileCode size={14} aria-hidden="true" />
        <span className="mono truncate" translate="no" title={proposal.file}>
          {name}
        </span>
      </figcaption>
      <pre className="assist-diff-body mono" translate="no">
        {proposal.diff.map((l, i) =>
          l.kind === "gap" ? (
            <span key={i} className="diff-line" data-kind="gap">
              <span className="diff-no" />
              <span className="diff-no" />
              <span className="diff-sign" aria-hidden="true">
                ⋯
              </span>
              <span className="visually-hidden">Unchanged lines left out</span>
            </span>
          ) : (
            <span key={i} className="diff-line" data-kind={l.kind}>
              <span className="diff-no" aria-hidden="true">
                {l.old ?? ""}
              </span>
              <span className="diff-no" aria-hidden="true">
                {l.new ?? ""}
              </span>
              <span className="diff-sign" aria-hidden="true">
                {l.kind === "add" ? "+" : l.kind === "remove" ? "−" : " "}
              </span>
              <span className="visually-hidden">{label(l)}</span>
              {l.text}
            </span>
          ),
        )}
      </pre>
    </figure>
  );
}

/**
 * One assist's answer, next to the facts it explains: an optional preview of the request, the
 * answer streaming in, and for Suggest a Fix the change as a diff to apply after confirming.
 */
export function AssistPanel({ title, subject, input, onClose }: { title: string; subject: string; input: AssistInput; onClose: () => void }) {
  const titleId = useId();
  const [phase, setPhase] = useState<Phase>({ kind: "preparing" });
  const [text, setText] = useState("");
  const [applied, setApplied] = useState(false);
  const jobId = useRef<string | null>(null);
  const buffer = useRef("");
  const frame = useRef(0);
  const sendButton = useRef<HTMLDivElement>(null);
  const { notify } = useActivity();
  const { confirm } = useUi();
  const queryClient = useQueryClient();

  const flush = useCallback(() => {
    frame.current = 0;
    setText(buffer.current);
  }, []);

  const send = useCallback(
    (preview: AssistPreview) => {
      const id = crypto.randomUUID();
      jobId.current = id;
      buffer.current = "";
      setText("");
      setPhase({ kind: "answering", preview, status: "Sending…" });
      aiApi
        .run(preview.id, id, (event) => {
          if (event.kind === "status") {
            setPhase((p) => (p.kind === "answering" ? { ...p, status: event.text } : p));
          } else {
            buffer.current += event.text;
            frame.current ||= requestAnimationFrame(flush);
          }
        })
        .then((answer) => {
          cancelAnimationFrame(frame.current);
          frame.current = 0;
          buffer.current = answer.text;
          setText(answer.text);
          setPhase({ kind: "done", preview, answer });
          recordExplanation({ title, subject, provider: preview.provider, model: preview.model, text: visibleAnswer(answer.text, input.assist).text, input });
        })
        .catch((error: EngineErrorPayload) => {
          cancelAnimationFrame(frame.current);
          frame.current = 0;
          setText(buffer.current);
          setPhase(error.code === "cancelled" ? { kind: "stopped", preview } : { kind: "error", preview, error });
        })
        .finally(() => {
          jobId.current = null;
        });
    },
    [flush],
  );

  const start = useCallback(() => {
    setPhase({ kind: "preparing" });
    setApplied(false);
    aiApi
      .prepare(input)
      .then((preview) => (preview.confirm ? setPhase({ kind: "preview", preview }) : send(preview)))
      .catch((error: EngineErrorPayload) => setPhase({ kind: "error", preview: null, error }));
  }, [input, send]);

  useEffect(() => {
    start();
    return () => {
      cancelAnimationFrame(frame.current);
      if (jobId.current) void api.cancelJob(jobId.current);
    };
    // Runs once per panel; Ask Again calls start itself.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (phase.kind === "preview") sendButton.current?.querySelector<HTMLButtonElement>(".btn-primary")?.focus();
  }, [phase.kind]);

  const stop = () => {
    if (jobId.current) void api.cancelJob(jobId.current);
  };

  const preview = phase.kind === "preparing" ? null : phase.preview;
  const answering = phase.kind === "answering";
  const shown = visibleAnswer(text, input.assist);
  const fix = phase.kind === "done" ? phase.answer.fix : null;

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

  const copy = () => void navigator.clipboard.writeText(shown.text).then(() => notify({ tone: "ok", title: "Copied the answer" }, "info"));

  return (
    <section className="assist" aria-labelledby={titleId} aria-describedby={`${titleId}-via`}>
      <header className="assist-head">
        <Sparkles size={14} aria-hidden="true" className="assist-icon" />
        <h3 className="assist-title" id={titleId}>
          {title}
          <span className="visually-hidden">: {subject}</span>
        </h3>
        <span className="assist-via truncate" id={`${titleId}-via`}>
          {preview ? `${preview.provider} · ${preview.model}` : ""}
        </span>
        <IconButton size="sm" label={`Close ${title}`} tooltip="Close" icon={X} onPress={onClose} />
      </header>

      {phase.kind === "preparing" && (
        <p className="assist-status" role="status">
          <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> Gathering the facts…
        </p>
      )}

      {phase.kind === "preview" && (
        <>
          <p className="assist-note">
            This is everything Quayside will send to {phase.preview.provider}, along with the current date and time.{" "}
            {phase.preview.redactions > 0
              ? `${pluralize(phase.preview.redactions, "value")} that looked secret ${phase.preview.redactions === 1 ? "is" : "are"} hidden as [redacted].`
              : "Nothing in it looked secret."}
          </p>
          <RequestView preview={phase.preview} />
          <div className="assist-actions" ref={sendButton}>
            <Button size="sm" variant="quiet" onPress={onClose}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" onPress={() => send(phase.preview)}>
              Send
            </Button>
          </div>
        </>
      )}

      {(phase.kind === "answering" || phase.kind === "done" || phase.kind === "stopped" || (phase.kind === "error" && text)) && (
        <div className="assist-answer" aria-live="polite" aria-busy={answering}>
          {shown.text ? (
            <Suspense fallback={<p className="assist-plain">{shown.text}</p>}>
              <MarkdownView text={withoutImages(shown.text)} />
            </Suspense>
          ) : null}
        </div>
      )}

      {answering && (
        <div className="assist-status-row">
          <p className="assist-status">
            <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> {shown.editing ? "Writing the change…" : text ? "Answering…" : phase.status}
          </p>
          <Button size="sm" variant="quiet" icon={Square} onPress={stop}>
            Stop
          </Button>
        </div>
      )}

      {phase.kind === "stopped" && <p className="assist-status">Stopped.{text ? " The answer above is incomplete." : ""}</p>}

      {phase.kind === "error" && (
        <div className="assist-error" role="alert">
          <p className="assist-error-title">{phase.error.message}</p>
          {phase.error.detail && <p className="assist-error-detail mono">{phase.error.detail}</p>}
          <div className="assist-actions">
            {(phase.error.code === "invalidInput" || phase.error.message.includes("AI page")) && (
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

      {fix && (
        <div className="assist-fix">
          {fix.diff.length > 0 && <DiffView proposal={fix} />}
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

      {(phase.kind === "done" || phase.kind === "stopped") && (
        <footer className="assist-foot">
          <p className="assist-disclaimer">
            Written by {phase.preview.model} from Quayside's facts{phase.preview.redactions > 0 ? `, with ${formatCount(phase.preview.redactions)} hidden` : ""}. Check it before acting on it.
          </p>
          <div className="assist-actions">
            {shown.text && (
              <Button size="sm" variant="quiet" icon={Copy} onPress={copy}>
                Copy
              </Button>
            )}
            <Button size="sm" variant="quiet" icon={RotateCw} onPress={start}>
              Ask Again
            </Button>
          </div>
        </footer>
      )}
      <p className="visually-hidden" role="status">
        {phase.kind === "done" ? `${title}: the answer is ready.` : phase.kind === "stopped" ? "Stopped." : ""}
      </p>
    </section>
  );
}
