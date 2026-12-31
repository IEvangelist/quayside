// Writes the live workflow's job summary from the suite's log (live.yml): how many tests passed and
// which failed, and when the suite didn't finish, whether it hit its time limit and which test was
// running then. A run cut off at the limit otherwise looks like a run where nothing failed.
//
//   node scripts/live-summary.mjs <log> [--title <heading>] [--started <file>] [--limit <minutes>] [--also <phrases>]
//
// --started names a file holding the suite's start in seconds since 1970 (`date +%s`), and --limit
// the minutes its step may run. --also adds lines containing any of its `|`-separated phrases to the
// log excerpt. The phrases are plain text, not a pattern.
import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const RESULT = /^(ok|FAILED|ignored\b.*)$/;

/** What the log says: every test that started, its result, and whether each test binary finished. */
export function parseLog(log) {
  const tests = [];
  let runs = 0;
  let finished = 0;
  const totals = { passed: 0, failed: 0, ignored: 0, seconds: 0 };
  for (const raw of log.split(/\r?\n/)) {
    const line = raw.replace(/\x1b\[[0-9;]*m/g, "");
    if (/^running \d+ tests?$/.test(line)) runs++;
    const done = /^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;.*?finished in ([\d.]+)s/.exec(line);
    if (done) {
      finished++;
      totals.passed += Number(done[1]);
      totals.failed += Number(done[2]);
      totals.ignored += Number(done[3]);
      totals.seconds += Number(done[4]);
      continue;
    }
    // One test at a time, libtest prints a test's name when it starts and its result when it ends,
    // so a program the test runs can print in between.
    const started = /^test (\S+) \.\.\. ?(.*)$/.exec(line);
    if (started) {
      tests.push({ name: started[1], result: RESULT.exec(started[2].trim())?.[1] ?? null });
      continue;
    }
    const last = tests.at(-1);
    if (last && last.result === null && RESULT.test(line.trim())) last.result = line.trim();
  }
  const running = runs > finished ? (tests.findLast((t) => t.result === null)?.name ?? null) : null;
  return { tests, runs, finished, totals, complete: runs > 0 && runs === finished, running };
}

const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
const minutes = (seconds) => (seconds >= 90 ? `${Math.round(seconds / 60)} min` : `${Math.round(seconds)} s`);

/** The summary in Markdown. `elapsed` is how long the suite ran in seconds, `limit` its step's limit in minutes. */
export function summarize(log, { title = "Live suite", elapsed, limit, also } = {}) {
  const { tests, totals, complete, running, runs } = parseLog(log);
  const failed = [...new Set(tests.filter((t) => t.result === "FAILED").map((t) => t.name))];
  const out = [`### ${title}`, ""];
  if (complete) {
    out.push(
      `${totals.failed ? "❌" : "✅"} ${totals.passed} passed` +
        (totals.failed ? `, **${totals.failed} failed**` : "") +
        (totals.ignored ? `, ${totals.ignored} not run here` : "") +
        ` in ${minutes(totals.seconds)}.`,
    );
  } else {
    const passed = tests.filter((t) => t.result === "ok").length;
    const before = `${plural(passed, "test")} passed${failed.length ? ` and ${failed.length} failed` : ""} before that.`;
    const atLimit = limit !== undefined && elapsed !== undefined && elapsed >= limit * 60 - 30;
    if (!runs) out.push("⚠️ The suite didn't start: the build failed or was stopped first. The step's log says why.");
    else if (atLimit) out.push(`⏱️ **The suite hit its ${limit}-minute limit**${running ? ` while \`${running}\` was running` : ""}. ${before}`);
    else out.push(`⚠️ **The suite stopped${elapsed !== undefined ? ` after ${minutes(elapsed)}` : ""} without finishing**${running ? `, while \`${running}\` was running` : ""}. ${before}`);
  }
  out.push("");
  if (failed.length) {
    out.push("| Failed test |", "|---|", ...failed.slice(0, 50).map((name) => `| \`${name}\` |`), "");
  }
  const phrases = also ? also.split("|").filter(Boolean) : [];
  const keep = (line) =>
    /^test .*(FAILED|ok)$|^test result|panicked/.test(line) || phrases.some((phrase) => line.includes(phrase));
  const excerpt = log
    .split(/\r?\n/)
    .map((line) => line.replace(/\x1b\[[0-9;]*m/g, ""))
    .filter(keep)
    .slice(-200);
  if (running) excerpt.push(`test ${running} ... (still running)`);
  if (excerpt.length) out.push("<details><summary>The suite's log</summary>", "", "```", ...excerpt, "```", "", "</details>", "");
  return `${out.join("\n")}\n`;
}

function main() {
  const args = process.argv.slice(2);
  const option = (name) => {
    const i = args.indexOf(`--${name}`);
    return i < 0 ? undefined : args[i + 1];
  };
  const file = args[0];
  const log = file && existsSync(file) ? readFileSync(file, "utf8") : "";
  const startedFile = option("started");
  const started = startedFile && existsSync(startedFile) ? Number(readFileSync(startedFile, "utf8").trim()) : NaN;
  const limit = option("limit") === undefined ? undefined : Number(option("limit"));
  const markdown = summarize(log, {
    title: option("title"),
    elapsed: Number.isFinite(started) ? Date.now() / 1000 - started : undefined,
    limit: Number.isFinite(limit) ? limit : undefined,
    also: option("also"),
  });
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, markdown);
  else process.stdout.write(markdown);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
