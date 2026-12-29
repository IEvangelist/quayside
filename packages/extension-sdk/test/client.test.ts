// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { createClient, createMockClient, hostAllowed, inQuayside, isQuaysideError, NotInQuaysideError, type Container } from "../src/index";

const container = (name: string, state: Container["state"]): Container => ({
  id: `${name}-id`,
  name,
  image: "nginx:1.29",
  command: null,
  state,
  health: null,
  status: state,
  createdAt: 1,
  ports: [],
  composeProject: null,
  composeService: null,
  networks: [],
});

afterEach(() => {
  delete (window as { quayside?: unknown }).quayside;
});

describe("createClient", () => {
  it("returns the client Quayside injected, and says so outside Quayside", () => {
    expect(inQuayside()).toBe(false);
    expect(() => createClient()).toThrow(NotInQuaysideError);
    const injected = createMockClient();
    (window as { quayside?: unknown }).quayside = injected;
    expect(inQuayside()).toBe(true);
    expect(createClient()).toBe(injected);
  });
});

describe("hostAllowed", () => {
  it("matches a host exactly or under a wildcard, as Quayside does", () => {
    const granted = ["network:fetch:api.github.com,*.example.com", "containers:read"];
    expect(hostAllowed("api.github.com", granted)).toBe(true);
    expect(hostAllowed("API.GitHub.com.", granted)).toBe(true);
    expect(hostAllowed("a.b.example.com", granted)).toBe(true);
    expect(hostAllowed("example.com", granted)).toBe(false);
    expect(hostAllowed("evilexample.com", granted)).toBe(false);
    expect(hostAllowed("github.com", granted)).toBe(false);
  });
});

describe("createMockClient", () => {
  it("answers from what it's given and checks each call's permission", async () => {
    const mock = createMockClient({ permissions: ["containers:read", "notifications"], containers: [container("web", "running"), container("db", "exited")] });
    expect((await mock.containers.list()).map((c) => c.name)).toEqual(["web", "db"]);
    expect((await mock.containers.list({ all: false })).map((c) => c.name)).toEqual(["web"]);
    const refused = await mock.containers.restart("web").catch((e: unknown) => e);
    expect(isQuaysideError(refused) && refused.code).toBe("permission");
    await mock.notify("Hello");
    expect(mock.notices).toEqual([{ title: "Hello" }]);
    expect(mock.calls.map((c) => [c.method, c.allowed])).toEqual([
      ["containers.list", true],
      ["containers.list", true],
      ["containers.restart", false],
      ["notify", true],
    ]);
  });

  it("fetches only from granted hosts", async () => {
    const mock = createMockClient({
      permissions: ["network:fetch:api.github.com"],
      fetch: (url) => ({ url, status: 200, statusText: "OK", headers: {}, body: "{}", encoding: "text" }),
    });
    expect((await mock.net.fetch("https://api.github.com/zen")).status).toBe(200);
    const refused = await mock.net.fetch("https://evil.example/").catch((e: unknown) => e);
    expect(isQuaysideError(refused) && refused.code).toBe("permission");
  });

  it("runs tools and commands as Quayside would", async () => {
    const mock = createMockClient({ permissions: ["containers:read", "containers:act"], containers: [container("web", "exited")] });
    mock.tools.handle("count", async () => ({ running: (await mock.containers.list({ all: false })).length }));
    expect(await mock.runTool("count")).toEqual({ running: 0 });
    await mock.containers.start("web");
    expect(await mock.runTool("count")).toEqual({ running: 1 });
    await expect(mock.runTool("missing")).rejects.toThrow("has no handler for its missing tool");
    let ran = 0;
    mock.commands.handle("greet", () => void ran++);
    await mock.runCommand("greet");
    expect(ran).toBe(1);
    const seen: string[] = [];
    mock.onContext((c) => seen.push(c.kind));
    mock.setContext({ kind: "tab", tab: "greeting", target: "container", id: "web-id", name: "web" });
    expect(seen).toEqual(["tab"]);
  });
});
