// The demo build: Quayside's real UI with its backend replaced by fixtures. The mocks go in
// before any app module loads, then the app's own entry renders exactly as it does in Tauri.
// The clock goes first of all, so `?now=` is in place before any fixture reads the time.
import "./fixtures/clock";
import pkg from "../package.json";
import { scenarios, undeclaredScenarioPrefixes } from "./fixtures/handlers";
import { installMocks } from "./fixtures/mock";
import { allFlags, demoOs, fixedNow, flags, policy, scenario } from "./fixtures/params";

declare global {
  interface Window {
    /** What the demo was started with, for flows to check (`e2e/flows.mjs`). */
    __quaysideDemo?: { scenario: string; scenarios: string[]; scenarioPrefixes: string[]; os: string; flags: string[]; policy: typeof policy; now: number | null };
  }
}

installMocks();
window.__quaysideDemo = { scenario, scenarios: Object.keys(scenarios), scenarioPrefixes: undeclaredScenarioPrefixes, os: demoOs, flags: allFlags ? ["all"] : [...flags], policy, now: fixedNow };
// A few past updates, so About shows its update history.
const day = 86_400_000;
localStorage.setItem(
  "quayside.updates.v1",
  JSON.stringify({
    lastVersion: pkg.version,
    history: [
      { from: "0.8.1", to: pkg.version, at: Date.now() - 2 * day },
      { from: "0.7.1", to: "0.8.0", at: Date.now() - 19 * day },
      { from: "0.6.1", to: "0.7.0", at: Date.now() - 41 * day },
      { from: "0.6.0", to: "0.6.1", at: Date.now() - 44 * day },
      { from: "0.5.0", to: "0.6.0", at: Date.now() - 52 * day },
      { from: "0.4.0", to: "0.5.0", at: Date.now() - 60 * day },
      { from: "0.3.1", to: "0.4.0", at: Date.now() - 71 * day },
    ],
  }),
);
// Dockerfiles opened in the workbench before, so Builds lists them.
localStorage.setItem(
  "quayside.dockerfiles.v1",
  JSON.stringify([
    { path: "C:\\src\\storefront\\api\\Dockerfile", context: "C:\\src\\storefront\\api", at: Date.now() - 3 * 3_600_000, problems: 1, warnings: 7 },
    { path: "C:\\src\\storefront\\worker\\Dockerfile", context: "C:\\src\\storefront\\worker", at: Date.now() - 2 * day, problems: 0, warnings: 0 },
  ]),
);
// The demo shows the Windows app on every OS, or the Mac or Linux app with ?os=mac or ?os=linux.
const os = new URLSearchParams(location.search).get("os");
const mac = os === "mac";
document.documentElement.dataset.platform = mac ? "macos" : os === "linux" ? "linux" : "windows";
if (os === "linux") localStorage.setItem("quayside.lastEngineName", "Docker Engine");
if (mac) {
  localStorage.setItem("quayside.lastEngineName", "Apple Containers");
  // macOS draws the window's traffic lights itself, so the browser demo paints stand-ins where
  // tauri.macos.conf.json's trafficLightPosition puts them, in the space app.css leaves for them.
  const lights = document.createElement("div");
  lights.setAttribute("aria-hidden", "true");
  lights.style.cssText = "position:fixed;top:14px;left:14px;z-index:2147483647;display:flex;gap:8px;pointer-events:none";
  for (const [fill, edge] of [["#ff5f57", "#e0443e"], ["#febc2e", "#dea123"], ["#28c840", "#1aab29"]]) {
    const dot = document.createElement("span");
    dot.style.cssText = `width:12px;height:12px;border-radius:50%;background:${fill};box-shadow:inset 0 0 0 0.5px ${edge}`;
    lights.append(dot);
  }
  document.documentElement.append(lights);
}
void import("../src/main.tsx");
