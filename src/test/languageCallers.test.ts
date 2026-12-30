// Text callers put together from lib helpers, in whole messages that follow the window's language
// (docs/specs/w5-i18n-sweep.md, mop-up of the callers): lists, sentence-start and mid-sentence forms,
// jobs found by what they act on rather than by a title in one language, and a status compared by
// its verdict rather than by its English.
import { afterEach, describe, expect, it } from "vitest";
import type { Job, JobSubject } from "../lib/activity";
import { engineNames } from "../lib/api";
import { appSubject, runningOn } from "../lib/apps";
import { listOf, reportSummary } from "../lib/convert";
import { worksOnText } from "../lib/debugShell";
import { flatten, switchLanguage } from "../lib/i18n";
import { trustLamp, trustSummary } from "../lib/imageUpdates";
import { kubeSubject } from "../lib/kube";
import { formatList, formatListParts } from "../lib/lists";
import { formatSummary, mergeEntries } from "../lib/logs";
import { intervalText } from "../lib/org";
import { pseudo } from "../lib/pseudo";
import { lanes, type TestContainer } from "../lib/tests";

afterEach(() => switchLanguage("en"));

/** A message as the pseudo-locale shows it, placeholders filled. */
const inPseudo = (english: string, values: Record<string, string> = {}) => pseudo(english).replace(/\{\{(\w+)\}\}/g, (_, name: string) => values[name]);
// A language counts as the window's once its catalog has a translation; until then it stays English.
const translated = () => Promise.resolve(flatten({ any: { message: "x" } }));

describe("lists", () => {
  it("join names the way the window's language does, and English without a comma before and", async () => {
    expect(formatList(["web", "api", "worker"])).toBe("web, api and worker");
    expect(formatList(["web", "api"])).toBe("web and api");
    expect(formatList(["web"])).toBe("web");
    expect(formatList(["3 to check", "12 that change"], "unit")).toBe("3 to check, 12 that change");
    expect(listOf(["web", "api", "worker"])).toBe("web, api and worker");

    await switchLanguage("de", { load: translated });
    expect(formatList(["web", "api", "worker"])).toBe("web, api und worker");
    await switchLanguage("ja", { load: translated });
    expect(formatList(["web", "api", "worker"])).toBe("web、api、worker");
    await switchLanguage("pseudo");
    expect(formatList(["web", "api", "worker"])).toBe("web, api and worker");
  });

  it("join with or, count the items past a limit, and put elements such as links between the words", async () => {
    expect(formatList(["WSL Containers", "Docker Engine", "Podman"], "or")).toBe("WSL Containers, Docker Engine or Podman");
    expect(formatList(["a", "b", "c", "d", "e"], "and", 3)).toBe("a, b, c and 2 more");
    expect(formatList(["a", "b", "c"], "and", 3)).toBe("a, b and c");
    expect(formatList(["github.com", "pypi.org"], "and", 1)).toBe("github.com and 1 more");
    expect(formatListParts([1, 2, 3])).toEqual([1, ", ", 2, " and ", 3]);
    expect(formatListParts([1])).toEqual([1]);

    await switchLanguage("de", { load: translated });
    expect(formatList(["web", "api"], "or")).toBe("web oder api");
    expect(formatListParts(["x", "y"])).toEqual(["x", " und ", "y"]);
    // Intl's unit lists are for measurements, which Chinese writes with nothing between them; facts get the language's list.
    await switchLanguage("zh-Hans", { load: translated });
    expect(formatList(["3 to check", "12 that change"], "unit")).toBe("3 to check和12 that change");
  });

  it("put a report's counts in one list, still in English's words", () => {
    expect(reportSummary({ objects: 17, check: 1, changed: 12, leftOut: 1, kept: 0 })).toBe("1 to check, 12 that change, 1 left out");
    expect(reportSummary({ objects: 2, check: 0, changed: 0, leftOut: 0, kept: 2 })).toBe("2 kept");
  });
});

