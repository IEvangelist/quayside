// The demo build: Quayside's real UI with its backend replaced by fixtures. The mocks go in
// before any app module loads, then the app's own entry renders exactly as it does in Tauri.
import { installMocks } from "./fixtures/mock";

installMocks();
void import("../src/main.tsx");
