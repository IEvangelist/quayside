// @vitest-environment jsdom
/**
 * Dialogs that fit their content and the window (docs/specs/dialogs.md): a bulk confirmation lists
 * what it affects, one row each, in a body that scrolls between a title and buttons that stay put; a
 * body takes focus itself only when it scrolls with nothing in it to focus; and a table behind a
 * dialog doesn't lay itself out again when the dialog locks the page's scroll.
 */
import { act, cleanup, render, screen, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConfirmDialog, DialogBody, type ConfirmItem } from "../components/ui";
import { useColumnLayout } from "../lib/columns";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const hex = (i: number) => `${i.toString(16).padStart(4, "0")}${"ab".repeat(30)}`;

describe("a bulk confirmation", () => {
  const items: ConfirmItem[] = [
    ...Array.from({ length: 198 }, (_, i) => ({ name: hex(i), short: hex(i).slice(0, 12), detail: "local" })),
    { name: "k3d-quayside-images", detail: "local", warn: "Quayside's Kubernetes cluster can't start without it" },
    { name: "shop_pgdata", detail: "local", skip: "In use by shop-db-1, so it stays" },
  ];
  const open = () =>
    render(
      <ConfirmDialog
        isOpen
        onOpenChange={() => {}}
        onConfirm={() => {}}
        options={{ title: "Delete 199 volumes?", body: "All data in these volumes is deleted. This can't be undone.", items, itemsLabel: "Volumes", confirmLabel: "Delete 199 Volumes" }}
      />,
    );

  it("lists all 200 items in its body, and keeps the title and the buttons out of the part that scrolls", async () => {
    open();
    const dialog = screen.getByRole("alertdialog", { name: "Delete 199 volumes?" });
    const list = await within(dialog).findByRole("list", { name: "Volumes" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(200);
    const body = dialog.querySelector(".dialog-body")!;
    expect(body.contains(list)).toBe(true);
    expect(body.contains(within(dialog).getByRole("heading", { name: "Delete 199 volumes?" }))).toBe(false);
    for (const name of ["Cancel", "Delete 199 Volumes"]) expect(body.contains(within(dialog).getByRole("button", { name }))).toBe(false);
  });

  it("says why a row stays, and shows a long id short with its whole name in its tooltip and for screen readers", async () => {
    open();
    const rows = within(await screen.findByRole("list", { name: "Volumes" })).getAllByRole("listitem");
    const kept = rows.at(-1)!;
    expect(kept.textContent).toBe("shop_pgdataIn use by shop-db-1, so it stays");
    expect(kept.hasAttribute("data-skip")).toBe(true);
    // A row the action takes at a cost says so in place of its detail.
    expect(rows.at(-2)!.textContent).toBe("k3d-quayside-imagesQuayside's Kubernetes cluster can't start without it");
    const first = rows[0];
    expect(first.querySelector(".confirm-item-name")!.getAttribute("title")).toBe(hex(0));
    expect(within(first).getByText(hex(0)).className).toBe("visually-hidden");
    expect(within(first).getByText(hex(0).slice(0, 12)).getAttribute("aria-hidden")).toBe("true");
    expect(within(first).getByText("local")).toBeTruthy();
  });
});

describe("a dialog's body", () => {
  /** jsdom lays nothing out, so a test says how tall the body's content is and how tall the body. */
  const sized = (content: number, box: number) => {
    vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("dialog-body") ? content : 0;
    });
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("dialog-body") ? box : 0;
    });
  };
  const Open = ({ children }: { children: ReactNode }) => (
    <ModalOverlay isOpen className="modal-overlay">
      <Modal className="modal">
        <Dialog className="dialog">
          <Heading slot="title" className="dialog-title">
            Release notes
          </Heading>
          <DialogBody>{children}</DialogBody>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );

  it("takes focus, named after its dialog, when it scrolls with nothing in it to focus", () => {
    sized(900, 300);
    render(
      <Open>
        <p>Every change in this release.</p>
      </Open>,
    );
    expect(screen.getByRole("region", { name: "Release notes" }).tabIndex).toBe(0);
  });

  it("leaves focus to what's in it when it holds a control, and isn't a stop when it fits", () => {
    sized(900, 300);
    render(
      <Open>
        <input aria-label="Name" />
      </Open>,
    );
    expect(screen.queryByRole("region")).toBeNull();
    cleanup();
    sized(300, 300);
    render(
      <Open>
        <p>A short note.</p>
      </Open>,
    );
    expect(screen.queryByRole("region")).toBeNull();
    expect(document.querySelector(".dialog-body")!.hasAttribute("tabindex")).toBe(false);
  });

  it("listens to nothing while it scrolls", () => {
    sized(900, 300);
    const scrolls: EventTarget[] = [];
    const add = EventTarget.prototype.addEventListener;
    vi.spyOn(EventTarget.prototype, "addEventListener").mockImplementation(function (this: EventTarget, type: string, ...rest: [EventListenerOrEventListenerObject | null, (boolean | AddEventListenerOptions)?]) {
      if (type === "scroll") scrolls.push(this);
      return add.call(this, type, ...rest);
    });
    const { container } = render(
      <Open>
        <p>Every change in this release.</p>
      </Open>,
    );
    // React listens for every event once, at its root; nothing else may.
    expect(scrolls.filter((target) => target !== container)).toEqual([]);
  });
});

describe("a table behind a dialog", () => {
  function Table({ onRender }: { onRender: () => void }) {
    const layout = useColumnLayout("dialogs-test", [{ id: "name" }], "rows");
    onRender();
    return <div ref={layout.ref} />;
  }

  it("doesn't lay itself out again when a dialog locks the page's scroll, and still does when text size or fonts change", async () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        disconnect() {}
      },
    );
    const root = document.documentElement;
    let renders = 0;
    render(<Table onRender={() => renders++} />);
    await act(async () => {});
    const settled = renders;
    try {
      // What React Aria writes on <html> while a dialog is open, and the selection bar's clearance.
      await act(async () => {
        root.style.setProperty("overflow", "hidden");
        root.style.setProperty("padding-right", "15px");
        root.style.setProperty("--selection-clearance", "48px");
      });
      expect(renders, "the scroll lock isn't a change in how wide text renders").toBe(settled);
      await act(async () => {
        root.dataset.scale = "120";
      });
      expect(renders, "a new text size measures the columns again").toBeGreaterThan(settled);
      const scaled = renders;
      await act(async () => {
        root.style.setProperty("--font-ui", "Verdana, sans-serif");
      });
      expect(renders, "a new font measures the columns again").toBeGreaterThan(scaled);
      const fonted = renders;
      // The root's own font size, as the audit's 200% text sets it once the page has loaded.
      await act(async () => {
        root.style.fontSize = "200%";
      });
      expect(renders, "a new root font size measures the columns again").toBeGreaterThan(fonted);
    } finally {
      root.removeAttribute("style");
      delete root.dataset.scale;
    }
  });
});
