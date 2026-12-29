// @vitest-environment jsdom
// Text in src/components P to Z that's kept outside a render (docs/specs/w5-i18n-sweep.md): lamps
// that pages and the tray build, constants other pages read, and a count put together for a
// caller's kind of row. Each reads the language when it's read, so it follows a change without a
// reload.
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { STATUS } from "../components/Readiness";
import { REGISTRY_PROVIDERS } from "../components/Registries";
import { SEVERITIES } from "../components/Security";
import { SelectionBar } from "../components/SelectionBar";
import { containerLamp, elsewhereLamp, engineLamp } from "../components/status";
import { switchLanguage } from "../lib/i18n";
import { pseudo } from "../lib/pseudo";

beforeAll(() => {
  class Inert {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", Inert);
});

afterEach(async () => {
  cleanup();
  await act(() => switchLanguage("en"));
});

/** A message as the pseudo-locale shows it, placeholders filled. */
const inPseudo = (english: string, values: Record<string, string> = {}) => pseudo(english).replace(/\{\{(\w+)\}\}/g, (_, name: string) => values[name]);

describe("text kept outside a render", () => {
  it("reads the language each time, constants included", async () => {
    const other = REGISTRY_PROVIDERS.find((p) => p.id === "other")!;
    const critical = SEVERITIES.find((s) => s.id === "critical")!;
    expect([elsewhereLamp.label, STATUS.fail.label, other.label, critical.label]).toEqual(["Not available", "Fix first", "Other", "Critical"]);

    await act(() => switchLanguage("pseudo"));
    expect(elsewhereLamp.label).toBe(inPseudo("Not available"));
    expect(STATUS.fail.label).toBe(inPseudo("Fix first"));
    expect(other.label).toBe(inPseudo("Other"));
    expect(critical.label).toBe(inPseudo("Critical"));
    expect(containerLamp({ state: "running", health: "healthy" }).label).toBe(inPseudo("Healthy"));
    expect(engineLamp(undefined).label).toBe(inPseudo("Checking…"));

    await act(() => switchLanguage("en"));
    expect(elsewhereLamp.label).toBe("Not available");
  });
});

describe("SelectionBar", () => {
  it("counts the selected rows in a whole sentence for each kind, and follows the language", async () => {
    const { rerender } = render(
      <SelectionBar count={1} noun="image" onClear={() => undefined}>
        <span />
      </SelectionBar>,
    );
    expect(screen.getByRole("toolbar", { name: "Actions for 1 selected image" })).toBeTruthy();
    expect(screen.getByText("1 image selected")).toBeTruthy();

    rerender(
      <SelectionBar count={3} noun="volume" onClear={() => undefined}>
        <span />
      </SelectionBar>,
    );
    expect(screen.getByText("3 volumes selected")).toBeTruthy();

    await act(() => switchLanguage("pseudo"));
    expect(screen.getByRole("toolbar", { name: inPseudo("Actions for {{count}} selected volumes", { count: "3" }) })).toBeTruthy();
    expect(screen.getByText(inPseudo("{{count}} volumes selected", { count: "3" }))).toBeTruthy();
  });
});
