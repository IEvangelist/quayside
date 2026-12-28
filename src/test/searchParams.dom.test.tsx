// @vitest-environment jsdom
import { act, cleanup, render } from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router";
import { afterEach, expect, it } from "vitest";
import { useParamWriter } from "../lib/searchParams";

afterEach(cleanup);

let write: ReturnType<typeof useParamWriter>;
let search = "";

function Probe() {
  write = useParamWriter();
  search = useLocation().search;
  return null;
}

const shown = () => Object.fromEntries(new URLSearchParams(search));

it("builds each write on the one before it when no render comes between them", () => {
  render(
    <MemoryRouter initialEntries={["/apps/shop?tab=logs"]}>
      <Probe />
    </MemoryRouter>,
  );
  // The Summary toggle, then the debounced query landing before React renders again.
  act(() => {
    write((p) => p.set("summary", "1"));
    write((p) => p.set("q", "-health"));
  });
  expect(shown()).toEqual({ tab: "logs", summary: "1", q: "-health" });

  // Once a render has caught up, a write starts from the address again.
  act(() => write((p) => p.delete("summary")));
  expect(shown()).toEqual({ tab: "logs", q: "-health" });
});
