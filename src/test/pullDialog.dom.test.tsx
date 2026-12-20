// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PullDialog } from "../components/PullDialog";

afterEach(cleanup);

describe("Pull dialog keyboard", () => {
  it("closes on Escape from the image field", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(
      <QueryClientProvider client={new QueryClient()}>
        <PullDialog isOpen initial="" onClose={onClose} onPull={() => {}} />
      </QueryClientProvider>,
    );
    const field = screen.getByRole("textbox", { name: "Image" });
    expect(document.activeElement).toBe(field);
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
