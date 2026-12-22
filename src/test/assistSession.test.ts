import { describe, expect, it } from "vitest";
import type { AgentPrompt, AgentStep, AssistAnswer, AssistPreview } from "../lib/ai";
import { answerOwner, assistReducer, canFollowUp, compactTokens, initialSession, lastTurn, sentSummary, splitOffer, transcript, usageLine, type AssistAction, type AssistSession } from "../lib/assistSession";

const preview = (confirm = false): AssistPreview => ({
  id: "p1",
  assist: "containerStopped",
  name: "Diagnose",
  provider: "GitHub Copilot",
  model: "Auto",
  system: "You're the assistant inside Quayside.",
  prompt: "Container: api\nExit code: 137",
  redactions: 2,
  confirm,
});

const step = (id: number, status: AgentStep["status"], effect: AgentStep["effect"] = "read"): AgentStep => ({ id, tool: "get_logs", title: `Step ${id}`, status, effect, evidence: status === "running" ? null : "lines" });

const prompt = (id: number): AgentPrompt => ({ id, client: "Quayside AI", tool: "restart_container", title: "Restart api?", detail: "Stops and starts api.", destructive: false, engine: "wslc", expiresMs: 0 });

const answer = (text: string, hidden = 0): AssistAnswer => ({ text, fix: null, conversation: "c1", steps: 1, hidden, usage: null });

function play(...actions: AssistAction[]): AssistSession {
  return actions.reduce(assistReducer, initialSession);
}

describe("The assist panel", () => {
  it("starts answering right away unless the preview is turned on", () => {
    const direct = play({ type: "prepared", preview: preview(false), jobId: "j1" });
    expect(direct.phase).toBe("talking");
    expect(lastTurn(direct)).toMatchObject({ state: "answering", jobId: "j1", question: null });

    const previewed = play({ type: "prepared", preview: preview(true), jobId: "j1" });
    expect(previewed.phase).toBe("preview");
    expect(assistReducer(previewed, { type: "send", jobId: "j2" })).toMatchObject({ phase: "talking", turns: [{ jobId: "j2", state: "answering" }] });
  });

  it("shows each tool call as a step, and what the model said before it moves out of the answer", () => {
    const s = play(
      { type: "prepared", preview: preview(), jobId: "j1" },
      { type: "event", event: { kind: "delta", text: "Let me read the logs." } },
      { type: "event", event: { kind: "note", text: "Let me read the logs." } },
      { type: "event", event: { kind: "step", step: step(1, "running") } },
      { type: "event", event: { kind: "step", step: step(1, "done") } },
      { type: "event", event: { kind: "delta", text: "It ran out of " } },
      { type: "event", event: { kind: "delta", text: "memory." } },
    );
    const t = lastTurn(s)!;
    expect(t.timeline).toEqual([
      { kind: "note", text: "Let me read the logs." },
      { kind: "step", step: step(1, "done") },
    ]);
    expect(t.text).toBe("It ran out of memory.");
  });

  it("puts an approval card under its step until it's answered or withdrawn", () => {
    const asked = play(
      { type: "prepared", preview: preview(), jobId: "j1" },
      { type: "event", event: { kind: "step", step: step(4, "running", "change") } },
      { type: "event", event: { kind: "approval", step: 4, prompt: prompt(9) } },
      { type: "event", event: { kind: "approval", step: 4, prompt: prompt(9) } },
    );
    expect(lastTurn(asked)!.approvals).toEqual([{ step: 4, prompt: prompt(9), deciding: false }]);

    // Approve: the card waits for Quayside, closes, and the step goes on to finish.
    const approving = assistReducer(asked, { type: "deciding", promptId: 9 });
    expect(lastTurn(approving)!.approvals[0].deciding).toBe(true);
    const ran = [
      { type: "event", event: { kind: "approvalClosed", promptId: 9 } },
      { type: "event", event: { kind: "step", step: step(4, "done", "change") } },
    ] as AssistAction[];
    const after = ran.reduce(assistReducer, approving);
    expect(lastTurn(after)!.approvals).toEqual([]);
    expect(lastTurn(after)!.timeline).toEqual([{ kind: "step", step: step(4, "done", "change") }]);

    // Deny: the card closes and the step says so.
    const denied = [
      { type: "event", event: { kind: "approvalClosed", promptId: 9 } },
      { type: "event", event: { kind: "step", step: step(4, "denied", "change") } },
    ] as AssistAction[];
    expect(lastTurn(denied.reduce(assistReducer, asked))!.timeline).toEqual([{ kind: "step", step: step(4, "denied", "change") }]);

    // Stopping clears any card still open: nothing can be approved after the turn ends.
    const stopped = assistReducer(asked, { type: "failed", error: { code: "cancelled", message: "Cancelled", detail: null } });
    expect(lastTurn(stopped)).toMatchObject({ state: "stopped", approvals: [] });
  });

  it("takes follow-up questions in the same conversation, one at a time", () => {
    const answered = play({ type: "prepared", preview: preview(), jobId: "j1" }, { type: "answered", answer: answer("It ran out of memory.", 1) });
    expect(answered).toMatchObject({ phase: "talking", conversation: "c1" });
    expect(canFollowUp(answered)).toBe(true);

    const asking = assistReducer(answered, { type: "followUp", question: "How much memory does it need?", jobId: "j2" });
    expect(asking.phase === "talking" && asking.turns.map((t) => [t.question, t.state])).toEqual([
      [null, "done"],
      ["How much memory does it need?", "answering"],
    ]);
    expect(canFollowUp(asking)).toBe(false);
    expect(assistReducer(asking, { type: "followUp", question: "again?", jobId: "j3" })).toBe(asking);

    const done = assistReducer(asking, { type: "answered", answer: answer("About 512 MB.") });
    expect(transcript(done.phase === "talking" ? done.turns : [])).toBe("It ran out of memory.\n\n---\n\n**How much memory does it need?**\n\nAbout 512 MB.");

    // A stopped first answer can't be followed up without a conversation.
    const noConversation = play({ type: "prepared", preview: preview(), jobId: "j1" }, { type: "answered", answer: { ...answer("x"), conversation: null } });
    expect(canFollowUp(noConversation)).toBe(false);
  });

  it("says what was sent: the facts, what the tools read, the follow-ups and what was hidden", () => {
    const s = play(
      { type: "prepared", preview: preview(), jobId: "j1" },
      { type: "event", event: { kind: "step", step: step(1, "done") } },
      { type: "event", event: { kind: "step", step: step(2, "failed") } },
      { type: "answered", answer: answer("Done.", 3) },
      { type: "followUp", question: "And now?", jobId: "j2" },
      { type: "answered", answer: answer("Fixed.", 0) },
    );
    const turns = s.phase === "talking" ? s.turns : [];
    expect(sentSummary(preview(), turns)).toBe("Sent to GitHub Copilot: Quayside's instructions and the facts below, 2 tool results and 1 follow-up question. 5 values that looked secret were hidden first.");
    expect(sentSummary({ ...preview(), redactions: 0 }, [])).toBe("Sent to GitHub Copilot: Quayside's instructions and the facts below. Nothing in it looked secret.");
  });

  it("ignores events once a turn has ended", () => {
    const done = play({ type: "prepared", preview: preview(), jobId: "j1" }, { type: "answered", answer: answer("Done.") });
    expect(assistReducer(done, { type: "event", event: { kind: "delta", text: "late" } })).toEqual(done);
  });

  it("ends the conversation of an answer that lands after the panel closed or started over", () => {
    const ended: string[] = [];
    const owner = answerOwner((c) => ended.push(c));
    const first = owner.current();
    expect(owner.accept(first, "c1")).toBe(true);
    expect(ended).toEqual([]);

    // Ask Again while the first answer is still on its way: it's not shown, and its session ends.
    owner.restart();
    expect(owner.accept(first, "c2")).toBe(false);
    expect(ended).toEqual(["c2"]);
    const second = owner.current();
    expect(owner.accept(second, "c3")).toBe(true);

    // Closed mid-answer: the answer that arrives later is ended, not adopted; errors just drop.
    owner.close();
    expect(owner.accept(second, "c4")).toBe(false);
    expect(owner.accept(second, null)).toBe(false);
    expect(ended).toEqual(["c2", "c4"]);

    // React's development double mount opens it again with a fresh token.
    owner.open();
    expect(owner.accept(owner.current(), "c5")).toBe(true);
  });
});

