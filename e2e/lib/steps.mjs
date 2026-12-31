// The flow runner's browser side: finding targets and running each step against the demo, with
// failures that say what was expected, what the page showed instead and what it has nearby.
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./demo.mjs";
import { describeTarget, flowUrl, ipcExpectation, ipcFailure, ipcMet, kindOf, normalizeStep, show, STEPS, urlMatches } from "./flow.mjs";

/** A step that didn't hold. Its message is what the report shows. */
export class FlowError extends Error {}

export const TIMEOUTS = { action: 10_000, expect: 5_000, ready: 20_000 };

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const secs = (ms) => `${(ms / 1000).toFixed(ms < 1000 ? 1 : 0)} s`;
const quoted = (v) => (v instanceof RegExp ? String(v) : JSON.stringify(v));
const squash = (s) => String(s ?? "").replace(/\s+/g, " ").trim();
const cut = (s, n = 200) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);
const isPlain = (v) => typeof v === "object" && v !== null && !Array.isArray(v) && !(v instanceof RegExp);

/**
 * Each element's text as it shows, once every one has painted. Rows with `content-visibility: auto`,
 * such as a confirmation's, skip painting until they're laid out in view, and read as empty until then.
 */
export async function paintedTexts(locator, timeout = TIMEOUTS.expect) {
  const until = Date.now() + timeout;
  for (;;) {
    const texts = await locator.allInnerTexts();
    if ((texts.length && texts.every((text) => text.trim())) || Date.now() > until) return texts;
    await sleep(100);
  }
}

/** Every element a target matches, as a Playwright locator. */
export function locate(page, target) {
  if (typeof target === "string") return page.locator(target);
  const scope = target.within !== undefined ? single(page, target.within) : page;
  const exact = target.exact === undefined ? {} : { exact: target.exact };
  let loc;
  if (target.role) loc = scope.getByRole(target.role, { ...(target.name === undefined ? {} : { name: target.name }), ...exact });
  else if (target.text !== undefined) loc = scope.getByText(target.text, exact);
  else if (target.label !== undefined) loc = scope.getByLabel(target.label, exact);
  else if (target.placeholder !== undefined) loc = scope.getByPlaceholder(target.placeholder, exact);
  else if (target.testId !== undefined) loc = scope.getByTestId(target.testId);
  else loc = scope.locator(target.css);
  if (target.hasText !== undefined) loc = loc.filter({ hasText: target.hasText });
  return target.nth === "last" ? loc.last() : target.nth !== undefined ? loc.nth(target.nth) : loc;
}

/** The one element a step acts on: the first match, unless the target picks another with `nth`. */
export function single(page, target) {
  const loc = locate(page, target);
  return isPlain(target) && target.nth !== undefined ? loc : loc.first();
}

/**
 * The element a person looking at the screen would mean: the first visible match, and with a dialog
 * open, the dialog's own (its "Close", not the title bar's). A target with `nth` or `within` says
 * which it means itself.
 */
