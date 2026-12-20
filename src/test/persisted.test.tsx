import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { explanationsNow, HISTORY_KEY, reloadExplanations } from "../lib/aiHistory";
import { DISMISSED_KEY, reloadDismissed, useDismissed } from "../lib/insights";
import aiHistory from "./fixtures/v0.1.2/ai-history.json";
import dismissed from "./fixtures/v0.2.0/insights-dismissed.json";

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
});
