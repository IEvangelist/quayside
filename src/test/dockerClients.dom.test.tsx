// @vitest-environment jsdom
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DockerEndpoint } from "../lib/api";

const notify = vi.fn();
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify }) }));

const { CopyFor, ClientHostList } = await import("../components/DockerClients");

const OWN = "\\\\.\\pipe\\quayside-docker";
const DEFAULT = "\\\\.\\pipe\\docker_engine";
const endpoint = (address: string, state: DockerEndpoint["state"] = "listening"): DockerEndpoint => ({ address, dockerHost: `npipe://${address.replace(/\\/g, "/")}`, state, reason: null });

const writeText = vi.fn(async () => {});

beforeEach(() => {
  notify.mockClear();
  writeText.mockClear();
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
});
afterEach(cleanup);

describe("Copy for", () => {
  it("lists each client's DOCKER_HOST for Quayside's pipe and copies the one picked", async () => {
    render(<CopyFor endpoint={endpoint(OWN)} status={{ endpoints: [endpoint(OWN), endpoint(DEFAULT)] }} pipe="Quayside's pipe" />);
    await userEvent.click(screen.getByRole("button", { name: "Copy for… Quayside's pipe" }));
    const dialog = await screen.findByRole("dialog", { name: "DOCKER_HOST for each client" });
    expect(within(dialog).getByText("npipe:////./pipe/quayside-docker")).toBeTruthy();
    expect(within(dialog).getByText("npipe://./pipe/quayside-docker")).toBeTruthy();
    expect(within(dialog).getByText("Reads no pipe from DOCKER_HOST. Leave it unset and it uses Windows' default pipe, which Quayside serves now.")).toBeTruthy();
    expect(within(dialog).getByText("Uses the default pipe")).toBeTruthy();

    await userEvent.click(within(dialog).getByRole("button", { name: "Copy DOCKER_HOST for .NET" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("npipe://./pipe/quayside-docker"));
    await userEvent.click(within(dialog).getByRole("button", { name: "Copy DOCKER_HOST for the docker CLI, Go, Java and Python" }));
    await waitFor(() => expect(writeText).toHaveBeenLastCalledWith("npipe:////./pipe/quayside-docker"));
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: "Copied DOCKER_HOST for .NET" }), "info");

    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("tells Node.js users where the default pipe leads when Quayside doesn't serve it", () => {
    const { rerender } = render(<ClientHostList endpoint={endpoint(OWN)} status={{ endpoints: [endpoint(OWN), endpoint(DEFAULT, "taken")] }} />);
    expect(screen.getByText("Reads no pipe from DOCKER_HOST, so it uses Windows' default pipe, which another program holds now.")).toBeTruthy();
    expect(screen.getByText("Reaches another program")).toBeTruthy();
    rerender(<ClientHostList endpoint={endpoint(OWN)} status={{ endpoints: [endpoint(OWN), endpoint(DEFAULT, "skipped")] }} />);
    expect(screen.getByText("Can't reach Quayside")).toBeTruthy();
    rerender(<ClientHostList endpoint={endpoint(DEFAULT)} status={{ endpoints: [endpoint(OWN), endpoint(DEFAULT)] }} />);
    expect(screen.getByText("Finds this pipe by itself. Leave DOCKER_HOST unset.")).toBeTruthy();
    expect(screen.getByText("npipe://./pipe/docker_engine")).toBeTruthy();
  });

  it("shows nothing per client for a socket, which every client reads the same way", () => {
    const { container } = render(<ClientHostList endpoint={{ address: "/run/user/1000/quayside/docker.sock", dockerHost: "unix:///run/user/1000/quayside/docker.sock" }} status={undefined} />);
    expect(container.textContent).toBe("");
  });
});
