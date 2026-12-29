import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { explanationsNow, HISTORY_KEY, reloadExplanations } from "../lib/aiHistory";
import { ASK_DOCK_KEY, savedDockLayout } from "../lib/askDock";
import { DISMISSED_KEY, reloadDismissed, useDismissed } from "../lib/insights";
import { EXPLORE_REGISTRIES_KEY, savedExploreRegistries } from "../lib/registry";
import aiHistory from "./fixtures/v0.1.2/ai-history.json";
import dismissed from "./fixtures/v0.2.0/insights-dismissed.json";
import exploreRegistries from "./fixtures/v0.6.0/explore-registries.json";
import askDock from "./fixtures/v0.8.0/ask-dock.json";
import recentDockerfiles from "./fixtures/v0.9.0/recent-dockerfiles.json";
import browserPorts from "./fixtures/v0.12.0/browser-ports.json";
import preferences from "./fixtures/v0.12.0/preferences.json";
import preferencesLanguage from "./fixtures/v0.12.0/preferences-language.json";
import compactWhenIdle from "./fixtures/v0.12.0/wsl-compact-when-idle.json";
import sidebarLayout from "./fixtures/v0.12.0/sidebar-layout.json";
import { sanitizeSidebarLayout } from "../lib/sidebarLayout";
import { RECENT_DOCKERFILES_KEY, recentDockerfiles as savedDockerfiles } from "../lib/craft";
import { BROWSER_PORTS_KEY, chosenWebPort, reloadBrowserPorts, savedBrowserPorts } from "../lib/endpoints";
import { sanitizePreferences } from "../lib/preferences";
import { dueNow, readSchedule, reloadSchedule, SCHEDULE_KEY } from "../lib/wsldoctor";

/**
 * What released versions of Quayside left in localStorage (`fixtures/<version>/`), read back the way
 * the app reads it today. Every remembered shape gets a fixture when it ships.
 */
const store = new Map<string, string>();
vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k), clear: () => store.clear() });

beforeEach(() => {
  store.clear();
  reloadExplanations();
  reloadDismissed();
});

describe("state saved by earlier versions", () => {
  it("keeps the AI answers 0.1.2 remembered, with the way to ask again", () => {
    store.set(HISTORY_KEY, JSON.stringify(aiHistory));
    expect(explanationsNow()).toEqual(aiHistory);
  });

  it("keeps the insights 0.2.0 dismissed and snoozed", () => {
    store.set(DISMISSED_KEY, JSON.stringify(dismissed));
    const Probe = () => JSON.stringify(useDismissed());
    expect(JSON.parse(renderToStaticMarkup(<Probe />).replaceAll("&quot;", '"'))).toEqual(dismissed);
  });

  it("keeps the registries 0.6.0 added to Explore as tabs", () => {
    store.set(EXPLORE_REGISTRIES_KEY, JSON.stringify(exploreRegistries));
    expect(savedExploreRegistries()).toEqual(exploreRegistries);
  });

  it("keeps the Ask Quayside dock's width and full screen from 0.8.0", () => {
    store.set(ASK_DOCK_KEY, JSON.stringify(askDock));
    expect(savedDockLayout()).toEqual(askDock);
  });

  it("keeps the Dockerfiles 0.9.0 listed on the Builds page, with their counts", () => {
    store.set(RECENT_DOCKERFILES_KEY, JSON.stringify(recentDockerfiles));
    expect(savedDockerfiles()).toEqual(recentDockerfiles);
  });

  it("keeps the port Open in Browser opens for each container, from 0.12.0", () => {
    store.set(BROWSER_PORTS_KEY, JSON.stringify(browserPorts));
    reloadBrowserPorts();
    expect(savedBrowserPorts()).toEqual(browserPorts);
    const dashboard = [
      { hostIp: "0.0.0.0", hostPort: 18888, containerPort: 18888, protocol: "tcp" },
      { hostIp: "0.0.0.0", hostPort: 4317, containerPort: 18889, protocol: "tcp" },
    ];
    expect(chosenWebPort("aspire-dashboard", dashboard, savedBrowserPorts())).toMatchObject({ chosen: { url: "http://localhost:18888" }, remembered: true });
  });

  it("keeps the preferences 0.12.0 saved, with how often to check images for updates", () => {
    expect(sanitizePreferences(preferences)).toEqual(preferences);
    expect(sanitizePreferences({ ...preferences, imageUpdateChecks: "hourly" })).not.toHaveProperty("imageUpdateChecks");
  });

  it("keeps the language 0.12.0 picked, and leaves out one it doesn't know", () => {
    expect(sanitizePreferences(preferencesLanguage)).toEqual(preferencesLanguage);
    expect(sanitizePreferences({ ...preferencesLanguage, language: "tlh" })).not.toHaveProperty("language");
  });

  it("keeps the disks 0.12.0 was waiting to compact when their engine is next idle", () => {
    store.set(SCHEDULE_KEY, JSON.stringify(compactWhenIdle));
    reloadSchedule();
    expect(readSchedule()).toEqual(compactWhenIdle);
    expect(dueNow(readSchedule(), "docker", [])).toEqual(["docker:data"]);
  });

  it("keeps the sidebar groups 0.12.0 folded and the pages it hid, and drops what isn't a name", () => {
    expect(sanitizeSidebarLayout(sidebarLayout)).toEqual(sidebarLayout);
    expect(sanitizeSidebarLayout({ collapsed: "workflows", hidden: ["/tests", 3, null] })).toEqual({ collapsed: [], hidden: ["/tests"] });
  });
});
