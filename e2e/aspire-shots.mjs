// Captures the Aspire dashboard screenshots for the OpenTelemetry docs, in light and dark.
// Usage, from the repo root:
//   cd src-tauri && cargo test --lib -- --ignored dashboard::live::showcase --nocapture
// That starts Quayside's Aspire dashboard on WSL Containers, fills it with real work, and runs this
// script while metrics still flow. Set QUAYSIDE_SHOTS_REVIEW=1 to have it pass --review.
// Writes docs/images/aspire-<id>-<theme>.png, listed in website/static-shots.json. --review writes
// 1x captures to e2e/_aspire instead, for a quick look.
import { mkdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const repo = resolve(fileURLToPath(new URL("..", import.meta.url)));
const work = join(repo, "e2e", "_aspire");
const review = process.argv.includes("--review");
// --only traces,trace recaptures some shots against a dashboard that still has its data.
const only = process.argv.find((a) => a.startsWith("--only="))?.slice(7).split(",");
const login = readFileSync(join(work, "login.txt"), "utf8").trim();
const traces = JSON.parse(readFileSync(join(work, "traces.json"), "utf8"));
const base = new URL(login).origin;

/** id, path, and what to do before the capture. */
const shots = [
  // Every trace, newest at the bottom: Quayside's requests with the wslc commands under them, and a failure.
  // The list sits on its newest row, so this height fits whole rows under the header.
  { id: "traces", path: "/traces", height: 884 },
  // The restart span's details: its command line, exit code and timing.
  { id: "trace", path: `/traces/detail/${traces.restart}`, click: { text: "restart", exact: true } },
  { id: "logs", path: "/structuredlogs", click: { text: "wslc pull:" } },
  { id: "call-duration", path: "/metrics/resource/quayside?meter=quayside&instrument=quayside.call.duration&duration=5" },
  { id: "container-memory", path: "/metrics/resource/shop-web-1?meter=quayside&instrument=container.memory.usage&duration=5" },
];

const browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : { channel: "msedge" }).catch(() => chromium.launch({ channel: "chrome" }));
const outDir = review ? work : join(repo, "docs", "images");
mkdirSync(outDir, { recursive: true });
for (const theme of ["light", "dark"]) {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: review ? 1 : 2, colorScheme: theme, locale: "en-US", timezoneId: "UTC", reducedMotion: "reduce" });
  const page = await context.newPage();
  await page.goto(login);
  await page.waitForURL((u) => !u.pathname.startsWith("/login"));
  let collapsed = false;
  for (const shot of shots.filter((s) => !only || only.includes(s.id))) {
    await page.setViewportSize({ width: 1440, height: shot.height ?? 900 });
    await page.goto(base + shot.path);
    await page.waitForLoadState("networkidle").catch(() => {});
    await page.waitForTimeout(2500);
    // The telemetry sources list squeezes every page; collapsing it once keeps it collapsed.
    if (!collapsed) {
      await page.getByRole("button", { name: "Collapse resource list" }).click();
      await page.waitForTimeout(800);
      collapsed = true;
    }
    if (shot.click) {
      await page.getByText(shot.click.text, { exact: !!shot.click.exact }).first().click();
      await page.waitForTimeout(1200);
      // The details pane focuses its filter box when it opens.
      await page.evaluate(() => document.activeElement?.blur());
    }
    // Hovering leaves tooltips and highlights behind; park the pointer in a corner.
    await page.mouse.move(1439, 899);
    const file = join(outDir, `aspire-${shot.id}-${theme}.png`);
    await page.screenshot({ path: file });
    console.log(file);
  }
  await context.close();
}
await browser.close();
