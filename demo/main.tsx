// The demo build: Quayside's real UI with its backend replaced by fixtures. The mocks go in
// before any app module loads, then the app's own entry renders exactly as it does in Tauri.
import { installMocks } from "./fixtures/mock";

installMocks();
// The demo shows the Windows app on every OS, or the Mac app with ?os=mac.
const mac = new URLSearchParams(location.search).get("os") === "mac";
document.documentElement.dataset.platform = mac ? "macos" : "windows";
if (mac) localStorage.setItem("quayside.lastEngineName", "Apple Containers");
void import("../src/main.tsx");
