import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import React from "react";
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
import { UpdateDialog } from "./components/UpdateDialog";
import "./styles/app.css";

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
    <PreferencesProvider>
      <QueryClientProvider client={queryClient}>
        <HashRouter>
          <ActivityProvider>
            <EngineWithNotifications>
              <UpdatesProvider>
                <UiProvider>
                  <ContextMenuProvider>
                    <App />
                    <UpdateDialog />
                  </ContextMenuProvider>
                </UiProvider>
              </UpdatesProvider>
            </EngineWithNotifications>
          </ActivityProvider>
        </HashRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  </React.StrictMode>,
);
