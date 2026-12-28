// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FieldCatalog, LogSummary as Summary, QueryError } from "../lib/logquery";

const catalog: FieldCatalog = {
  fields: [
    { name: "level", count: 40, numeric: false },
    { name: "req.url", count: 30, numeric: false },
    { name: "responseTime", count: 30, numeric: true },
  ],
  values: [],
  sources: ["api"],
};
const urls = [
  { value: "/checkout", count: 9 },
  { value: "/cart", count: 4 },
];
let summary: Summary;
const call = vi.fn(async (command: string, args?: Record<string, unknown>) => {
  switch (command) {
    case "logs_fields":
      return args?.field === "req.url" ? { ...catalog, values: urls } : catalog;
    case "logs_summary":
      return summary;
    default:
      throw { code: "invalidInput", message: `No fixture for ${command}`, detail: null };
  }
});
vi.mock("../lib/api", async (original) => ({ ...(await original<typeof import("../lib/api")>()), call }));

const { QueryField } = await import("../components/logs/QueryField");
const { default: LogSummary } = await import("../components/logs/LogSummary");

function Providers({ children }: { children: ReactNode }) {
  return <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{children}</QueryClientProvider>;
}

/** The field as the Logs tab holds it: its value in state, and an error when there is one. */
function Field({ start = "", error = null }: { start?: string; error?: QueryError | null }) {
  const [value, setValue] = useState(start);
  return (
    <Providers>
      <QueryField label="Query logs for api" value={value} onChange={setValue} error={error} errorId="query-error" view="v1" />
      <p id="query-error">{error?.message}</p>
    </Providers>
  );
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("QueryField", () => {
  it("colors each part of the query and underlines where it doesn't read", () => {
    const { container } = render(<Field start={'level>=warn -"time out" OR x status='} error={{ message: "Add a value after status=.", at: 35, len: 1 }} />);
    const text = (css: string) => [...container.querySelectorAll(`.query-layer ${css}`)].map((n) => n.textContent);
    expect(text(".q-field")).toEqual(["level", "status"]);
    expect(text(".q-op")).toEqual([">=", "="]);
    expect(text(".q-value")).toEqual(["warn"]);
    expect(text(".q-not")).toEqual(["-"]);
    expect(text(".q-phrase")).toEqual(['"time out"']);
    expect(text(".q-keyword")).toEqual(["OR"]);
    expect(text("[data-error]")).toEqual(["="]);
    const input = screen.getByRole("combobox", { name: "Query logs for api" });
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(input.getAttribute("aria-describedby")).toBe("query-error");
  });

  it("suggests fields, then a field's common values, and takes one with the keyboard", async () => {
    const user = userEvent.setup();
    render(<Field />);
    const input = screen.getByRole("combobox", { name: "Query logs for api" });
    await user.click(input);
    await user.type(input, "req.");
    expect(await screen.findByRole("option", { name: /^req\.url/ })).toBeTruthy();
    expect(input.getAttribute("aria-expanded")).toBe("true");
    await user.keyboard("{Enter}");
    expect((input as HTMLInputElement).value).toBe("req.url:");
    // The field's values, most common first; ↓ moves to the next.
    expect(await screen.findByRole("option", { name: /^\/checkout/ })).toBeTruthy();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("option", { name: /^\/cart/ }).getAttribute("aria-selected")).toBe("true");
    expect(input.getAttribute("aria-activedescendant")).toBe(screen.getByRole("option", { name: /^\/cart/ }).id);
    await user.keyboard("{Enter}");
    expect((input as HTMLInputElement).value).toBe("req.url:/cart ");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(call).toHaveBeenCalledWith("logs_fields", { view: "v1", field: "req.url" });
    // Esc closes the list first, then clears the field.
    await user.keyboard("{Escape}");
    expect((input as HTMLInputElement).value).toBe("");
  });
});

describe("LogSummary", () => {
  const T = Date.UTC(2026, 11, 21, 16, 0);

  function show(draft = "-health") {
    summary = {
      entries: 9,
      total: 12,
      histogram: { from: T, step: 60_000, counts: [[1, 0, 2, 0, 0], [0, 0, 0, 0, 0], [0, 1, 3, 0, 2]], untimed: 0 },
      fields: [
        { name: "service", count: 9, numeric: false },
        { name: "responseTime", count: 9, numeric: true },
      ],
      top: { field: "service", values: [{ value: "api", count: 7 }, { value: "worker", count: 2 }], other: 0, missing: 0, distinct: 2, capped: false },
      numbers: { field: "responseTime", count: 9, min: 2, max: 900, mean: 140, p50: 40, p90: 600, p95: 700, p99: 812.5, spread: Array(24).fill(1) },
    };
    const onQuery = vi.fn();
    render(
      <Providers>
        <LogSummary view="v1" query="-health" draft={draft} version={1} onQuery={onQuery} onClose={() => undefined} />
      </Providers>,
    );
    return onQuery;
  }

  it("moves between bars with entries and narrows the query to a bar's minute", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(T + 10 * 60_000);
    const user = userEvent.setup();
    const onQuery = show("-health level>=warn");
    const bars = await screen.findByRole("group", { name: "Entries per minute" });
    const [first, empty, last] = [...bars.querySelectorAll("button")];
    expect(last.tabIndex).toBe(0);
    expect(empty.hasAttribute("disabled")).toBe(true);
    expect(last.getAttribute("aria-label")).toMatch(/^\d\d:\d\d to \d\d:\d\d: 1 warning, 3 info, 2 without a level$/);
    last.focus();
    await user.keyboard("{ArrowLeft}");
    expect(document.activeElement).toBe(first);
    await user.keyboard("{Enter}");
    // It adds to what the field holds, not to the query the summary last ran.
    expect(onQuery).toHaveBeenLastCalledWith("-health level>=warn @-10m..-9m");
    await user.keyboard("{End}");
    expect(document.activeElement).toBe(last);
  });

  it("adds a top value or a percentile to the query", async () => {
    const user = userEvent.setup();
    const onQuery = show();
    await user.click(await screen.findByRole("button", { name: /^worker/ }));
    expect(onQuery).toHaveBeenLastCalledWith("-health service=worker");
    await user.click(screen.getByRole("button", { name: "p99: 813. Show entries at or above it" }));
    expect(onQuery).toHaveBeenLastCalledWith("-health responseTime>=812.5");
    expect(screen.getByRole("group", { name: "Spread of responseTime" })).toBeTruthy();
    await waitFor(() => expect(call).toHaveBeenCalledWith("logs_summary", { view: "v1", query: "-health", top: null, numeric: null }));
  });
});
