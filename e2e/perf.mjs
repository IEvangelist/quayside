// Measures Quayside's startup and idle cost per page against a real build.
// Usage: node e2e/perf.mjs --exe src-tauri/target/release/quayside.exe [--idle 60] [--out perf.json]
//        [--features all|<flag>,<flag>] [--pages containers,apps]
// It launches the exe with remote debugging, waits for the Containers list, then sits on each page for
// --idle seconds and records engine calls (from Quayside's own call log), renderer CPU time, JS heap
// and the process tree's CPU and memory. The app is closed at the end.
// --features turns Labs flags on through QUAYSIDE_FEATURES, so a feature's background work is measured
// with it on. --out keeps each feature set's run under its own key ("none" without --features), so
// running with and without a flag into the same file compares them.
import { chromium } from "playwright-core";
import { spawn, execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : fallback;
};
const exe = resolve(arg("exe", "src-tauri/target/release/quayside.exe"));
const idle = Number(arg("idle", "60")) * 1000;
const port = Number(arg("port", "9555"));
const out = arg("out");
const features = arg("features");
const pages = arg("pages")
  ?.split(",")
  .map((p) => p.trim())
  .filter(Boolean);
const key = features ?? "none";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// CPU seconds and working set for the app and every process under it (WebView2 runs as children).
function tree(rootPid) {
  const ps = `$all = Get-CimInstance Win32_Process | Select ProcessId, ParentProcessId;
    $ids = @(${rootPid}); $added = $true
    while ($added) { $added = $false; foreach ($p in $all) { if ($ids -contains $p.ParentProcessId -and -not ($ids -contains $p.ProcessId)) { $ids += $p.ProcessId; $added = $true } } }
    $procs = Get-Process -Id $ids -ErrorAction SilentlyContinue
    "{0}|{1}|{2}" -f ($procs | Measure-Object CPU -Sum).Sum, ($procs | Measure-Object WorkingSet64 -Sum).Sum, $procs.Count`;
  const [cpu, mem, count] = execFileSync("powershell", ["-NoProfile", "-Command", ps], { windowsHide: true, encoding: "utf8" }).trim().split("|");
  return { cpu: Number(cpu), memMB: Math.round(Number(mem) / 1048576), processes: Number(count) };
}

const started = Date.now();
// WebView2's debugging endpoint listens on 127.0.0.1 only.
const child = spawn(exe, [], {
  env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`, ...(features ? { QUAYSIDE_FEATURES: features } : {}) },
  stdio: "ignore",
  windowsHide: false,
});

let browser;
for (let i = 0; i < 100 && !browser; i++) {
  await sleep(100);
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`).catch(() => undefined);
}
if (!browser) throw new Error("Quayside didn't expose a debugging port");
const connectedMs = Date.now() - started;
let page;
for (let i = 0; i < 100 && !page; i++) {
  page = browser.contexts().flatMap((c) => c.pages())[0];
  if (!page) await sleep(100);
}
await page.waitForFunction(() => document.querySelectorAll("[role=row], tbody tr").length > 1, null, { timeout: 30000 });
const dataMs = Date.now() - started;
const nav = await page.evaluate(() => {
  const paint = performance.getEntriesByName("first-contentful-paint")[0];
  const n = performance.getEntriesByType("navigation")[0];
  return { fcp: Math.round(paint?.startTime ?? 0), domContentLoaded: Math.round(n?.domContentLoadedEventEnd ?? 0) };
});

