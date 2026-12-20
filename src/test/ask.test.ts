import { beforeEach, describe, expect, it } from "vitest";
import type { AssistAnswer, AssistInput, AssistPreview } from "../lib/ai";
import { askNow, askQuestion, closeAsk, openAsk, resetAsk, subscribeAsk, toggleAsk } from "../lib/ask";
import { askContext, contextLabel, followUpText, sameContext, starterQuestions } from "../lib/askContext";
import { assistReducer, canFollowUp, initialSession, lastTurn } from "../lib/assistSession";
import { filterSections, withAsk, type PaletteSection } from "../lib/palette";

const contains = (text: string, sub: string) => text.toLowerCase().includes(sub.toLowerCase());

describe("Ask Quayside's dock", () => {
  beforeEach(() => resetAsk());

  it("opens, closes and keeps a conversation's place once opened", () => {
    let changes = 0;
    const off = subscribeAsk(() => changes++);
    expect(askNow()).toEqual({ open: false, mounted: false, request: null });
    openAsk();
    expect(askNow()).toMatchObject({ open: true, mounted: true });
    closeAsk();
    expect(askNow()).toMatchObject({ open: false, mounted: true });
    toggleAsk();
    expect(askNow().open).toBe(true);
    openAsk();
    expect(changes).toBe(3);
    off();
  });

  it("asking opens the dock with a request it acts on once; an empty question only opens it", () => {
    askQuestion("  ");
    expect(askNow()).toMatchObject({ open: true, request: null });
    closeAsk();
    askQuestion("  Why is api slow? ");
    const first = askNow().request!;
    expect(askNow().open).toBe(true);
    expect(first).toMatchObject({ question: "Why is api slow?" });
    askQuestion("Free up 10 GB", { fresh: true });
    expect(askNow().request).toMatchObject({ question: "Free up 10 GB", fresh: true });
    expect(askNow().request!.id).toBeGreaterThan(first.id);
  });
});

describe("what a question is about", () => {
  const names = (kind: string, id: string) => (kind === "container" && id === "abc123" ? "api" : undefined);

  it("takes the page and the object in view from the route, with names for IDs", () => {
    expect(askContext("/containers/abc123", "?tab=stats", names)).toEqual({
      page: "Container",
      route: "/containers/abc123?tab=stats",
      subject: { kind: "container", id: "abc123", name: "api" },
    });
    expect(askContext("/images/ghcr.io%2Fshop%2Fapi%3A1.2")).toMatchObject({ page: "Image", subject: { kind: "image", id: "ghcr.io/shop/api:1.2", name: "ghcr.io/shop/api:1.2" } });
    expect(askContext("/apps/shop").subject).toEqual({ kind: "app", id: "shop", name: "shop" });
    expect(askContext("/builds/b-1").subject?.kind).toBe("build");
    expect(askContext("/storage")).toEqual({ page: "Storage", route: "/storage", subject: null });
    expect(askContext("/explore/repo", "?name=nginx").subject).toBeNull();
    expect(askContext("/containers/%E0%A4%A")).toMatchObject({ subject: { id: "%E0%A4%A" } });
  });

  it("says what it's about, and offers questions for it", () => {
    const api = askContext("/containers/abc123", "", names);
    expect(contextLabel(api)).toBe("Container api");
    expect(contextLabel(askContext("/storage"))).toBe("Storage page");
    expect(starterQuestions(api).every((q) => q.includes("api"))).toBe(true);
    expect(starterQuestions(askContext("/storage"))).toContain("Free up 10 GB");
    expect(starterQuestions(askContext("/ai")).length).toBeGreaterThan(0);
  });

  it("a follow-up from another page says where it was asked; from the same page it's sent as typed", () => {
    const api = askContext("/containers/abc123", "", names);
    const storage = askContext("/storage");
    expect(sameContext(api, askContext("/containers/abc123", "?tab=logs", names))).toBe(true);
    expect(followUpText("And now?", api, api)).toBe("And now?");
    expect(followUpText("What about here?", storage, api)).toBe("What about here?\n\n(Asked from the Storage page, /storage.)");
    expect(followUpText("Is it healthy?", api, storage)).toContain("container api (ID abc123)");
    expect(followUpText("Hi", storage, null)).toContain("(Asked from the Storage page");
  });

  it("a conversation's first turn is the question; follow-ups continue it once it's answered", () => {
    const context = askContext("/containers/abc123", "", names);
    const input: AssistInput = { assist: "ask", engine: "docker", question: "Why is api slow?", context };
    expect(input.context.subject?.name).toBe("api");
    const preview: AssistPreview = { id: "p1", assist: "ask", name: "Ask Quayside", provider: "GitHub Copilot", model: "Auto", system: "", prompt: "", redactions: 0, confirm: false };
    let s = assistReducer(initialSession, { type: "prepared", preview, jobId: "j1" });
    expect(canFollowUp(s)).toBe(false);
    s = assistReducer(s, { type: "event", event: { kind: "delta", text: "It's out of memory." } });
    const answer: AssistAnswer = { text: "It's out of memory.", fix: null, conversation: "c1", steps: 2, hidden: 0, usage: null };
    s = assistReducer(s, { type: "answered", answer });
    expect(canFollowUp(s)).toBe(true);
    const sent = followUpText("Raise the limit to 1 GB", askContext("/storage"), context);
    s = assistReducer(s, { type: "followUp", question: "Raise the limit to 1 GB", jobId: "j2" });
    expect(sent).toContain("Raise the limit to 1 GB\n\n(Asked from the Storage page");
    expect(lastTurn(s)).toMatchObject({ question: "Raise the limit to 1 GB", state: "answering" });
    expect(canFollowUp(s)).toBe(false);
  });
});

describe("the command palette's Ask item", () => {
  const sections: PaletteSection[] = [{ id: "go", title: "Go to", items: [{ id: "go-storage", label: "Go to Storage", icon: null, run: () => undefined }] }];
  const ask = (q: string) => ({ id: "ask-quayside", label: `Ask Quayside: ${q}`, icon: null, run: () => undefined });

  it("appears only with AI on and something typed, after the matches, and never filters out", () => {
    expect(withAsk(sections, "", true, ask)).toBe(sections);
    expect(withAsk(sections, "storage", false, ask)).toBe(sections);
    const matched = withAsk(filterSections(sections, "storage", contains), "storage", true, ask);
    expect(matched.map((s) => s.id)).toEqual(["go", "ask"]);
    const nothing = withAsk(filterSections(sections, "why is web slow", contains), " why is web slow ", true, ask);
    expect(nothing).toEqual([{ id: "ask", title: "Ask Quayside", items: [expect.objectContaining({ label: "Ask Quayside: why is web slow" })] }]);
  });
});
