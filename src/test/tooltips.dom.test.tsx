// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SHOW_DELAY, Tip, TooltipLayer } from "../components/Tooltips";

const hover = (el: Element) => fireEvent.pointerOver(el, { pointerType: "mouse" });
const wait = (ms = SHOW_DELAY) => act(() => void vi.advanceTimersByTime(ms));

describe("tooltip layer", () => {
  // Timers only: jsdom delivers MutationObserver records as microtasks.
  beforeEach(() => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] }));
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("draws a title after a rest, holds it back while hovered and puts it back on leaving", () => {
    render(
      <>
        <span title="C:\Users\you\.quayside\builds">builds</span>
        <span>elsewhere</span>
        <TooltipLayer />
      </>,
    );
    const name = screen.getByText("builds");
    hover(name);
    expect(name.hasAttribute("title")).toBe(false);
    expect(screen.queryByRole("tooltip")).toBeNull();
    wait();
    const tip = screen.getByRole("tooltip");
    expect(tip.textContent).toBe("C:\\Users\\you\\.quayside\\builds");
    expect(name.getAttribute("aria-describedby")).toBe(tip.firstElementChild?.id);

    hover(screen.getByText("elsewhere"));
    wait(200);
    expect(screen.queryByRole("tooltip")).toBeNull();
    expect(name.getAttribute("title")).toBe("C:\\Users\\you\\.quayside\\builds");
    expect(name.hasAttribute("aria-describedby")).toBe(false);
  });

  it("shows markup from <Tip>, follows a title React changes and closes on Esc", async () => {
    const { rerender } = render(
      <>
        <Tip content={<strong>Owner only</strong>}>
          <span>access</span>
        </Tip>
        <span title="one">count</span>
        <TooltipLayer />
      </>,
    );
    hover(screen.getByText("access"));
    wait();
    expect(screen.getByRole("tooltip").querySelector("strong")?.textContent).toBe("Owner only");

    // Moving straight to the next one shows it without another wait.
    hover(screen.getByText("count"));
    expect(screen.getByRole("tooltip").textContent).toBe("one");
    rerender(
      <>
        <Tip content={<strong>Owner only</strong>}>
          <span>access</span>
        </Tip>
        <span title="two">count</span>
        <TooltipLayer />
      </>,
    );
    await vi.waitFor(() => expect(screen.getByRole("tooltip").textContent).toBe("two"));
    expect(screen.getByText("count").hasAttribute("title")).toBe(false);

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("ignores elements without a title and touch", () => {
    render(
      <>
        <span title="  ">blank</span>
        <span title="tapped">touch</span>
        <TooltipLayer />
      </>,
    );
    hover(screen.getByText("blank"));
    fireEvent.pointerOver(screen.getByText("touch"), { pointerType: "touch" });
    wait();
    expect(screen.queryByRole("tooltip")).toBeNull();
    expect(screen.getByText("touch").getAttribute("title")).toBe("tapped");
  });

  it("leaves a frame's title alone: it's the frame's name, and the page inside has its own tooltips", () => {
    render(
      <div title="Extension">
        <iframe title="Hello" />
        <TooltipLayer />
      </div>,
    );
    const frame = screen.getByTitle("Hello");
    hover(frame);
    wait();
    expect(screen.queryByRole("tooltip")).toBeNull();
    expect(frame.getAttribute("title")).toBe("Hello");
  });

  // W11: a 500 ms check ran for the window's whole life, tooltip or not.
  it("runs nothing on a timer while no tooltip shows", () => {
    render(
      <>
        <span title="Engine: WSL Containers">engine</span>
        <span>elsewhere</span>
        <TooltipLayer />
      </>,
    );
    expect(vi.getTimerCount(), "nothing waits before a tooltip shows").toBe(0);
    hover(screen.getByText("engine"));
    wait();
    expect(screen.getByRole("tooltip")).toBeTruthy();
    expect(vi.getTimerCount(), "the check that its control is still there").toBe(1);
    hover(screen.getByText("elsewhere"));
    wait(200);
    expect(screen.queryByRole("tooltip")).toBeNull();
    expect(vi.getTimerCount(), "and nothing once it's gone").toBe(0);
  });
});

describe("a tooltip stays while hover or focus is on its control (WCAG 1.4.13)", () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] }));
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    delete (document as { elementFromPoint?: unknown }).elementFromPoint;
  });

  it("stays when something else scrolls or gets clicked, and closes on a click on its control", () => {
    render(
      <>
        <div data-testid="log">
          <p>GET /health 200</p>
        </div>
        <button type="button" title="Restart shop-api-1">
          restart
        </button>
        <span>elsewhere</span>
        <TooltipLayer />
      </>,
    );
    const button = screen.getByText("restart");
    hover(button);
    wait();
    // A followed log scrolls, and something else on the page is clicked.
    fireEvent.scroll(screen.getByTestId("log"));
    fireEvent.pointerDown(screen.getByText("elsewhere"), { pointerType: "mouse" });
    wait(1000);
    expect(screen.getByRole("tooltip").textContent).toBe("Restart shop-api-1");

    fireEvent.pointerDown(button, { pointerType: "mouse" });
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("keeps one keyboard focus opened while the pointer comes and goes, and closes once both have left", () => {
    render(
      <>
        <button type="button" title="Copy the address">
          copy
        </button>
        <span>elsewhere</span>
        <TooltipLayer />
      </>,
    );
    const button = screen.getByText("copy");
    act(() => button.focus());
    expect(screen.getByRole("tooltip").textContent).toBe("Copy the address");
    hover(button);
    hover(screen.getByText("elsewhere"));
    wait(1000);
    expect(screen.getByRole("tooltip").textContent).toBe("Copy the address");
    expect(button.getAttribute("title")).toBe("Copy the address");

    act(() => button.blur());
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("stays when the pointer moves from the tooltip back to its control", () => {
    render(
      <>
        <span title="C:\data\orders">orders</span>
        <TooltipLayer />
      </>,
    );
    const name = screen.getByText("orders");
    hover(name);
    wait();
    const tip = screen.getByRole("tooltip");
    hover(tip);
    // React Aria asks to close as the pointer leaves the tooltip; the pointer is back on the control.
    fireEvent.pointerOut(tip, { pointerType: "mouse", relatedTarget: name });
    hover(name);
    wait(1000);
    expect(screen.getByRole("tooltip").textContent).toBe("C:\\data\\orders");
  });

  it("goes with its control when the control's list scrolls under a resting pointer, and closes once the pointer is off it", () => {
    render(
      <div data-testid="list">
        <span title="shop-web-1">web</span>
        <span>worker</span>
        <TooltipLayer />
      </div>,
    );
    const name = screen.getByText("web");
    name.getBoundingClientRect = () => ({ x: 10, y: 10, top: 10, left: 10, bottom: 26, right: 50, width: 40, height: 16, toJSON: () => ({}) });
    let under: Element = name;
    (document as unknown as { elementFromPoint?: () => Element }).elementFromPoint = () => under;
    hover(name);
    wait();
    fireEvent.scroll(screen.getByTestId("list"));
    expect(screen.getByRole("tooltip").textContent).toBe("shop-web-1");

    under = screen.getByText("worker");
    fireEvent.scroll(screen.getByTestId("list"));
    expect(screen.queryByRole("tooltip")).toBeNull();
  });
});
