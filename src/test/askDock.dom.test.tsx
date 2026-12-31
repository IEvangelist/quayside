// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { AskDock } from "../components/ai/AskDock";
import { openAsk, resetAsk } from "../lib/ask";
import { ASK_DOCK_KEY } from "../lib/askDock";

vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker" }));
vi.mock("../components/ai/Composer", () => ({ Composer: () => null }));

beforeAll(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  // A 1600px window at 16px text: room for a dock up to 70rem beside the page.
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1600);
});

beforeEach(() => {
  localStorage.clear();
  resetAsk();
  act(() => openAsk());
});

afterEach(cleanup);

function renderDock() {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={["/storage"]}>
        <div className="shell">
          <nav className="sidebar" />
          <main className="main" />
          <AskDock />
        </div>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const saved = () => JSON.parse(localStorage.getItem(ASK_DOCK_KEY) ?? "null");

describe("Ask Quayside's dock layout", () => {
  it("resizes from the keyboard and keeps the width after it's reopened", async () => {
    const user = userEvent.setup();
    const { unmount } = renderDock();
    const edge = screen.getByRole("separator", { name: "Resize Ask Quayside" });
    expect(edge.getAttribute("aria-valuenow")).toBe("26");
    await act(() => new Promise(requestAnimationFrame));
    edge.focus();
    await user.keyboard("{ArrowLeft}{Shift>}{ArrowLeft}{/Shift}");
    expect(edge.getAttribute("aria-valuenow")).toBe("31");
    await user.keyboard("{End}");
    expect(saved()).toEqual({ width: 70, full: false });
    await user.keyboard("{Home}");
    expect(saved().width).toBe(20);
    unmount();

    renderDock();
    expect(screen.getByRole("separator").getAttribute("aria-valuenow")).toBe("20");
    expect(screen.getByRole("complementary").style.getPropertyValue("--ask-dock-w")).toBe("20rem");
  });

  it("resizes by dragging its edge, within the room beside the page", () => {
    renderDock();
    const edge = screen.getByRole("separator");
    fireEvent.pointerDown(edge, { button: 0, clientX: 1000, pointerId: 1 });
    fireEvent.pointerMove(edge, { clientX: 840, pointerId: 1 });
    expect(edge.getAttribute("aria-valuenow")).toBe("36");
    fireEvent.pointerMove(edge, { clientX: -2000, pointerId: 1 });
    fireEvent.pointerUp(edge, { pointerId: 1 });
    expect(saved().width).toBe(70);
    fireEvent.doubleClick(edge);
    expect(saved().width).toBe(26);
  });

  it("goes full screen, taking the page out of reach until it's restored, and remembers it", async () => {
    const user = userEvent.setup();
    const { container, unmount } = renderDock();
    await user.click(screen.getByRole("button", { name: "Full screen" }));
    expect(screen.queryByRole("separator")).toBeNull();
    expect(container.querySelector<HTMLElement>(".main")!.inert).toBe(true);
    expect(saved().full).toBe(true);
    // The button keeps focus as it turns into its opposite, rather than dropping it on the page.
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Exit full screen" }));
    unmount();

    const again = renderDock();
    expect(again.container.querySelector(".ask-dock")!.hasAttribute("data-full")).toBe(true);
    await user.click(screen.getByRole("button", { name: "Exit full screen" }));
    expect(again.container.querySelector<HTMLElement>(".sidebar")!.inert).toBe(false);
    expect(saved().full).toBe(false);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Full screen" }));
  });

  it("leaves focus on a dock button pressed before the dock's first frame", async () => {
    renderDock();
    const button = screen.getByRole("button", { name: "Full screen" });
    button.focus();
    await act(() => new Promise(requestAnimationFrame));
    expect(document.activeElement).toBe(button);
  });

  it("ignores a saved layout it can't read", () => {
    localStorage.setItem(ASK_DOCK_KEY, JSON.stringify({ width: "wide", full: "yes" }));
    renderDock();
    expect(screen.getByRole("separator").getAttribute("aria-valuenow")).toBe("26");
  });

  it("changes width from its width menu with clicks, within the room beside the page (WCAG 2.5.7)", async () => {
    const user = userEvent.setup();
    renderDock();
    await act(() => new Promise(requestAnimationFrame));
    const edge = screen.getByRole("separator", { name: "Resize Ask Quayside" });
    const choose = async (item: string) => {
      await user.click(screen.getByRole("button", { name: "Dock width" }));
      await user.click(await screen.findByRole("menuitem", { name: item }));
    };
    await choose("Wider");
    expect(edge.getAttribute("aria-valuenow")).toBe("30");
    expect(saved()).toEqual({ width: 30, full: false });
    await choose("Narrower");
    await choose("Narrower");
    expect(saved().width).toBe(22);
    // Never narrower than it can be used, and Narrower stops there.
    await choose("Narrower");
    expect(saved().width).toBe(20);
    await user.click(screen.getByRole("button", { name: "Dock width" }));
    expect((await screen.findByRole("menuitem", { name: "Narrower" })).getAttribute("aria-disabled")).toBe("true");
    await user.click(screen.getByRole("menuitem", { name: "Default Width" }));
    expect(saved().width).toBe(26);
    // Focus goes back to the menu's button, once the menu has closed.
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Dock width" })));
  });
});
