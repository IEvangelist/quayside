/** Installs Tauri's IPC mocks so the real app runs in a browser against the fixtures. */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { dispatch } from "./handlers";

export function installMocks() {
  mockWindows("main");
  mockIPC((cmd, args) => dispatch(cmd, (args ?? {}) as Record<string, unknown>), { shouldMockEvents: true });
}