describe("whole messages", () => {
  it("say which engines a debug shell works on in one sentence, in any language", async () => {
    await switchLanguage("pseudo");
    expect(worksOnText(["docker", "podman"], engineNames, 4)).toBe(inPseudo("Works on {{engines}}.", { engines: "Docker Engine and Podman" }));
    expect(worksOnText(["wslc", "docker", "podman", "apple"], engineNames, 4)).toBe(pseudo("Works on every Linux engine."));
  });

  it("have a form that starts a sentence instead of a capitalized one", async () => {
    expect([intervalText(120, true), intervalText(60, true), intervalText(30, true), intervalText(120)]).toEqual(["Every 2 hours", "Every hour", "Every 30 minutes", "every 2 hours"]);
    await switchLanguage("pseudo");
    expect(intervalText(120, true)).toBe(inPseudo("Every {{count}} hours", { count: "2" }));
  });

  it("read a test container's marks mid-sentence in its lane's summary, not as lowercased labels", async () => {
    const container = { id: "a".repeat(64), name: "shop-db-1", image: "postgres:17", created: 0, started: 100, ready: 1_100, readyBy: "healthCheck", ryuk: false } as unknown as TestContainer;
    const session = { started: 0, ended: null, lastSeen: 2_000 };
    expect(lanes([container], session, 2_000).lanes[0].summary).toMatch(/: created at .+, started at .+, healthy at .+, still there\.$/);
    await switchLanguage("pseudo");
    expect(lanes([container], session, 2_000).lanes[0].summary).toContain(pseudo("healthy"));
  });
});

describe("jobs", () => {
  const job = (title: string, subject: JobSubject | undefined, more: Partial<Job> = {}): Job => ({ id: title, kind: "task", title, engine: "docker", status: "running", output: [], startedAt: 0, subject, ...more });

  it("are found by what they act on, whatever language their title is in", () => {
    const jobs = [
      job("Remove shop", { of: appSubject("shop"), action: "down" }, { status: "succeeded" }),
      job("[Ŕéɱöṽé šĥöþ]", { of: appSubject("shop"), action: "down" }),
      job("Restart shop", { of: kubeSubject("kind-dev", "k8s/shop/shop"), action: "restart" }),
    ];
    expect(runningOn(jobs, appSubject("shop"), "docker")?.title).toBe("[Ŕéɱöṽé šĥöþ]");
    expect(runningOn(jobs, appSubject("shop"), "podman")).toBeUndefined();
    expect(runningOn(jobs, appSubject("shopfront"))).toBeUndefined();
    // A Kubernetes app's jobs are its context's: the same namespace and name elsewhere aren't busy.
    expect(runningOn(jobs, kubeSubject("kind-dev", "k8s/shop/shop"))?.subject?.action).toBe("restart");
    expect(runningOn(jobs, kubeSubject("prod", "k8s/shop/shop"))).toBeUndefined();
    expect(runningOn([job("Restart shop", undefined)], appSubject("shop"))).toBeUndefined();
  });
});

describe("an image's signature", () => {
  it("leaves out the summary of an unsigned image by its verdict, so the lamp says it once in any language", async () => {
    const unsigned = { verdict: "unsigned" as const, summary: "Not signed" };
    const signed = { verdict: "signed" as const, summary: "Signed by release@example.com" };
    expect([trustSummary(unsigned), trustSummary(signed)]).toEqual([null, "Signed by release@example.com"]);
    await switchLanguage("pseudo");
    // The backend's summary stays English while the lamp's word doesn't, so comparing the two would show both.
    expect(trustLamp({ ...unsigned } as Parameters<typeof trustLamp>[0], false).label).toBe(pseudo("Not signed"));
    expect(trustSummary(unsigned)).toBeNull();
  });
});

describe("a log's formats", () => {
  it("are named in the language shown, though the entries came in before it changed", async () => {
    const { entries } = mergeEntries([], [{ stream: "stdout", timestamp: null, text: "info: Started", flavor: ".NET" }], "c", 10, () => 1);
    const counted = new Map([[entries[0].format!, 1]]);
    expect(formatSummary(counted, String)?.label).toBe("Text · .NET");
    await switchLanguage("pseudo");
    expect(formatSummary(counted, String)?.label).toBe(`${pseudo("Text")} · .NET`);
  });
});
