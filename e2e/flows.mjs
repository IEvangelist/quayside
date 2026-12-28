// Runs end-to-end flows over the demo build (dist-demo/, the real UI with its backend mocked by
// demo/fixtures): journeys a person takes, each step checked as it goes. Flows live in
// e2e/flows/<id>.mjs; docs/testing.md says how to write one.
//
// Usage: pnpm demo:build && node e2e/flows.mjs [--only <ids>] [--headed] [--trace] [--workers <n>]
//        [--retries <n>] [--shard <i>/<n>] [--url <demo URL>] [--out <dir>] [--list] [--self-test]
//
// --only     flow ids or file ids, comma-separated; a prefix or part of an id also matches
// --headed   shows the browser, one flow at a time (add --slowmo <ms> to watch each step)
// --trace    keeps a Playwright trace of each failed flow (npx playwright show-trace <zip>)
// --shard    runs one share of the flows, as CI does: --shard 1/2
// --url      drives a demo that's already running (pnpm demo:dev) instead of serving dist-demo
// --self-test runs e2e/flows-selftest.mjs and checks that the runner catches what it should
//
// Without --url it serves dist-demo on 127.0.0.1. CHROME_PATH picks the browser; otherwise Edge, or
// Chrome. Writes report.json, junit.xml and summary.md to --out (default e2e/_flows), plus failure
// screenshots, traces and `shot` images, and adds the summary to $GITHUB_STEP_SUMMARY in CI.
// Exits 1 when a flow fails.
import { spawn } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { cpus } from "node:os";
import { basename, join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { launchBrowser, repo, serveDemo } from "./lib/demo.mjs";
import { ACTIONS, checkFlows, DEFAULT_VIEWPORT, describeStep, exitCode, failureText, flowUrl, junitXml, kindOf, markdownSummary, selectFlows, shardOf, totals } from "./lib/flow.mjs";
import { appReady, FlowError, ipcCalls, lastIpc, runStep, TIMEOUTS } from "./lib/steps.mjs";

const argv = process.argv.slice(2);
const flag = (name) => {
  const i = argv.indexOf(`--${name}`);
  if (i === -1) return argv.find((a) => a.startsWith(`--${name}=`))?.split("=").slice(1).join("=");
  return argv[i + 1];
};
const has = (name) => argv.includes(`--${name}`);

const selfTest = has("self-test");
const SELF_TEST_FILE = join(repo, "e2e", "flows-selftest.mjs");
const file = selfTest ? SELF_TEST_FILE : flag("file") && resolve(flag("file"));
const only = flag("only")
  ?.split(",")
  .map((s) => s.trim())
  .filter(Boolean);
const headed = has("headed");
const trace = has("trace");
const retries = Math.max(0, Number(flag("retries") ?? 0));
const workers = headed ? 1 : Math.max(1, Number(flag("workers") ?? Math.min(4, Math.max(1, cpus().length - 1))));
const shard = flag("shard");
const outDir = resolve(flag("out") ?? join(repo, "e2e", "_flows", selfTest ? "selftest" : ""));
const slowMo = Number(flag("slowmo") ?? 0) || undefined;
const FLOW_TIMEOUT = 60_000;
const rel = (path) => relative(repo, path).replaceAll("\\", "/");

// Animations and transitions finish at once, so steps and images never catch something mid-move.
const STILL = `
  *, *::before, *::after {
    animation-duration: 1ms !important;
    animation-delay: 0s !important;
    animation-iteration-count: 1 !important;
    transition-duration: 1ms !important;
    transition-delay: 0s !important;
    caret-color: transparent !important;
    scroll-behavior: auto !important;
  }
  ::view-transition-group(*), ::view-transition-old(*), ::view-transition-new(*) { animation: none !important; }
`;

// ───────────── Flows ─────────────

const flowsDir = join(repo, "e2e", "flows");
const files = file ? [file] : readdirSync(flowsDir).filter((n) => n.endsWith(".mjs")).sort().map((n) => join(flowsDir, n));
const entries = [];
for (const path of files) {
  if (!existsSync(path)) {
    console.error(`No flow file at ${path}.`);
    process.exit(1);
  }
  const mod = await import(pathToFileURL(path).href);
  for (const flow of mod.flows ?? []) entries.push({ file: rel(path), fileId: basename(path, ".mjs"), flow });
}

const problems = checkFlows(entries);
if (problems.length) {
  console.error(`Fix these before the flows can run:\n${problems.map((p) => `  - ${p}`).join("\n")}`);
  process.exit(1);
}

let selected;
try {
  selected = shardOf(selectFlows(entries, only), shard);
} catch (error) {
  console.error(error.message);
  process.exit(1);
}
if (only && selectFlows(entries, only).length === 0) {
  console.error(`No flow matches --only ${only.join(",")}. Flows: ${entries.map((e) => e.flow.id).join(", ")}`);
  process.exit(1);
}

if (has("list")) {
  for (const { file: f, flow } of selected) console.log(`${flow.id.padEnd(32)} ${flow.title}  (${f}${flow.skip ? `, skipped: ${flow.skip}` : ""})`);
  console.log(`\n${selected.length} flow${selected.length === 1 ? "" : "s"}${shard ? ` in shard ${shard}` : ""}.`);
  process.exit(0);
}

// ───────────── Running one ─────────────

for (const old of ["failures", "traces", "shots", "child", "report.json", "junit.xml", "summary.md"]) rmSync(join(outDir, old), { recursive: true, force: true });
mkdirSync(outDir, { recursive: true });

const server = flag("url") ? null : await serveDemo();
const base = flag("url") ?? server.base;
const browser = await launchBrowser({ headed, slowMo });

const squash = (s) => String(s ?? "").replace(/\s+/g, " ").trim();
const secs = (ms) => `${(ms / 1000).toFixed(1)} s`;

async function runFlow({ flow }, attempt) {
  const started = Date.now();
  const suffix = attempt > 1 ? `-attempt-${attempt}` : "";
  const theme = flow.theme ?? "light";
  const context = await browser.newContext({ viewport: flow.viewport ?? DEFAULT_VIEWPORT, colorScheme: theme, reducedMotion: "reduce", locale: "en-US", timezoneId: "America/Chicago" });
  await context.addInitScript(
    ({ theme, css }) => {
      // The theme a flow starts in; a flow that changes it keeps its choice across reloads.
      if (!localStorage.getItem("quayside.preferences.v1")) localStorage.setItem("quayside.preferences.v1", JSON.stringify({ theme, motion: "reduced" }));
      const still = () => {
        const el = document.createElement("style");
        el.textContent = css;
        document.head.append(el);
      };
      if (document.head) still();
      else document.addEventListener("DOMContentLoaded", still, { once: true });
    },
    { theme, css: STILL },
  );
  if (trace) await context.tracing.start({ screenshots: true, snapshots: true });
  const page = await context.newPage();
  const ignored = (text) => (flow.ignoreErrors ?? []).some((p) => (p instanceof RegExp ? p.test(text) : text.includes(p)));
  const pageErrors = [];
  const consoleErrors = [];
  const missing = new Set();
  page.on("pageerror", (e) => !ignored(e.message) && pageErrors.push(squash(e.message)));
  page.on("console", (m) => {
    const fixture = /^\[demo\] No fixture for "([^"]+)"/.exec(m.text());
    if (fixture) missing.add(fixture[1]);
    else if (m.type() === "error" && !ignored(m.text())) consoleErrors.push(squash(m.text()).slice(0, 300));
  });

  const ctx = { flow, base, shotsDir: join(outDir, "shots"), shots: [], mark: 0, since: "since the flow started" };
  let stepIndex = 0;
  const healthy = () => {
    if (pageErrors.length) throw new FlowError(`The page threw: ${pageErrors[0]}`);
    if (missing.size) throw new FlowError(`The UI called ${[...missing].join(", ")}, which no demo fixture answers. Add a handler in demo/fixtures/features/<id>.ts.`);
  };
  const body = (async () => {
    await page.goto(flowUrl(base, flow), { waitUntil: "load", timeout: TIMEOUTS.ready });
    const demo = await appReady(page);
    const known = (id) => demo.scenarios.includes(id) || (demo.scenarioPrefixes ?? []).some((prefix) => id.startsWith(`${prefix}-`));
    if (demo.scenario && !known(demo.scenario))
      throw new FlowError(`Unknown scenario "${demo.scenario}". The demo knows ${demo.scenarios.join(", ")}. A feature adds its own as \`scenarios\` in demo/fixtures/features/<id>.ts.`);
    if (demo.problems?.length) throw new FlowError(`The demo couldn't use what the flow set: ${demo.problems.join(" ")}`);
    healthy();
    for (const [i, step] of flow.steps.entries()) {
      stepIndex = i + 1;
      if (ACTIONS.has(kindOf(step))) {
        ctx.mark = await lastIpc(page);
        ctx.since = `since step ${stepIndex} (${describeStep(step)})`;
      }
      await runStep(page, step, ctx);
      healthy();
    }
    stepIndex = 0;
    const crash = await page.locator(".crash-details").count();
    if (crash) throw new FlowError("The view crashed after the last step.");
  })();
  body.catch(() => {});

  let timer;
  const limit = flow.timeout ?? FLOW_TIMEOUT;
  let error = null;
  try {
    await Promise.race([body, new Promise((_, reject) => (timer = setTimeout(() => reject(new FlowError(`The flow took longer than ${secs(limit)}.`)), limit)))]);
  } catch (e) {
    error = { message: e instanceof FlowError ? e.message : String(e?.message ?? e).split("\n").slice(0, 4).join("\n") };
  } finally {
    clearTimeout(timer);
  }

  if (error) {
    if (stepIndex) Object.assign(error, { step: describeStep(flow.steps[stepIndex - 1]), stepIndex, steps: flow.steps.length });
    error.hash = await page.evaluate(() => location.hash).catch(() => null);
    if (pageErrors.length) error.pageErrors = pageErrors.slice(0, 5);
    if (consoleErrors.length) error.consoleErrors = consoleErrors.slice(0, 5);
    error.ipc = (await ipcCalls(page).catch(() => []))
      .filter((c) => !c.cmd.startsWith("plugin:"))
      .slice(-12)
      .map(({ cmd, args }) => ({ cmd, args }));
    const crash = await page.locator(".crash-details").first().innerText({ timeout: 500 }).catch(() => null);
    if (crash) error.message += `\nThe view crashed: ${squash(crash).slice(0, 400)}`;
    const shot = join(outDir, "failures", `${flow.id}${suffix}.png`);
    mkdirSync(join(outDir, "failures"), { recursive: true });
    if (await page.screenshot({ path: shot }).then(() => true, () => false)) error.screenshot = rel(shot);
  }
  if (trace) {
    const path = join(outDir, "traces", `${flow.id}${suffix}.zip`);
    await context.tracing.stop(error ? { path } : {}).catch(() => {});
    if (error && existsSync(path)) error.trace = rel(path);
  }
  await context.close().catch(() => {});
  return { error, durationMs: Date.now() - started, shots: ctx.shots.map(rel) };
}

