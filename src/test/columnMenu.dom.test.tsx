// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Cell, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { useColumnLayout } from "../lib/columns";
import { ContextMenuProvider } from "../lib/contextMenu";
import { SortableColumn, TableFrame } from "../lib/list";
import { readJson } from "../lib/storage";

const STORE = "quayside.columnWidths.v1";
const SPECS = [
  { id: "name", min: 120, grow: 1 },
  { id: "image", min: 100 },
];
const ROWS = [{ id: "shop-web-1", image: "nginx:1.29" }];

beforeAll(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  // jsdom lays nothing out: the frame has room, and the columns start at their minimums.
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 400 });
});
afterEach(() => {
  cleanup();
  localStorage.clear();
});

function Things() {
  const layout = useColumnLayout("things", SPECS, ROWS);
  return (
    <div ref={layout.ref}>
      <TableFrame {...layout.containerProps}>
        <Table aria-label="Containers" className="table">
          <TableHeader columns={layout.columns} dependencies={[layout.columnProps]}>
            {(col) => (
              <SortableColumn id={col.id} isRowHeader={col.id === "name"} {...layout.columnProps(col.id)}>
                {col.id === "name" ? "Name" : "Image"}
              </SortableColumn>
            )}
          </TableHeader>
          <TableBody items={ROWS}>
            {(r) => (
              <Row id={r.id}>
                <Cell>{r.id}</Cell>
                <Cell>{r.image}</Cell>
              </Row>
            )}
          </TableBody>
        </Table>
      </TableFrame>
    </div>
  );
}

const saved = () => readJson<Record<string, Record<string, number>>>(STORE, {}).things ?? {};
const header = (name: string) => screen.getByRole("columnheader", { name: new RegExp(`^${name}`) });

async function choose(user: ReturnType<typeof userEvent.setup>, column: string, item: string) {
  fireEvent.contextMenu(header(column), { button: 2, clientX: 40, clientY: 10 });
  const menu = await screen.findByRole("menu", { name: `${column} column` });
  await user.click(within(menu).getByRole("menuitem", { name: item }));
}

describe("a column's header menu (WCAG 2.5.7)", () => {
  it("makes a column wider or narrower with a click, keeps the width as a drag would, and fits it again", async () => {
    render(
      <ContextMenuProvider>
        <Things />
      </ContextMenuProvider>,
    );
    const user = userEvent.setup();
    fireEvent.contextMenu(header("Image"), { button: 2, clientX: 200, clientY: 10 });
    let menu = await screen.findByRole("menu", { name: "Image column" });
    // Nobody has set its width, and it's at its narrowest.
    expect(within(menu).getByRole("menuitem", { name: "Fit to Content" }).getAttribute("aria-disabled")).toBe("true");
    expect(within(menu).getByRole("menuitem", { name: "Narrower" }).getAttribute("aria-disabled")).toBe("true");
    await user.click(within(menu).getByRole("menuitem", { name: "Wider" }));
    const wider = saved().image;
    expect(wider).toBe(100 + 48);

    await choose(user, "Image", "Wider");
    expect(saved().image).toBe(wider + 48);
    await choose(user, "Image", "Narrower");
    expect(saved().image).toBe(wider);

    fireEvent.contextMenu(header("Image"), { button: 2, clientX: 200, clientY: 10 });
    menu = await screen.findByRole("menu", { name: "Image column" });
    await user.click(within(menu).getByRole("menuitem", { name: "Fit to Content" }));
    expect(saved().image).toBeUndefined();
  });

  it("opens from the keyboard on the header's resizer, where focus lands", async () => {
    render(
      <ContextMenuProvider>
        <Things />
      </ContextMenuProvider>,
    );
    const user = userEvent.setup();
    const resizer = screen.getByRole("slider", { name: /^Resize Name/ });
    resizer.focus();
    // Shift+F10 and the Menu key fire a context menu event on the focused element, with no pointer position.
    fireEvent.contextMenu(resizer, { button: 0, clientX: 0, clientY: 0 });
    const menu = await screen.findByRole("menu", { name: "Name column" });
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(saved().name).toBeGreaterThanOrEqual(120 + 48);
    expect(menu.isConnected).toBe(false);
  });
});
