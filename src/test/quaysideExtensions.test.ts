import { describe, expect, it, vi } from "vitest";
import { backendLines } from "../components/extensions/Review";
import { pagesOf, type Manifest, type QuaysideExtension } from "../lib/quaysideExtensions";
import { callError, commandsOf, contributionSummary, isPageMessage, runExtensionCommand, serveCommands, stateOf, tabsFor } from "../lib/quaysideExtensionsHost";

const manifest = (over: Partial<Manifest> = {}): Manifest => ({
  manifestVersion: 1,
  id: "hello",
  name: "Hello",
  version: "1.0.0",
  publisher: "Quayside samples",
  ui: { entry: "index.html" },
  permissions: ["containers:read", "mcp:tools", "palette:commands"],
  contributes: {
    pages: [{ id: "home", title: "Hello" }],
    tabs: [
      { id: "greeting", title: "Hello", for: "container" },
      { id: "layers", title: "Layers", for: "image" },
    ],
    commands: [{ id: "greet", title: "Say Hello" }],
    tools: [{ name: "count_containers", title: "Count Containers", description: "Counts them.", effect: "read", input: {} }],
  },
  ...over,
});

const ext = (over: Partial<QuaysideExtension> = {}): QuaysideExtension => ({
  manifest: manifest(),
  source: { kind: "folder", path: "C:\\src\\hello" },
  granted: ["containers:read", "mcp:tools", "palette:commands"],
  enabled: true,
  installedMs: 1,
  updatedMs: 1,
  problems: [],
  more: [],
  ...over,
});

describe("what an extension adds", () => {
  it("says it in a few words, counting each kind", () => {
    expect(contributionSummary(manifest())).toBe("1 page, 1 container tab, 1 image tab, 1 command and 1 agent tool");
    expect(contributionSummary(manifest({ contributes: { pages: [], tabs: [], commands: [], tools: [] } }))).toBe("Adds nothing yet");
    const two = manifest({ contributes: { pages: [{ id: "a", title: "A" }, { id: "b", title: "B" }], tabs: [], commands: [], tools: [] } });
    expect(contributionSummary(two)).toBe("2 pages");
  });

  it("shows tabs, pages and commands only for extensions that are on, and commands only when granted", () => {
    const off = ext({ manifest: manifest({ id: "off" }), enabled: false });
    const ungranted = ext({ manifest: manifest({ id: "quiet" }), granted: ["containers:read"] });
    const tabs = tabsFor([ext(), off], "container");
    expect(tabs.map((t) => t.key)).toEqual(["ext-hello-greeting"]);
    expect(tabsFor([ext()], "app")).toEqual([]);
    expect(pagesOf([ext(), off]).map((p) => p.href)).toEqual(["/ext/hello/home"]);
    expect(commandsOf([ext(), off, ungranted]).map((c) => `${c.ext.manifest.id}:${c.command.id}`)).toEqual(["hello:greet"]);
  });

  it("puts a dev folder's problems and an update to review before on and off", () => {
    expect(stateOf(ext())).toBe("on");
    expect(stateOf(ext({ enabled: false }))).toBe("off");
    expect(stateOf(ext({ pending: manifest({ version: "1.1.0" }), more: ["containers:act"] }))).toBe("review");
    expect(stateOf(ext({ pending: manifest({ version: "1.1.0" }), more: ["containers:act"], problems: [{ path: "id", message: "x" }] }))).toBe("problems");
  });
});

describe("messages from an extension's page", () => {
  it("are calls with a method, marked as Quayside's", () => {
    expect(isPageMessage({ quayside: "qx", id: 1, method: "containers.list" })).toBe(true);
    expect(isPageMessage({ quayside: "qx", method: "ready" })).toBe(true);
    expect(isPageMessage({ quayside: "dd", method: "exec" })).toBe(false);
    expect(isPageMessage({ quayside: "qx" })).toBe(false);
    expect(isPageMessage("qx")).toBe(false);
    expect(isPageMessage(null)).toBe(false);
  });

  it("are refused with the backend's code and words, or as failed", () => {
    expect(callError({ code: "permission", message: "Hello wasn't allowed to restart a container." })).toEqual({ code: "permission", message: "Hello wasn't allowed to restart a container." });
    expect(callError(new Error("boom"))).toEqual({ code: "failed", message: "boom" });
    expect(callError("lost")).toEqual({ code: "failed", message: "lost" });
  });
});

describe("palette commands", () => {
  it("wait for the services host, then go straight to it", () => {
    const run = vi.fn();
    runExtensionCommand("hello", "greet");
    const stop = serveCommands(run);
    expect(run).toHaveBeenCalledWith("hello", "greet");
    runExtensionCommand("hello", "again");
    expect(run).toHaveBeenLastCalledWith("hello", "again");
    stop();
    runExtensionCommand("hello", "later");
    expect(run).toHaveBeenCalledTimes(2);
    const next = vi.fn();
    serveCommands(next)();
    expect(next).toHaveBeenCalledWith("hello", "later");
  });
});

describe("a backend in the review", () => {
  it("says what its compose file asks of the engine", () => {
    expect(backendLines({ images: ["acme/notes-api:1.2.0"], dockerSocket: true, privileged: false, ports: ["8080:80"], hostAccess: ["the host's network"], hostBinaries: [], needsDockerCli: true })).toEqual([
      "Runs acme/notes-api:1.2.0 with Docker Compose",
      "Mounts the engine's Docker socket, so it can control every container",
      "Reaches the host: the host's network",
      "Publishes 8080:80",
      "Needs the docker CLI and Compose, which Quayside downloads first",
    ]);
    expect(backendLines({ images: [], dockerSocket: false, privileged: true, ports: [], hostAccess: [], hostBinaries: [], needsDockerCli: false })).toEqual(["Runs containers with Docker Compose", "Runs privileged"]);
  });
});
