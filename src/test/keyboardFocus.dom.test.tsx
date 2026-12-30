// @vitest-environment jsdom
/**
 * Keyboard focus that stays put (docs/specs/retro-0.12.md, retro-keyboard-focus): app shortcuts leave
 * a terminal's Ctrl and Alt chords to its shell (B3), and a focus move that waits for a frame, a timer
 * or a result doesn't take focus from where the person moved it meanwhile (B5).
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { installMocks } from "../../demo/fixtures/mock";
import { ContainerTerminal } from "../components/Terminal";
import type { TerminalEvent } from "../lib/api";
import { focusIfStill, focusIsStill } from "../lib/focus";
import { PreferencesProvider } from "../lib/preferences";
import { useShortcuts, type ShortcutId } from "../lib/shortcuts";

// xterm draws to a canvas jsdom doesn't have; this one keeps its hidden textarea, which is what takes focus.
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    options = {};
    textarea: HTMLTextAreaElement | undefined;
    open(host: HTMLElement) {
      const box = document.createElement("div");
      box.className = "xterm";
      this.textarea = document.createElement("textarea");
      this.textarea.setAttribute("aria-label", "Terminal input");
      box.append(this.textarea);
      host.append(box);
    }
    focus() {
      this.textarea?.focus();
    }
    loadAddon() {}
    attachCustomKeyEventHandler() {}
    onData() {
      return { dispose() {} };
    }
    write() {}
    reset() {}
    clear() {}
    getSelection() {
      return "";
    }
    dispose() {}
  },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit() {}
  },
}));
vi.mock("../lib/engine", () => ({ useActiveKind: () => "docker" }));
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify: vi.fn() }) }));

beforeAll(() => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  installMocks();
});

afterEach(() => cleanup());

function Shortcuts({ handlers }: { handlers: Partial<Record<ShortcutId, () => void>> }) {
  useShortcuts(handlers);
  return (
    <>
      <input aria-label="Name" />
      <div className="xterm">
        <textarea aria-label="Terminal input" />
      </div>
    </>
  );
}

function renderShortcuts(handlers: Partial<Record<ShortcutId, () => void>>) {
  render(
    <PreferencesProvider>
      <Shortcuts handlers={handlers} />
    </PreferencesProvider>,
  );
  return screen.getByRole("textbox", { name: "Terminal input" });
}

describe("shortcuts while typing in a terminal (B3)", () => {
  it("leave Ctrl and Alt chords to the shell, and keep them outside it", () => {
    const handlers = { palette: vi.fn(), sidebar: vi.fn(), ask: vi.fn(), containers: vi.fn(), images: vi.fn(), ai: vi.fn(), activity: vi.fn(), back: vi.fn() };
    const terminal = renderShortcuts(handlers);
    const chords = [
      { key: "k", ctrlKey: true },
      { key: "b", ctrlKey: true },
      { key: "j", ctrlKey: true },
      { key: "1", ctrlKey: true },
      { key: "2", ctrlKey: true },
      { key: "i", ctrlKey: true },
      { key: "A", ctrlKey: true, shiftKey: true },
      { key: "ArrowLeft", altKey: true },
    ];
    for (const chord of chords) expect(fireEvent.keyDown(terminal, chord), `${JSON.stringify(chord)} goes to the shell untouched`).toBe(true);
    for (const handler of Object.values(handlers)) expect(handler).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Name" }), { key: "k", ctrlKey: true });
    fireEvent.keyDown(document.body, { key: "b", ctrlKey: true });
    expect([handlers.palette.mock.calls.length, handlers.sidebar.mock.calls.length]).toEqual([1, 1]);
  });

  it("still keep F5 and Ctrl+R from reloading the window, and F5 still refreshes", () => {
    const refresh = vi.fn();
    const terminal = renderShortcuts({ refresh });
    expect(fireEvent.keyDown(terminal, { key: "F5" })).toBe(false);
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(fireEvent.keyDown(terminal, { key: "r", ctrlKey: true })).toBe(false);
  });

  it("keep Command chords, which a terminal leaves alone on macOS", () => {
    const palette = vi.fn();
    const terminal = renderShortcuts({ palette });
    fireEvent.keyDown(terminal, { key: "k", metaKey: true });
    expect(palette).toHaveBeenCalledTimes(1);
  });
});

describe("a focus move that had to wait (B5)", () => {
  function renderPage() {
    render(
      <main id="main" tabIndex={-1}>
        <section aria-label="Panel">
          <button>Inside</button>
        </section>
        <button>Elsewhere</button>
        <button>Target</button>
      </main>,
    );
    const button = (name: string) => screen.getByRole("button", { name });
    return { main: document.getElementById("main")!, panel: screen.getByRole("region", { name: "Panel" }), inside: button("Inside"), elsewhere: button("Elsewhere"), target: button("Target") };
  }

  it("happens while focus rests on the body or the main pane, or is still where it was or inside the component", () => {
    const { main, panel, inside, elsewhere, target } = renderPage();
    expect(focusIfStill(target, {})).toBe(true);
    expect(document.activeElement).toBe(target);
    for (const [start, still] of [
      [main, {}],
      [inside, { within: [panel] }],
      [elsewhere, { from: elsewhere }],
    ] as const) {
      act(() => start.focus());
      expect(focusIfStill(target, still)).toBe(true);
      expect(document.activeElement).toBe(target);
    }
  });

  it("leaves focus where the person moved it meanwhile", () => {
    const { panel, inside, elsewhere, target } = renderPage();
    act(() => elsewhere.focus());
    expect(focusIsStill({ from: inside, within: [panel] })).toBe(false);
    expect(focusIfStill(target, { from: inside, within: [panel] })).toBe(false);
    expect(document.activeElement).toBe(elsewhere);
  });
});

describe("a terminal that opens after a wait (B5)", () => {
  function renderTerminal() {
    let finish = () => {};
    let emit: (event: TerminalEvent) => void = () => {};
    const open = vi.fn((_session: string, _cols: number, _rows: number, onEvent: (event: TerminalEvent) => void) => {
      emit = onEvent;
      return new Promise<void>((resolve) => (finish = resolve));
    });
    render(
      <PreferencesProvider>
        <QueryClientProvider client={new QueryClient()}>
          <ContainerTerminal containerId="shop-api-1" containerName="shop-api-1" state="running" isVisible open={open} />
        </QueryClientProvider>
      </PreferencesProvider>,
    );
    const opens = () =>
      act(async () => {
        emit({ kind: "data", data: "$ " });
        finish();
      });
    return { open, opens };
  }

  it("takes focus when nobody has moved it", async () => {
    const { open, opens } = renderTerminal();
    expect(open).toHaveBeenCalledTimes(1);
    await opens();
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Terminal input" }));
  });

  it("leaves focus on a button the person tabbed to while it connected, so Enter doesn't go to the shell", async () => {
    const { opens } = renderTerminal();
    const disconnect = await screen.findByRole("button", { name: "Disconnect" });
    act(() => disconnect.focus());
    await opens();
    expect(document.activeElement).toBe(disconnect);
  });
});
