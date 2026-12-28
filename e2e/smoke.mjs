// Smoke-tests a built Quayside: starts the exe, waits for first paint, visits every route in
// src/App.tsx and fails if Quayside exits, a page shows the "hit a problem" screen or doesn't render,
// or there's an uncaught error or a CSP violation. Other console errors are listed as warnings; the
// unit tests cover them. No container engine is needed.
// Usage: node e2e/smoke.mjs --exe src-tauri/target/release/quayside.exe [--port 9556] [--identifier dev.quayside.app] [--stub-engine] [--features all] [--shots dir]
// The exe must be a production build (tauri build, release or --debug); a plain cargo build loads the dev server.
// With no engine ready, only the Welcome page shows, so the script checks it, then stands in an engine
// for the UI (--stub-engine forces that) and visits every route; the backend still answers every other call.
// --features runs Quayside with QUAYSIDE_FEATURES set to it (`all`, or flag ids), so the pages are
// checked with those Labs flags on, and fails unless Quayside reports each of them on. Without it,
// QUAYSIDE_FEATURES is left unset whatever the shell has.
// --shots saves a screenshot of each page it checks. On CI, the results also go to the job summary.
// Once the window is up, it runs `quayside status --json` against it, with the exe and through the
// bin\quayside.cmd shim the installer puts on the PATH, and times the command line's round trips.
import { chromium } from "playwright-core";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { connect } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : fallback;
};
const exe = resolve(arg("exe", "src-tauri/target/release/quayside.exe"));
const port = Number(arg("port", "9556"));
// The single-instance plugin keys on the bundle identifier; debug builds use their own.
const identifier = arg("identifier", /[\\/]debug[\\/]/i.test(exe) ? "dev.quayside.debug" : "dev.quayside.app");
const forceStub = process.argv.includes("--stub-engine");
const shots = arg("shots") && resolve(arg("shots"));
const features = arg("features");
/** How the run is labelled in the log and the job summary. */
const pass = features ? ` with QUAYSIDE_FEATURES=${features}` : "";
const STUB_FLAG = "quayside-smoke-stub";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (message) => console.log(`smoke: ${message}`);

/** Every route the app declares, with params filled in, so new pages are covered without editing this. */
function routes() {
  const app = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../src/App.tsx"), "utf8");
  const paths = [...app.matchAll(/<Route\s+path="([^"]+)"/g)].map((m) => m[1]).filter((p) => p !== "/" && p !== "*");
  if (paths.length === 0) throw new Error("Found no routes in src/App.tsx");
  return paths.map((p) => p.replace(/:[^/]+/g, "smoke-test"));
}

/** True when another copy with this identifier holds the single-instance lock, so a launch would hand off to it. */
function lockHeld() {
  const ps = `$m = $null; [System.Threading.Mutex]::TryOpenExisting('${identifier}-sim', [ref]$m)`;
  return execFileSync("powershell", ["-NoProfile", "-Command", ps], { windowsHide: true, encoding: "utf8" }).trim() === "True";
}

function portInUse() {
  return new Promise((done) => {
    const socket = connect({ host: "127.0.0.1", port }, () => (socket.destroy(), done(true)));
    socket.on("error", () => done(false));
  });
}

// --- The command line --------------------------------------------------------------------------

const shim = join(dirname(exe), "bin", "quayside.cmd");
const VERSION = /^\[package\][^[]*?^version\s*=\s*"([^"]+)"/m.exec(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../src-tauri/Cargo.toml"), "utf8"))[1];
// Milliseconds for the median of five runs. Generous: a runner starts processes slowly, and status
// waits on the app.
const CLI_BUDGETS = { version: 1500, status: 5000, features: 5000 };

/** Runs `quayside <args>` with the exe, or through the shim as a terminal would, and times it. */
function cli(args, viaShim = false) {
  const started = performance.now();
  const r = viaShim
    ? spawnSync(process.env.ComSpec ?? "cmd.exe", ["/d", "/s", "/c", `""${shim}" ${args.join(" ")}"`], { encoding: "utf8", windowsHide: true, windowsVerbatimArguments: true, timeout: 60_000 })
    : spawnSync(exe, args, { encoding: "utf8", windowsHide: true, timeout: 60_000 });
  return { code: r.status, out: r.stdout ?? "", err: `${r.stderr ?? ""}${r.error?.message ?? ""}`, ms: performance.now() - started };
}

