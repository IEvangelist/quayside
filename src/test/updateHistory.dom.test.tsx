// @vitest-environment jsdom
import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

const openUrl = vi.fn();
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl }));

const { UpdateHistory } = await import("../components/About");

describe("Update history", () => {
  const history = [
    { from: "0.8.1", to: "0.9.0-preview.1", at: Date.UTC(2026, 11, 20) },
    { from: "0.7.1", to: "0.8.0", at: Date.UTC(2026, 10, 2) },
  ];

  it("links each version to its release notes and to the changes since the one before", () => {
    render(<UpdateHistory history={history} current="0.9.0-preview.1" />);
    fireEvent.click(screen.getByRole("link", { name: "Release notes for Quayside 0.8.0" }));
    expect(openUrl).toHaveBeenLastCalledWith("https://github.com/IEvangelist/quayside/releases/tag/v0.8.0");
    fireEvent.click(screen.getByRole("link", { name: "Changes from 0.8.1 to 0.9.0-preview.1" }));
    expect(openUrl).toHaveBeenLastCalledWith("https://github.com/IEvangelist/quayside/compare/v0.8.1...v0.9.0-preview.1");
  });

  it("marks the running version and previews only", () => {
    render(<UpdateHistory history={history} current="0.9.0-preview.1" />);
    const [newest, older] = screen.getAllByRole("row").slice(1);
    expect(within(newest).getByText("Running")).toBeTruthy();
    expect(within(newest).getByText("Preview")).toBeTruthy();
    expect(within(older).queryByText("Running")).toBeNull();
    expect(within(older).queryByText("Preview")).toBeNull();
  });

  it("shows the five newest until asked for all", () => {
    const many = Array.from({ length: 8 }, (_, i) => ({ from: `0.${i}.0`, to: `0.${i + 1}.0`, at: Date.UTC(2026, 11, 20 - i) }));
    const { container } = render(<UpdateHistory history={many} current="0.1.0" />);
    const view = within(container);
    expect(view.getAllByRole("row")).toHaveLength(1 + 5);
    fireEvent.click(view.getByRole("button", { name: "Show All 8" }));
    expect(view.getAllByRole("row")).toHaveLength(1 + 8);
    fireEvent.click(view.getByRole("button", { name: "Show Fewer" }));
    expect(view.getAllByRole("row")).toHaveLength(1 + 5);
  });

  it("shows nothing before the first update", () => {
    const { container } = render(<UpdateHistory history={[]} current="0.8.3" />);
    expect(container.innerHTML).toBe("");
  });
});
