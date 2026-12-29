import { describe, expect, it } from "vitest";
import type { AppModel } from "../lib/api";
import { bayApps, stackPorts, worktreeWithoutStack, type Checkout, type Stack } from "../lib/stacks";

const SHOP = "C:\\Users\\dev\\src\\shop";
const git = (repo: string, worktree: string | null, branch = "main"): Checkout => ({ repo, repoKey: repo.replace(/\\/g, "/").toLowerCase(), repoName: repo.split("\\").at(-1)!, worktree, branch });
const stack = (branch: string): Stack => ({
  base: "shop",
  repo: SHOP,
  repoName: "shop",
  worktree: `${SHOP}-wt\\${branch}`,
  branch,
  ports: [
    { service: "web", container: 80, protocol: "tcp", requested: 8080, host: 43_080 },
    { service: "web", container: 80, protocol: "tcp", nth: 1, requested: 8081, host: 43_081 },
  ],
  domains: [],
  missing: false,
});
const app = (name: string, extra: Partial<AppModel> = {}): AppModel => ({
  name,
  provider: "compose",
  file: null,
  dir: null,
  workloads: [],
  networks: [],
  volumes: [],
  endpoints: [],
  edges: [],
  status: { phase: "notStarted", longRunning: 0, longRunningUp: 0, inits: 0, initsDone: 0, detail: null },
  running: 0,
  openedMs: null,
  missing: false,
  watch: { workloads: [], issues: [] },
  ...extra,
});

describe("repository bays", () => {
  it("leave the list as it is while nothing is a stack", () => {
    const list = [app("shop", { git: git(SHOP, null) }), app("blog")];
    expect(bayApps(list)).toEqual({ bays: [], rest: list });
  });

  it("put a repository's main checkout first, then its stacks in the order given, and leave the rest alone", () => {
    const list = [
      app("blog"),
      app("shop-fix-login", { git: git(SHOP, `${SHOP}-wt\\fix-login`, "fix/login"), stack: stack("fix/login") }),
      app("shop", { git: git(SHOP, null), running: 2 }),
      app("other", { git: git("C:\\Users\\dev\\src\\other", null) }),
      app("shop-feature-cart", { git: git(SHOP.toUpperCase(), `${SHOP}-wt\\feature-cart`, "feature/cart"), stack: stack("feature/cart"), running: 5 }),
    ];
    const { bays, rest } = bayApps(list);
    expect(rest.map((a) => a.name)).toEqual(["blog", "other"]);
    expect(bays).toHaveLength(1);
    expect(bays[0]).toMatchObject({ name: "shop", repo: SHOP, stacks: 2, running: 2 });
    expect(bays[0].apps.map((a) => a.name)).toEqual(["shop", "shop-fix-login", "shop-feature-cart"]);
  });
});

describe("stacks", () => {
  it("show each port once, the first publish of it", () => {
    expect(stackPorts(stack("x")).map((p) => p.host)).toEqual([43_080]);
  });

  it("say when a worktree's file isn't a stack", () => {
    expect(worktreeWithoutStack({ git: git(SHOP, `${SHOP}-wt\\x`), stack: undefined })).toBe(true);
    expect(worktreeWithoutStack({ git: git(SHOP, `${SHOP}-wt\\x`), stack: stack("x") })).toBe(false);
    expect(worktreeWithoutStack({ git: git(SHOP, null), stack: undefined })).toBe(false);
    expect(worktreeWithoutStack({ git: undefined, stack: undefined })).toBe(false);
  });
});
