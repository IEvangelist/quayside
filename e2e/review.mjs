// Visual and accessibility review of the running Quayside app over WebView2's DevTools protocol.
// Usage: start `npm run tauri dev` with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333,
// then: node e2e/review.mjs <outDir> [round]
import { AxeBuilder } from "@axe-core/playwright";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium } from "playwright-core";

const outDir = process.argv[2] ?? "screens";
const round = process.argv[3] ?? "r1";
mkdirSync(outDir, { recursive: true });

const browser = await chromium.connectOverCDP("http://127.0.0.1:9333");
const page = browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().includes("localhost:1420"));
if (!page) throw new Error("Quayside page not found");

const settle = () => page.waitForTimeout(900);
const go = async (hash) => {
  await page.evaluate((h) => (window.location.hash = h), hash);
  await settle();
};
const theme = async (t) => {
  await page.evaluate((v) => (document.documentElement.dataset.theme = v), t);
  await page.waitForTimeout(200);
};

const workerId = await page.evaluate(async () => {
  const { invoke } = window.__TAURI_INTERNALS__;
  const list = await invoke("containers_list", { engine: "wslc" });
  return list.find((c) => c.name === "shop-worker-1")?.id;
});

const routes = [
  ["containers", "#/containers"],
  ["detail-logs", `#/containers/${workerId}?tab=logs`],
  ["detail-stats", `#/containers/${workerId}?tab=stats`],
  ["images", "#/images"],
  ["volumes", "#/volumes"],
  ["networks", "#/networks"],
  ["settings", "#/settings"],
];

const report = { violations: {} };
for (const [width, height, label] of [
  [1280, 800, "wide"],
  [720, 720, "narrow"],
]) {
  await page.setViewportSize({ width, height });
  for (const [name, hash] of routes) {
    await go(hash);
    for (const t of ["light", "dark"]) {
      if (label === "narrow" && t === "dark") continue;
      await theme(t);
      if (name === "detail-stats") await page.waitForTimeout(6500);
      await page.screenshot({ path: join(outDir, `${round}-${label}-${t}-${name}.png`) });
      if (label === "wide") {
        const result = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
        for (const v of result.violations) {
          const key = `${v.id} (${v.impact})`;
          report.violations[key] ??= { help: v.help, where: [] };
          report.violations[key].where.push(`${name}/${t}: ${v.nodes.slice(0, 3).map((n) => n.target.join(" ")).join(" | ")}`);
        }
      }
    }
  }
}

await page.setViewportSize({ width: 1280, height: 800 });
await theme("light");
await page.emulateMedia({ forcedColors: "active" });
await go("#/containers");
await page.screenshot({ path: join(outDir, `${round}-wide-hc-containers.png`) });
await page.emulateMedia({ forcedColors: "none" });

// Overlays: command palette, row menu, engine switcher.
await go("#/containers");
await page.keyboard.press("Control+k");
await page.waitForTimeout(400);
await page.keyboard.type("shop");
await page.waitForTimeout(300);
await page.screenshot({ path: join(outDir, `${round}-wide-light-palette.png`) });
await page.keyboard.press("Escape");
await page.keyboard.press("Escape");
await page.waitForTimeout(400);
await page.getByRole("button", { name: /More actions for shop-web-1/ }).click();
await page.waitForTimeout(300);
await page.screenshot({ path: join(outDir, `${round}-wide-light-row-menu.png`) });
await page.keyboard.press("Escape");
await page.getByRole("button", { name: /^Engine:/ }).click();
await page.waitForTimeout(400);
await page.screenshot({ path: join(outDir, `${round}-wide-light-engines.png`) });
await page.keyboard.press("Escape");
await page.waitForTimeout(300);

// Live pull: open the dialog by shortcut, submit, and capture the activity panel mid-flight.
await page.keyboard.press("Control+Shift+D");
await page.waitForTimeout(400);
await page.screenshot({ path: join(outDir, `${round}-wide-light-pull-dialog.png`) });
await page.keyboard.type(process.env.PULL_REF ?? "nginx:1.29-alpine");
await page.keyboard.press("Enter");
await page.waitForTimeout(Number(process.env.PULL_CAPTURE_MS ?? 2500));
await page.screenshot({ path: join(outDir, `${round}-wide-light-pulling.png`) });
await page.waitForTimeout(20000);
await page.screenshot({ path: join(outDir, `${round}-wide-light-pulled.png`) });
await page.keyboard.press("Escape");

writeFileSync(join(outDir, `${round}-axe.json`), JSON.stringify(report, null, 2));
console.log(JSON.stringify(report, null, 2));
await browser.close();
