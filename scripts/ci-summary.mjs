// Writes the Markdown job summaries CI shows on each run page. Reporting only: it never fails a job,
// the checks themselves do that.
// Usage: node scripts/ci-summary.mjs web|native
// Inputs are the report files the jobs write (vitest-report.json, bundle.json, cargo-test.log,
// cargo-audit.json) and each check's step outcome in the environment.
import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { relative } from "node:path";

const env = process.env;
const lines = [];
const out = (...text) => lines.push(...text);
const json = (file) => (existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : null);
const cell = (text) => String(text).replaceAll("|", "\\|").replaceAll("\n", " ");

const OUTCOME = { success: "✅ Passed", failure: "❌ Failed", cancelled: "⚪ Cancelled", skipped: "⏭️ Skipped" };
const outcome = (value) => OUTCOME[value] ?? "➖ Didn't run";
const checks = (rows) => {
  out("| Check | Result |", "|---|---|");
  for (const [name, value] of rows) out(`| ${name} | ${outcome(value)} |`);
  out("");
};

function vitest(file) {
  const report = json(file);
  if (!report) return out("_The unit tests didn't produce a report._", "");
  const ends = report.testResults.map((t) => t.endTime);
  const seconds = ends.length ? ((Math.max(...ends) - report.startTime) / 1000).toFixed(1) : "0";
  const skipped = report.numPendingTests + report.numTodoTests;
  out(
    `**Unit tests:** ${report.numPassedTests} passed` +
      (report.numFailedTests ? `, **${report.numFailedTests} failed**` : "") +
      (skipped ? `, ${skipped} skipped` : "") +
      ` across ${report.testResults.length} files in ${seconds} s`,
    "",
  );
  const failed = report.testResults.flatMap((file) =>
    file.assertionResults.filter((t) => t.status === "failed").map((t) => ({ file: relative(process.cwd(), file.name).replaceAll("\\", "/"), test: t })),
  );
  if (failed.length) {
    out("| Failed test | File |", "|---|---|");
    for (const { file, test } of failed.slice(0, 25)) out(`| ${cell(test.fullName)} | \`${file}\` |`);
    if (failed.length > 25) out(`| …and ${failed.length - 25} more | |`);
    out("");
  }
}

function bundle(file, baselineFile) {
  const now = json(file);
  if (!now) return;
  const base = json(baselineFile);
  const filled = Math.min(20, Math.round((now.kb / now.budget) * 20));
  const bar = "█".repeat(filled) + "░".repeat(20 - filled);
  let delta = "";
  if (base) {
    const d = now.kb - base.kb;
    delta = d === 0 ? " · no change from main" : ` · ${d > 0 ? "+" : "−"}${Math.abs(d)} KB from main`;
  }
  const status = now.kb > now.budget ? `❌ ${now.kb - now.budget} KB over` : `${now.budget - now.kb} KB to spare`;
  out(`**Startup JavaScript:** ${now.kb} KB of ${now.budget} KB (${status}${delta})`, "", `\`${bar}\` ${Math.round((now.kb / now.budget) * 100)}%`, "");
  if (now.lazyOnly) {
    const lazy = now.lazyOnly;
    const was = base?.lazyOnly ? `, ${lazy.kb === base.lazyOnly.kb ? "as on main" : `${base.lazyOnly.kb} KB on main`}` : "";
    out(`**Only lazy pages use:** ${lazy.kb} KB of it (${lazy.declarations} declarations${was}), plus ${lazy.exportList.kb} KB listing the ${lazy.exportList.names} names they import from the entry`, "");
  }
  if (now.files.length > 1) {
    out("<details><summary>Files loaded before first paint</summary>", "", "| File | Size |", "|---|---|");
    for (const f of now.files) out(`| \`${f.file}\` | ${f.kb} KB |`);
    out("", "</details>", "");
  }
}

