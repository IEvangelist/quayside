// Builds the Contributors page roster from the repository's issues and pull requests on GitHub.
// sync.mjs calls fetchContributors on every site build; when GitHub can't be reached it falls
// back to website/contributors.json. Run this file directly to refresh that snapshot.
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const OWNER = "IEvangelist";
const NAME = "quayside";
const avatarHost = "https://avatars.githubusercontent.com";

// A line in an issue or PR description that says a tool helped write it.
const disclosure = (tool) =>
  new RegExp(`^.*\\b(with (the )?help (from|of)|generated (with|by)|written with|assisted by|co-authored (with|by))\\b.*\\b${tool}\\b`, "im");
const trailer = (tool) => new RegExp(`^Co-authored-by:\\s*[^\\n]*\\b${tool}\\b`, "im");

export const TOOLS = [
  {
    name: "Claude",
    href: "https://github.com/apps/claude",
    avatar: `${avatarHost}/in/1236702?s=128`,
    bots: ["claude"],
    text: [disclosure("Claude"), trailer("Claude")],
  },
  {
    name: "GitHub Copilot",
    href: "https://github.com/apps/copilot-swe-agent",
    avatar: `${avatarHost}/in/1143301?s=128`,
    bots: ["copilot", "copilot-swe-agent"],
    text: [disclosure("Copilot"), trailer("Copilot")],
  },
  {
    name: "Dependabot",
    href: "https://github.com/apps/dependabot",
    avatar: `${avatarHost}/in/29110?s=128`,
    bots: ["dependabot"],
    text: [],
  },
];

const byCount = (a, b) => b.pullRequests + b.issues - (a.pullRequests + a.issues) || b.pullRequests - a.pullRequests;

// items: { kind: "issue" | "pr", author: { __typename, login, name?, databaseId? } | null, texts: string[] }
export function tally(items) {
  const people = new Map();
  const tools = TOOLS.map(({ name, href, avatar }) => ({ name, href, avatar, pullRequests: 0, issues: 0 }));
  for (const { kind, author, texts } of items) {
    const field = kind === "pr" ? "pullRequests" : "issues";
    if (author?.__typename === "User") {
      const person = people.get(author.login) ?? { login: author.login, name: author.name || null, avatarId: author.databaseId, pullRequests: 0, issues: 0 };
      person[field] += 1;
      people.set(author.login, person);
    }
    const bot = author?.__typename === "Bot" ? author.login.toLowerCase().replace(/\[bot\]$/, "") : "";
    TOOLS.forEach((tool, i) => {
      if (tool.bots.includes(bot) || texts.some((t) => tool.text.some((re) => re.test(t)))) tools[i][field] += 1;
    });
  }
  return {
    people: [...people.values()].sort((a, b) => byCount(a, b) || a.login.localeCompare(b.login, "en")),
    tools: tools.filter((t) => t.pullRequests + t.issues > 0).sort((a, b) => byCount(a, b) || a.name.localeCompare(b.name, "en")),
  };
}

const AUTHOR = "author { __typename login ... on User { name databaseId } }";
const PAGE = "pageInfo { hasNextPage endCursor }";
const commits = (after) => `commits(first: 100${after}) { ${PAGE} nodes { commit { message } } }`;
const QUERIES = {
  issues: `issues(first: 100, after: $after) { ${PAGE} nodes { body ${AUTHOR} } }`,
  pullRequests: `pullRequests(first: 50, after: $after) { ${PAGE} nodes { id body ${AUTHOR} mergeCommit { message } ${commits("")} } }`,
};

async function request(token, query, variables) {
  const res = await fetch("https://api.github.com/graphql", {
    method: "POST",
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json", "user-agent": "quayside-site" },
    body: JSON.stringify({ query, variables }),
  });
  if (!res.ok) throw new Error(`GitHub GraphQL ${res.status}`);
  const json = await res.json();
  if (json.errors?.length) throw new Error(`GitHub GraphQL: ${json.errors[0].message}`);
  return json.data;
}

async function graphql(token, field) {
  const nodes = [];
  let after = null;
  do {
    const data = await request(
      token,
      `query($owner: String!, $name: String!, $after: String) { repository(owner: $owner, name: $name) { ${QUERIES[field]} } }`,
      { owner: OWNER, name: NAME, after },
    );
    const page = data.repository[field];
    nodes.push(...page.nodes);
    after = page.pageInfo.hasNextPage ? page.pageInfo.endCursor : null;
  } while (after);
  return nodes;
}

// Pull requests with more than 100 commits need further pages, or later co-author trailers are missed.
async function allCommits(token, pull) {
  const messages = pull.commits.nodes.map((c) => c.commit.message);
  let { hasNextPage, endCursor } = pull.commits.pageInfo;
  while (hasNextPage) {
    const data = await request(
      token,
      `query($id: ID!, $commitsAfter: String) { node(id: $id) { ... on PullRequest { ${commits(", after: $commitsAfter")} } } }`,
      { id: pull.id, commitsAfter: endCursor },
    );
    const page = data.node.commits;
    messages.push(...page.nodes.map((c) => c.commit.message));
    ({ hasNextPage, endCursor } = page.pageInfo);
  }
  return messages;
}

export async function fetchContributors(token) {
  if (!token) throw new Error("no GitHub token");
  const [issues, rawPulls] = await Promise.all([graphql(token, "issues"), graphql(token, "pullRequests")]);
  const pulls = [];
  for (const pull of rawPulls) pulls.push({ ...pull, messages: await allCommits(token, pull) });
  const roster = tally([
    ...issues.map((n) => ({ kind: "issue", author: n.author, texts: [n.body ?? ""] })),
    ...pulls.map((n) => ({
      kind: "pr",
      author: n.author,
      texts: [n.body ?? "", n.mergeCommit?.message ?? "", ...n.messages],
    })),
  ]);
  if (!roster.people.length) throw new Error("GitHub returned no contributors");
  return roster;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const token = process.env.GITHUB_TOKEN || process.env.GH_TOKEN || execFileSync("gh", ["auth", "token"], { encoding: "utf8", windowsHide: true }).trim();
  const roster = await fetchContributors(token);
  const file = join(dirname(fileURLToPath(import.meta.url)), "..", "contributors.json");
  writeFileSync(file, `${JSON.stringify(roster, null, 2)}\n`);
  console.log(`Wrote ${roster.people.length} people and ${roster.tools.length} tools to website/contributors.json.`);
}