describe("usage under an answer", () => {
  it("reads tokens at a glance", () => {
    expect([0, 340, 999, 1000, 1234, 12_345, 999_949, 999_950, 3_400_000].map(compactTokens)).toEqual(["0", "340", "999", "1k", "1.2k", "12.3k", "999.9k", "1M", "3.4M"]);
  });

  it("says what the provider reported, and nothing when it didn't", () => {
    expect(usageLine({ inputTokens: 1234, outputTokens: 340, credits: null })).toBe("1.2k tokens in, 340 out");
    expect(usageLine({ inputTokens: 1, outputTokens: 1, credits: null })).toBe("1 token in, 1 out");
    expect(usageLine(null)).toBeNull();
    expect(usageLine(undefined)).toBeNull();
    expect(usageLine({ inputTokens: 0, outputTokens: 0, credits: 0 })).toBeNull();
  });

  it("adds Copilot's charge only when it reported one", () => {
    expect(usageLine({ inputTokens: 5000, outputTokens: 200, credits: 0.025 })).toBe("5k tokens in, 200 out · 0.03 AI credits");
    expect(usageLine({ inputTokens: 5000, outputTokens: 200, credits: 0.004 })).toBe("5k tokens in, 200 out · under 0.01 AI credits");
    expect(usageLine({ inputTokens: 5000, outputTokens: 200, credits: 0 })).toBe("5k tokens in, 200 out · no AI credits");
    expect(usageLine({ inputTokens: 5000, outputTokens: 200, credits: 1 })).toBe("5k tokens in, 200 out · 1 AI credit");
  });

  it("takes the closing offer out of an answer, and holds back a line that may become one while it streams", () => {
    const answerText = "Three images nothing uses take 2 GB.\n\n**Offer:** Remove the three unused images.\n";
    expect(splitOffer(answerText)).toEqual({ text: "Three images nothing uses take 2 GB.", offer: "Remove the three unused images" });
    expect(splitOffer("Nothing to do.\nOffer is not a line here")).toEqual({ text: "Nothing to do.\nOffer is not a line here", offer: null });
    expect(splitOffer("C: is full of other files.")).toEqual({ text: "C: is full of other files.", offer: null });

    expect(splitOffer("Two images are unused.\nOff", true)).toEqual({ text: "Two images are unused.", offer: null });
    expect(splitOffer("Two images are unused.\nOffer: Remove th", true)).toEqual({ text: "Two images are unused.", offer: null });
    expect(splitOffer("Two images are unused.\nOften", true).text).toBe("Two images are unused.\nOften");

    const s = play({ type: "prepared", preview: preview(), jobId: "j1" }, { type: "answered", answer: answer(answerText) });
    expect(transcript(s.phase === "talking" ? s.turns : [])).toBe("Three images nothing uses take 2 GB.");
  });
});