async function pick(page, target) {
  if (isPlain(target) && (target.nth !== undefined || target.within !== undefined)) return single(page, target);
  const loc = locate(page, target);
  const index = await loc
    .evaluateAll((els) => {
      const shown = els.map((el, i) => [el, i]).filter(([el]) => el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden");
      if (!shown.length) return 0;
      for (const dialog of [...document.querySelectorAll("[role=dialog], [role=alertdialog], dialog[open]")].reverse()) {
        const inside = shown.find(([el]) => dialog.contains(el));
        if (inside) return inside[1];
      }
      return shown[0][1];
    })
    .catch(() => 0);
  return loc.nth(index);
}

/** Names of the visible elements sharing a missing target's role, so a renamed control is easy to spot. */
async function nearby(page, target) {
  if (!isPlain(target) || !target.role) return "";
  const names = await locate(page, { role: target.role, ...(target.within === undefined ? {} : { within: target.within }) })
    .evaluateAll((els) => {
      const text = (el) => (el.innerText ?? el.textContent ?? "").replace(/\s+/g, " ").trim();
      const name = (el) => {
        const label = el.getAttribute("aria-label");
        if (label) return label.trim();
        const by = el.getAttribute("aria-labelledby");
        if (by) return by.split(/\s+/).map((id) => document.getElementById(id)).filter(Boolean).map(text).join(" ");
        if (el.labels?.length) return [...el.labels].map(text).join(" ");
        return text(el) || el.getAttribute("title") || el.getAttribute("placeholder") || "";
      };
      return els.filter((el) => el.getClientRects().length > 0).map(name);
    })
    .catch(() => []);
  const unique = [...new Set(names.filter(Boolean).map((n) => (n.length > 60 ? `${n.slice(0, 59)}…` : n)))];
  if (!unique.length) return ` There's no visible ${target.role} at all.`;
  return ` Visible ${target.role}s: ${unique
    .slice(0, 15)
    .map((n) => JSON.stringify(n))
    .join(", ")}${unique.length > 15 ? `, and ${unique.length - 15} more` : ""}.`;
}

/** Waits for a target to be visible (or another state) and returns it, or fails saying what's there. */
async function present(page, target, timeout, state = "visible") {
  const all = locate(page, target);
  try {
    if (state === "visible") await all.filter({ visible: true }).first().waitFor({ state, timeout });
    else await single(page, target).waitFor({ state, timeout });
    return state === "visible" ? await pick(page, target) : single(page, target);
  } catch {
    const count = await all.count().catch(() => 0);
    if (count > 0 && state === "visible") throw new FlowError(`${describeTarget(target)} is on the page but not visible after ${secs(timeout)}.`);
    if (count > 0) throw new FlowError(`${describeTarget(target)} didn't become ${state} within ${secs(timeout)}.`);
    throw new FlowError(`No ${describeTarget(target)} after ${secs(timeout)}.${await nearby(page, target)}`);
  }
}

/** Turns Playwright's long action errors into the reason that matters. */
async function actionFailed(error, loc, verb, target) {
  if (error instanceof FlowError) return error;
  const enabled = await loc.isEnabled({ timeout: 500 }).catch(() => true);
  if (!enabled) return new FlowError(`Couldn't ${verb} ${describeTarget(target)}: it stayed disabled.`);
  const lines = String(error.message).split("\n");
  const reason = [...lines].reverse().find((l) => /intercepts pointer events|not stable|not visible|outside of the viewport|detached/.test(l));
  const cover = await loc
    .evaluate((el) => {
      const r = el.getBoundingClientRect();
      const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
      if (!hit || el.contains(hit) || hit.contains(el)) return null;
      const label = hit.getAttribute("aria-label") ?? hit.closest("[role=dialog], [role=alertdialog]")?.getAttribute("aria-label");
      return `${hit.localName}${hit.classList.length ? `.${[...hit.classList].slice(0, 2).join(".")}` : ""}${label ? ` "${label}"` : ""}`;
    }, null, { timeout: 500 })
    .catch(() => null);
  if (cover) return new FlowError(`Couldn't ${verb} ${describeTarget(target)}: ${cover} covers it. Scope the target with within if you meant another match.`);
  return new FlowError(`Couldn't ${verb} ${describeTarget(target)}: ${squash(reason ?? lines[0])}`);
}

/** Retries `check` (which returns null when it holds, or why not) until it holds or time runs out; then the last reason. */
async function until(check, timeout) {
  const end = Date.now() + timeout;
  for (;;) {
    // The page can change under a check, such as an element it was reading going away: look again.
    const why = await check().catch((e) => (e instanceof FlowError ? e.message : `The page changed while it was being checked: ${squash(String(e?.message ?? e).split("\n")[0])}`));
    if (!why) return null;
    if (Date.now() >= end) return why;
    await sleep(100);
  }
}

const fail = (why) => {
  if (why) throw new FlowError(why);
};

async function stateProblem(el, state, target) {
  const name = describeTarget(target);
  const count = await el.count();
  if (state === "hidden") return (await el.isHidden()) ? null : `Expected ${name} to be hidden, but it's visible.`;
  if (state === "detached") return count === 0 ? null : `Expected no ${name}, but it's there.`;
  if (count === 0) return `No ${name}.`;
  const aria = (attr) => el.getAttribute(attr, { timeout: 1000 });
  switch (state) {
    case "visible":
      return (await el.isVisible()) ? null : `${name} is on the page but not visible.`;
    case "attached":
      return null;
    case "enabled":
      return (await el.isEnabled({ timeout: 1000 })) ? null : `Expected ${name} to be enabled, but it's disabled.`;
    case "disabled":
      return (await el.isDisabled({ timeout: 1000 })) ? null : `Expected ${name} to be disabled, but it's enabled.`;
    case "checked":
    case "unchecked": {
      const checked = await el.isChecked({ timeout: 1000 }).catch(async () => (await aria("aria-checked")) === "true");
      return checked === (state === "checked") ? null : `Expected ${name} to be ${state}, but it's ${checked ? "checked" : "unchecked"}.`;
    }
    case "focused": {
      const focused = await el.evaluate((e) => e === document.activeElement || e.contains(document.activeElement));
      if (focused) return null;
      const where = await el.page().evaluate(() => {
        const a = document.activeElement;
        if (!a || a === document.body) return "nothing";
        const words = (s) => (s ?? "").replace(/\s+/g, " ").trim();
        const by = a.getAttribute("aria-labelledby");
        const name =
          a.getAttribute("aria-label") ||
          (by ? by.split(/\s+/).map((id) => words(document.getElementById(id)?.innerText)).join(" ") : "") ||
          (a.labels?.length ? words(a.labels[0].innerText) : "") ||
          words(a.innerText).slice(0, 50);
        return `${a.getAttribute("role") ?? a.localName}${name ? ` ${JSON.stringify(name)}` : ""}`;
      });
      return `Expected ${name} to have focus, but focus is on ${where}.`;
    }
    case "editable":
      return (await el.isEditable({ timeout: 1000 })) ? null : `Expected ${name} to be editable, but it's read-only or disabled.`;
    case "readonly": {
      const readOnly = await el.evaluate((e) => e.readOnly === true || e.getAttribute("aria-readonly") === "true");
      return readOnly ? null : `Expected ${name} to be read-only, but it ${(await el.isDisabled({ timeout: 1000 })) ? "is disabled instead" : "can be edited"}.`;
    }
    case "expanded":
    case "collapsed": {
      const expanded = (await aria("aria-expanded")) === "true";
      return expanded === (state === "expanded") ? null : `Expected ${name} to be ${state}, but it's ${expanded ? "expanded" : "collapsed"}.`;
    }
    case "selected": {
      const selected = (await aria("aria-selected")) === "true" || (await el.evaluate((e) => e.selected === true));
      return selected ? null : `Expected ${name} to be selected, but it isn't.`;
    }
    case "pressed":
      return (await aria("aria-pressed")) === "true" ? null : `Expected ${name} to be pressed, but it isn't.`;
    default:
      return `Unknown state "${state}".`;
  }
}

const inRange = (n, want) => (typeof want === "number" ? n === want : (want.min === undefined || n >= want.min) && (want.max === undefined || n <= want.max));
const countText = (want) => (typeof want === "number" ? String(want) : want.max === undefined ? `at least ${want.min}` : want.min === undefined ? `at most ${want.max}` : `${want.min} to ${want.max}`);
const textHolds = (want, actual) => (want instanceof RegExp ? want.test(actual) : actual.includes(squash(want)));

async function expectProblem(page, step) {
  const target = step.expect;
  const name = describeTarget(target);
  if (step.count !== undefined) {
    const n = await locate(page, target).count();
    if (!inRange(n, step.count)) return `Expected ${countText(step.count)} × ${name}, found ${n}.`;
  }
  // With text to read and several matches on screen, the step is about the one that reads it.
  let shown = null;
  let el;
  if (step.text !== undefined && !(isPlain(target) && target.nth !== undefined)) {
    const all = locate(page, target);
    shown = await all
      .evaluateAll((els) => els.flatMap((e, i) => (e.getClientRects().length > 0 && getComputedStyle(e).visibility !== "hidden" ? [{ i, text: e.innerText ?? e.textContent ?? "" }] : [])))
      .catch(() => []);
    const reading = shown.find((s) => textHolds(step.text, squash(s.text)));
    el = reading ? all.nth(reading.i) : await pick(page, target);
  } else el = await pick(page, target);
  const checksContent = step.text !== undefined || step.value !== undefined || step.attr !== undefined;
  const state = step.state ?? (step.count === undefined && !checksContent ? "visible" : undefined);
  if (state) {
    const why = await stateProblem(el, state, target);
    if (why) return why;
  }
  if (!checksContent) return null;
  if ((await el.count()) === 0) return `No ${name}.`;
  if (step.text !== undefined && shown?.length > 1) {
    if (!shown.some((s) => textHolds(step.text, squash(s.text))))
      return `None of the ${shown.length} matches for ${name} reads ${quoted(step.text)}. They read ${shown
        .slice(0, 5)
        .map((s) => JSON.stringify(cut(squash(s.text))))
        .join(", ")}${shown.length > 5 ? ", and more" : ""}.`;
  } else if (step.text !== undefined) {
    const actual = squash(await el.innerText({ timeout: 1000 }).catch(() => el.textContent({ timeout: 1000 })));
    if (!textHolds(step.text, actual)) return `Expected ${name} to read ${quoted(step.text)}, but it reads ${JSON.stringify(cut(actual))}.`;
  }
  if (step.value !== undefined) {
    const actual = await el.inputValue({ timeout: 1000 }).catch(() => null);
    if (actual === null) return `${name} has no value to check: it isn't a field.`;
    if (!(step.value instanceof RegExp ? step.value.test(actual) : actual === step.value)) return `Expected ${name} to hold ${quoted(step.value)}, but it holds ${JSON.stringify(cut(actual))}.`;
  }
  for (const [attr, want] of Object.entries(step.attr ?? {})) {
    const actual = await el.getAttribute(attr, { timeout: 1000 });
    const holds = want === null ? actual === null : want === true ? actual !== null : want instanceof RegExp ? actual !== null && want.test(actual) : actual === String(want);
    if (!holds) return `Expected ${name} to have ${attr}=${want === null ? "(none)" : quoted(want)}, but it has ${actual === null ? "none" : JSON.stringify(actual)}.`;
  }
  return null;
}

/** The IPC calls since `mark`, from the demo's log. */
export async function ipcCalls(page, mark = 0) {
  const calls = await page.evaluate((m) => (window.__quaysideIpc ? window.__quaysideIpc.filter((c) => c.seq > m) : null), mark);
  if (calls === null) throw new FlowError("The demo isn't logging IPC calls. Flows open it with ?ipclog=1; rebuild it with pnpm demo:build if the build predates the log.");
  return calls;
}

/** The latest IPC call's number, so `expectIpc` can look only at what comes after. */
export const lastIpc = (page) => page.evaluate(() => window.__quaysideIpc?.at(-1)?.seq ?? 0);

/** Waits for the app to be up: the splash gone, a page in `#main` with its effects run, and the demo's start-up facts in place. */
export async function appReady(page, timeout = TIMEOUTS.ready) {
  await page.waitForSelector(".splash", { state: "detached", timeout }).catch(() => {
    throw new FlowError(`The app didn't finish starting within ${secs(timeout)}: the splash screen is still up.`);
  });
  await page.waitForSelector("#main", { state: "attached", timeout }).catch(() => {
    throw new FlowError(`The app started but showed no page (#main) within ${secs(timeout)}.`);
  });
  // Keyboard shortcuts and listeners attach in effects, after the frame that first paints the page.
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  const demo = await page.evaluate(() => window.__quaysideDemo ?? null);
  if (!demo) throw new FlowError("This demo build predates flows (no window.__quaysideDemo). Rebuild it with pnpm demo:build.");
  return demo;
}

/** Waits for a route change to land: the hash set and no skeleton rows left in the page. */
async function settleRoute(page, timeout) {
  await page.waitForFunction(() => !document.querySelector("main .skeleton"), null, { timeout }).catch(() => {});
}

/**
 * Runs one step. `ctx` carries the flow, the demo's base URL, where images go, the IPC mark for
 * `expectIpc`, and what that mark is (`since`).
 */
export async function runStep(page, raw, ctx) {
  const step = normalizeStep(raw);
  const kind = kindOf(step);
  const v = step[kind];
  const timeout = step.timeout ?? (kind.startsWith("expect") ? TIMEOUTS.expect : TIMEOUTS.action);
  switch (kind) {
    case "go":
      if (v.startsWith("?")) {
        await page.goto(flowUrl(ctx.base, ctx.flow, v), { waitUntil: "load", timeout });
        await appReady(page);
      } else {
        await page.evaluate((hash) => (location.hash = hash), v);
      }
      await settleRoute(page, timeout);
      return;
    case "click": {
      const loc = await present(page, v, timeout);
      await loc
        .click({ timeout, ...(step.button ? { button: step.button } : {}), ...(step.modifiers ? { modifiers: step.modifiers } : {}), ...(step.force ? { force: true } : {}), ...(step.double ? { clickCount: 2 } : {}) })
        .catch(async (e) => {
          throw await actionFailed(e, loc, "click", v);
        });
      return;
    }
    case "hover":
    case "focus": {
      const loc = await present(page, v, timeout);
      await loc[kind]({ timeout }).catch(async (e) => {
        throw await actionFailed(e, loc, kind, v);
      });
      return;
    }
    case "type":
      if (step.into === undefined) return void (await page.keyboard.type(v, { delay: step.delay ?? 0 }));
      {
        const loc = await present(page, step.into, timeout);
        // Replaces what the field holds with real keystrokes, so suggestions and search react as they do to typing.
        await loc.fill("", { timeout }).catch(() => loc.click({ timeout }));
        await loc.pressSequentially(v, { delay: step.delay ?? 0, timeout });
      }
      return;
    case "fill": {
      const target = isPlain(v) ? Object.fromEntries(Object.entries(v).filter(([k]) => k !== "value")) : v;
      const loc = await present(page, target, timeout);
      await loc.fill(step.value ?? v.value, { timeout }).catch(async (e) => {
        throw await actionFailed(e, loc, "fill", target);
      });
      return;
    }
    case "press":
      if (step.on === undefined) return void (await page.keyboard.press(v));
      await (await present(page, step.on, timeout)).press(v, { timeout });
      return;
    case "wait":
      await page.waitForTimeout(v);
      return;
    case "waitFor":
      if (step.text !== undefined) return void fail(await until(() => expectProblem(page, { expect: v, text: step.text, state: step.state ?? "visible" }), timeout));
      await present(page, v, timeout, step.state ?? "visible");
      return;
    case "expect":
      fail(await until(() => expectProblem(page, step), timeout));
      return;
    case "expectUrl": {
      let hash = "";
      const why = await until(async () => {
        hash = await page.evaluate(() => location.hash);
        return urlMatches(v, hash) ? null : "no";
      }, timeout);
      if (why) throw new FlowError(`Expected the URL ${quoted(v)}, but it's ${JSON.stringify(hash)}.`);
      return;
    }
    case "expectIpc": {
      const expectation = ipcExpectation(v);
      let calls = [];
      const met = async () => {
        calls = await ipcCalls(page, ctx.mark);
        return ipcMet(calls, expectation);
      };
      if (expectation.count === 0) {
        // Nothing to wait for: give anything in flight a moment to arrive, then look.
        await sleep(Math.min(timeout, 600));
        if (await met()) return;
      } else {
        const atLeast = { ...expectation, count: undefined };
        const why = await until(async () => {
          calls = await ipcCalls(page, ctx.mark);
          return ipcMet(calls, atLeast) ? null : "no";
        }, timeout);
        // An exact count waits a moment longer, so a call that's about to repeat is counted.
        if (!why && expectation.count !== undefined) await sleep(300);
        if (!why && (await met())) return;
      }
      throw new FlowError(ipcFailure(calls, expectation, ctx.since));
    }
    case "shot": {
      const dir = join(ctx.shotsDir, ctx.flow.id);
      mkdirSync(dir, { recursive: true });
      const path = join(dir, `${String(ctx.shots.length + 1).padStart(2, "0")}-${v}.png`);
      await page.evaluate(() => document.fonts.ready);
      if (step.of !== undefined) await (await present(page, step.of, TIMEOUTS.action)).screenshot({ path, animations: "disabled" });
      else await page.screenshot({ path, fullPage: !!step.full, animations: "disabled" });
      ctx.shots.push(path);
      return;
    }
    case "axe": {
      const options = isPlain(v) ? v : {};
      let builder = axeFor(page);
      if (options.include) builder = builder.include(options.include);
      if (options.exclude) builder = builder.exclude(options.exclude);
      if (options.disable) builder = builder.disableRules(options.disable);
      const { violations } = await builder.analyze();
      if (violations.length) {
        const lines = violations.flatMap((x) => [`- ${x.id} (${x.impact}): ${x.help}`, ...x.nodes.slice(0, 3).map((n) => `    ${n.target.join(" ")}: ${squash(n.failureSummary?.split("\n").slice(1, 2).join(" ") ?? "")}`)]);
        throw new FlowError(`axe found ${violations.length} problem${violations.length === 1 ? "" : "s"}:\n${lines.join("\n")}`);
      }
      return;
    }
    case "emit":
      await page.evaluate(([event, payload]) => window.__TAURI_INTERNALS__.invoke("plugin:event|emit", { event, payload }), [v, step.payload ?? null]);
      return;
    case "run": {
      let timer;
      const limit = new Promise((_, reject) => {
        timer = setTimeout(() => reject(new FlowError(`${step.title ?? "The run step"} didn't finish within ${secs(timeout)}.`)), timeout);
      });
      try {
        await Promise.race([v({ page, flow: ctx.flow, base: ctx.base }), limit]);
      } finally {
        clearTimeout(timer);
      }
      return;
    }
    default:
      throw new FlowError(`Unknown step ${show(step)}; steps are ${Object.keys(STEPS).join(", ")}.`);
  }
}
