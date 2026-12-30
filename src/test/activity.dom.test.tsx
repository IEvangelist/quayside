// @vitest-environment jsdom
/**
 * Jobs are read through `useJobs`, which re-renders a component only when what it selects changes
 * (docs/performance.md has the render budget for a job's progress). These are the cases where
 * selecting could go stale.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen } from "@testing-library/react";
import { useState, type ReactNode } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { useActivity, useJobs } from "../lib/activity";
import { switchLanguage, t } from "../lib/i18n";

let actions: ReturnType<typeof useActivity>;
function Actions() {
  actions = useActivity();
  return null;
}

beforeAll(async () => {
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  const { installMocks } = await import("../../demo/fixtures/mock");
  installMocks();
}, 60_000);

afterEach(async () => {
  cleanup();
  await act(() => switchLanguage("en"));
});

async function providers(children: ReactNode) {
  const { ActivityProvider } = await import("../lib/activity");
  const { EngineProvider } = await import("../lib/engine");
  const { PreferencesProvider } = await import("../lib/preferences");
  const { UiProvider } = await import("../lib/ui");
  const { UpdatesProvider } = await import("../lib/updates");
  return (
    <PreferencesProvider>
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <MemoryRouter initialEntries={["/containers"]}>
          <ActivityProvider>
            <EngineProvider onDisconnect={() => {}}>
              <UpdatesProvider>
                <UiProvider>
                  <Actions />
                  {children}
                </UiProvider>
              </UpdatesProvider>
            </EngineProvider>
          </ActivityProvider>
        </MemoryRouter>
      </QueryClientProvider>
    </PreferencesProvider>
  );
}

/** A task that runs until the test ends and says nothing meanwhile. */
const quiet = () => new Promise<void>(() => {});

describe("reading jobs", () => {
  it("finds the job a task started by the id the task kept, before the task says anything", async () => {
    // As Deploy, Devices and Security keep theirs: in a variable `start` sets, so they find the job after a page closes and opens again.
    let kept: string | null = null;
    function Publish() {
      const publishing = useJobs((jobs) => jobs.some((j) => j.id === kept && j.status === "running"));
      return <p>{publishing ? "Publishing" : "Idle"}</p>;
    }
    render(await providers(<Publish />));
    expect(screen.getByText("Idle")).toBeTruthy();

    await act(async () =>
      actions.runTask("docker", "Publish", (id) => ((kept = id), quiet()), { title: "Published" }),
    );
    expect(screen.getByText("Publishing")).toBeTruthy();
  });

  it("says what the running job is doing in the window's language, when it changes", async () => {
    const { StatusBar } = await import("../components/Activity");
    function Bar() {
      const [open, setOpen] = useState(false);
      return <StatusBar activityOpen={open} onActivityOpenChange={setOpen} />;
    }
    render(await providers(<Bar />));
    await act(async () => actions.runTask("docker", "Publish", quiet, { title: "Published" }));
    const chip = () => document.querySelector(".statusbar-button .truncate")?.textContent;
    expect(chip()).toBe("Publish · Working…");

    // Nothing about the job changed, but its summary is in another language now.
    await act(() => switchLanguage("pseudo"));
    const working = t("activity.summary.working", "Working…");
    expect(working).not.toBe("Working…");
    expect(chip()).toBe(`Publish · ${working}`);
  });
});