/** `quayside status --json` from the exe and the shim, then the median times of a few commands. */
function checkCli() {
  const times = {};
  for (const [label, viaShim] of [
    ["quayside.exe", false],
    ["bin\\quayside.cmd", true],
  ]) {
    if (viaShim && !existsSync(shim)) {
      fail(`[command line] ${shim} isn't there, so the build didn't copy the shim from src-tauri/windows`);
      continue;
    }
    const r = cli(["status", "--json"], viaShim);
    let status = null;
    try {
      status = JSON.parse(r.out);
    } catch {
      // Reported below with what it printed.
    }
    // 4: Quayside answers, but no engine is ready, as on a runner with Docker hidden.
    if (![0, 4].includes(r.code) || status?.running !== true || status?.version !== VERSION) {
      fail(`[command line] ${label} status --json exited with ${r.code} and printed ${(r.out || r.err).trim().slice(0, 300) || "nothing"}`);
    } else log(`${label} status --json: running ${status.version}, exit ${r.code}, ${Math.round(r.ms)} ms`);
  }
  const median = (name, args, ok = [0]) => {
    const runs = Array.from({ length: 5 }, () => cli(args));
    const bad = runs.find((r) => !ok.includes(r.code));
    if (bad) fail(`[command line] quayside ${args.join(" ")} exited with ${bad.code}: ${(bad.out || bad.err).trim().slice(0, 300)}`);
    times[name] = Math.round(runs.map((r) => r.ms).sort((a, b) => a - b)[2]);
    if (times[name] > CLI_BUDGETS[name]) fail(`[command line] quayside ${args.join(" ")} took ${times[name]} ms (median of 5), over its ${CLI_BUDGETS[name]} ms budget`);
  };
  median("version", ["--version"]);
  median("status", ["status", "--json"], [0, 4]);
  median("features", ["features", "list", "--json", "--no-launch"]);
  log(`command line, median of 5: --version ${times.version} ms, status --json ${times.status} ms, features list --json ${times.features} ms`);
  return times;
}

// Records CSP violations from the first script on, and, when asked, stands in an engine: an empty
// bootstrap would leave the UI on the Welcome page. Tauri's IPC calls the global fetch on every call.
function initScript(flag) {
  window.__smokeViolations = [];
  document.addEventListener("securitypolicyviolation", (e) =>
    window.__smokeViolations.push(`${e.violatedDirective} blocked ${e.blockedURI || "inline code"} (${e.sourceFile || "document"}:${e.lineNumber})`),
  );
  // Other documents (about:blank before the app loads) can't read storage.
  let stub = false;
  try {
    stub = sessionStorage.getItem(flag) === "1";
  } catch {
    return;
  }
  if (!stub) return;
  const fetch = window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const url = typeof input === "string" ? input : input.url;
    if (!/\/engines_bootstrap(\?|$)/.test(url)) return fetch(input, init);
    const detected = await fetch(url.replace("engines_bootstrap", "engines_detect"), init);
    const engines = detected.headers.get("Tauri-Response") === "ok" ? await detected.json() : [];
    // An engine that isn't ready, when there is one, so engine calls fail the way they do on a runner.
    const kind = (engines.find((e) => e.state?.kind !== "ready") ?? engines[0])?.kind ?? "wslc";
    const body = JSON.stringify({ engines, active: { kind, generation: 1 } });
    window.__smokeStub = kind;
    return new Response(body, { headers: { "Content-Type": "application/json", "Tauri-Response": "ok" } });
  };
}