async function runWithRetries(entry) {
  const { file: f, fileId, flow } = entry;
  const meta = { id: flow.id, title: flow.title, file: f, fileId };
  if (flow.skip) return { ...meta, status: "skipped", skip: String(flow.skip), attempts: 0, durationMs: 0, shots: [] };
  let first = null;
  let last = null;
  let total = 0;
  for (let attempt = 1; attempt <= retries + 1; attempt++) {
    last = await runFlow(entry, attempt);
    total += last.durationMs;
    if (!last.error) return { ...meta, status: first ? "flaky" : "passed", attempts: attempt, durationMs: total, shots: last.shots, ...(first ? { error: first.error } : {}) };
    first ??= last;
  }
  return { ...meta, status: "failed", attempts: retries + 1, durationMs: total, shots: last.shots, error: last.error };
}

// ───────────── Running them all ─────────────

const MARK = { passed: "✓", failed: "✗", flaky: "!", skipped: "-" };
const started = Date.now();
console.log(`Running ${selected.length} flow${selected.length === 1 ? "" : "s"}${shard ? ` (shard ${shard})` : ""} with ${Math.min(workers, selected.length) || 1} worker${workers === 1 ? "" : "s"} against ${base}\n`);
const results = new Array(selected.length);
let next = 0;
await Promise.all(
  Array.from({ length: Math.min(workers, selected.length) }, async () => {
    for (let i = next++; i < selected.length; i = next++) {
      const r = await runWithRetries(selected[i]);
      results[i] = r;
      const note = r.status === "flaky" ? ` (passed on attempt ${r.attempts})` : r.status === "skipped" ? ` (${r.skip})` : "";
      console.log(`  ${MARK[r.status]} ${r.fileId} › ${r.title} [${r.id}] ${secs(r.durationMs)}${note}`);
    }
  }),
);
const durationMs = Date.now() - started;