function cargoTests(file) {
  if (!existsSync(file)) return out("_The Rust tests didn't run._", "");
  const log = readFileSync(file, "utf8");
  const totals = { passed: 0, failed: 0, ignored: 0, seconds: 0 };
  for (const m of log.matchAll(/test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;.*?finished in ([\d.]+)s/g)) {
    totals.passed += Number(m[1]);
    totals.failed += Number(m[2]);
    totals.ignored += Number(m[3]);
    totals.seconds += Number(m[4]);
  }
  out(
    `**Rust tests:** ${totals.passed} passed` +
      (totals.failed ? `, **${totals.failed} failed**` : "") +
      (totals.ignored ? `, ${totals.ignored} ignored (the live engine suite)` : "") +
      ` in ${totals.seconds.toFixed(1)} s`,
    "",
  );
  const failed = [...new Set([...log.matchAll(/^test (\S+) \.\.\. FAILED/gm)].map((m) => m[1]))];
  if (failed.length) {
    out("| Failed test |", "|---|");
    for (const name of failed.slice(0, 25)) out(`| \`${name}\` |`);
    out("");
  }
}

function cargoAudit(file) {
  const report = json(file);
  if (!report) return;
  const vulns = report.vulnerabilities?.list ?? [];
  const warnings = Object.entries(report.warnings ?? {}).flatMap(([kind, list]) => list.map((w) => ({ kind, ...w })));
  if (!vulns.length && !warnings.length) return out("**Rust dependency audit:** no advisories.", "");
  out(`**Rust dependency audit:** ${vulns.length} ${vulns.length === 1 ? "vulnerability" : "vulnerabilities"}, ${warnings.length} ${warnings.length === 1 ? "warning" : "warnings"}`, "");
  out("| Advisory | Crate | Kind | Fixed in |", "|---|---|---|---|");
  for (const v of vulns) {
    out(`| [${v.advisory.id}](https://rustsec.org/advisories/${v.advisory.id}) ${cell(v.advisory.title)} | ${v.package.name} ${v.package.version} | vulnerability | ${v.versions?.patched?.join(", ") || "no fix yet"} |`);
  }
  for (const w of warnings) {
    const id = w.advisory?.id;
    const title = id ? `[${id}](https://rustsec.org/advisories/${id}) ${cell(w.advisory.title)}` : "";
    out(`| ${title} | ${w.package.name} ${w.package.version} | ${w.kind} | |`);
  }
  out("");
}

const section = process.argv[2];
if (section === "web") {
  // The unit tests run in shards of their own (ci.yml, web-tests), so a job shows only the checks it ran.
  out(`## Web${env.PART ? ` (${env.PART})` : ""}`);
  checks(
    [
      ["Lockfile registry", env.LOCKFILE],
      ["Unit tests", env.TESTS],
      ["Type check and build", env.BUILD],
      ["Startup bundle budget", env.BUNDLE],
      ["pnpm audit (production)", env.AUDIT],
    ].filter(([, value]) => value),
  );
  if (env.TESTS) vitest("vitest-report.json");
  bundle("bundle.json", ".bundle-baseline/bundle.json");
} else if (section === "native") {
  // The macOS runner splits the checks into parts that run side by side (ci.yml, native-macos), so a
  // part shows only the checks it ran.
  out(`## Native (${[env.RUNNER_OS, env.PART].filter(Boolean).join(", ")})`);
  checks(
    [
      ["Clippy", env.CLIPPY],
      ["Rust tests", env.TESTS],
      ["Opened the app for 20 seconds", env.LAUNCH],
      ["cargo audit", env.AUDIT],
    ].filter(([, value]) => value),
  );
  if (env.TESTS) cargoTests("cargo-test.log");
  cargoAudit("cargo-audit.json");
} else {
  console.error(`Unknown section "${section}". Use web or native.`);
  process.exit(2);
}

const markdown = `${lines.join("\n")}\n`;
if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, markdown);
else process.stdout.write(markdown);