const problems = [];
const fail = (message) => problems.push(message);
const warnings = [];
/** Each page checked, for the job summary. */
const visited = [];
let paint = null;
/** The Labs flags on, with --features. */
let labs = null;
/** The command line's median times, once it's been checked. */
let cliTimes = null;
/** Stops before launching anything. */
const bail = (message) => {
  console.error(`smoke: ${message}`);
  process.exit(1);
};

if (!existsSync(exe)) bail(`No Quayside build at ${exe}`);
if (lockHeld()) {
  bail(
    `Another Quayside with identifier ${identifier} is running, and the single-instance plugin would hand this launch to it. ` +
      "Quit it, or build the smoke binary with its own identifier (see docs/releasing.md).",
  );
}
if (await portInUse()) bail(`Port ${port} is already in use; pass --port to pick another`);

// A fresh WebView2 profile next to the build, so leftover state can't hide a first-run problem.
const profile = join(dirname(exe), `smoke-webview2-${process.pid}`);

const started = Date.now();
const env = {
  ...process.env,
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
  // Quayside passes this to WebView2 itself; some WebView2 installs ignore the variable above.
  QUAYSIDE_REMOTE_DEBUGGING_PORT: String(port),
  WEBVIEW2_USER_DATA_FOLDER: profile,
};
if (features) env.QUAYSIDE_FEATURES = features;
else delete env.QUAYSIDE_FEATURES;
const child = spawn(exe, [], {
  env,
  // Stderr says why it quit: a panic's message, or Rust's note that a thread overflowed its stack.
  stdio: ["ignore", "ignore", "pipe"],
});
let stderr = "";
child.stderr.on("data", (d) => (stderr = (stderr + d).slice(-4000)));
let exited = null;
child.on("exit", (code) => (exited = code ?? "signal"));
log(`started ${exe} (pid ${child.pid})${pass}`);
/** How Quayside ended, with the NTSTATUS in hex (0xC00000FD is a stack overflow) and what it wrote to stderr. */
const exitReport = () => {
  const code = typeof exited === "number" ? `code ${exited}${exited < 0 || exited > 0xffff ? `, 0x${(exited >>> 0).toString(16).toUpperCase()}` : ""}` : exited;
  return `Quayside exited (${code})${stderr.trim() ? `. Its stderr: ${stderr.trim()}` : ""}`;
};