await browser.close();
await server?.close();

// Self-test flows fail on purpose; the verdicts below say whether each failed the right way.
for (const r of selfTest ? [] : results.filter((x) => x.status === "failed" || x.status === "flaky")) {
  console.log(`\n${MARK[r.status]} ${r.title} [${r.id}] in ${r.file}${r.status === "flaky" ? ", passed on a retry; the first attempt failed" : ""}`);
  console.log(
    failureText(r)
      .split("\n")
      .map((l) => `    ${l}`)
      .join("\n"),
  );
  console.log(`    Run it again: node e2e/flows.mjs --only ${r.id} --headed`);
}

const t = totals(results);
const report = { base, shard: shard ?? null, workers, retries, durationMs, totals: t, flows: results };
writeFileSync(join(outDir, "report.json"), `${JSON.stringify(report, null, 2)}\n`);
writeFileSync(join(outDir, "junit.xml"), junitXml(results, durationMs));
const summary = markdownSummary(results, { durationMs, shard });
writeFileSync(join(outDir, "summary.md"), summary);
if (process.env.GITHUB_STEP_SUMMARY && !selfTest) appendFileSync(process.env.GITHUB_STEP_SUMMARY, summary);
console.log(`\n${t.passed} passed, ${t.failed} failed${t.flaky ? `, ${t.flaky} flaky` : ""}${t.skipped ? `, ${t.skipped} skipped` : ""} in ${secs(durationMs)}. Reports: ${rel(outDir)}/`);

