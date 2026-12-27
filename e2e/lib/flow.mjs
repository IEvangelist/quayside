// The flow runner's pure parts (e2e/flows.mjs): checking flows, building their URLs, describing
// steps, matching IPC calls, choosing and sharding flows, and writing the reports. Nothing here
// drives a browser, so `pnpm test` covers it (e2e/flows.test.mjs).

/** Every step a flow can take, with the options each accepts. docs/testing.md describes them. */
export const STEPS = {
  go: ["timeout"],
  click: ["button", "modifiers", "double", "force", "timeout"],
  hover: ["timeout"],
  focus: ["timeout"],
  type: ["into", "delay", "timeout"],
  fill: ["value", "timeout"],
  press: ["on", "timeout"],
  wait: [],
  waitFor: ["state", "text", "timeout"],
  expect: ["state", "count", "text", "value", "attr", "timeout"],
  expectUrl: ["timeout"],
  expectIpc: ["timeout"],
  shot: ["of", "full"],
  axe: [],
  emit: ["payload"],
  run: ["title", "timeout"],
};
/** Steps that do something. An `expectIpc` looks at the calls made since the last of these. */
export const ACTIONS = new Set(["go", "click", "hover", "focus", "type", "fill", "press", "emit", "run"]);
/** Where a flow's clock starts unless it sets `now` (null for the real clock), so its review images read the same on every run. */
export const DEFAULT_NOW = "2026-12-21T16:30:00Z";
export const DEFAULT_VIEWPORT = { width: 1280, height: 800 };
export const STATES = ["visible", "hidden", "attached", "detached", "enabled", "disabled", "checked", "unchecked", "focused", "editable", "readonly", "expanded", "collapsed", "selected", "pressed"];
const WAIT_STATES = ["visible", "hidden", "attached", "detached"];
const FLOW_KEYS = ["id", "title", "route", "flags", "scenario", "os", "policy", "now", "theme", "viewport", "query", "steps", "skip", "timeout", "ignoreErrors", "outcome", "error"];
const TARGET_KINDS = ["role", "text", "label", "placeholder", "css", "testId"];
const TARGET_KEYS = [...TARGET_KINDS, "name", "exact", "hasText", "within", "nth", "value"];
const KEBAB = /^[a-z0-9]+(-[a-z0-9]+)*$/;

const isPlain = (v) => typeof v === "object" && v !== null && !Array.isArray(v) && !(v instanceof RegExp);
const isText = (v) => typeof v === "string" || v instanceof RegExp;

// ───────────── Describing ─────────────

