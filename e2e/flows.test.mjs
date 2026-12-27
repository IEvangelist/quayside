import { describe, expect, it } from "vitest";
import { checkFlow, checkFlows, DEFAULT_NOW, describeStep, exitCode, flowUrl, ipcFailure, ipcMet, junitXml, markdownSummary, mismatch, normalizeStep, selectFlows, shardOf, urlMatches } from "./lib/flow.mjs";

const flow = (over = {}) => ({ id: "pull-image", title: "Pull an image", route: "#/images", steps: [{ click: { role: "button", name: "Pull" } }], ...over });
const call = (seq, cmd, args = {}) => ({ seq, t: seq, cmd, args });

describe("checking flows", () => {
  it("accepts a well-formed flow", () => {
    expect(checkFlow(flow({ scenario: "welcome", os: "mac", flags: ["resource-saver"], steps: [{ expect: { role: "row" }, count: { min: 1 } }, { expectIpc: { cmd: "image_pull", args: { reference: /redis/ } } }, { shot: "pulled" }] }), "core.mjs")).toEqual([]);
  });

  it("names a misspelt step and lists the real ones", () => {
    const [problem] = checkFlow(flow({ steps: [{ clik: { role: "button", name: "Pull" } }] }), "core.mjs");
    expect(problem).toMatch(/^core\.mjs: flow "pull-image", step 1: no step in .*\("clik" isn't one\)\. Steps: go, click/);
  });

  it("names an option a step doesn't take", () => {
    expect(checkFlow(flow({ steps: [{ click: "button", timout: 100 }] }))).toEqual([`flow "pull-image", step 1: click doesn't take "timout" (it takes button, modifiers, double, force, timeout)`]);
  });

  it("rejects a target that's two things at once, and an id that isn't kebab-case", () => {
    const problems = checkFlow(flow({ id: "Pull image", steps: [{ click: { role: "button", text: "Pull" } }] }));
    expect(problems.join("\n")).toMatch(/id is kebab-case/);
    expect(problems.join("\n")).toMatch(/a target needs exactly one of role, text, label, placeholder, css, testId, not role and text/);
  });

  it("points long waits at waitFor and expect", () => {
    expect(checkFlow(flow({ steps: [{ wait: 8000 }] }))[0]).toMatch(/wait 8000 ms is long; wait for what you're waiting on with waitFor or expect/);
  });

  it("catches a scenario set in both the route and the flow", () => {
    expect(checkFlow(flow({ route: "?scenario=long#/images", scenario: "welcome" }))[0]).toMatch(/the scenario is set twice/);
  });

  it("catches the same id in two files", () => {
    expect(checkFlows([{ file: "a.mjs", flow: flow() }, { file: "b.mjs", flow: flow() }])).toEqual([`Flow id "pull-image" is used in a.mjs and b.mjs`]);
  });

  it("accepts options written inside the target, as the spec's shape reads", () => {
    expect(normalizeStep({ expect: { role: "radio", name: "Automatic", count: 0 } })).toEqual({ expect: { role: "radio", name: "Automatic" }, count: 0 });
    expect(normalizeStep({ expect: { role: "switch", name: "Start", state: "disabled" } })).toEqual({ expect: { role: "switch", name: "Start" }, state: "disabled" });
    expect(normalizeStep({ expect: { role: "status", text: "Pulled" } })).toEqual({ expect: { role: "status" }, text: "Pulled" });
    expect(normalizeStep({ expect: { text: "Saved" } })).toEqual({ expect: { text: "Saved" } });
    expect(checkFlow(flow({ steps: [{ expect: { role: "dialog", count: 0 } }, { waitFor: { css: ".splash", state: "detached" } }] }))).toEqual([]);
    expect(describeStep({ expect: { role: "button", name: "Update Now", count: 0 } })).toBe('expect 0 × button "Update Now"');
  });

  it("reads text beside a role in waitFor as it does in expect, and knows read-only fields", () => {
    expect(normalizeStep({ waitFor: { role: "alert", text: "SOCKS proxies aren't supported" } })).toEqual({ waitFor: { role: "alert" }, text: "SOCKS proxies aren't supported" });
    expect(normalizeStep({ waitFor: { text: "connect directly" } })).toEqual({ waitFor: { text: "connect directly" } });
    expect(describeStep({ waitFor: { role: "alert", text: "SOCKS" } })).toBe('wait for alert to read "SOCKS"');
    expect(checkFlow(flow({ steps: [{ waitFor: { role: "alert", text: "SOCKS" } }, { expect: { role: "textbox", name: "HTTP proxy", state: "readonly" } }] }))).toEqual([]);
    expect(checkFlow(flow({ steps: [{ waitFor: { role: "alert", text: "SOCKS", state: "hidden" } }] }))[0]).toMatch(/text doesn't go with state "hidden"/);
  });
});

describe("a flow's URL", () => {
  it("carries the demo switches the flow asks for, the fixed clock and the IPC log", () => {
    const url = new URL(flowUrl("http://127.0.0.1:4000/", flow({ scenario: "long", os: "linux", flags: ["a", "b"], policy: { features: { a: "off" } } })));
    expect(url.hash).toBe("#/images");
    expect(Object.fromEntries(url.searchParams)).toEqual({ scenario: "long", os: "linux", flags: "a,b", policy: '{"features":{"a":"off"}}', now: DEFAULT_NOW, ipclog: "1" });
  });

  it("leaves Windows and the real clock out when asked, and lets the route's own switches win", () => {
    const url = new URL(flowUrl("http://127.0.0.1:4000", flow({ os: "windows", now: null, route: "?scenario=welcome&os=mac#/" })));
    expect(Object.fromEntries(url.searchParams)).toEqual({ scenario: "welcome", os: "mac", ipclog: "1" });
  });

  it("matches a route without a query whatever query the page has, and decodes both sides", () => {
    expect(urlMatches("#/apps/shop", "#/apps/shop?tab=graph")).toBe(true);
    expect(urlMatches("#/apps/shop?tab=logs", "#/apps/shop?tab=graph")).toBe(false);
    expect(urlMatches("#/images/nginx:1.29-alpine", "#/images/nginx%3A1.29-alpine")).toBe(true);
    expect(urlMatches(/^#\/images\//, "#/images/redis")).toBe(true);
  });
});

describe("expectIpc", () => {
  const calls = [call(1, "plugin:event|listen"), call(2, "containers_list", { engine: "wslc" }), call(3, "container_action", { engine: "wslc", id: "shop-web-1", action: "stop" })];

  it("matches on the arguments it names, by value, pattern or function", () => {
    expect(ipcMet(calls, { cmd: "container_action", args: { action: "stop" } })).toBe(true);
    expect(ipcMet(calls, { cmd: "container_action", args: { id: /^shop-/, engine: (e) => e === "wslc" } })).toBe(true);
    expect(ipcMet(calls, { cmd: "container_action", args: { action: "start" } })).toBe(false);
    expect(ipcMet(calls, { cmd: "containers_list", count: 0 })).toBe(false);
    expect(ipcMet(calls, { cmd: "image_pull", count: 0 })).toBe(true);
  });

  it("finds the first difference, nested and in lists", () => {
    expect(mismatch({ spec: { ports: [{ host: 8080 }] } }, { spec: { ports: [{ host: 8081, container: 80 }] } })).toEqual({ path: "spec.ports[0].host", expected: 8080, actual: 8081 });
    expect(mismatch({ ids: ["a"] }, { ids: ["a", "b"] })).toMatchObject({ path: "ids.length", expected: 1, actual: 2 });
    expect(mismatch({ name: "web" }, {})).toMatchObject({ path: "name", actual: undefined });
  });

  it("says where the arguments differ", () => {
    expect(ipcFailure(calls, { cmd: "container_action", args: { action: "start" } }, "since step 2 (click button \"Start\")")).toBe(
      `Expected a call to container_action with { action: "start" } since step 2 (click button "Start"), but none of the 1 container_action call matched:\n  - { engine: "wslc", id: "shop-web-1", action: "stop" }\n    action is "stop", not "start"`,
    );
  });

  it("lists what was called instead, leaving out the plumbing", () => {
    expect(ipcFailure(calls, { cmd: "image_pull" })).toBe("Expected a call to image_pull since the flow started, but image_pull wasn't called. Called: containers_list, container_action.");
  });

  it("says how often a command was called when it shouldn't have been", () => {
    expect(ipcFailure(calls, { cmd: "containers_list", count: 0 })).toBe("Expected no containers_list since the flow started, but it was called 1 time.");
  });
});

describe("choosing flows", () => {
  const entries = ["run-container", "pull-image", "pull-dialog", "switch-engine", "change-theme"].map((id) => ({ fileId: "core", flow: flow({ id }) }));

  it("picks by id, by prefix or by file", () => {
    expect(selectFlows(entries, ["pull"]).map((e) => e.flow.id)).toEqual(["pull-image", "pull-dialog"]);
    expect(selectFlows(entries, ["core"])).toHaveLength(5);
  });

  it("deals shards round-robin, together covering every flow once", () => {
    const shards = [1, 2, 3].map((i) => shardOf(entries, `${i}/3`).map((e) => e.flow.id));
    expect(shards[0]).toEqual(["run-container", "switch-engine"]);
    expect(shards.flat().sort()).toEqual(entries.map((e) => e.flow.id).sort());
    expect(() => shardOf(entries, "4/3")).toThrow(/the index runs from 1 to 3/);
    expect(() => shardOf(entries, "half")).toThrow(/--shard takes <index>\/<total>/);
  });
});

describe("reports", () => {
  const failed = {
    id: "pull-image",
    title: "Pull <an> image",
    file: "e2e/flows/core.mjs",
    fileId: "core",
    status: "failed",
    attempts: 1,
    durationMs: 2500,
    error: { message: 'Expected status to read "Pulled", but it reads "Pulling… 45%".', step: 'expect status to read "Pulled"', stepIndex: 4, steps: 6, hash: "#/images", screenshot: "e2e/_flows/failures/pull-image.png" },
  };
  const passed = { id: "change-theme", title: "Change the theme", file: "e2e/flows/core.mjs", fileId: "core", status: "passed", attempts: 1, durationMs: 1200 };
  const flaky = { ...passed, id: "switch-engine", status: "flaky", attempts: 2, error: { message: "first try failed" } };

  it("writes JUnit with failures escaped", () => {
    const text = junitXml([failed, passed], 3700);
    expect(text).toContain('<testsuites name="flows" tests="2" failures="1" skipped="0" time="3.700">');
    expect(text).toContain('name="pull-image: Pull &lt;an&gt; image" time="2.500"');
    expect(text).toContain("Step 4 of 6: expect status to read &quot;Pulled&quot;");
  });

  it("writes a summary with each failure and how to run it again", () => {
    const text = markdownSummary([failed, passed, flaky], { durationMs: 3700, shard: "1/2" });
    expect(text).toMatch(/^## Flows \(shard 1 of 2\)\n\n✅ 1 passed · ❌ 1 failed · ⚠️ 1 flaky · 4 s · shard 1 of 2/);
    expect(text).toContain("Run it again: `node e2e/flows.mjs --only pull-image --headed`");
    expect(text).toContain("⚠️ flaky on attempt 2");
  });

  it("fails the run on a failed flow, not on a flaky one", () => {
    expect(exitCode([passed, flaky])).toBe(0);
    expect(exitCode([passed, failed])).toBe(1);
  });

  it("describes steps in a few words", () => {
    expect(describeStep({ type: "redis", into: { role: "searchbox", name: "Search images" } })).toBe('type "redis" into searchbox "Search images"');
    expect(describeStep({ expect: { role: "row" }, count: 6 })).toBe("expect 6 × row");
    expect(describeStep({ expectIpc: { cmd: "image_pull", args: { reference: "redis" } } })).toBe('expect image_pull { reference: "redis" }');
    expect(describeStep({ click: { role: "menuitem", name: /^Compare/, within: ".menu" } })).toBe('click menuitem /^Compare/ in ".menu"');
  });
});
