// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { Hash } from "lucide-react";
import { MemoryRouter, useLocation, useNavigate } from "react-router";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useDetailFocus } from "../components/DetailFocus";
import { Fact, Facts } from "../components/DetailLayout";
import { savedDetailFocus } from "../lib/detailFocus";

vi.stubGlobal(
  "ResizeObserver",
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
);

beforeEach(() => localStorage.clear());
afterEach(cleanup);

describe("focus mode on detail pages", () => {
  let focus: ReturnType<typeof useDetailFocus>;
  let go: ReturnType<typeof useNavigate>;
  let search = "";

  function Page({ defaultTab }: { defaultTab: string }) {
    focus = useDetailFocus(defaultTab);
    go = useNavigate();
    search = useLocation().search;
    return null;
  }
  const open = (path: string) =>
    render(
      <MemoryRouter initialEntries={[path]}>
        <Page defaultTab="logs" />
      </MemoryRouter>,
    );

  it("is remembered for each tab, on every page of the same kind", () => {
    open("/containers/web");
    expect(focus.expanded).toBe(false);
    act(() => focus.toggle());
    expect(focus.expanded).toBe(true);
    expect(savedDetailFocus()).toEqual(["containers/*:logs"]);

    act(() => void go("/containers/web?tab=inspect"));
    expect(focus.expanded).toBe(false);
    act(() => void go("/containers/api?tab=logs"));
    expect(focus.expanded).toBe(true);
    // Another kind of page remembers its own.
    act(() => void go("/apps/shop?tab=logs"));
    expect(focus.expanded).toBe(false);

    act(() => void go("/containers/web"));
    act(() => focus.toggle());
    expect(focus.expanded).toBe(false);
    expect(savedDetailFocus()).toEqual([]);
  });

  it("opens a link's tab focused without remembering it, and leaves it to that tab", () => {
    open("/containers/web?tab=logs&expand=1");
    expect(focus.expanded).toBe(true);
    expect(savedDetailFocus()).toEqual([]);

    // Switching tabs keeps the rest of the address, as the pages do.
    act(() => void go(`/containers/web${search.replace("tab=logs", "tab=terminal")}`));
    expect(focus.expanded).toBe(false);
    expect(new URLSearchParams(search).has("expand")).toBe(false);
  });

  it("leaves focus mode from a link and forgets the link", () => {
    open("/containers/web?tab=logs&expand=1");
    act(() => focus.toggle());
    expect(focus.expanded).toBe(false);
    expect(new URLSearchParams(search).has("expand")).toBe(false);
    expect(savedDetailFocus()).toEqual([]);
  });
});

describe("a detail page's facts in a short window", () => {
  const tiles = (limits: string | null) => (
    <Facts fold label="About web">
      <Fact icon={Hash} label="Image">
        <a className="mono" href="#/images/nginx">
          nginx:1.29-alpine
        </a>
        <a href="#/images/nginx?tab=updates">Update</a>
      </Fact>
      <Fact icon={Hash} label="Endpoints" action={<button type="button">Edit ports</button>}>
        <ul>
          <li>
            <span>localhost:8080</span>
            <span>
              <span aria-hidden="true">→ </span>
              <span className="visually-hidden">to container port</span>
              80/tcp
            </span>
          </li>
          <li>
            <span>localhost:8443</span>
            <span>
              <span aria-hidden="true">→ </span>
              443/tcp
            </span>
          </li>
        </ul>
      </Fact>
      <Fact icon={Hash} label="Limits">
        {limits ?? <span className="skeleton" />}
      </Fact>
    </Facts>
  );
  const line = () =>
    [...document.querySelectorAll(".facts-line-item")].map((item) => [item.querySelector("dt")!.textContent, item.querySelector("dd")!.textContent, item.querySelector("dd")!.className]);

  it("reads each tile as it's drawn into one line, and keeps it in step with the tiles", async () => {
    const { rerender } = render(tiles(null));
    expect(line()).toEqual([
      ["Image", "nginx:1.29-alpine Update", "mono"],
      ["Endpoints", "localhost:8080 → 80/tcp, localhost:8443 → 443/tcp", ""],
    ]);
    rerender(tiles("2 CPUs"));
    await waitFor(() => expect(line()).toContainEqual(["Limits", "2 CPUs", ""]));
  });

  it("opens and folds the tiles from the line's chevron", () => {
    const { container } = render(tiles("2 CPUs"));
    const fold = container.querySelector(".facts-fold")!;
    const show = screen.getByRole("button", { name: "Show Details" });
    expect(show.getAttribute("aria-expanded")).toBe("false");
    expect(show.getAttribute("aria-controls")).toBe(container.querySelector("dl.facts")!.id);

    fireEvent.click(show);
    expect(fold.hasAttribute("data-open")).toBe(true);
    expect(screen.getByRole("button", { name: "Hide Details" }).getAttribute("aria-expanded")).toBe("true");

    // The rest of the line is a mouse target for the same control.
    fireEvent.click(container.querySelector(".facts-line-items")!);
    expect(fold.hasAttribute("data-open")).toBe(false);
  });
});
