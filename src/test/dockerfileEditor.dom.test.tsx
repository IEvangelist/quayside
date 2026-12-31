// @vitest-environment jsdom
import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const state = vi.hoisted(() => ({
  confirm: vi.fn(async (_options: { title: string; confirmLabel?: string }) => true),
  toTray: false,
  listener: null as null | ((event: { preventDefault: () => void }) => unknown),
  unlisten: vi.fn(),
  destroy: vi.fn(async () => {}),
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    onCloseRequested: async (listener: (event: { preventDefault: () => void }) => unknown) => {
      state.listener = listener;
      return () => {
        state.listener = null;
        state.unlisten();
      };
    },
    destroy: state.destroy,
  }),
}));
vi.mock("../lib/ui", () => ({ useUi: () => ({ confirm: state.confirm }) }));
vi.mock("../lib/preferences", async (original) => ({
  ...(await original<typeof import("../lib/preferences")>()),
  usePreference: (key: string) => (key === "closeToTray" ? state.toTray : undefined),
}));

import { dropBuffer, keepBuffer, useUnsavedCloseGuard } from "../lib/dockerfileEditor";
import { fromFile } from "../lib/dockerfileEditorCalls";

const PATH = "C:\\src\\api\\Dockerfile";
const SAVED = "FROM node:22\n";
const buffer = (text: string) => ({ path: PATH, text, saved: { text: SAVED, fingerprint: "1" }, format: fromFile(SAVED).format, at: Date.now() });

/** Closes the window as the title bar's close button does, and returns the close event. */
async function closeWindow() {
  const event = { preventDefault: vi.fn() };
  await act(async () => void (await state.listener!(event)));
  return event;
}

afterEach(() => {
  dropBuffer(PATH);
  state.toTray = false;
  state.listener = null;
  vi.clearAllMocks();
});

describe("closing the window with an unsaved Dockerfile", () => {
  it("listens only while a Dockerfile is unsaved, and closes only when you say so", async () => {
    keepBuffer(buffer(SAVED));
    renderHook(() => useUnsavedCloseGuard());
    expect(state.listener).toBeNull();

    act(() => keepBuffer(buffer("FROM node:23\n")));
    await waitFor(() => expect(state.listener).not.toBeNull());

    state.confirm.mockResolvedValueOnce(false);
    const kept = await closeWindow();
    expect(kept.preventDefault).toHaveBeenCalled();
    expect(state.confirm).toHaveBeenCalledWith(expect.objectContaining({ title: "Close Quayside with an unsaved Dockerfile?", confirmLabel: "Close Without Saving" }));
    expect(state.destroy).not.toHaveBeenCalled();

    await closeWindow();
    expect(state.destroy).toHaveBeenCalledTimes(1);

    act(() => keepBuffer(buffer(SAVED)));
    await waitFor(() => expect(state.unlisten).toHaveBeenCalled());
    expect(state.listener).toBeNull();
  });

  it("doesn't ask when closing keeps Quayside running, since the window and its text stay", async () => {
    state.toTray = true;
    keepBuffer(buffer("FROM node:23\n"));
    renderHook(() => useUnsavedCloseGuard());
    await waitFor(() => expect(state.listener).not.toBeNull());

    const event = await closeWindow();
    expect(event.preventDefault).toHaveBeenCalled();
    expect(state.confirm).not.toHaveBeenCalled();
    expect(state.destroy).not.toHaveBeenCalled();
  });
});
