import { afterEach, describe, expect, it, vi } from "vitest";
import { fetchContributors, tally } from "./contributors.mjs";

const user = (login, name = null) => ({ __typename: "User", login, name, databaseId: 1 });
const bot = (login) => ({ __typename: "Bot", login });

describe("contributors tally", () => {
  it("ranks people by total, then pull requests, then handle", () => {
    const { people } = tally([
      { kind: "issue", author: user("b"), texts: [] },
      { kind: "issue", author: user("b"), texts: [] },
      { kind: "pr", author: user("a"), texts: [] },
      { kind: "issue", author: user("a"), texts: [] },
      { kind: "issue", author: user("c"), texts: [] },
      { kind: "pr", author: bot("dependabot[bot]"), texts: [] },
      { kind: "issue", author: null, texts: [] },
    ]);
    expect(people.map((p) => p.login)).toEqual(["a", "b", "c"]);
  });

  it("credits tools once per item from bot authors, disclosures and co-author trailers", () => {
    const { tools } = tally([
      { kind: "pr", author: bot("dependabot"), texts: [] },
      { kind: "pr", author: user("a"), texts: ["Fix.\n\nCo-authored-by: Copilot App <1+Copilot@users.noreply.github.com>", "Co-authored-by: Copilot App <x>"] },
      { kind: "issue", author: user("a"), texts: ["Investigated and written with help from Claude Opus 5.6."] },
      { kind: "issue", author: user("a"), texts: ["Open in ChatGPT, Claude or GitHub Copilot."] },
    ]);
    expect(tools.map(({ name, pullRequests, issues }) => [name, pullRequests, issues])).toEqual([
      ["Dependabot", 1, 0],
      ["GitHub Copilot", 1, 0],
      ["Claude", 0, 1],
    ]);
  });
});

describe("fetchContributors", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("reads every page of a pull request's commits", async () => {
    const done = { hasNextPage: false, endCursor: null };
    const respond = (data) => ({ ok: true, json: async () => ({ data }) });
    vi.stubGlobal("fetch", vi.fn(async (_url, { body }) => {
      const { query, variables } = JSON.parse(body);
      if (query.includes("node(id:")) {
        expect(variables).toEqual({ id: "PR_1", commitsAfter: "c100" });
        return respond({ node: { commits: { pageInfo: done, nodes: [{ commit: { message: "Co-authored-by: Claude <noreply@anthropic.com>" } }] } } });
      }
      if (query.includes("issues(")) return respond({ repository: { issues: { pageInfo: done, nodes: [] } } });
      return respond({
        repository: {
          pullRequests: {
            pageInfo: done,
            nodes: [{
              id: "PR_1",
              body: "",
              author: { __typename: "User", login: "a", name: null, databaseId: 1 },
              mergeCommit: null,
              commits: { pageInfo: { hasNextPage: true, endCursor: "c100" }, nodes: [{ commit: { message: "Start" } }] },
            }],
          },
        },
      });
    }));
    const { tools } = await fetchContributors("token");
    expect(tools.map(({ name, pullRequests }) => [name, pullRequests])).toEqual([["Claude", 1]]);
  });
});
