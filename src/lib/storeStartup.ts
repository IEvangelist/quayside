import { useQuery } from "@tanstack/react-query";
import { call } from "./api";

/**
 * Start at sign-in in the Microsoft Store's package (`src-tauri/src/msix.rs`). The package can't
 * write a Run key that outlives an update, so Windows starts it through the manifest's startup
 * task, and Windows keeps its state: Task Manager's Startup apps and policy can change it too.
 */

/** `off-by-user`: turned off in Task Manager or Settings, where only you can turn it on again. */
export type StoreSignIn = "on" | "off" | "off-by-user" | "on-by-policy" | "off-by-policy";

export const STORE_STARTUP_KEY = ["store-startup"] as const;

export const storeStartupApi = {
  status: () => call<StoreSignIn>("msix_startup"),
  /** Asks Windows to start Quayside when you sign in, or to stop. */
  set: (enabled: boolean) => call<StoreSignIn>("msix_startup_set", { enabled }),
};

/** The startup task's state, asked only in the Store's package. */
export function useStoreStartup(store: boolean) {
  return useQuery({ queryKey: STORE_STARTUP_KEY, queryFn: storeStartupApi.status, enabled: store, retry: false });
}