const cdp = await page.context().newCDPSession(page);
await cdp.send("Performance.enable");
const metrics = async () => Object.fromEntries((await cdp.send("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));
// The call log is keyed by call id, so read it all and filter by start time.
const calls = () => page.evaluate(() => window.__TAURI_INTERNALS__.invoke("diagnostics_calls", { since: 0 }));

const containers = await page.evaluate((e) => window.__TAURI_INTERNALS__.invoke("containers_list", { engine: e }).catch(() => []), arg("engine", "wslc"));
const api = containers.find?.((c) => /api/.test(c.name))?.id;
const allRoutes = [
  ["containers", "#/containers"],
  ["apps", "#/apps"],
  ["images", "#/images"],
  ["networks", "#/networks"],
  ["security", "#/security"],
  ["settings", "#/settings"],
  ...(api ? [["logs", `#/containers/${api}?tab=logs`], ["stats", `#/containers/${api}?tab=stats`]] : []),
];
const unknown = (pages ?? []).filter((p) => !allRoutes.some(([name]) => name === p));
if (unknown.length) {
  child.kill();
  throw new Error(`Unknown --pages ${unknown.join(", ")}; pages are ${allRoutes.map(([name]) => name).join(", ")}`);
}
const routes = pages ? allRoutes.filter(([name]) => pages.includes(name)) : allRoutes;

const results = [];
for (const [name, hash] of routes) {
  await page.evaluate((h) => { location.hash = h; }, hash);
  await sleep(5000);
  const t0 = Date.now();
  const m0 = await metrics();
  const p0 = tree(child.pid);
  await sleep(idle);
  const m1 = await metrics();
  const p1 = tree(child.pid);
  const log = (await calls()).filter((c) => c.at >= t0);
  const byOp = {};
  for (const c of log) byOp[c.operation] = (byOp[c.operation] ?? 0) + 1;
  const perMin = (n) => Math.round((n * 60000) / idle * 10) / 10;
  results.push({
    page: name,
    callsPerMin: perMin(log.length),
    cliPerMin: perMin(log.filter((c) => c.kind !== "http").length),
    operations: Object.fromEntries(Object.entries(byOp).map(([k, v]) => [k, perMin(v)])),
    rendererScriptMsPerMin: Math.round(((m1.ScriptDuration - m0.ScriptDuration) * 1000 * 60000) / idle),
    rendererTaskMsPerMin: Math.round(((m1.TaskDuration - m0.TaskDuration) * 1000 * 60000) / idle),
    jsHeapMB: Math.round(m1.JSHeapUsedSize / 1048576),
    cpuPct: Math.round(((p1.cpu - p0.cpu) / (idle / 1000)) * 1000) / 10,
    memMB: p1.memMB,
  });
  console.log(JSON.stringify(results.at(-1)));
}

/** The report already at `file`, or an empty one when there isn't one yet. */
function readPrevious(file) {
  try {
    return JSON.parse(readFileSync(file, "utf8"));
  } catch (e) {
    if (e.code === "ENOENT") return {};
    throw e;
  }
}

const report = { exe, features: key, at: new Date().toISOString(), idleSeconds: idle / 1000, startup: { connectedMs, dataMs, ...nav }, pages: results };
console.table(results.map(({ operations, ...r }) => r));
console.log("startup", report.startup);
if (out) {
  // Each feature set's run is kept under its own key; a file from before keys becomes the "none" run.
  const previous = readPrevious(out);
  const runs = previous.runs ?? (previous.pages ? { none: previous } : {});
  runs[key] = report;
  writeFileSync(out, JSON.stringify({ runs }, null, 2));
  const base = runs.none;
  if (key !== "none" && base) {
    console.log(`\nWith ${key} on, against the run without flags:`);
    console.table(
      results.map((r) => {
        const b = base.pages.find((p) => p.page === r.page);
        const delta = (now, then) => (then === undefined ? "–" : `${now - then >= 0 ? "+" : ""}${Math.round((now - then) * 10) / 10}`);
        return { page: r.page, cliPerMin: r.cliPerMin, "Δ CLI/min": delta(r.cliPerMin, b?.cliPerMin), cpuPct: r.cpuPct, "Δ CPU %": delta(r.cpuPct, b?.cpuPct), memMB: r.memMB, "Δ MB": delta(r.memMB, b?.memMB) };
      }),
    );
  }
}
await browser.close();
child.kill();
