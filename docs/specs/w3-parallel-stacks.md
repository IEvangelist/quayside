# One stack per git worktree

Backlog id `w3-parallel-stacks`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | `parallel-stacks` |
| Depends on | [w1-endpoints](w1-endpoints.md), [w0-flags-policy](w0-flags-policy.md) |
| Touches | compose-runner, appmodel |

Why: coding agents work in parallel worktrees, and each needs its own copy of the stack. This is a hypothesis; no issue asks for it directly.
- A Compose file opened from a git worktree (a `.git` file pointing into `worktrees/`) becomes a stack keyed by repository and worktree, with:
  - the project name `<project>-<branch>`;
  - host ports remapped to stable free ports per worktree, kept in `apps.json` and shown as "web 3000 -> 43000";
  - volumes per stack;
  - with local domains on, names like `<service>.<branch>.<project>.localhost`;
  - optional `QUAYSIDE_PORT_<SERVICE>` variables that tell services their URLs.
- Apps groups stacks under their repository with WORKTREE chips. An agent that calls `start_app` with a path inside a worktree gets that worktree's stack.
- A stack whose worktree is gone shows Missing, with Remove Stack and Its Volumes.
- Tests: deterministic port allocation, generated overrides, live (two worktrees of `samples/shop` side by side), flows, DOM. Docs: `apps.md`; `labs`. Shots `apps-stacks`. CHANGELOG.
