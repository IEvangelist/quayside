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
import { RECENT_DOCKERFILES_KEY, recentDockerfiles as savedDockerfiles } from "../lib/craft";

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
});
