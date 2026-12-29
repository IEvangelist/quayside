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
});
