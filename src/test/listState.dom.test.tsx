// @vitest-environment jsdom
import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, useNavigate, useSearchParams } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import { SearchFilter } from "../components/ui";
import { useListState } from "../lib/list";

afterEach(cleanup);

function List() {
  const list = useListState({ sort: "name" });
  const navigate = useNavigate();
  const [params] = useSearchParams();
  return (
    <>
      <SearchFilter label="Filter" value={list.query} onChange={list.setQuery} placeholder="Filter…" />
      <button onClick={() => navigate("?q=redis")}>Open a link</button>
      <button onClick={list.clear}>Clear</button>
      <output>{params.get("q") ?? ""}</output>
    </>
  );
}

const renderList = (entry = "/containers") =>
  render(
    <MemoryRouter initialEntries={[entry]}>
      <List />
    </MemoryRouter>,
  );

const field = () => screen.getByRole("searchbox", { name: "Filter" }) as HTMLInputElement;

describe("a list's search text", () => {
  it("keeps what's typed and writes it to the URL", async () => {
    renderList();
    await userEvent.setup({ delay: null }).type(field(), "shop-api");
    expect(field().value).toBe("shop-api");
    expect(await screen.findByText("shop-api", { selector: "output" })).toBeTruthy();
  });

  it("starts from the URL and follows a change made from outside", async () => {
    renderList("/containers?q=shop");
    expect(field().value).toBe("shop");
    const user = userEvent.setup({ delay: null });
    await user.type(field(), "-api");
    await user.click(screen.getByRole("button", { name: "Open a link" }));
    expect(field().value).toBe("redis");
  });

  it("empties the field and the URL on Clear", async () => {
    renderList("/containers?q=shop");
    await userEvent.setup({ delay: null }).click(screen.getByRole("button", { name: "Clear" }));
    expect(field().value).toBe("");
    expect(screen.getByText("", { selector: "output" })).toBeTruthy();
  });

  it("keeps a keystroke's text when a sort is chosen before the list draws again", () => {
    let list!: ReturnType<typeof useListState>;
    function Sorted() {
      list = useListState({ sort: "name" });
      const [params] = useSearchParams();
      return <output>{params.toString()}</output>;
    }
    render(
      <MemoryRouter initialEntries={["/containers"]}>
        <Sorted />
      </MemoryRouter>,
    );
    act(() => {
      list.setQuery("shop");
      list.setSort({ column: "image", direction: "descending" });
    });
    const written = new URLSearchParams(document.querySelector("output")?.textContent ?? "");
    expect(Object.fromEntries(written)).toEqual({ q: "shop", sort: "image", dir: "descending" });
  });
});
