import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { answerFinder, explanationsNow, HISTORY_KEY, OLD_TITLES, reloadExplanations, type Explanation } from "../lib/aiHistory";
import { ASK_DOCK_KEY, savedDockLayout } from "../lib/askDock";
import { DISMISSED_KEY, reloadDismissed, useDismissed } from "../lib/insights";
import { EXPLORE_REGISTRIES_KEY, savedExploreRegistries } from "../lib/exploreRegistries";
import aiHistory from "./fixtures/v0.1.2/ai-history.json";
import aiHistoryAssists from "./fixtures/v0.12.1/ai-history.json";
import dismissed from "./fixtures/v0.2.0/insights-dismissed.json";
import exploreRegistries from "./fixtures/v0.6.0/explore-registries.json";
import askDock from "./fixtures/v0.8.0/ask-dock.json";
import recentDockerfiles from "./fixtures/v0.9.0/recent-dockerfiles.json";
import browserPorts from "./fixtures/v0.12.0/browser-ports.json";
import preferences from "./fixtures/v0.12.0/preferences.json";
import preferencesLanguage from "./fixtures/v0.12.0/preferences-language.json";
import compactWhenIdle from "./fixtures/v0.12.0/wsl-compact-when-idle.json";
import sidebarLayout from "./fixtures/v0.12.0/sidebar-layout.json";
import preferencesSingleKeys from "./fixtures/v0.12.1/preferences-single-keys.json";
import detailFocus from "./fixtures/v0.13.1/detail-focus.json";
import preferencesFlight from "./fixtures/v0.13.1/preferences-flight-recorder.json";
import { sanitizeSidebarLayout } from "../lib/sidebarLayout";
import { DETAIL_FOCUS_KEY, savedDetailFocus } from "../lib/detailFocus";
import { RECENT_DOCKERFILES_KEY, recentDockerfiles as savedDockerfiles } from "../lib/craft";
import { BROWSER_PORTS_KEY, chosenWebPort, reloadBrowserPorts, savedBrowserPorts } from "../lib/endpoints";
import { defaultPreferences, sanitizePreferences } from "../lib/preferences";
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

  it("keeps the assist each answer came from in 0.12.1, and finds answers by it in any language", () => {
    store.set(HISTORY_KEY, JSON.stringify(aiHistoryAssists));
    expect(explanationsNow()).toEqual(aiHistoryAssists);
    const find = answerFinder(explanationsNow());
    // Asked while the window showed French and Japanese; the rows ask in English.
    expect(find({ assist: "insight", subject: "api keeps restarting", titles: [OLD_TITLES.diagnose, OLD_TITLES.fix] })?.title).toBe("Diagnostiquer");
    expect(find({ assist: "container", subject: "web", titles: [OLD_TITLES.diagnose] })?.title).toBe("診断");
    expect(find({ assist: "fix", subject: "Port 8080 is taken", titles: [OLD_TITLES.fix] })?.provider).toBe("Ollama");
    // Another assist about the same subject isn't the same question.
    expect(find({ assist: "app", subject: "web", titles: [OLD_TITLES.diagnose] })).toBeUndefined();
  });

  it("finds answers kept before 0.12.1 by their English title, and the newest of two", () => {
    const old: Explanation = { id: "o1", title: "Fix with AI", subject: "api keeps restarting", provider: "Ollama", model: "llama3.2", at: 1_000, text: "Old.", truncated: false, href: null, ask: null };
    const newer: Explanation = { ...old, id: "n1", title: "Diagnostiquer", at: 2_000, background: true, assist: "insight" };
    const question = { assist: "insight", subject: "api keeps restarting", titles: [OLD_TITLES.diagnose, OLD_TITLES.fix] } as const;
    expect(answerFinder([old])(question)?.id).toBe("o1");
    expect(answerFinder([newer, old])(question)?.id).toBe("n1");
    expect(answerFinder([{ ...old, title: "Explain" }])(question)).toBeUndefined();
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

  it("keeps single-key shortcuts on for preferences saved before the setting, and off once turned off", () => {
    const before = { ...defaultPreferences, ...sanitizePreferences(preferences) };
    expect(before.singleKeyShortcuts).toBe(true);
    expect(sanitizePreferences(preferencesSingleKeys)).toEqual(preferencesSingleKeys);
    expect({ ...defaultPreferences, ...sanitizePreferences(preferencesSingleKeys) }.singleKeyShortcuts).toBe(false);
    expect(sanitizePreferences({ ...preferencesSingleKeys, singleKeyShortcuts: "off" })).not.toHaveProperty("singleKeyShortcuts");
  });

  it("keeps the flight recorder's settings, starts earlier preferences at 4 MB, 2,000 events and 30 seconds, and holds them in bounds", () => {
    expect(sanitizePreferences(preferencesFlight)).toEqual(preferencesFlight);
    expect({ ...defaultPreferences, ...sanitizePreferences(preferencesSingleKeys) }).toMatchObject({ flightRecordMb: 4, flightEventsShown: 2_000, flightStepSeconds: 30 });
    expect(sanitizePreferences({ ...preferencesFlight, flightRecordMb: 1e6, flightEventsShown: 10, flightStepSeconds: 2.6 })).toMatchObject({ flightRecordMb: 1_024, flightEventsShown: 500, flightStepSeconds: 3 });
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

  it("keeps the tabs 0.13.1 left in focus mode, and drops what isn't one", () => {
    store.set(DETAIL_FOCUS_KEY, JSON.stringify(detailFocus));
    expect(savedDetailFocus()).toEqual(detailFocus);
    store.set(DETAIL_FOCUS_KEY, JSON.stringify(["images/*:layers", 7, null]));
    expect(savedDetailFocus()).toEqual(["images/*:layers"]);
    store.set(DETAIL_FOCUS_KEY, JSON.stringify({ "containers/*:logs": true }));
    expect(savedDetailFocus()).toEqual([]);
  });
});
