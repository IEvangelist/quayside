import { describe, expect, it } from "vitest";
import { FIRED_RECENTLY_MS, firingHref, firingSentence, ruleState, rulesFor, whenWords, type AlertFiring, type AlertRuleView, type AlertsView } from "../lib/logalerts";
import { firingNotice } from "../components/logs/LogAlertsListener";

const firing = (over: Partial<AlertFiring> = {}): AlertFiring => ({
  rule: "r1",
  ruleName: "Checkout errors",
  at: 1_000,
  engine: "docker",
  scope: { kind: "app", name: "shop" },
  container: "shop-api-1",
  containerId: "abc123",
  kind: "atLeast",
  matches: 4,
  minutes: 10,
  query: "level>=error service:api",
  lines: [],
  changes: [],
  ...over,
});

const rule = (over: Partial<AlertRuleView> = {}): AlertRuleView => ({
  id: "r1",
  name: "Checkout errors",
  scope: { kind: "app", name: "shop" },
  query: "level>=error",
  when: { kind: "atLeast", count: 3, minutes: 10 },
  enabled: true,
  createdMs: 0,
  status: { following: ["shop-api-1"], fired: [] },
  ...over,
});

describe("alert rules", () => {
  it("say when they fire in words", () => {
    expect(whenWords({ kind: "atLeast", count: 1, minutes: 1 })).toBe("at least 1 match in 1 minute");
    expect(whenWords({ kind: "atLeast", count: 5, minutes: 10 })).toBe("at least 5 matches in 10 minutes");
    expect(whenWords({ kind: "none", minutes: 5 })).toBe("no match for 5 minutes");
  });

  it("put a firing in one sentence, with or without where, as the notification reads", () => {
    expect(firingSentence(firing())).toBe("4 lines matched level>=error service:api within 10 minutes on shop-api-1.");
    expect(firingSentence(firing({ kind: "none", matches: 0, minutes: 5, container: undefined }), false)).toBe("No line matched level>=error service:api for 5 minutes.");
    expect(firingNotice(firing({ kind: "none", container: undefined }))).toEqual({ title: "Checkout errors fired on shop", body: "No line matched level>=error service:api for 10 minutes." });
  });

  it("link a firing to the Logs tab it watches, with its query", () => {
    expect(firingHref(firing())).toBe("/apps/shop?tab=logs&q=level%3E%3Derror%20service%3Aapi");
    expect(firingHref(firing({ scope: { kind: "container", name: "web 1" }, containerId: undefined, container: "web 1", query: "x" }))).toBe("/containers/web%201?tab=logs&q=x");
  });

  it("show a container its own rules and its app's", () => {
    const view: AlertsView = {
      on: true,
      rules: [rule(), rule({ id: "r2", scope: { kind: "container", name: "shop-api-1" } }), rule({ id: "r3", scope: { kind: "container", name: "shop-web-1" } }), rule({ id: "r4", scope: { kind: "app", name: "blog" } })],
    };
    expect(rulesFor(view, "shop-api-1", "shop").map((r) => r.id)).toEqual(["r1", "r2"]);
    expect(rulesFor(view, null, "shop").map((r) => r.id)).toEqual(["r1"]);
    expect(rulesFor(undefined, "shop-api-1", "shop")).toEqual([]);
  });

  it("tell their state for the lamp", () => {
    const now = 10 * 60 * 60_000;
    expect(ruleState(rule(), false, now)).toBe("off");
    expect(ruleState(rule({ enabled: false }), true, now)).toBe("paused");
    expect(ruleState(rule(), true, now)).toBe("watching");
    expect(ruleState(rule({ status: { following: [], fired: [] } }), true, now)).toBe("waiting");
    expect(ruleState(rule({ status: { following: [], fired: [firing({ at: now - 60_000 })] } }), true, now)).toBe("fired");
    expect(ruleState(rule({ status: { following: ["a"], fired: [firing({ at: now - FIRED_RECENTLY_MS - 1 })] } }), true, now)).toBe("watching");
  });
});