/** A value the way a person reads it in a failure: strings quoted, patterns as /x/, objects compact and cut at `max`. */
export function show(value, max = 160) {
  const seen = new WeakSet();
  const walk = (v) => {
    if (v instanceof RegExp) return String(v);
    if (typeof v === "function") return v.name ? `${v.name}()` : "(a function)";
    if (typeof v === "string") return JSON.stringify(v);
    if (v === undefined) return "undefined";
    if (typeof v !== "object" || v === null) return String(v);
    if (seen.has(v)) return "(cycle)";
    seen.add(v);
    if (Array.isArray(v)) return `[${v.map(walk).join(", ")}]`;
    return `{ ${Object.entries(v)
      .map(([k, x]) => `${/^[A-Za-z_$][\w$]*$/.test(k) ? k : JSON.stringify(k)}: ${walk(x)}`)
      .join(", ")} }`.replace("{  }", "{}");
  };
  const text = walk(value);
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

const quoted = (v) => (v instanceof RegExp ? String(v) : JSON.stringify(v));

/** `button "Run"`, `text /Pulled/`, `".splash"`: a target the way failures name it. */
export function describeTarget(target) {
  if (typeof target === "string") return JSON.stringify(target);
  if (!isPlain(target)) return show(target);
  let text;
  if (target.role) text = target.name === undefined ? target.role : `${target.role} ${quoted(target.name)}`;
  else if (target.text !== undefined) text = `text ${quoted(target.text)}`;
  else if (target.label !== undefined) text = `field labelled ${quoted(target.label)}`;
  else if (target.placeholder !== undefined) text = `field with placeholder ${quoted(target.placeholder)}`;
  else if (target.css !== undefined) text = JSON.stringify(target.css);
  else if (target.testId !== undefined) text = `test id ${quoted(target.testId)}`;
  else text = show(target);
  if (target.hasText !== undefined) text += ` with text ${quoted(target.hasText)}`;
  if (target.nth !== undefined) text = `${target.nth === "last" ? "the last" : `number ${target.nth + 1} of the`} ${text}`;
  if (target.within !== undefined) text += ` in ${describeTarget(target.within)}`;
  return text;
}

/** The step's kind: its one key that names a step. */
export const kindOf = (step) => Object.keys(step ?? {}).find((k) => k in STEPS);

/** Options a step also accepts inside its target, as `{ expect: { role: "row", count: 3 } }` reads. */
const NESTED = { expect: ["state", "count", "text", "value", "attr", "timeout"], waitFor: ["state", "text", "timeout"], click: ["button", "modifiers", "double", "force", "timeout"], hover: ["timeout"], focus: ["timeout"] };

/**
 * A step with options written inside its target moved out beside it, so `{ expect: { role: "radio",
 * name: "Dark", state: "checked" } }` and `{ expect: { role: "radio", name: "Dark" }, state: "checked" }`
 * mean the same. `text` stays the target when nothing else names one: `{ expect: { text: "Saved" } }`.
 */
export function normalizeStep(step) {
  const kind = kindOf(step);
  const target = step?.[kind];
  if (!NESTED[kind] || !isPlain(target)) return step;
  const options = NESTED[kind].filter((key) => key in target && !(key === "text" && !TARGET_KINDS.some((k) => k !== "text" && target[k] !== undefined)));
  if (!options.length) return step;
  const rest = Object.fromEntries(Object.entries(target).filter(([key]) => !options.includes(key)));
  const moved = Object.fromEntries(options.filter((key) => step[key] === undefined).map((key) => [key, target[key]]));
  return { ...step, [kind]: rest, ...moved };
}

/** A step in a few words, for progress and failures: `click button "Run"`. */
export function describeStep(raw) {
  const step = normalizeStep(raw);
  const kind = kindOf(step);
  const v = step[kind];
  switch (kind) {
    case "go":
      return `go to ${v}`;
    case "click":
      return `${step.double ? "double-click" : step.button === "right" ? "right-click" : "click"} ${describeTarget(v)}`;
    case "hover":
    case "focus":
      return `${kind} ${describeTarget(v)}`;
    case "type":
      return step.into ? `type ${JSON.stringify(v)} into ${describeTarget(step.into)}` : `type ${JSON.stringify(v)}`;
    case "fill":
      return `fill ${describeTarget(v)} with ${JSON.stringify(step.value ?? v?.value ?? "")}`;
    case "press":
      return step.on ? `press ${v} on ${describeTarget(step.on)}` : `press ${v}`;
    case "wait":
      return `wait ${v} ms`;
    case "waitFor":
      return `wait for ${describeTarget(v)}${step.state && step.state !== "visible" ? ` to be ${step.state}` : ""}${step.text !== undefined ? ` to read ${quoted(step.text)}` : ""}`;
    case "expect":
      return `expect ${describeExpect(step)}`;
    case "expectUrl":
      return `expect the URL ${quoted(v)}`;
    case "expectIpc": {
      const e = ipcExpectation(v);
      const count = e.count === undefined ? "" : e.count === 0 ? "no " : `${e.count} × `;
      return `expect ${count}${e.cmd}${e.args === undefined ? "" : ` ${show(e.args, 100)}`}`;
    }
    case "shot":
      return `shot ${JSON.stringify(v)}`;
    case "axe":
      return isPlain(v) && v.include ? `axe on ${describeTarget(v.include)}` : "axe";
    case "emit":
      return `emit ${v}`;
    case "run":
      return step.title ?? `run ${v.name || "a function"}`;
    default:
      return show(step);
  }
}

function describeExpect(step) {
  const target = describeTarget(step.expect);
  const parts = [];
  if (step.count !== undefined) parts.push(typeof step.count === "number" ? `${step.count} × ${target}` : `${showRange(step.count)} × ${target}`);
  if (step.state) parts.push(`${target} to be ${step.state}`);
  if (step.text !== undefined) parts.push(`${target} to read ${quoted(step.text)}`);
  if (step.value !== undefined) parts.push(`${target} to hold ${quoted(step.value)}`);
  if (step.attr) parts.push(`${target} to have ${show(step.attr, 80)}`);
  return parts.length ? parts.join(", ") : `${target} to be visible`;
}

const showRange = ({ min, max }) => (max === undefined ? `at least ${min}` : min === undefined ? `at most ${max}` : `${min} to ${max}`);

// ───────────── Checking flows ─────────────

function checkTarget(target, where, problems) {
  if (typeof target === "string") {
    if (!target.trim()) problems.push(`${where}: an empty selector`);
    return;
  }
  if (!isPlain(target)) return void problems.push(`${where}: a target is a CSS selector or an object such as { role: "button", name: "Run" }, not ${show(target)}`);
  const kinds = TARGET_KINDS.filter((k) => target[k] !== undefined);
  if (kinds.length !== 1) problems.push(`${where}: a target needs exactly one of ${TARGET_KINDS.join(", ")}, not ${kinds.length ? kinds.join(" and ") : "none"}`);
  for (const key of Object.keys(target)) if (!TARGET_KEYS.includes(key)) problems.push(`${where}: unknown target key "${key}" (use ${TARGET_KEYS.join(", ")})`);
  if (target.name !== undefined && !isText(target.name)) problems.push(`${where}: name is a string or a RegExp`);
  if (target.hasText !== undefined && !isText(target.hasText)) problems.push(`${where}: hasText is a string or a RegExp`);
  if (target.nth !== undefined && target.nth !== "last" && !(Number.isInteger(target.nth) && target.nth >= 0)) problems.push(`${where}: nth is a number from 0, or "last"`);
  if (target.within !== undefined) checkTarget(target.within, `${where} (within)`, problems);
}

function checkStep(raw, where, problems) {
  if (!isPlain(raw)) return void problems.push(`${where}: a step is an object such as { click: { role: "button", name: "Run" } }, not ${show(raw)}`);
  const step = normalizeStep(raw);
  const kinds = Object.keys(step).filter((k) => k in STEPS);
  if (kinds.length !== 1) {
    const unknown = Object.keys(step).filter((k) => !(k in STEPS));
    return void problems.push(
      kinds.length ? `${where}: one step per object, not ${kinds.join(" and ")}` : `${where}: no step in ${show(step, 80)}${unknown.length ? ` ("${unknown[0]}" isn't one)` : ""}. Steps: ${Object.keys(STEPS).join(", ")}`,
    );
  }
  const kind = kinds[0];
  const v = step[kind];
  for (const key of Object.keys(step)) if (key !== kind && !STEPS[kind].includes(key)) problems.push(`${where}: ${kind} doesn't take "${key}"${STEPS[kind].length ? ` (it takes ${STEPS[kind].join(", ")})` : ""}`);
  if (step.timeout !== undefined && !(typeof step.timeout === "number" && step.timeout > 0)) problems.push(`${where}: timeout is milliseconds`);
  switch (kind) {
    case "go":
      if (typeof v !== "string" || !(v.startsWith("#/") || v.startsWith("?"))) problems.push(`${where}: go takes a route such as "#/images" or "?scenario=welcome#/"`);
      break;
    case "click":
    case "hover":
    case "focus":
    case "waitFor":
      checkTarget(v, where, problems);
      if (kind === "waitFor" && step.state !== undefined && !WAIT_STATES.includes(step.state)) problems.push(`${where}: waitFor's state is one of ${WAIT_STATES.join(", ")}`);
      if (kind === "waitFor" && step.text !== undefined) {
        if (!isText(step.text)) problems.push(`${where}: text is a string or a RegExp`);
        else if (step.state === "hidden" || step.state === "detached") problems.push(`${where}: waitFor reads the text of something on the page, so text doesn't go with state "${step.state}"`);
      }
      if (step.button !== undefined && !["left", "right", "middle"].includes(step.button)) problems.push(`${where}: button is left, right or middle`);
      break;
    case "type":
      if (typeof v !== "string") problems.push(`${where}: type takes the text to type`);
      if (step.into !== undefined) checkTarget(step.into, `${where} (into)`, problems);
      break;
    case "fill":
      checkTarget(isPlain(v) ? Object.fromEntries(Object.entries(v).filter(([k]) => k !== "value")) : v, where, problems);
      if (typeof (step.value ?? v?.value) !== "string") problems.push(`${where}: fill needs a value, such as { fill: { label: "Name" }, value: "web" }`);
      break;
    case "press":
      if (typeof v !== "string" || !v) problems.push(`${where}: press takes a key such as "Enter" or "Control+K"`);
      if (step.on !== undefined) checkTarget(step.on, `${where} (on)`, problems);
      break;
    case "wait":
      if (!(typeof v === "number" && v >= 0)) problems.push(`${where}: wait takes milliseconds`);
      else if (v > 5000) problems.push(`${where}: wait ${v} ms is long; wait for what you're waiting on with waitFor or expect, which retry until it shows`);
      break;
    case "expect":
      checkTarget(v, where, problems);
      if (step.state !== undefined && !STATES.includes(step.state)) problems.push(`${where}: state is one of ${STATES.join(", ")}`);
      if (step.count !== undefined && !(Number.isInteger(step.count) && step.count >= 0) && !(isPlain(step.count) && (step.count.min !== undefined || step.count.max !== undefined)))
        problems.push(`${where}: count is a number or { min, max }`);
      if (step.text !== undefined && !isText(step.text)) problems.push(`${where}: text is a string or a RegExp`);
      if (step.value !== undefined && !isText(step.value)) problems.push(`${where}: value is a string or a RegExp`);
      if (step.attr !== undefined && !isPlain(step.attr)) problems.push(`${where}: attr is an object of attribute names and values`);
      break;
    case "expectUrl":
      if (!isText(v)) problems.push(`${where}: expectUrl takes a route such as "#/images" or a RegExp`);
      break;
    case "expectIpc": {
      const e = ipcExpectation(v);
      if (typeof e.cmd !== "string" || !e.cmd) problems.push(`${where}: expectIpc takes a command name, or { cmd, args, count }`);
      if (e.count !== undefined && !(Number.isInteger(e.count) && e.count >= 0)) problems.push(`${where}: expectIpc's count is a number`);
      if (isPlain(v)) for (const key of Object.keys(v)) if (!["cmd", "command", "args", "count"].includes(key)) problems.push(`${where}: expectIpc doesn't take "${key}" (it takes cmd, args, count)`);
      break;
    }
    case "shot":
      if (typeof v !== "string" || !KEBAB.test(v)) problems.push(`${where}: shot takes a kebab-case name, such as "pull-dialog"`);
      if (step.of !== undefined) checkTarget(step.of, `${where} (of)`, problems);
      break;
    case "axe":
      if (v !== true && !isPlain(v)) problems.push(`${where}: axe is true, or { include, exclude, disable }`);
      if (isPlain(v)) {
        for (const key of Object.keys(v)) if (!["include", "exclude", "disable"].includes(key)) problems.push(`${where}: axe doesn't take "${key}" (it takes include, exclude, disable)`);
        for (const key of ["include", "exclude"]) if (v[key] !== undefined && typeof v[key] !== "string") problems.push(`${where}: axe's ${key} is a CSS selector`);
        if (v.disable !== undefined && !(Array.isArray(v.disable) && v.disable.every((r) => typeof r === "string"))) problems.push(`${where}: axe's disable is a list of rule ids`);
      }
      break;
    case "emit":
      if (typeof v !== "string" || !v) problems.push(`${where}: emit takes an event name such as "engine://event"`);
      break;
    case "run":
      if (typeof v !== "function") problems.push(`${where}: run takes a function, async ({ page }) => { … }`);
      break;
  }
}

/** What's wrong with a flow, as sentences that say where; empty when it's fine to run. */
export function checkFlow(flow, file = "") {
  const problems = [];
  const at = `${file ? `${file}: ` : ""}flow ${typeof flow?.id === "string" ? `"${flow.id}"` : "(no id)"}`;
  if (!isPlain(flow)) return [`${file}: a flow is an object, not ${show(flow)}`];
  if (typeof flow.id !== "string" || !KEBAB.test(flow.id)) problems.push(`${at}: id is kebab-case, such as "pull-image"`);
  if (typeof flow.title !== "string" || !flow.title.trim()) problems.push(`${at}: needs a title saying what the person does`);
  if (typeof flow.route !== "string" || !/^(\?[^#]*)?#\//.test(flow.route)) problems.push(`${at}: route is where the flow starts, such as "#/containers"`);
  for (const key of Object.keys(flow)) if (!FLOW_KEYS.includes(key)) problems.push(`${at}: unknown key "${key}"`);
  if (flow.flags !== undefined && flow.flags !== "all" && !(Array.isArray(flow.flags) && flow.flags.every((f) => typeof f === "string" && f)))
    problems.push(`${at}: flags is a list of flag ids, or "all"`);
  if (flow.os !== undefined && !["windows", "mac", "linux"].includes(flow.os)) problems.push(`${at}: os is windows, mac or linux`);
  if (flow.theme !== undefined && !["light", "dark"].includes(flow.theme)) problems.push(`${at}: theme is light or dark`);
  if (flow.scenario !== undefined && (typeof flow.scenario !== "string" || !flow.scenario)) problems.push(`${at}: scenario is a scenario id`);
  if (typeof flow.route === "string" && flow.scenario !== undefined && /[?&]scenario=/.test(flow.route.split("#")[0])) problems.push(`${at}: the scenario is set twice, in route and scenario`);
  if (flow.now !== undefined && flow.now !== null && Number.isNaN(Date.parse(flow.now))) problems.push(`${at}: now is an ISO time such as "${DEFAULT_NOW}", or null for the real clock`);
  if (flow.viewport !== undefined && !(isPlain(flow.viewport) && flow.viewport.width > 0 && flow.viewport.height > 0)) problems.push(`${at}: viewport is { width, height }`);
  if (flow.timeout !== undefined && !(typeof flow.timeout === "number" && flow.timeout > 0)) problems.push(`${at}: timeout is milliseconds`);
  if (flow.ignoreErrors !== undefined && !(Array.isArray(flow.ignoreErrors) && flow.ignoreErrors.every(isText))) problems.push(`${at}: ignoreErrors is a list of strings or RegExps`);
  if (flow.outcome !== undefined && !["pass", "fail"].includes(flow.outcome)) problems.push(`${at}: outcome is pass or fail (self-test flows only)`);
  if (!Array.isArray(flow.steps) || flow.steps.length === 0) problems.push(`${at}: needs steps`);
  else flow.steps.forEach((step, i) => checkStep(step, `${at}, step ${i + 1}`, problems));
  return problems;
}

/** Problems across every flow: each one's own, and ids used twice. `entries` are `{ file, flow }`. */
export function checkFlows(entries) {
  const problems = entries.flatMap(({ file, flow }) => checkFlow(flow, file));
  const seen = new Map();
  for (const { file, flow } of entries) {
    if (typeof flow?.id !== "string") continue;
    if (seen.has(flow.id)) problems.push(`Flow id "${flow.id}" is used in ${seen.get(flow.id)} and ${file}`);
    else seen.set(flow.id, file);
  }
  return problems;
}

// ───────────── URLs ─────────────

/**
 * The URL a flow starts at: its route's hash, with the demo switches it asks for (scenario, os,
 * flags, policy, the clock) and `ipclog=1`, so `expectIpc` can read the calls. Switches written
 * into `route` itself (`?scenario=welcome#/`) win over the flow's.
 */
export function flowUrl(base, flow, route = flow.route) {
  const hashAt = route.indexOf("#");
  const own = new URLSearchParams(route.startsWith("?") ? route.slice(1, hashAt >= 0 ? hashAt : undefined) : "");
  const hash = hashAt >= 0 ? route.slice(hashAt) : "#/";
  const search = new URLSearchParams();
  if (flow.scenario) search.set("scenario", flow.scenario);
  if (flow.os && flow.os !== "windows") search.set("os", flow.os);
  if (flow.flags !== undefined) search.set("flags", flow.flags === "all" ? "all" : flow.flags.join(","));
  if (flow.policy !== undefined) search.set("policy", typeof flow.policy === "string" ? flow.policy : JSON.stringify(flow.policy));
  if (flow.now !== null) search.set("now", flow.now ?? DEFAULT_NOW);
  for (const [k, v] of Object.entries(flow.query ?? {})) search.set(k, String(v));
  for (const [k, v] of own) search.set(k, v);
  search.set("ipclog", "1");
  return `${base.endsWith("/") ? base : `${base}/`}?${search}${hash}`;
}

/** Whether the page's `hash` is the route `expected` names: a route without a query matches any query. */
export function urlMatches(expected, hash) {
  const decode = (s) => {
    try {
      return decodeURIComponent(s);
    } catch {
      return s;
    }
  };
  const actual = decode(hash);
  if (expected instanceof RegExp) return expected.test(actual) || expected.test(hash);
  const want = decode(expected);
  return actual === want || (!want.includes("?") && actual.split("?")[0] === want);
}

// ───────────── IPC ─────────────

/** `"image_pull"` or `{ cmd, args, count }`, in one shape. */
export function ipcExpectation(v) {
  if (typeof v === "string") return { cmd: v };
  if (!isPlain(v)) return {};
  return { cmd: v.cmd ?? v.command, args: v.args, count: v.count };
}

/**
 * Where `actual` first differs from `expected`, or null when it matches. Objects match when every
 * key `expected` names matches (others may be there too); lists match item by item; a RegExp
 * tests text; a function is asked.
 */
export function mismatch(expected, actual, path = "") {
  const at = path || "the arguments";
  if (typeof expected === "function") return expected(actual) ? null : { path: at, expected, actual };
  if (expected instanceof RegExp) return typeof actual === "string" || typeof actual === "number" ? (expected.test(String(actual)) ? null : { path: at, expected, actual }) : { path: at, expected, actual };
  if (Array.isArray(expected)) {
    if (!Array.isArray(actual)) return { path: at, expected, actual };
    if (actual.length !== expected.length) return { path: `${at}.length`, expected: expected.length, actual: actual.length };
    for (let i = 0; i < expected.length; i++) {
      const m = mismatch(expected[i], actual[i], `${path}[${i}]`);
      if (m) return m;
    }
    return null;
  }
  if (isPlain(expected)) {
    if (!isPlain(actual)) return { path: at, expected, actual };
    for (const [key, want] of Object.entries(expected)) {
      const m = mismatch(want, actual[key], path ? `${path}.${key}` : key);
      if (m) return m;
    }
    return null;
  }
  if (expected === undefined) return actual === undefined || actual === null ? null : { path: at, expected, actual };
  return Object.is(expected, actual) ? null : { path: at, expected, actual };
}

/** The calls to `cmd` that match `args`. */
export const matchingCalls = (calls, { cmd, args }) => calls.filter((c) => c.cmd === cmd && (args === undefined || !mismatch(args, c.args)));

/** Whether the calls meet the expectation: at least one match, or exactly `count`. */
export function ipcMet(calls, expectation) {
  const n = matchingCalls(calls, expectation).length;
  return expectation.count === undefined ? n > 0 : n === expectation.count;
}

const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** Why the calls don't meet the expectation, naming what was called instead and where it differed. */
export function ipcFailure(calls, expectation, since = "since the flow started") {
  const { cmd, args, count } = expectation;
  const want = args === undefined ? cmd : `${cmd} with ${show(args, 120)}`;
  const same = calls.filter((c) => c.cmd === cmd);
  const matched = matchingCalls(calls, expectation);
  if (count !== undefined && matched.length > 0) return `Expected ${count === 0 ? "no" : count} ${want} ${since}, but it was called ${plural(matched.length, "time")}.`;
  if (same.length === 0) {
    const others = new Map();
    for (const c of calls) if (!c.cmd.startsWith("plugin:")) others.set(c.cmd, (others.get(c.cmd) ?? 0) + 1);
    const list = [...others].map(([name, n]) => (n > 1 ? `${name} ×${n}` : name));
    return `Expected ${count === undefined ? "a call to" : `${count} ×`} ${want} ${since}, but ${cmd} wasn't called. ${list.length ? `Called: ${list.slice(0, 20).join(", ")}${list.length > 20 ? ", …" : ""}.` : "Nothing was called."}`;
  }
  const lines = same.slice(-3).map((c) => {
    const m = mismatch(args, c.args);
    return `  - ${show(c.args, 200)}${m ? `\n    ${m.path} is ${show(m.actual, 80)}, not ${show(m.expected, 80)}` : ""}`;
  });
  return `Expected ${count === undefined ? "a call to" : `${count} ×`} ${want} ${since}, but none of the ${plural(same.length, `${cmd} call`)} matched${same.length > 3 ? " (the last 3)" : ""}:\n${lines.join("\n")}`;
}

// ───────────── Choosing flows ─────────────

/** Flows whose id or file id is one of `only`, starts with it and a dash, or contains it. */
export function selectFlows(entries, only) {
  if (!only?.length) return entries;
  const hit = (id, o) => id === o || id.startsWith(`${o}-`) || id.includes(o);
  return entries.filter(({ fileId, flow }) => only.some((o) => hit(flow.id, o) || hit(fileId ?? "", o)));
}

/** `"2/3"` → the second of three shares, dealt round-robin so long and short flows spread out. */
export function shardOf(entries, spec) {
  if (!spec) return entries;
  const match = /^(\d+)\/(\d+)$/.exec(spec);
  if (!match) throw new Error(`--shard takes <index>/<total>, such as 1/3, not "${spec}"`);
  const [index, total] = [Number(match[1]), Number(match[2])];
  if (total < 1 || index < 1 || index > total) throw new Error(`--shard ${spec}: the index runs from 1 to ${total}`);
  return entries.filter((_, i) => i % total === index - 1);
}

// ───────────── Reports ─────────────

export function totals(results) {
  const count = (status) => results.filter((r) => r.status === status).length;
  return { total: results.length, passed: count("passed"), failed: count("failed"), flaky: count("flaky"), skipped: count("skipped") };
}

/** 1 when any flow failed, after retries. */
export const exitCode = (results) => (results.some((r) => r.status === "failed") ? 1 : 0);

const xml = (s) =>
  String(s)
    .replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/g, "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
const seconds = (ms) => (ms / 1000).toFixed(3);

/** The failure as one block of text: where it stopped, why, and what to look at. */
export function failureText(result) {
  const e = result.error;
  if (!e) return "";
  const lines = [];
  if (e.step) lines.push(`Step ${e.stepIndex} of ${e.steps}: ${e.step}`);
  lines.push(e.message);
  if (e.hash) lines.push(`At ${e.hash}`);
  if (e.pageErrors?.length) lines.push(`Page errors:\n${e.pageErrors.map((m) => `  - ${m}`).join("\n")}`);
  if (e.ipc?.length) lines.push(`Last IPC calls:\n${e.ipc.map((c) => `  - ${c.cmd} ${show(c.args, 140)}`).join("\n")}`);
  if (e.screenshot) lines.push(`Screenshot: ${e.screenshot}`);
  if (e.trace) lines.push(`Trace: ${e.trace} (open with npx playwright show-trace)`);
  return lines.join("\n");
}

/** JUnit XML: one suite per flow file, one case per flow. */
export function junitXml(results, durationMs) {
  const t = totals(results);
  const byFile = new Map();
  for (const r of results) byFile.set(r.fileId, [...(byFile.get(r.fileId) ?? []), r]);
  const suites = [...byFile].map(([fileId, list]) => {
    const s = totals(list);
    const time = list.reduce((n, r) => n + r.durationMs, 0);
    const cases = list.map((r) => {
      const head = `    <testcase classname="flows.${xml(fileId)}" name="${xml(`${r.id}: ${r.title}`)}" time="${seconds(r.durationMs)}"`;
      if (r.status === "failed") return `${head}>\n      <failure message="${xml(r.error?.message ?? "failed")}">${xml(failureText(r))}</failure>\n    </testcase>`;
      if (r.status === "skipped") return `${head}>\n      <skipped message="${xml(r.skip ?? "skipped")}"/>\n    </testcase>`;
      if (r.status === "flaky") return `${head}>\n      <system-out>${xml(`Passed on attempt ${r.attempts}. The first attempt failed:\n${failureText(r)}`)}</system-out>\n    </testcase>`;
      return `${head}/>`;
    });
    return `  <testsuite name="${xml(fileId)}" tests="${s.total}" failures="${s.failed}" skipped="${s.skipped}" time="${seconds(time)}">\n${cases.join("\n")}\n  </testsuite>`;
  });
  return `<?xml version="1.0" encoding="UTF-8"?>\n<testsuites name="flows" tests="${t.total}" failures="${t.failed}" skipped="${t.skipped}" time="${seconds(durationMs)}">\n${suites.join("\n")}\n</testsuites>\n`;
}

const ICON = { passed: "✅", failed: "❌", flaky: "⚠️", skipped: "⏭️" };

/** The Markdown summary CI adds to the run's page: a line of totals, every flow, then each failure. */
export function markdownSummary(results, { durationMs, shard } = {}) {
  const t = totals(results);
  const head = [`✅ ${t.passed} passed`, `❌ ${t.failed} failed`, ...(t.flaky ? [`⚠️ ${t.flaky} flaky`] : []), ...(t.skipped ? [`⏭️ ${t.skipped} skipped`] : []), `${Math.round((durationMs ?? 0) / 1000)} s`, ...(shard ? [`shard ${shard.replace("/", " of ")}`] : [])];
  const out = [`## Flows${shard ? ` (shard ${shard.replace("/", " of ")})` : ""}`, "", head.join(" · "), ""];
  if (results.length) {
    out.push("| Flow | Result | Time |", "|---|---|---|");
    for (const r of results) out.push(`| \`${r.fileId}\` › ${r.title.replace(/\|/g, "&#124;")} (\`${r.id}\`) | ${ICON[r.status]} ${r.status}${r.attempts > 1 ? ` on attempt ${r.attempts}` : ""} | ${(r.durationMs / 1000).toFixed(1)} s |`);
  } else out.push("No flows in this run.");
  for (const r of results.filter((x) => x.status === "failed" || x.status === "flaky")) {
    out.push("", `### ${ICON[r.status]} ${r.title} (\`${r.id}\`)`, "", "```text", failureText(r), "```", "", `Run it again: \`node e2e/flows.mjs --only ${r.id} --headed\``);
  }
  return `${out.join("\n")}\n`;
}
