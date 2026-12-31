// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DictationSection } from "../components/ai/DictationSettings";
import type { VoiceStatus } from "../lib/ai";

const settings = { provider: "copilot", dictation: "model" };
let aiSettings: Record<string, unknown> = settings;
let model: VoiceStatus["model"];
let job: { progress: { done: number; of: number } | null; unpacking: boolean } | null = null;
const actions = { download: vi.fn(), remove: vi.fn(), cancelDownload: vi.fn() };

vi.mock("../lib/ai", () => ({
  aiApi: { save: vi.fn() },
  useAi: () => ({ data: { settings: aiSettings } }),
}));
vi.mock("../lib/aiAssist", () => ({ useAiUpdate: () => vi.fn() }));
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify: vi.fn() }) }));
vi.mock("../lib/dictation", async (actual) => ({
  ...(await actual<typeof import("../lib/dictation")>()),
  useVoiceModel: () => {
    const data: VoiceStatus = { system: { kind: null, available: false, note: null }, model };
    return { voice: { data }, model, downloading: !!job, progress: job?.progress ?? null, unpacking: job?.unpacking ?? false, ...actions };
  },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  aiSettings = settings;
  job = null;
});

const base = { supported: true, name: "Nemotron 3.5 ASR", runtime: "sherpa-onnx 2.0.4", downloadBytes: 507_000_000 };
const show = () =>
  render(
    <MemoryRouter initialEntries={["/ai"]}>
      <DictationSection />
    </MemoryRouter>,
  );

describe("the AI page's Dictation section", () => {
  it("shows the installed model in use, what it takes on disk, and removes it", async () => {
    model = { ...base, installed: true, diskBytes: 682_000_000, folder: "C:\\data\\ai\\voice\\m" };
    show();
    expect(screen.getByRole("heading", { name: /Nemotron 3\.5 ASR/ }).textContent).toContain("In Use");
    expect(screen.getByText("Installed · 682 MB")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Show Nemotron 3.5 ASR in its folder" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Remove Nemotron 3.5 ASR" }));
    expect(actions.remove).toHaveBeenCalledOnce();
  });

  it("offers the download with its size when the model isn't there", async () => {
    model = { ...base, installed: false, diskBytes: null, folder: null };
    show();
    expect(screen.getByText("Not installed · 507 MB download")).toBeTruthy();
    expect(screen.queryByText("In Use")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Download" }));
    expect(actions.download).toHaveBeenCalledWith(false);
  });

  it("shows a download's progress, then that it's unpacking, and can cancel it", async () => {
    model = { ...base, installed: false, diskBytes: null, folder: null };
    job = { progress: { done: 121, of: 484 }, unpacking: false };
    const { rerender } = show();
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("25");
    expect(screen.getByText("121 of 484 MB")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Download" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(actions.cancelDownload).toHaveBeenCalledOnce();

    job = { progress: { done: 484, of: 484 }, unpacking: true };
    rerender(
      <MemoryRouter initialEntries={["/ai"]}>
        <DictationSection />
      </MemoryRouter>,
    );
    expect(screen.getByText("Unpacking…")).toBeTruthy();
  });

  it("with AI off, still shows a model on disk so it can be removed, and nothing otherwise", () => {
    aiSettings = { provider: "off", dictation: "auto" };
    model = { ...base, installed: true, diskBytes: 1, folder: null };
    show();
    expect(screen.queryByRole("radiogroup", { name: "Dictation" })).toBeNull();
    expect(screen.getByRole("button", { name: "Remove Nemotron 3.5 ASR" })).toBeTruthy();
    cleanup();

    model = { ...base, installed: false, diskBytes: null, folder: null };
    const { container } = show();
    expect(container.textContent).toBe("");
  });
});
