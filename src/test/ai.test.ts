import { describe, expect, it } from "vitest";
import { containerTrouble, explainablesNow, registerExplainable, subscribeExplainables } from "../lib/ai";
import { jobFacts, visibleAnswer } from "../lib/aiAssist";

describe("AI assists", () => {
  it("shows a fix's prose while it streams, and holds back its edit blocks", () => {
    const streaming = "Publish web on 8081 instead.\n\n```yaml\n<<<<<<< FIND\n      - \"8080:80\"\n====";
    expect(visibleAnswer(streaming, "fix")).toEqual({ text: "Publish web on 8081 instead.", editing: true });
    expect(visibleAnswer("Port 8080 is taken.", "fix")).toEqual({ text: "Port 8080 is taken.", editing: false });
    // Other assists show everything as written.
    expect(visibleAnswer("<<<<<<< FIND", "failure")).toEqual({ text: "<<<<<<< FIND", editing: false });
  });

  it("holds back Refine with AI's File lines with its blocks, even before the block starts", () => {
    expect(visibleAnswer("Ask the app in the health check.\n\n**File:** `Dockerf", "containerize")).toEqual({ text: "Ask the app in the health check.", editing: true });
    expect(visibleAnswer("Two changes.\n\nFile: compose.yaml\n<<<<<<< FIND\n    init: true", "containerize")).toEqual({ text: "Two changes.", editing: true });
    expect(visibleAnswer("The drafts are right as they are.", "containerize")).toEqual({ text: "The drafts are right as they are.", editing: false });
  });

  it("sends a failed job's error, last output and failed build step", () => {
    const facts = jobFacts({
      kind: "build",
      title: "Build shop/web",
      error: { message: "The build failed.", detail: "exit status 1" },
      output: Array.from({ length: 80 }, (_, i) => `line ${i + 1}`),
      startedAt: 1000,
      endedAt: 5000,
      build: {
        steps: [
          { status: "done", instruction: "FROM node:22", output: [] },
          { status: "failed", instruction: "RUN npm ci", output: ["npm ERR! code ERESOLVE"] },
        ],
      },
    });
    expect(facts).toMatchObject({ kind: "build", error: "The build failed.", detail: "exit status 1", startedMs: 1000, endedMs: 5000 });
    expect(facts.output).toHaveLength(60);
    expect(facts.output?.[0]).toBe("line 21");
    expect(facts.failedStep).toEqual({ instruction: "RUN npm ci", output: ["npm ERR! code ERESOLVE"] });
    expect(jobFacts({ kind: "pull", title: "Pull x", output: [], startedAt: 1 }).error).toBe("It failed without a message.");
  });

  it("finds container trouble an assist can explain", () => {
    expect(containerTrouble({ state: "exited", health: null, status: "Exited (137) 2 minutes ago" })).toBe("stopped");
    expect(containerTrouble({ state: "exited", health: null, status: "Exited (0) 2 minutes ago" })).toBeNull();
    // Inspect knows better than the list's status text.
    expect(containerTrouble({ state: "exited", health: null, status: "Exited" }, [{ State: { ExitCode: 0, OOMKilled: true } }])).toBe("stopped");
    expect(containerTrouble({ state: "exited", health: null, status: "Exited (1)" }, { State: { ExitCode: 0 } })).toBeNull();
    expect(containerTrouble({ state: "restarting", health: null })).toBe("stopped");
    expect(containerTrouble({ state: "running", health: "unhealthy" })).toBe("unhealthy");
    expect(containerTrouble({ state: "running", health: "healthy" })).toBeNull();
    expect(containerTrouble({ state: "created", health: null })).toBeNull();
  });

  it("offers on-screen assists to the command palette until they leave", () => {
    const seen: number[] = [];
    const request = { label: "Why?", subject: "web to api", input: () => ({ assist: "app" as const, engine: "wslc" as const, name: "shop" }) };
    const stop = subscribeExplainables(() => seen.push(explainablesNow().length));
    const release = registerExplainable("a", request);
    expect(explainablesNow()).toEqual([request]);
    release();
    expect(explainablesNow()).toEqual([]);
    stop();
    expect(seen).toEqual([1, 0]);
  });
});