if (!selfTest) process.exit(exitCode(results));

// ───────────── Self-test ─────────────
// Each self-test flow says how it should end (`outcome`, and for failures the message it should
// give, `error`). The runner passes only when every one does, and when a run with a failing flow
// exits 1 and one without exits 0.

const verdicts = results.map((r) => {
  const flow = selected.find((e) => e.flow.id === r.id).flow;
  const want = flow.outcome ?? "pass";
  if (want === "pass") return r.status === "passed" ? { ok: true, line: `${r.id} passed` } : { ok: false, line: `${r.id} should pass, but ${r.status}: ${failureText(r)}` };
  if (r.status !== "failed") return { ok: false, line: `${r.id} should fail, but ${r.status}` };
  if (flow.error && !flow.error.test(failureText(r))) return { ok: false, line: `${r.id} failed, but not with ${flow.error}:\n${failureText(r)}` };
  return { ok: true, line: `${r.id} failed as it should: ${r.error.message.split("\n")[0]}` };
});

/** Runs this runner on one self-test flow in a child process, against `demo`, and returns its exit code. */
function exitOf(id, demo) {
  return new Promise((done) => {
    const args = [fileURLToPath(import.meta.url), "--file", SELF_TEST_FILE, "--only", id, "--url", demo, "--out", join(outDir, "child", id), "--workers", "1"];
    spawn(process.execPath, args, { stdio: "ignore" }).on("exit", (code) => done(code));
  });
}
if (results.length === entries.length) {
  // This run's server is closed by now, so the children get their own unless --url names one.
  const again = flag("url") ? null : await serveDemo();
  const demo = flag("url") ?? again.base;
  for (const [id, want] of [
    ["selftest-passes", 0],
    ["selftest-ipc-not-called", 1],
  ]) {
    const code = await exitOf(id, demo);
    verdicts.push(code === want ? { ok: true, line: `a run of only ${id} exits ${code}` } : { ok: false, line: `a run of only ${id} should exit ${want}, but exits ${code}` });
  }
  await again?.close();
}

console.log("\nSelf-test:");
for (const v of verdicts) console.log(`  ${v.ok ? "✓" : "✗"} ${v.line.split("\n").join("\n      ")}`);
const bad = verdicts.filter((v) => !v.ok).length;
console.log(bad ? `\nThe runner missed ${bad} thing${bad === 1 ? "" : "s"} it should catch.` : `\nThe runner caught everything it should (${verdicts.length} checks).`);
process.exit(bad ? 1 : 0);
