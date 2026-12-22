// The demo build: Quayside's real UI with its backend replaced by fixtures. The mocks go in
// before any app module loads, then the app's own entry renders exactly as it does in Tauri.
import { installMocks } from "./fixtures/mock";

installMocks();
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
