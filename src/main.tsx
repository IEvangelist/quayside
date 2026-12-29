import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import React, { lazy, Suspense } from "react";
import ReactDOM from "react-dom/client";
import { HashRouter } from "react-router";
import { App } from "./App";
import { engineNames } from "./lib/api";
import { ActivityProvider, useActivity } from "./lib/activity";
import { EngineProvider } from "./lib/engine";
import { PreferencesProvider } from "./lib/preferences";
import { ContextMenuProvider } from "./lib/contextMenu";
import { UiProvider } from "./lib/ui";
import { UpdatesProvider } from "./lib/updates";
import { TooltipLayer } from "./components/Tooltips";
import { AppCrash, ErrorBoundary } from "./components/ErrorBoundary";
import { reportUncaughtErrors } from "./lib/diagnostics";
import { platform } from "./lib/platform";
import { followWindowFocus } from "./lib/windowFocus";
import "./styles/app.css";

/** The update dialog loads just after first paint; nothing can open it sooner. */
const UpdateDialog = lazy(() => import("./components/UpdateDialog").then((m) => ({ default: m.UpdateDialog })));

reportUncaughtErrors();
followWindowFocus();
// Styles follow the OS: macOS's traffic lights sit over the title bar, for one.
document.documentElement.dataset.platform = platform;

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: (failures, error) => failures < 1 && (error as { code?: string }).code !== "engineChanged",
      refetchOnWindowFocus: true,
    },
  },
});

function EngineWithNotifications({ children }: { children: React.ReactNode }) {
  const { notify } = useActivity();
  return (
    <EngineProvider
      onDisconnect={(engine, reason) =>
        notify(
          {
            tone: "warn",
            title: `Can't reach ${engineNames[engine]}`,
            description: reason ?? "Quayside keeps trying to reconnect.",
          },
          "disconnect",
        )
      }
    >
      {children}
    </EngineProvider>
  );
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary scope="app" fallback={(props) => <AppCrash {...props} />}>
      <PreferencesProvider>
        <QueryClientProvider client={queryClient}>
          <HashRouter>
            <ActivityProvider>
              <EngineWithNotifications>
                <UpdatesProvider>
                  <UiProvider>
                    <ContextMenuProvider>
                      <App />
                      <Suspense fallback={null}>
                        <UpdateDialog />
                      </Suspense>
                      <TooltipLayer />
                    </ContextMenuProvider>
                  </UiProvider>
                </UpdatesProvider>
              </EngineWithNotifications>
            </ActivityProvider>
          </HashRouter>
        </QueryClientProvider>
      </PreferencesProvider>
    </ErrorBoundary>
  </React.StrictMode>,
);