let browser;
let where = "startup";
try {
  for (let i = 0; i < 600 && !browser && exited === null; i++) {
    await sleep(100);
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`).catch(() => undefined);
  }
  if (!browser) {
    throw new Error(
      exited !== null
        ? `${exitReport()} before it opened a window. If another copy with identifier ${identifier} is running, the single-instance plugin handed the launch to it.`
        : `Quayside didn't expose a debugging port on ${port} within 60 seconds`,
    );
  }
  let page;
  for (let i = 0; i < 100 && !page; i++) {
    page = browser.contexts().flatMap((c) => c.pages())[0];
    if (!page) await sleep(100);
  }
  if (!page) throw new Error("Quayside's window has no page");
  log(`connected after ${Date.now() - started} ms`);

  // Off while a reload tears down the old document, whose cut-off IPC calls would look like failures.
  let watching = true;
  page.on("console", (m) => {
    // CSP messages list every allowed hash; the start says what was blocked.
    const text = m.text().replace(/\s+/g, " ");
    if (!watching) return;
    const line = `[${where}] console ${m.type()}: ${text.length > 300 ? `${text.slice(0, 300)}…` : text}`;
    if (/Content Security Policy|IPC custom protocol failed/i.test(text)) fail(line);
    else if (m.type() === "error") warnings.push(line);
  });
  page.on("pageerror", (e) => watching && fail(`[${where}] uncaught: ${e.message}`));
  page.on("framenavigated", (frame) => frame === page.mainFrame() && (watching = true));

  const violations = async () => {
    for (const v of await page.evaluate(() => window.__smokeViolations?.splice(0) ?? [])) fail(`[${where}] CSP: ${v}`);
  };
  const crashed = async () => {
    const screen = page.getByText(/hit a problem/);
    if (!(await screen.count())) return;
    const details = await page.locator(".crash-details pre").allInnerTexts();
    fail(`[${where}] shows the "${await screen.first().innerText()}" screen${details.length ? `: ${details.join("; ")}` : ""}`);
  };
  const snap = async (name) => {
    if (!shots) return;
    mkdirSync(shots, { recursive: true });
    await page.screenshot({ path: join(shots, `${name.replace(/^\//, "").replace(/[^\w-]+/g, "-") || "home"}.png`) }).catch((e) => log(`no screenshot of ${name}: ${e.message}`));
  };

  // The page loaded before the debugger attached, so reload to watch it from the first byte. Wait for
  // the app's own document first: right after launch the page can still be on about:blank.
  for (let i = 0; i < 300; i++) {
    const ready = await page.evaluate(() => document.readyState === "complete" && !!document.getElementById("root")).catch(() => false);
    if (ready) break;
    await sleep(100);
  }
  await page.addInitScript(initScript, STUB_FLAG);
  if (forceStub) await page.evaluate((f) => sessionStorage.setItem(f, "1"), STUB_FLAG);
  const load = async () => {
    watching = false;
    await page.reload({ waitUntil: "load" });
    await page.waitForFunction(() => performance.getEntriesByName("first-contentful-paint").length > 0 && document.getElementById("root")?.childElementCount > 0, null, { timeout: 30000 });
    // Engine detection can take a while; the Welcome page's heading changes once it's done.
    await page.waitForFunction(() => document.querySelector(".shell") || (document.querySelector(".welcome h1") && !/Looking for/.test(document.querySelector(".welcome h1").textContent)), null, { timeout: 60000 });
  };
  await load();
  paint = await page.evaluate(() => Math.round(performance.getEntriesByName("first-contentful-paint")[0].startTime));
  log(`first paint ${paint} ms after reload`);
  await sleep(1000);
  await crashed();
  await violations();

  // Once, without --features: the command line doesn't depend on Labs flags.
  if (!features) {
    where = "command line";
    cliTimes = checkCli();
  }

  if (features) {
    // QUAYSIDE_FEATURES turns on only shipped flags (and flags it names). This pass checks each one
    // it names is on, and the pages below then render with them on.
    where = "Labs";
    const view = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke("features_list").catch((e) => ({ error: String(e?.message ?? e) })));
    if (view.error) fail(`[Labs] features_list failed: ${view.error}`);
    else {
      const wanted = features.toLowerCase().split(/[,; ]+/).filter(Boolean);
      if (view.environment?.value !== features.trim()) fail(`[Labs] Quayside didn't read QUAYSIDE_FEATURES=${features}; features_list reports ${JSON.stringify(view.environment)}`);
      if (view.environment?.unknown?.length) fail(`[Labs] QUAYSIDE_FEATURES names no Labs feature called ${view.environment.unknown.join(" or ")}`);
      const due = view.features.filter((f) => f.available && f.lock?.by !== "policy" && (wanted.includes("all") ? f.shipped : wanted.includes(f.id)));
      for (const f of due.filter((f) => !f.on)) fail(`[Labs] ${f.title} is off, though QUAYSIDE_FEATURES=${features} turns it on`);
      labs = view.features.filter((f) => f.on).map((f) => f.title);
      log(`QUAYSIDE_FEATURES=${features} turns on ${labs.length ? labs.join(", ") : "no Labs feature"}`);
    }
  }

  if (!(await page.locator(".shell").count())) {
    log("no engine is ready: checked the Welcome page; standing in an engine to render every route");
    const before = problems.length;
    await snap("welcome");
    visited.push({ path: "Welcome", ok: problems.length === before });
    where = "stub engine";
    await page.evaluate((f) => sessionStorage.setItem(f, "1"), STUB_FLAG);
    await load();
    if (!(await page.locator(".shell").count())) throw new Error("The stand-in engine didn't bring up the workspace");
  }
  const stub = await page.evaluate(() => window.__smokeStub);
  if (stub) log(`the UI sees a stand-in ${stub} engine; the backend answers everything else`);

  for (const path of routes()) {
    where = path;
    const before = problems.length;
    // Marks what's on screen, so only the new page's own content counts as rendered.
    await page.evaluate((p) => {
      if (location.hash === `#${p}`) return;
      for (const el of document.querySelectorAll("#main *")) el.setAttribute("data-smoke-old", "");
      location.hash = p;
    }, path);
    const rendered = await page
      .waitForFunction(() => document.querySelector("#main .page:not([data-smoke-old]), #main h1:not([data-smoke-old])"), null, { timeout: 15000 })
      .then(() => true, () => false);
    // Lazy pages and their first queries settle before the check.
    await sleep(1200);
    const at = await page.evaluate(() => location.hash);
    const ok = rendered && at.startsWith(`#${path}`);
    if (!rendered) fail(`[${path}] didn't render`);
    else if (!ok) fail(`[${path}] redirected to ${at}`);
    await crashed();
    await snap(path);
    visited.push({ path, ok: ok && problems.length === before });
    log(`${ok ? "ok" : "FAILED"} ${path}`);
  }
  if (exited !== null) throw new Error(`${exitReport()} during the test`);
  where = "end";
  await violations();
} catch (error) {
  // A page that closes under the test usually means Quayside quit; give it a moment to say so.
  for (let i = 0; i < 20 && exited === null; i++) await sleep(100);
  fail(exited !== null && !error.message.startsWith("Quayside exited") ? `[${where}] ${error.message.split("\n")[0]}. ${exitReport()}` : error.message);
} finally {
  await Promise.race([browser?.close().catch(() => {}), sleep(5000)]);
  if (exited === null) {
    try {
      execFileSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true, stdio: "ignore" });
    } catch {
      // It may have exited on its own between the check and the kill.
    }
  }
  // A process Quayside started can outlive it and keep its stderr open, which would keep this script running.
  child.stderr.destroy();
  for (let i = 0; i < 20; i++) {
    try {
      rmSync(profile, { recursive: true, force: true });
      break;
    } catch {
      await sleep(250);
    }
  }
}

const uniqueWarnings = [...new Set(warnings)];
if (uniqueWarnings.length) {
  console.warn(`smoke: ${uniqueWarnings.length} console error(s), not failing the test:`);
  for (const w of uniqueWarnings) console.warn(`  - ${w}`);
}
if (problems.length) {
  const unique = [...new Set(problems)];
  console.error(`smoke: FAILED${pass} with ${unique.length} problem(s):`);
  for (const p of unique) console.error(`  - ${p}`);
  process.exitCode = 1;
} else {
  log(`passed${pass} in ${Math.round((Date.now() - started) / 1000)} s`);
}

if (process.env.GITHUB_STEP_SUMMARY) {
  const unique = [...new Set(problems)];
  const md = [
    `## Smoke test${pass} ${unique.length ? "❌ failed" : "✅ passed"}`,
    "",
    `${visited.length} pages checked in ${Math.round((Date.now() - started) / 1000)} s` + (paint === null ? "" : `, first paint ${paint} ms`) + (shots ? ". Screenshots are in the run's artifacts." : "."),
    "",
    ...(labs ? [`Labs flags on: ${labs.length ? labs.join(", ") : "none"}.`, ""] : []),
    ...(cliTimes
      ? [`Command line, median of 5 runs: \`--version\` ${cliTimes.version} ms, \`status --json\` ${cliTimes.status} ms, \`features list --json\` ${cliTimes.features} ms.`, ""]
      : []),
    ...(unique.length ? ["**Problems**", "", ...unique.map((p) => `- ${p.replaceAll("\n", " ")}`), ""] : []),
    ...(uniqueWarnings.length ? ["**Console errors** (not failures)", "", ...uniqueWarnings.map((w) => `- ${w.replaceAll("\n", " ")}`), ""] : []),
    "| Page | Result |",
    "|---|---|",
    ...visited.map((v) => `| \`${v.path}\` | ${v.ok ? "✅" : "❌"} |`),
    "",
  ];
  appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${md.join("\n")}\n`);
}
// Nothing left to wait for; don't let a stray handle keep the job running.
process.exit();
